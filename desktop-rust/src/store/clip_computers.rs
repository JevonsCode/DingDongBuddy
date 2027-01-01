//! Device IDs survive aliases, renames and disconnection. They are separate
//! from the ordinary app/source labels, which may be shared by many devices.
use super::Store;
use anyhow::Result;
use rusqlite::Connection;

const PROJECT: &str = "INSERT OR IGNORE INTO list_labels(rid,section,category,label)
 SELECT c.rid,c.section,
   CASE WHEN EXISTS(SELECT 1 FROM json_each(m.tags) t WHERE t.value='device-origin-computer')
        THEN 'origin-computer' ELSE 'origin-device' END,
   substr(tag.value,15)
 FROM item_meta m JOIN list_cards c USING(section,id),json_each(m.tags) tag
 WHERE m.section IN ('clip','archive') AND m.tags LIKE '%device-origin:%'
 AND tag.type='text' AND tag.value GLOB 'device-origin:?*'";

pub(super) fn project_one() -> String {
    format!("{PROJECT} AND m.section=?1 AND m.id=?2")
}

// Upgrade existing cards without rebuilding thumbnails or full-text indexes.
// The initial bulk loader also calls this after populating list_cards.
pub(super) fn backfill(db: &Connection) -> Result<()> {
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key='clip-origin-labels-v1')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let tx = db.unchecked_transaction()?;
    if tx.execute(
        "INSERT OR IGNORE INTO settings VALUES('clip-origin-labels-v1','1')",
        [],
    )? != 0
    {
        tx.execute(PROJECT, [])?;
    }
    tx.commit()?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    pub id: String,
    pub label: String,
    pub computer: bool,
    pub phone: bool,
}

impl Store {
    pub(super) fn has_computer_profiles(&self) -> Result<bool> {
        // Device tables are optional until pairing is first enabled. Never
        // open credentials, contact peers, or start a device worker here.
        let mut stmt = self.db.prepare_cached(
            "SELECT count(*)=2 FROM sqlite_schema WHERE type='table'
             AND name IN ('computer_devices','device_details')",
        )?;
        Ok(stmt.query_row([], |r| r.get(0))?)
    }

