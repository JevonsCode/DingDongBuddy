use super::{Filters, IndexProgress, Section, Store, refresh, startup};
use anyhow::Result;
use rusqlite::{Connection, params};
use std::{collections::BTreeSet, path::Path};
use tempfile::tempdir;

fn seed(dir: &Path) -> Result<()> {
    let mut shell = Store::open(dir, false)?;
    let db = shell.db.transaction()?;
    db.execute_batch("DELETE FROM settings WHERE key IN ('search-v1','search-clipboard-private-v1','search-mcp-public-fields-v1','library-policy-v2')")?;
    let now = chrono::Local::now().timestamp_millis();
    {
        let mut insert=db.prepare("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned) VALUES (?1,?2,?3,?4,?5,'[]','default-source',?6,1)")?;
        for i in 0..650 {
            insert.execute(params![
                "clip",
                format!("row-{i:04}"),
                "text",
                "visible",
                if i == 610 {
                    "lookuptarget中文"
                } else {
                    "normal"
                },
                now
            ])?;
        }
        for (section, id, kind, title, body) in [
            (
                "clip",
                "tagged",
                "text",
                "hidden-tagged-title",
                "hidden-tagged-body",
            ),
            (
                "clip",
                "declared",
                "SENSITIVE",
                "hidden-known-title",
                "hidden-known-body",
            ),
            (
                "archive",
                "snapshot",
                "url",
                "archive",
                "http://example.test/",
            ),
            (
                "library",
                "our-skill",
                "skill",
                "Visible skill",
                "lookuptarget中文",
            ),
            (
                "library",
                "private-mcp",
                "mcp",
                "Visible server",
                "private-mcp-body",
            ),
        ] {
            insert.execute(params![section, id, kind, title, body, now])?;
        }
    }
    db.execute_batch(r#"INSERT INTO item_meta(section,id,document,tags,sources) VALUES
        ('clip','tagged','{}','["  SeNsItIvE　"]','[]'),
        ('clip','row-0610','{"sortOrder":3,"activation":"disabled"}','["custom","code"]','["tool A","tool B"]'),
        ('library','our-skill','{"sortOrder":1,"projectRoots":["a"]}','["资源"]','[]');
        UPDATE items SET groups='["saved"]' WHERE section='archive';"#)?;
    db.commit()?;
    Ok(())
}

fn count(db: &Connection, table: &str) -> Result<i64> {
    Ok(db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?)
}
fn hits(db: &Store, section: Section, text: &str) -> Result<Vec<String>> {
    let filters = Filters {
        text: text.into(),
        ..Filters::default()
    };
    Ok(db
        .page(section, &filters, None, 50)?
        .rows
        .into_iter()
        .map(|r| r.id)
        .collect())
}
fn searchable(store: &Store) -> Result<()> {
    for term in ["lookuptarget", "中文", "中"] {
        assert_eq!(hits(store, Section::Clipboard, term)?, ["row-0610"]);
        assert_eq!(hits(store, Section::Library, term)?, ["our-skill"]);
        assert_eq!(
            store.resource_text_candidates(&BTreeSet::from([term.to_string()]))?,
            ["our-skill".to_owned()].into_iter().collect()
        );
    }
    for term in [
        "hidden-tagged-title",
        "hidden-tagged-body",
        "hidden-known-title",
        "hidden-known-body",
        "private-mcp-body",
    ] {
        assert!(hits(store, Section::Clipboard, term)?.is_empty());
        assert!(hits(store, Section::Library, term)?.is_empty());
    }
    assert_eq!(
        hits(store, Section::Library, "visible server")?,
        ["private-mcp"]
    );
    Ok(())
}

#[test]
fn queued_cards_match_foreground_projections_and_search_before_during_after_indexing() -> Result<()>
{
    let a = tempdir()?;
    let b = tempdir()?;
    seed(a.path())?;
    seed(b.path())?;
    // Use identical original timestamps so every persisted projection is comparable.
    let native = Connection::open(a.path().join("dingdong.sqlite3"))?;
    let stamp: i64 = native.query_row("SELECT updated FROM items LIMIT 1", [], |r| r.get(0))?;
    Connection::open(b.path().join("dingdong.sqlite3"))?
        .execute("UPDATE items SET updated=?", [stamp])?;
    let fast = Store::initialize(a.path(), false, Some(&IndexProgress::default()))?;
    let standard = Store::open(b.path(), false)?;
    let mut writer = startup::writer(&a.path().join("dingdong.sqlite3"))?;
    fast.db.execute(
        "ATTACH DATABASE ? AS oracle",
        [b.path().join("dingdong.sqlite3").to_str().unwrap()],
    )?;
    for table in [
        "list_cards",
        "list_labels",
        "clip_api_meta",
        "clip_api_tags",
        "clip_api_groups",
        "resource_policy",
        "resource_scope_labels",
    ] {
        for (one, two) in [("main", "oracle"), ("oracle", "main")] {
            let same:bool=fast.db.query_row(&format!("SELECT NOT EXISTS(SELECT * FROM {one}.{table} EXCEPT SELECT * FROM {two}.{table})"),[],|r|r.get(0))?;
            assert!(same, "{one} and {two} disagree in {table}");
        }
    }
    assert_eq!(count(&fast.db, "search_text_pending")?, 655);
    assert_eq!(count(&fast.db, "search_long")?, 0);
    searchable(&fast)?;
    searchable(&standard)?;
    assert_eq!(startup::index_batch(&mut writer)?, 512);
    // Row 0610 is still pending while visible row 0001 is already in the FTS.
    assert_eq!(count(&fast.db, "search_text_pending")?, 143);
    searchable(&fast)?;
    while startup::index_batch(&mut writer)? > 0 {}
    searchable(&fast)?;
    assert_eq!(count(&fast.db, "search_short")?, 655);
    Ok(())
}
#[test]
fn locked_and_rolled_back_batch_resumes_after_reopen_and_edits_beat_the_queue() -> Result<()> {
    let dir = tempdir()?;
    seed(dir.path())?;
    let mut store = Store::initialize(dir.path(), false, Some(&IndexProgress::default()))?;
    let path = dir.path().join("dingdong.sqlite3");
    let mut writer = startup::writer(&path)?;
    {
        let hold = store
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        assert!(
            matches!(startup::index_batch(&mut writer),Err(rusqlite::Error::SqliteFailure(code,_)) if code.code==rusqlite::ErrorCode::DatabaseBusy)
        );
        drop(hold);
    }
    writer.execute_batch("CREATE TEMP TRIGGER simulated_interrupt BEFORE DELETE ON main.search_text_pending BEGIN SELECT RAISE(ABORT,'synthetic interrupted commit'); END;")?;
    assert!(startup::index_batch(&mut writer).is_err());
    assert_eq!(count(&store.db, "search_long")?, 0);
    assert_eq!(count(&store.db, "search_short")?, 0);
    assert_eq!(count(&store.db, "search_text_pending")?, 655);
    drop(writer);
    drop(store);
    let mut store = Store::open(dir.path(), false)?;
    {
        let tx = store.db.transaction()?;
        tx.execute(
            "UPDATE items SET body='fresh-after-edit' WHERE id='row-0610' AND section='clip'",
            [],
        )?;
        tx.execute(
            "DELETE FROM items WHERE id='our-skill' AND section='library'",
            [],
        )?;
        refresh(&tx)?;
        tx.commit()?;
    }
    assert!(hits(&store, Section::Clipboard, "lookuptarget")?.is_empty());
    assert!(hits(&store, Section::Library, "lookuptarget")?.is_empty());
    assert_eq!(
        hits(&store, Section::Clipboard, "fresh-after-edit")?,
        ["row-0610"]
    );
    assert_eq!(count(&store.db, "search_text_pending")?, 653);
    let mut second = startup::writer(&path)?;
    while startup::index_batch(&mut second)? > 0 {}
    assert_eq!(count(&store.db, "search_long")?, 654);
    assert_eq!(
        hits(&store, Section::Clipboard, "fresh-after-edit")?,
        ["row-0610"]
    );
    Ok(())
}

#[test]
fn existing_index_repairs_normalized_private_tags_before_serving_rows() -> Result<()> {
    let dir = tempdir()?;
    seed(dir.path())?;
    let s = Store::open(dir.path(), false)?;
    s.db.execute_batch("DELETE FROM settings WHERE key='search-clipboard-private-tags-v2';
        UPDATE items SET kind='text',title='previously visible' WHERE section='clip' AND id='tagged';
        DELETE FROM list_pending;
        UPDATE list_cards SET kind='text',title='previously visible',preview='hidden-tagged-body' WHERE section='clip' AND id='tagged';")?;
    drop(s);
    let reopened = Store::open(dir.path(), false)?;
    assert!(hits(&reopened, Section::Clipboard, "hidden-tagged-body")?.is_empty());
    assert!(hits(&reopened, Section::Clipboard, "previously visible")?.is_empty());
    let safe:bool=reopened.db.query_row("SELECT kind='sensitive' AND preview='' FROM list_cards WHERE section='clip' AND id='tagged'",[],|r|r.get(0))?;
    assert!(safe);
    Ok(())
}

#[test]
fn pending_resources_are_folded_once_across_query_chunks_and_never_include_mcp() -> Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let dir = tempdir()?;
    seed(dir.path())?;
    let s = Store::initialize(dir.path(), false, Some(&IndexProgress::default()))?;
    s.db.execute_batch(
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated)
        VALUES ('library','indexed','prompt','visible','indexedword','[]','QA',1)",
    )?;
    refresh(&s.db)?;
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    s.db.create_scalar_function(
        "case_fold",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        move |ctx| {
            observed.fetch_add(1, Ordering::Relaxed);
            Ok(ctx.get_raw(0).as_str()?.to_lowercase())
        },
    )?;
    let mut terms: BTreeSet<_> = (0..130).map(|i| format!("absent{i}")).collect();
    terms.extend(
        [
            "",
            ".*",
            "[a-z]",
            "private-mcp-body",
            "visible server",
            "indexedword",
            "空白",
        ]
        .map(str::to_owned),
    );
    assert_eq!(
        s.resource_text_candidates(&terms)?,
        ["indexed".to_string()].into()
    );
    assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
    terms.extend(["中文", "lookuptarget"].map(str::to_owned));
    let both = ["our-skill".to_string(), "indexed".to_string()].into();
    let mut writer = startup::writer(&dir.path().join("dingdong.sqlite3"))?;
    {
        let tx = s.db.unchecked_transaction()?;
        assert_eq!(s.resource_text_candidates(&terms)?, both);
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
        while startup::index_batch(&mut writer)? > 0 {}
        // The reader must stay on the original snapshot until its caller commits.
        assert_eq!(s.resource_text_candidates(&terms)?, both);
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
        tx.commit()?;
    }
    assert_eq!(s.resource_text_candidates(&terms)?, both);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    Ok(())
}

#[test]
fn index_budget_does_not_queue_multiple_oversized_texts_in_a_transaction() -> Result<()> {
    let dir = tempdir()?;
    seed(dir.path())?;
    let file = dir.path().join("dingdong.sqlite3");
    let raw = Connection::open(&file)?;
    raw.execute(
        "UPDATE items SET body=? WHERE id IN ('row-0000','row-0001','row-0002') AND section='clip'",
        ["合".repeat(750_000)],
    )?;
    let s = Store::initialize(dir.path(), false, Some(&IndexProgress::default()))?;
    let mut db = startup::writer(&file)?;
    let first = startup::index_batch(&mut db)?;
    // Lexical rid order puts a small archive and a private card ahead of the oversized rows.
    assert!(first < 10);
    assert_eq!(startup::index_batch(&mut db)?, 1);
    assert_eq!(startup::index_batch(&mut db)?, 1);
    assert!(count(&s.db, "search_text_pending")? > 600);
    Ok(())
}
