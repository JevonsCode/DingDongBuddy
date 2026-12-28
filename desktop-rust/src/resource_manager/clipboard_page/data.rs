use crate::store::{Filters, Item, Section, Store, clip_groups, refresh_search};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, types::Value};
use std::collections::BTreeSet;
#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq)]
pub(super) struct ClipboardKey {
    pub archived: bool,
    pub id: String,
}

impl ClipboardKey {
    pub fn section(&self) -> Section {
        if self.archived {
            Section::Archive
        } else {
            Section::Clipboard
        }
    }

    pub fn from_item(item: &Item) -> Self {
        Self {
            archived: item.section == Section::Archive,
            id: item.id.clone(),
        }
    }
}

pub(super) enum Action<'a> {
    ArchiveTo(&'a [String]),
    Delete,
}

pub(super) fn apply(
    store: &Store,
    selected: &BTreeSet<ClipboardKey>,
    action: Action<'_>,
) -> Result<()> {
    if selected.is_empty() {
        return Ok(());
    }
    if let Action::ArchiveTo(groups) = &action {
        ensure!(!groups.is_empty(), "请选择归档分组");
    }
    let tx = rusqlite::Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    for key in selected {
        let section = key.section();
        match action {
            Action::Delete => {
                ensure!(
                    tx.execute(
                        "DELETE FROM items WHERE section=?1 AND id=?2",
                        params![section.key(), key.id]
                    )? == 1,
                    "选中的条目已发生变化，请重新选择"
                );
            }
            Action::ArchiveTo(add) => {
                let groups: Option<String> = tx
                    .query_row(
                        "SELECT groups FROM items WHERE section=?1 AND id=?2",
                        params![section.key(), key.id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let Some(groups) = groups else {
                    anyhow::bail!("选中的条目已发生变化，请重新选择")
                };
                let item = Item {
                    section,
                    id: key.id.clone(),
                    kind: String::new(),
                    title: String::new(),
                    body: String::new(),
                    groups: serde_json::from_str(&groups)?,
                    source: String::new(),
                    updated: 0,
                    pinned: false,
                    enabled: true,
                    copies: 0,
                };
                let mut merged = store.editable_groups(&item)?;
                merged.extend_from_slice(add);
                store.assign_groups_in(&tx, &item, &clip_groups::unique(&merged))?;
            }
        }
    }
    refresh_search(&tx)?;
    tx.commit()?;
    Ok(())
}
// The native list retains only eight pages of previews. Select the entire loaded range
// using the same indexed query and read just the two fields that identify a row.
pub(super) fn loaded_keys(
    store: &Store,
    filter: &Filters,
    limit: usize,
    only: Option<&BTreeSet<ClipboardKey>>,
) -> Result<BTreeSet<ClipboardKey>> {
    if limit == 0 || only.is_some_and(BTreeSet::is_empty) {
        return Ok(BTreeSet::new());
    }
    let (inner, mut binds) = store.page_query(Section::Clipboard, filter, None, limit)?;
    let mut sql = format!("SELECT id,section FROM (SELECT id,section FROM ({inner}) LIMIT ?)");
    binds.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
    if let Some(keys) = only {
        let keys: Vec<_> = keys.iter().map(|v| (v.section().key(), &v.id)).collect();
        sql.push_str(" WHERE (section,id) IN (SELECT json_extract(value,'$[0]'),json_extract(value,'$[1]') FROM json_each(?))");
        binds.push(serde_json::to_string(&keys)?.into());
    }
    let mut statement = store.db.prepare(&sql)?;
    Ok(statement
        .query_map(rusqlite::params_from_iter(binds), |row| {
            Ok(ClipboardKey {
                archived: row.get_ref(1)?.as_str()? == "archive",
                id: row.get(0)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}
pub(super) fn rule_for(
    db: &Connection,
    item: &Item,
    rules: &[crate::store::clip_rules::CategoryRule],
    custom: bool,
) -> Result<String> {
    let id: Option<String> = if custom {
        db.prepare_cached("SELECT l.label FROM list_cards c JOIN list_labels l ON c.rid=l.rid WHERE c.section=? AND c.id=? AND l.category='clip-rule'")?
            .query_row(params![item.section.key(),item.id],|row|row.get(0)).optional()?
    } else {
        rules
            .iter()
            .find(|r| r.enabled && r.kinds.contains(&item.kind))
            .map(|r| r.id.clone())
    };
    Ok(id
        .and_then(|id| {
            rules
                .iter()
                .find(|rule| rule.id == id)
                .map(|rule| rule.name.clone())
        })
        .unwrap_or_else(|| "未分类".into()))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: &str, source: &str, n: i64) -> Item {
        Item {
            section: Section::Clipboard,
            id: id.to_owned(),
            kind: "text".into(),
            title: "相同标题".into(),
            body: format!("合成正文 {n}"),
            groups: Vec::new(),
            source: source.into(),
            updated: n,
            pinned: false,
            enabled: true,
            copies: 1,
        }
    }
    #[test]
    fn bulk_archive_provenance_rollback_and_explicit_delete() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let a = item("a", "Alpha", 1);
        let b = item("b", "Beta", 2);
        store.put(Section::Clipboard, &a)?;
        store.put(Section::Clipboard, &b)?;
        let one = BTreeSet::from([ClipboardKey::from_item(&a)]);
        let both = BTreeSet::from([ClipboardKey::from_item(&a), ClipboardKey::from_item(&b)]);
        apply(&store, &one, Action::ArchiveTo(&["已有组".into()]))?;
        apply(&store, &both, Action::ArchiveTo(&["新归档".into()]))?;
        let archive: String = store.db.query_row(
            "SELECT id FROM item_meta WHERE section='archive' AND origin='a'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(store.editable_groups(&a)?, vec!["已有组", "新归档"]);
        let mut missing = both.clone();
        missing.insert(ClipboardKey {
            archived: false,
            id: "z-removed".into(),
        });
        assert!(apply(&store, &missing, Action::Delete).is_err());
        assert_eq!(store.body(Section::Clipboard, "a")?, a.body);
        apply(&store, &one, Action::Delete)?;
        assert_eq!(store.body(Section::Archive, &archive)?, a.body);
        assert_eq!(store.body(Section::Clipboard, "b")?, b.body);
        let archived = BTreeSet::from([ClipboardKey {
            archived: true,
            id: archive.clone(),
        }]);
        apply(&store, &archived, Action::Delete)?;
        assert!(store.body(Section::Archive, &archive).is_err());
        Ok(())
    }
    #[test]
    fn select_loaded_multi_source_pages_and_candidates() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        for n in 0..145 {
            let name = match n % 3 {
                0 => "Alpha",
                1 => "Beta",
                _ => "Excluded",
            };
            let item = item(&format!("qa-{n:03}"), name, n);
            store.put(Section::Clipboard, &item)?;
        }
        let f = Filters {
            sources: vec!["Alpha".into(), "Beta".into()],
            text: "合成".into(),
            ..Default::default()
        };
        let ids = loaded_keys(&store, &f, 73, None)?;
        assert_eq!(ids.len(), 73);
        let mut paged = BTreeSet::new();
        let mut after = None;
        while paged.len() < 73 {
            let page = store.page(
                Section::Clipboard,
                &f,
                after.as_ref(),
                (73 - paged.len()).min(19),
            )?;
            assert!(!page.rows.is_empty());
            for i in &page.rows {
                assert_ne!(i.source, "Excluded");
                paged.insert(ClipboardKey::from_item(i));
            }
            after = page.next;
        }
        assert_eq!(ids, paged);
        let all = loaded_keys(&store, &f, 200, None)?;
        assert_eq!(all.len(), 97);
        let wanted = BTreeSet::from([
            ClipboardKey {
                archived: false,
                id: "qa-144".into(),
            },
            ClipboardKey {
                archived: false,
                id: "qa-143".into(),
            },
            ClipboardKey {
                archived: false,
                id: "qa-000".into(),
            },
        ]);
        let visible = loaded_keys(&store, &f, 73, Some(&wanted))?;
        assert_eq!(visible.len(), 1);
        assert_eq!(visible.first().unwrap().id, "qa-144");
        Ok(())
    }
}
