use super::{CARD_SELECT, PENDING_FROM, SEARCH_TEXT, ShortTerms};
use crate::store::{Store, clip_rules, clipboard_api, resources};
use anyhow::Result;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, functions::FunctionFlags};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// Build complete, safe card and scope projections before exposing a populated
/// legacy database. Text postings have their own durable, searchable work list.
pub(super) fn prepare(db: &Connection) -> Result<()> {
    db.execute(&format!("{CARD_SELECT} ORDER BY i.section,i.id"), [])?;
    db.execute_batch("INSERT OR IGNORE INTO list_labels(rid,section,category,label)
        SELECT c.rid,c.section,'group',g.value FROM list_cards c,json_each(c.groups_text) g WHERE g.type='text' AND g.value<>'';
        INSERT OR IGNORE INTO list_labels(rid,section,category,label)
        SELECT c.rid,c.section,'source',s.value FROM list_cards c LEFT JOIN item_meta m USING(section,id),
            json_each(CASE WHEN coalesce(json_array_length(m.sources),0)>0 THEN m.sources ELSE json_array(c.source) END) s
        WHERE s.type='text' AND s.value<>'';")?;
    clipboard_api::project_fresh(db)?;
    if let Some(rules) = clip_rules::current_matcher(db)? {
        let mut cards = db
            .prepare("SELECT section,id,rid FROM list_cards WHERE section IN ('clip','archive')")?;
        let mut rows = cards.query([])?;
        while let Some(row) = rows.next()? {
            clip_rules::update_one(
                db,
                &rules,
                row.get_ref(0)?.as_str()?,
                row.get_ref(1)?.as_str()?,
                row.get(2)?,
            )?;
        }
    }
    let mut library = db.prepare("SELECT id FROM list_cards WHERE section='library'")?;
    let mut items = library.query([])?;
    while let Some(row) = items.next()? {
        resources::project(db, row.get_ref(0)?.as_str()?)?;
    }
    db.execute_batch(
        "INSERT OR IGNORE INTO settings VALUES('library-policy-v2','1');
        INSERT INTO search_text_pending SELECT rid FROM list_cards;
        DELETE FROM list_pending;",
    )?;
    Ok(())
}

pub(in crate::store) struct IndexWorker(Arc<AtomicBool>);
impl Drop for IndexWorker {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
impl IndexWorker {
    pub(in crate::store) fn start(store: &Store) -> Result<Option<Self>> {
        if !store
            .db
            .prepare_cached("SELECT 1 FROM search_text_pending LIMIT 1")?
            .exists([])?
        {
            return Ok(None);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let task = stop.clone();
        let file = store.dir.join("dingdong.sqlite3");
        thread::Builder::new()
            .name("dingdong-search-index".into())
            .spawn(move || {
                let result = (|| -> Result<()> {
                    let mut db = writer(&file)?;
                    while !task.load(Ordering::Acquire) {
                        match index_batch(&mut db) {
                            Ok(0) => break,
                            Ok(_) => thread::sleep(Duration::from_millis(1)),
                            Err(rusqlite::Error::SqliteFailure(e, _))
                                if matches!(
                                    e.code,
                                    rusqlite::ErrorCode::DatabaseBusy
                                        | rusqlite::ErrorCode::DatabaseLocked
                                ) =>
                            {
                                thread::sleep(Duration::from_millis(30))
                            }
                            Err(error) => return Err(error.into()),
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    eprintln!("搜索索引将于下次启动继续：{error}");
                }
            })?;
        Ok(Some(Self(stop)))
    }
}

pub(super) fn writer(file: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_millis(200))?;
    db.execute_batch("PRAGMA foreign_keys=ON")?;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    db.create_scalar_function("case_fold", 1, flags, |ctx| {
        Ok(ctx.get_raw(0).as_str()?.to_lowercase())
    })?;
    let terms = std::cell::RefCell::new(ShortTerms::default());
    db.create_scalar_function("search_short_terms", 1, flags, move |ctx| {
        Ok(terms
            .borrow_mut()
            .encode(ctx.get_raw(0).as_str()?)
            .to_owned())
    })?;
    Ok(db)
}

pub(super) fn index_batch(db: &mut Connection) -> rusqlite::Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Limit both postings and source bytes per writer lock. A single oversized
    // item still makes progress; SQLite can read octet_length without materializing its body.
    let upper = {
        let mut budget=tx.prepare_cached(&format!("SELECT p.rid,octet_length(i.groups)+octet_length(i.source)+coalesce(octet_length(m.tags),0)+
            CASE WHEN i.kind='sensitive' THEN 0 ELSE octet_length(i.title) END+
            CASE WHEN i.kind='sensitive' OR (i.section='library' AND i.kind='mcp') THEN 0 ELSE octet_length(i.body) END
            {PENDING_FROM} ORDER BY p.rid LIMIT 512"))?;
        let mut rows = budget.query([])?;
        let mut bytes = 0i64;
        let mut last = None;
        while let Some(row) = rows.next()? {
            bytes = bytes.saturating_add(row.get::<_, i64>(1)?);
            if last.is_some() && bytes > 2 * 1024 * 1024 {
                break;
            }
            last = Some(row.get::<_, i64>(0)?);
        }
        last
    };
    let Some(upper) = upper else {
        return Ok(0);
    };
    // Both postings and their removal from the fallback are visible in the same
    // commit. CROSS JOIN visits only the small current range of pending row IDs.
    for (table, column, body) in [
        ("search_long", "body", SEARCH_TEXT.to_owned()),
        (
            "search_short",
            "terms",
            format!("search_short_terms({SEARCH_TEXT})"),
        ),
    ] {
        tx.prepare_cached(&format!("INSERT OR REPLACE INTO {table}(rowid,{column}) SELECT p.rid,{body} {PENDING_FROM} WHERE p.rid<=?"))?.execute([upper])?;
    }
    let count = tx
        .prepare_cached("DELETE FROM search_text_pending WHERE rid<=?")?
        .execute([upper])?;
    tx.commit()?;
    Ok(count)
}
