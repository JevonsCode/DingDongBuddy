use super::{Item, Section, Store, refresh_search};
use crate::{classify, clipboard};
use anyhow::{Result, ensure};
use rusqlite::{Transaction, TransactionBehavior, params};

use std::borrow::Cow;
use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;

/// Only list-safe fields. Neither the clipboard body nor any attachments
/// are read when checking a selection. The key (section, id) is separate.
#[derive(Hash, Eq, PartialEq)]
pub(crate) struct Projection<'a> {
    kind: &'a str,
    title: &'a str,
    preview: &'a str,
    groups: Cow<'a, [String]>,
    source: &'a str,
    updated: i64,
    pinned: bool,
    enabled: bool,
    copies: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CardStamp(u64);

impl<'a> Projection<'a> {
    pub(crate) fn from_item(item: &'a Item) -> Self {
        Self {
            kind: &item.kind,
            title: &item.title,
            preview: &item.body,
            groups: Cow::Borrowed(&item.groups),
            source: &item.source,
            updated: item.updated,
            pinned: item.pinned,
            enabled: item.enabled,
            copies: item.copies,
        }
    }

    // Same column order as page_query, without materializing owned strings.
    pub(crate) fn from_row(row: &'a rusqlite::Row<'_>) -> Result<Self> {
        let groups = match row.get_ref(4)?.as_str()? {
            "[]" => Cow::Borrowed(&[][..]),
            text => Cow::Owned(serde_json::from_str::<Vec<String>>(text)?),
        };
        Ok(Self {
            kind: row.get_ref(1)?.as_str()?,
            title: row.get_ref(2)?.as_str()?,
            preview: row.get_ref(3)?.as_str()?,
            groups,
            source: row.get_ref(5)?.as_str()?,
            updated: row.get(6)?,
            pinned: row.get(7)?,
            enabled: row.get(8)?,
            copies: row.get(9)?,
        })
    }

    // Per-process comparison across page eviction. Never serialize or log it.
    pub(crate) fn stamp(&self) -> CardStamp {
        static HASH: OnceLock<RandomState> = OnceLock::new();
        CardStamp(HASH.get_or_init(RandomState::new).hash_one(self))
    }

    pub(crate) fn into_groups(self) -> Vec<String> {
        self.groups.into_owned()
    }
}

pub(crate) fn review_statement<'a>(
    tx: &'a Transaction<'_>,
) -> Result<rusqlite::CachedStatement<'a>> {
    let sql = format!(
        "SELECT c.id,c.kind,c.title,c.preview,c.groups_text,c.source,c.updated,c.pinned,c.enabled,c.copies
         FROM list_cards c WHERE c.section=?1 AND c.id=?2 AND {} AND {}",
        Store::CLIP_PROJECTION_READY, Store::CURRENT_CLIP_CARD
    );
    Ok(tx.prepare_cached(&sql)?)
}

pub(crate) fn check_card(tx: &Transaction<'_>, item: &Item) -> Result<()> {
    ensure!(item.section != Section::Library, "请选择剪贴板记录");
    ensure!(
        crate::clipboard_mode::Modules::read(tx)?.clipboard,
        "剪贴板已关闭"
    );
    let mut read = review_statement(tx)?;
    let mut rows = read.query(params![item.section.key(), item.id])?;
    let current = rows.next()?.map(Projection::from_row).transpose()?;
    ensure!(
        current == Some(Projection::from_item(item)),
        "记录已被更改或删除，请重新打开"
    );
    Ok(())
}

pub(crate) enum CardChange {
    TogglePin,
    Delete,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditField {
    Title,
    Text,
}
impl EditField {
    pub fn caption(self) -> &'static str {
        match self {
            Self::Title => "编辑标题",
            Self::Text => "编辑文本",
        }
    }
}

