use crate::paged_list::ClipboardKey;
use crate::store::{
    Item, Store, clip_groups,
    clipboard_edit::{CardStamp, Projection, review_statement},
    refresh_search,
};
use anyhow::{Result, ensure};
use rusqlite::{TransactionBehavior, params};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Marked = BTreeMap<ClipboardKey, CardStamp>;

pub(super) enum Action<'a> {
    ArchiveTo {
        existing: &'a BTreeSet<String>,
        new_name: &'a str,
    },
    Delete,
}

pub(super) const CHANGED: &str = "所选记录或分组已变化，未执行操作，请重新选择";

#[derive(Debug)]
pub(super) struct Changed;
impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(CHANGED)
    }
}
impl std::error::Error for Changed {}

pub(super) fn apply(store: &Store, selected: &Marked, action: Action<'_>) -> Result<()> {
    if selected.is_empty() {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    ensure!(
        crate::clipboard_mode::Modules::read(&tx)?.clipboard,
        "剪贴板已关闭"
    );
    {
        // One catalog lookup per batch. Explicitly selected destinations must
        // still exist, while the separate text field may create a new group.
        let mut order = Vec::new();
        let mut add = BTreeSet::new();
        if let Action::ArchiveTo { existing, new_name } = action {
            order = clip_groups::ordered(&tx)?;
            ensure!(existing.iter().all(|name| order.contains(name)), Changed);
            add.clone_from(existing);
            if !new_name.trim().is_empty() {
                add.insert(new_name.trim().to_owned());
            }
            ensure!(!add.is_empty(), "请选择归档分组");
        }
        let count = order.len();
        let mut read = review_statement(&tx)?;
        let mut delete = tx.prepare_cached("DELETE FROM items WHERE section=?1 AND id=?2")?;
        for (key, expected) in selected {
            let section = key.section();
            let groups = {
                let mut rows = read.query(params![section.key(), key.id])?;
                let current = Projection::from_row(rows.next()?.ok_or(Changed)?)?;
                ensure!(current.stamp() == *expected, Changed);
                current.into_groups()
            };
            if add.is_empty() {
                ensure!(
                    delete.execute(params![section.key(), key.id])? == 1,
                    Changed
                );
            } else {
                let item = Item {
                    section,
                    id: key.id.clone(),
                    groups,
                    kind: String::new(),
                    title: String::new(),
                    body: String::new(),
                    source: String::new(),
                    updated: 0,
                    pinned: false,
                    enabled: true,
                    copies: 0,
                };
                let mut merged = store.editable_groups(&item)?;
                merged.extend(add.iter().cloned());
                let groups = clip_groups::normalize_in_order(&mut order, &merged)?;
                store.assign_normalized_groups(&tx, &item, &groups)?;
            }
        }
        if count != order.len() {
            clip_groups::store_order(&tx, &order)?;
        }
    }
    refresh_search(&tx)?;
    tx.commit()?;
    Ok(())
}
pub(crate) struct ClipRecord {
    pub category: String,
    pub groups: Vec<String>,
    pub sources: Vec<String>,
}

impl ClipRecord {
    // Keep the selected page row intact for revalidation on Copy. Hand the
    // full text directly to the viewer, never back to the list cache.
    pub(crate) fn load(store: &Store, item: &Item) -> Result<(Self, Option<String>)> {
        use crate::store::{clip_rules, clipboard_edit::check_card};
        let tx = store.db.unchecked_transaction()?;
        check_card(&tx, item)?;
        ensure!(clip_rules::KINDS.contains(&item.kind.as_str()), Changed);
        let (raw, rule): (Option<String>, Option<String>) = tx
            .prepare_cached(
                "SELECT m.sources, rule.label FROM list_cards c
             LEFT JOIN item_meta m USING(section,id)
             LEFT JOIN list_labels rule ON rule.rid=c.rid AND rule.category='clip-rule'
             WHERE c.section=?1 AND c.id=?2",
            )?
            .query_row(params![item.section.key(), item.id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        // A malformed optional history must not mask a valid primary source.
        // Keep this fallback separate from the mandatory privacy checks above.
        let mut sources: Vec<String> = raw
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        sources.retain(|v| !v.trim().is_empty());
        if sources.is_empty() && !item.source.trim().is_empty() {
            sources.push(item.source.clone());
        }
        let rules = clip_rules::configured(&tx)?;
        let custom = rules.is_some();
        let category = rule_for(
            &item.kind,
            &rules.unwrap_or_else(clip_rules::defaults),
            custom,
            rule.as_deref(),
        );
        let groups = store.editable_groups(item)?;
        let body = (item.kind != "sensitive")
            .then(|| store.card_body(item))
            .transpose()?;
        tx.commit()?;
        Ok((
            Self {
                category,
                groups,
                sources,
            },
            body,
        ))
    }
}

// Resolve labels against the current language without a database access
// or a second cache in the render loop. Unmatched custom rules stay unclassified.
pub(super) fn rule_for(
    kind: &str,
    rules: &[crate::store::clip_rules::CategoryRule],
    custom: bool,
    projected: Option<&str>,
) -> String {
    let rule = if custom {
        projected.and_then(|id| rules.iter().find(|r| r.enabled && r.id == id))
    } else {
        rules
            .iter()
            .find(|r| r.enabled && r.kinds.iter().any(|k| k == kind))
    };
    rule.map_or_else(|| crate::locale::ui("未分类"), |r| r.display_name())
        .to_owned()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::paged_list::ClipboardPages;
    use crate::store::{Filters, Section};
    fn selected(items: &[Item]) -> Marked {
        items
            .iter()
            .map(|row| {
                (
                    ClipboardKey::from_item(row),
                    Projection::from_item(row).stamp(),
                )
            })
            .collect()
    }

    fn archive_new(store: &Store, selected: &Marked, name: &str) -> Result<()> {
        apply(
            store,
            selected,
            Action::ArchiveTo {
                existing: &BTreeSet::new(),
                new_name: name,
            },
        )
    }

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
    fn record_details_load_one_full_body_with_all_sources_and_reject_stale_cards() -> Result<()> {
        let d = tempfile::tempdir()?;
        let store = Store::open(d.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        let text = "Case 42 ".repeat(1024);
        tx.execute(r#"INSERT INTO items VALUES('clip','same','text','Sample',?1,'["Work","Later"]','Editor',5,0,1,17)"#, [&text])?;
        tx.execute_batch(r#"
            INSERT INTO item_meta(section,id,sources) VALUES('clip','same','["Editor","Notes","Maps"]');
            INSERT INTO items VALUES('archive','same','sensitive','Secret','Hidden','["Work"]','Vault',6,0,1,1);
        "#)?;
        refresh_search(&tx)?;
        tx.commit()?;
        let custom: Vec<crate::store::clip_rules::CategoryRule> =
            serde_json::from_str(r#"[{"id":"work","name":"Ticket","contentPattern":"^Case"}]"#)?;
        store.replace_clip_rules(&store.clip_rules()?, &custom)?;
        let rows = store
            .page(
                Section::Clipboard,
                &Filters {
                    category: ":group:Work".into(),
                    ..Default::default()
                },
                None,
                50,
            )?
            .rows;
        let row = rows
            .iter()
            .find(|i| i.section == Section::Clipboard)
            .unwrap();
        assert!(row.body.len() < text.len());
        let (record, body) = ClipRecord::load(&store, row)?;
        assert_eq!(body.as_ref(), Some(&text));
        assert_eq!(row.copies, 17);
        assert_eq!(row.groups, ["Work", "Later"]);
        assert_eq!(record.groups, row.groups);
        assert_eq!(record.category, "Ticket");
        assert_eq!(record.sources, ["Editor", "Notes", "Maps"]);
        let archive = rows.iter().find(|i| i.section == Section::Archive).unwrap();
        let (record, hidden) = ClipRecord::load(&store, archive)?;
        assert!(hidden.is_none());
        assert_eq!(record.sources, ["Vault"]);
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch(r#"
            INSERT INTO items VALUES('archive','other','text','Sample','Case','["From archive"]','Editor',4,0,1,1);
            INSERT INTO item_meta(section,id,origin) VALUES('archive','other','same');
        "#)?;
        refresh_search(&tx)?;
        tx.commit()?;
        assert_eq!(ClipRecord::load(&store, row)?.0.groups, ["From archive"]);
        assert_eq!(ClipRecord::load(&store, archive)?.0.groups, ["Work"]);
        store.db.execute_batch("UPDATE item_meta SET sources='invalid' WHERE section='clip'; DELETE FROM list_pending WHERE section='clip';")?;
        assert_eq!(ClipRecord::load(&store, row)?.0.sources, ["Editor"]);
        store.db.execute_batch(
            r#"UPDATE item_meta SET tags='["sensitive"]' WHERE section='clip';
            DELETE FROM list_pending WHERE section='clip';"#,
        )?;
        assert!(ClipRecord::load(&store, row).is_err());
        assert!(ClipRecord::load(&store, archive).is_ok());
        store
            .db
            .execute("DELETE FROM items WHERE section='archive'", [])?;
        assert!(ClipRecord::load(&store, archive).is_err());
        Ok(())
    }

    #[test]
    fn page_rules_distinguish_archive_and_history_and_do_not_label_unmatched_rows() -> Result<()> {
        let d = tempfile::tempdir()?;
        let store = Store::open(d.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch(r#"
        INSERT INTO items VALUES('archive','same','image','Sample','Photo','["Work"]','Camera',6,0,1,1);
        INSERT INTO items VALUES('clip','same','text','Sample','Case 1','["Work"]','Editor',5,0,1,1);
        INSERT INTO items VALUES('archive','unmatched','text','Sample','Note','["Work"]','QA',4,0,1,1);
        INSERT INTO clipboard_formats VALUES('archive','same','PNG',x'00010203');
        INSERT INTO item_meta(section,id,tags) VALUES('clip','same','["device-origin:mobile"]');
        "#)?;
        refresh_search(&tx)?;
        tx.commit()?;
        let old = store.clip_rules()?;
        let mut custom: Vec<crate::store::clip_rules::CategoryRule> = serde_json::from_str(
            r#"[
            {"id":"work","name":"Ticket","contentPattern":"^Case"},
            {"id":"camera","name":"Photos","kinds":["image"]}
        ]"#,
        )?;
        store.replace_clip_rules(&old, &custom)?;
        let reader = Store::reader(d.path())?;
        let tx = reader.db.unchecked_transaction()?;
        let page = reader.page(
            Section::Clipboard,
            &Filters {
                category: ":group:Work".into(),
                ..Default::default()
            },
            None,
            50,
        )?;
        let rows = &page.rows;
        assert_eq!(rows.len(), 3);
        let mut next = custom.clone();
        next[0].enabled = false;
        store.replace_clip_rules(&custom, &next)?;
        // Despite a concurrent change the labels must belong to the same
        // read snapshot as the rows, just like image sizes and origin flags.
        let cards = reader.clipboard_card_details(rows, true)?;
        let popup = reader.clipboard_card_details(rows, false)?;
        assert!(popup.values().all(|c| c.rule_id.is_none()));
        for (i, row) in rows.iter().enumerate() {
            let card = cards.get(&i);
            let id = card.and_then(|v| v.rule_id.as_deref());
            let label = rule_for(&row.kind, &custom, true, id);
            match (row.section, row.id.as_str()) {
                (Section::Clipboard, "same") => {
                    assert_eq!(label, "Ticket");
                    assert!(cards[&i].device_origin);
                    assert_eq!(cards[&i].png_bytes, None);
                }
                (Section::Archive, "same") => {
                    assert_eq!(label, "Photos");
                    assert!(!cards[&i].device_origin);
                    assert_eq!(cards[&i].png_bytes, Some(4));
                }
                (Section::Archive, "unmatched") => {
                    assert!(card.is_none());
                    assert_eq!(label, crate::locale::ui("未分类"));
                }
                _ => unreachable!(),
            }
        }
        tx.commit()?;
        let updated = reader.clipboard_card_details(rows, true)?;
        assert!(
            updated
                .values()
                .all(|card| card.rule_id.as_deref() != Some("work"))
        );
        assert_eq!(rule_for("text", &old, false, None), old[3].display_name());
        assert_eq!(
            rule_for("text", &next, true, Some("work")),
            crate::locale::ui("未分类")
        );
        custom[0].name = "Renamed".into();
        assert_eq!(rule_for("text", &custom, true, Some("work")), "Renamed");
        Ok(())
    }

    #[test]
    fn manager_groups_follow_latest_archive_in_page_snapshot_only() -> Result<()> {
        let d = tempfile::tempdir()?;
        let store = Store::open(d.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch(r#"
        INSERT INTO items VALUES('clip','shared','text','Sample','Note','[]','QA',5,0,1,1);
        INSERT INTO items VALUES('archive','shared','text','Other','Note','["Unrelated"]','QA',6,0,1,1);
        INSERT INTO items VALUES('archive','a','text','Old','Note','["Old"]','QA',1,0,1,1);
        INSERT INTO items VALUES('archive','b','text','Current','Note','["Trip","Ride"]','QA',4,0,1,1);
        INSERT INTO items VALUES('archive','c','text','Tie','Note','["Other"]','QA',4,0,1,1);
        INSERT INTO item_meta(section,id,origin) VALUES('archive','a','shared'),('archive','c','shared'),('archive','b','shared');
        "#)?;
        refresh_search(&tx)?;
        tx.commit()?;
        let reader = Store::reader(d.path())?;
        let tx = reader.db.unchecked_transaction()?;
        let rows = reader
            .page(Section::Clipboard, &Filters::default(), None, 50)?
            .rows;
        assert_eq!(rows.len(), 1);
        store.db.execute(
            "UPDATE items SET groups='[]' WHERE section='archive' AND id='b'",
            [],
        )?;
        let groups = |store: &Store| -> Result<Option<Box<str>>> {
            Ok(store
                .clipboard_card_details(&rows, true)?
                .remove(&0)
                .and_then(|card| card.archive_groups))
        };
        assert_eq!(groups(&reader)?.as_deref(), Some("Trip · Ride"));
        assert_eq!(reader.editable_groups(&rows[0])?, ["Trip", "Ride"]);
        assert!(rows[0].groups.is_empty());
        assert!(reader.clipboard_card_details(&rows, false)?.is_empty());
        tx.commit()?;
        assert_eq!(groups(&reader)?.as_deref(), Some(""));
        store.db.execute(
            "DELETE FROM item_meta WHERE section='archive' AND origin='shared'",
            [],
        )?;
        assert!(groups(&reader)?.is_none());
        Ok(())
    }

    #[test]
    fn fifty_custom_categories_match_one_page_without_fetching_bodies_again() -> Result<()> {
        let d = tempfile::tempdir()?;
        let store = Store::open(d.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        for i in 0..50 {
            tx.execute(
                "INSERT INTO items VALUES('clip',?1,'text','Sample',?2,'[]','QA',?3,0,1,1)",
                params![format!("id-{i}"), format!("Item {i}"), i],
            )?;
            tx.execute(
                "INSERT INTO items VALUES('archive',?1,'text','Sample','Note',?2,'QA',?3,0,1,1)",
                params![format!("archive-{i}"), format!(r#"["Group {i}"]"#), i],
            )?;
            tx.execute(
                "INSERT INTO item_meta(section,id,origin) VALUES('archive',?1,?2)",
                params![format!("archive-{i}"), format!("id-{i}")],
            )?;
        }
        refresh_search(&tx)?;
        tx.commit()?;
        let custom: Vec<crate::store::clip_rules::CategoryRule> = serde_json::from_str(
            r#"[
            {"id":"even","name":"Even","contentPattern":"[02468]$"},
            {"id":"odd","name":"Odd"}
        ]"#,
        )?;
        store.replace_clip_rules(&store.clip_rules()?, &custom)?;
        let reader = Store::reader(d.path())?;
        let rows = reader
            .page(Section::Clipboard, &Filters::default(), None, 50)?
            .rows;
        assert_eq!(rows.len(), 50);
        assert!(reader.clipboard_card_details(&rows, false)?.is_empty());
        let batch = reader.clipboard_card_details(&rows, true)?;
        assert_eq!(batch.len(), 50);
        for (i, row) in rows.iter().enumerate() {
            let expected = if row.updated % 2 == 0 { "Even" } else { "Odd" };
            assert_eq!(
                batch[&i].archive_groups.as_deref().unwrap(),
                format!("Group {}", row.updated)
            );
            assert_eq!(
                rule_for(&row.kind, &custom, true, batch[&i].rule_id.as_deref()),
                expected
            );
        }
        Ok(())
    }

    #[test]
    fn pending_bulk_write_aborts_if_clipboard_was_disabled() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let a = item("a", "Alpha", 1);
        store.put(Section::Clipboard, &a)?;
        let selected = selected(std::slice::from_ref(&a));
        crate::clipboard_mode::Modules {
            clipboard: false,
            ..Default::default()
        }
        .save(&store)?;
        assert!(apply(&store, &selected, Action::Delete).is_err());
        assert!(archive_new(&store, &selected, "Group").is_err());
        assert_eq!(store.body(Section::Clipboard, "a")?, a.body);
        assert!(store.editable_groups(&a)?.is_empty());
        crate::clipboard_mode::Modules::legacy(true).save(&store)?;
        archive_new(&store, &selected, "Group")?;
        assert_eq!(store.editable_groups(&a)?, vec!["Group"]);
        Ok(())
    }

    #[test]
    fn bulk_archive_provenance_rollback_and_explicit_delete() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let a = item("a", "Alpha", 1);
        let b = item("b", "Beta", 2);
        store.put(Section::Clipboard, &a)?;
        store.put(Section::Clipboard, &b)?;
        let one = selected(std::slice::from_ref(&a));
        let both = selected(&[a.clone(), b.clone()]);
        archive_new(&store, &one, "已有组")?;
        archive_new(&store, &both, "新归档")?;
        let archive: String = store.db.query_row(
            "SELECT id FROM item_meta WHERE section='archive' AND origin='a'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(store.editable_groups(&a)?, vec!["已有组", "新归档"]);
        let mut missing = both.clone();
        missing.insert(
            ClipboardKey {
                archived: false,
                id: "z-removed".into(),
            },
            Projection::from_item(&a).stamp(),
        );
        assert!(apply(&store, &missing, Action::Delete).is_err());
        assert_eq!(store.body(Section::Clipboard, "a")?, a.body);
        apply(&store, &one, Action::Delete)?;
        assert_eq!(store.body(Section::Archive, &archive)?, a.body);
        assert_eq!(store.body(Section::Clipboard, "b")?, b.body);
        let candidate = store
            .list(Section::Archive, "", "", 2)?
            .into_iter()
            .find(|row| row.id == archive)
            .expect("expected archive for a");
        let archived = selected(&[candidate]);
        apply(&store, &archived, Action::Delete)?;
        assert!(store.body(Section::Archive, &archive).is_err());
        Ok(())
    }
    #[test]
    fn changed_late_row_rolls_back_earlier_deletes_archives_and_catalog_additions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let other = Store::open(dir.path(), false)?;
        let a = item("a", "Alpha", 1);
        let b = item("z", "Beta", 2);
        store.put(Section::Clipboard, &a)?;
        store.put(Section::Clipboard, &b)?;
        for edit in [
            "UPDATE items SET title='Renamed' WHERE id='z'",
            "UPDATE items SET body='Changed' WHERE id='z'",
            "UPDATE items SET pinned=1 WHERE id='z'",
            "UPDATE items SET copies=copies+1 WHERE id='z'",
            r#"UPDATE items SET groups='["Other"]' WHERE id='z'"#,
            "UPDATE items SET kind='sensitive' WHERE id='z'",
            "DELETE FROM items WHERE id='z'",
        ] {
            let selection = selected(&store.list(Section::Clipboard, "", "", 10)?);
            let tx = other.db.unchecked_transaction()?;
            tx.execute_batch(edit)?;
            refresh_search(&tx)?;
            tx.commit()?;
            for result in [
                apply(&store, &selection, Action::Delete),
                archive_new(&store, &selection, "Uncommitted"),
            ] {
                assert!(result.unwrap_err().is::<Changed>(), "{edit}");
                assert_eq!(store.body(Section::Clipboard, "a")?, a.body);
                assert!(store.groups(Section::Clipboard)?.is_empty());
                assert_eq!(store.count(Section::Archive)?, 0);
            }
        }
        Ok(())
    }

    #[test]
    fn archive_destinations_must_still_exist_and_reuse_stored_spelling() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let a = item("a", "Alpha", 1);
        store.put(Section::Clipboard, &a)?;
        store.create_clip_group("Work")?;
        let picked = selected(std::slice::from_ref(&a));
        let destinations = BTreeSet::from(["Work".to_owned()]);
        let archive = || {
            apply(
                &store,
                &picked,
                Action::ArchiveTo {
                    existing: &destinations,
                    new_name: " Summer ",
                },
            )
        };
        store.rename_clip_group("Work", "Renamed")?;
        assert!(archive().unwrap_err().is::<Changed>());
        assert_eq!(store.groups(Section::Clipboard)?, ["Renamed"]);
        assert_eq!(store.count(Section::Archive)?, 0);
        store.rename_clip_group("Renamed", "Work")?;
        archive()?;
        archive_new(&store, &picked, "summer")?;
        assert_eq!(store.groups(Section::Clipboard)?, ["Work", "Summer"]);
        assert_eq!(store.count(Section::Archive)?, 1);
        let mut names = store.editable_groups(&a)?;
        names.sort();
        assert_eq!(names, ["Summer", "Work"]);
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
        let mut pages = ClipboardPages::default();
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
            assert!(pages.accept(paged.len(), &page.rows));
            for i in &page.rows {
                assert_ne!(i.source, "Excluded");
                paged.insert(ClipboardKey::from_item(i));
            }
            after = page.next;
        }
        assert_eq!(pages.keys().cloned().collect::<BTreeSet<_>>(), paged);
        let first = pages.clone();
        let page = store.page(Section::Clipboard, &f, after.as_ref(), 200)?;
        assert!(pages.accept(paged.len(), &page.rows));
        assert_eq!(pages.keys().count(), 97);
        assert_eq!(first.keys().count(), 73);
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
        let visible: BTreeSet<_> = first
            .keys()
            .filter(|k| wanted.contains(*k))
            .cloned()
            .collect();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible.first().unwrap().id, "qa-144");
        Ok(())
    }
}