    pub(crate) fn clip_origins(&self, scope: &str) -> Result<Vec<Origin>> {
        let (join, remark, paired_id) = if self.has_computer_profiles()? {
            (
                "LEFT JOIN computer_devices d ON d.id=o.peer LEFT JOIN device_details a ON a.id=d.id",
                "nullif(trim(a.remark),'')",
                "d.id IS NOT NULL",
            )
        } else {
            ("", "NULL", "0")
        };
        let group = scope.strip_prefix(":group:");
        let section=match scope {
            ":archive"=>"l.section='archive'",
            _ if group.is_some()=>"l.section IN ('clip','archive') AND EXISTS(SELECT 1 FROM list_labels g WHERE g.rid=l.rid AND g.category='group' AND g.label=?1)
              AND (l.section='archive' OR NOT EXISTS(SELECT 1 FROM item_meta a JOIN list_cards b ON b.id=a.origin WHERE a.section='archive' AND b.rid=l.rid))",
            _=>"l.section='clip'",
        };
        let sql=format!("WITH origins AS (
            SELECT l.label peer,max(l.category='origin-computer') explicit,max(l.rid) rid
            FROM list_labels l WHERE {section} AND l.category IN ('origin-computer','origin-device') GROUP BY l.label)
            SELECT o.peer,coalesce({remark},nullif(json_extract(m.sources,'$[0]'),''),c.source),
                   (o.explicit OR {paired_id}),EXISTS(SELECT 1 FROM phone_devices p WHERE p.id=o.peer)
            FROM origins o JOIN list_cards c USING(rid) LEFT JOIN item_meta m ON m.section=c.section AND m.id=c.id {join}");
        let mut stmt = self.db.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(group), |r| {
            Ok(Origin {
                id: r.get(0)?,
                label: r.get(1)?,
                computer: r.get(2)?,
                phone: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Filters, Section, refresh_search};
    use rusqlite::params;

    #[test]
    fn origin_filter_combines_history_archive_search_source_and_cursor() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let store = Store::open(folder.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        for (id, sec, peer, name, app) in [
            ("a", "clip", "one", "Old", "Browser"),
            ("b", "clip", "one", "New", "Browser"),
            ("c", "clip", "two", "New", "Browser"),
            ("d", "clip", "one", "New", "Other"),
            ("e", "archive", "one", "Old", "Browser"),
            ("f", "archive", "three", "Work", "Browser"),
        ] {
            tx.execute("INSERT INTO items VALUES(?1,?2,'text','Example','Synthetic text','[\"Work\"]',?3,1,0,1,1)",params![sec,id,name])?;
            tx.execute("INSERT INTO item_meta(section,id,tags,sources) VALUES(?,?,json_array('device-origin-computer','device-origin:'||?),json_array(?,?))",params![sec,id,peer,name,app])?;
        }
        refresh_search(&tx)?;
        tx.commit()?;
        let reader = Store::reader(folder.path())?;
        let mut f = Filters {
            computer: "one".into(),
            text: "Synthetic".into(),
            sources: vec!["Browser".into()],
            ..Default::default()
        };
        for (scope, expected, count) in [
            ("", vec!["a", "b"], 2),
            (":archive", vec!["e"], 2),
            (":group:Work", vec!["a", "b", "e"], 3),
            (":group:Missing", vec![], 0),
        ] {
            f.category = scope.into();
            let mut cursor = None;
            let mut actual = Vec::new();
            loop {
                let page = reader.page(Section::Clipboard, &f, cursor.as_ref(), 1)?;
                actual.extend(page.rows.into_iter().map(|row| row.id));
                cursor = page.next;
                if cursor.is_none() {
                    break;
                }
            }
            actual.sort();
            assert_eq!(actual, expected);
            assert_eq!(reader.clip_origins(scope)?.len(), count);
        }
        // A Beta 2 database with existing cards and no origin projection.
        store.db.execute_batch("DELETE FROM list_labels WHERE category GLOB 'origin-*';DELETE FROM settings WHERE key='clip-origin-labels-v1'")?;
        assert!(reader.clip_origins("")?.is_empty());
        drop(store);
        let store = Store::open(folder.path(), false)?;
        assert_eq!(reader.clip_origins("")?.len(), 2);
        let tx = store.db.unchecked_transaction()?;
        tx.execute(
            "UPDATE item_meta SET tags='[]' WHERE section='clip' AND id='c'",
            [],
        )?;
        refresh_search(&tx)?;
        tx.commit()?;
        let left = reader.clip_origins("")?;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "one");
        assert!(left[0].computer);
        Ok(())
    }

    #[test]
    fn mixed_origin_cards_never_inherit_the_other_sections_format() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let store = Store::open(folder.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch("INSERT INTO items VALUES('clip','same','text','Sample','History','[\"Work\"]','Mobile',4,0,1,0);
        INSERT INTO items VALUES('archive','same','image','Sample','Archive','[\"Work\"]','Laptop',5,0,1,0);
        INSERT INTO item_meta(section,id,tags) VALUES('clip','same','[\"device-origin:mobile\"]');
        INSERT INTO item_meta(section,id,tags) VALUES('archive','same','[\"device-origin:desk\",\"device-origin-computer\"]');
        INSERT INTO clipboard_formats VALUES('archive','same','PNG',x'000102');")?;
        refresh_search(&tx)?;
        tx.commit()?;
        let page = store.page(
            Section::Clipboard,
            &Filters {
                category: ":group:Work".into(),
                ..Default::default()
            },
            None,
            10,
        )?;
        assert_eq!(page.rows.len(), 2);
        let details = store.clipboard_card_details(&page.rows, false)?;
        for (n, row) in page.rows.iter().enumerate() {
            let entry = &details[&n];
            assert!(entry.device_origin);
            assert_eq!(entry.computer_origin, row.section == Section::Archive);
            assert_eq!(
                entry.png_bytes,
                (row.section == Section::Archive).then_some(3)
            );
        }
        Ok(())
    }

    #[test]
    fn aliases_do_not_replace_origin_ids_or_depend_on_an_active_connection() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let store = Store::open(folder.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS computer_devices(id TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS device_details(id TEXT PRIMARY KEY, remark TEXT NOT NULL);
        INSERT INTO computer_devices(id) VALUES('desk');
        INSERT INTO device_details(id,remark) VALUES('desk','Desk Alias');
        INSERT INTO items VALUES('clip','x','text','Sample','Example','[]','Laptop',4,0,1,0);
        INSERT INTO item_meta(section,id,tags) VALUES('clip','x','[\"device-origin:desk\"]');",
        )?;
        refresh_search(&tx)?;
        tx.commit()?;
        let before = store.clip_origins("")?;
        assert_eq!(before[0].label, "Desk Alias");
        assert!(before[0].computer);
        let rows = store
            .page(Section::Clipboard, &Filters::default(), None, 10)?
            .rows;
        assert!(store.clipboard_card_details(&rows, false)?[&0].computer_origin);
        store
            .db
            .execute("UPDATE device_details SET remark=''", [])?;
        let after = store.clip_origins("")?;
        assert_eq!(after[0].id, before[0].id);
        assert_eq!(after[0].label, "Laptop");
        store
            .db
            .execute_batch("DELETE FROM device_details; DELETE FROM computer_devices")?;
        assert!(!store.clip_origins("")?[0].computer);
        assert!(!store.clipboard_card_details(&rows, false)?[&0].computer_origin);
        let plan=store.db.prepare("EXPLAIN QUERY PLAN SELECT rid FROM list_labels WHERE section IN ('clip','archive') AND category IN ('origin-computer','origin-device') AND label=?")?.query_map(["desk"],|r|r.get::<_,String>(3))?.collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(
            plan.iter().any(|row| row.contains("labels_by_name")),
            "{plan:?}"
        );
        Ok(())
    }
}
