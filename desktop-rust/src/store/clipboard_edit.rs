use super::{Item, Section, Store, refresh_search};
use crate::{classify, clipboard};
use anyhow::{Result, ensure};
use rusqlite::{Transaction, TransactionBehavior, params};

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