pub(super) fn update_text_formats(
    tx: &Transaction<'_>,
    item: &Item,
    body: &str,
    sensitive: bool,
) -> Result<()> {
    tx.execute(
        "DELETE FROM clipboard_formats WHERE section=?1 AND id=?2 AND format IN (?3,?4)",
        params![item.section.key(), item.id, clipboard::HTML, clipboard::RTF],
    )?;
    if item.kind == "file" {
        tx.execute(
            "DELETE FROM clipboard_formats WHERE section=?1 AND id=?2 AND format=?3",
            params![item.section.key(), item.id, clipboard::FILES],
        )?;
        if !sensitive {
            let paths = body
                .lines()
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if let Some(bytes) = clipboard::files_bytes(&paths) {
                tx.execute(
                    "INSERT INTO clipboard_formats VALUES(?1,?2,?3,?4)",
                    params![item.section.key(), item.id, clipboard::FILES, bytes],
                )?;
            }
        }
    }
    Ok(())
}

impl Store {
    /// Menus and confirmations may outlive a projected row. Check the same
    /// safe fields the user saw while holding the write reservation. Never
    /// copy the original body or attachment into the confirmation state.
    pub(crate) fn change_clipboard_card(&self, item: &Item, change: CardChange) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        check_card(&tx, item)?;
        let statement = match change {
            CardChange::TogglePin => {
                "UPDATE items SET pinned=NOT pinned WHERE section=?1 AND id=?2"
            }
            CardChange::Delete => "DELETE FROM items WHERE section=?1 AND id=?2",
        };
        ensure!(
            tx.execute(statement, params![item.section.key(), item.id])? == 1,
            "记录已被更改或删除，请重新打开"
        );
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn edit_clipboard(
        &self,
        item: &Item,
        field: EditField,
        original: &str,
        value: &str,
    ) -> Result<()> {
        ensure!(item.section != Section::Library, "请选择剪贴板记录");
        ensure!(!value.trim().is_empty(), "内容不能为空");
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let stamp = chrono::Utc::now().timestamp_millis();
        let changed = match field {
            EditField::Title => {
                let safe_title = classify::private_title(value).unwrap_or(value.trim());
                tx.execute(
                    "UPDATE items SET title=?1,updated=?2 WHERE section=?3 AND id=?4 AND title=?5",
                    params![safe_title, stamp, item.section.key(), item.id, original],
                )?
            }
            EditField::Text => {
                let protected = classify::private_title(value);
                let changed = tx.execute("UPDATE items SET body=?1,kind=CASE WHEN ?2 IS NULL THEN kind ELSE 'sensitive' END,
                    title=coalesce(?2,title),updated=?3 WHERE section=?4 AND id=?5 AND body=?6",
                    params![value, protected, stamp, item.section.key(), item.id, original])?;
                if changed == 1 && value != original {
                    update_text_formats(&tx, item, value, protected.is_some())?;
                }
                changed
            }
        };
        ensure!(changed == 1, "记录已被更改或删除，请重新打开");
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_rechecks_the_projected_row_and_keeps_the_other_section() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch(r#"INSERT INTO items VALUES('clip','same','text','History','One','[]','QA',13,0,1,1);
            INSERT INTO items VALUES('archive','same','text','Archive','Two','["QA"]','QA',13,0,1,1);"#)?;
        refresh_search(&tx)?;
        tx.commit()?;
        let archive = || -> Result<Item> { Ok(store.list(Section::Archive, "", "", 1)?.remove(0)) };
        let original = archive()?;
        store.change_clipboard_card(&original, CardChange::TogglePin)?;
        assert!(
            store
                .change_clipboard_card(&original, CardChange::TogglePin)
                .is_err()
        );
        assert!(
            store
                .change_clipboard_card(&original, CardChange::Delete)
                .is_err()
        );
        let pinned = archive()?;
        assert!(pinned.pinned);
        assert!(!store.list(Section::Clipboard, "", "", 1)?[0].pinned);
        // A second writer can update groups or content without advancing the timestamp.
        let other = Store::open(dir.path(), false)?;
        for sql in [
            r#"UPDATE items SET groups='["Changed"]' WHERE section='archive'"#,
            "UPDATE items SET body='Changed' WHERE section='archive'",
            "UPDATE items SET title='Renamed', updated=updated+1 WHERE section='archive'",
        ] {
            let prior = archive()?;
            let tx = other.db.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            refresh_search(&tx)?;
            tx.commit()?;
            assert!(
                store
                    .change_clipboard_card(&prior, CardChange::Delete)
                    .is_err()
            );
        }
        let current = archive()?;
        store.change_clipboard_card(&current, CardChange::Delete)?;
        assert!(
            store
                .change_clipboard_card(&current, CardChange::Delete)
                .is_err()
        );
        assert_eq!(store.count(Section::Archive)?, 0);
        assert_eq!(store.body(Section::Clipboard, "same")?, "One");
        Ok(())
    }

    #[test]
    fn pending_privacy_changes_block_actions_and_hidden_cards_stay_deletable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        store.capture_payload(&clipboard::Payload::text("Example".into()), "QA")?;
        let before = store.list(Section::Clipboard, "", "", 1)?.remove(0);
        store
            .db
            .execute("UPDATE items SET kind='sensitive' WHERE section='clip'", [])?;
        assert!(
            store
                .change_clipboard_card(&before, CardChange::Delete)
                .is_err()
        );
        let tx = store.db.unchecked_transaction()?;
        refresh_search(&tx)?;
        tx.commit()?;
        let private = store.list(Section::Clipboard, "", "", 1)?.remove(0);
        assert!(private.body.is_empty());
        assert!(
            store
                .change_clipboard_card(&before, CardChange::TogglePin)
                .is_err()
        );
        let mut resource = private.clone();
        resource.section = Section::Library;
        assert!(
            store
                .change_clipboard_card(&resource, CardChange::Delete)
                .is_err()
        );
        store.change_clipboard_card(&private, CardChange::Delete)?;
        assert_eq!(store.count(Section::Clipboard)?, 0);
        Ok(())
    }

    #[test]
    fn separate_edits_preserve_archived_content_and_drop_only_obsolete_formats() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path(), false)?;
        let mut payload = clipboard::Payload::text("第一份正文".into());
        payload
            .formats
            .push((clipboard::HTML.into(), b"<b>one</b>".to_vec()));
        db.capture_payload(&payload, "测试")?;
        let history = db.list(Section::Clipboard, "", "", 2)?.remove(0);
        db.assign_groups(&history, &["原始版本".into()])?;
        let archived = db.list(Section::Archive, "", "", 2)?.remove(0);
        db.edit_clipboard(&history, EditField::Title, &history.title, "  新标题  ")?;
        assert!(
            db.edit_clipboard(&history, EditField::Title, &history.title, "覆盖")
                .is_err()
        );
        assert_eq!(db.formats(&history)?.len(), 1);
        db.edit_clipboard(&history, EditField::Text, &payload.body, " 第二份正文\n")?;
        assert!(
            db.edit_clipboard(&history, EditField::Text, &payload.body, "旧编辑")
                .is_err()
        );
        assert!(db.formats(&history)?.is_empty());
        let hit = db.list(Section::Clipboard, "第二份", "", 2)?.remove(0);
        assert_eq!(hit.title, "新标题");
        assert_eq!(db.body(Section::Clipboard, &hit.id)?, " 第二份正文\n");
        assert_eq!(db.body(Section::Archive, &archived.id)?, payload.body);
        assert_eq!(db.formats(&archived)?.len(), 1);
        db.edit_clipboard(
            &history,
            EditField::Text,
            " 第二份正文\n",
            "token=synthetic_only_private",
        )?;
        assert!(
            db.list(Section::Clipboard, "synthetic_only", "", 2)?
                .is_empty()
        );
        Ok(())
    }
}
