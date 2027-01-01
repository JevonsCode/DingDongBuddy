use super::*;
use crate::{
    legacy::upgrade::Source,
    resource_transfer::{HISTORY_FILE, persist, selection::Selection},
};

#[test]
fn same_id_rows_are_independent_and_only_selected_online_requests_run() -> Result<()> {
    let root = tempdir()?;
    let db = Store::open(root.path(), false)?;
    let local = resource("shared", "prompt", "Local row");
    let mut a = resource("shared", "prompt", "");
    a["contentURL"] = json!("https://example.invalid/a");
    let mut b = a.clone();
    b["contentURL"] = json!("https://example.invalid/b");
    let items = parse(vec![a, local, b])?;
    let mut devices = Selection::new(&items, false);
    assert_eq!((devices.count, devices.online), (0, 0));
    devices.toggle(&items, 1);
    assert_eq!((devices.count, devices.online), (1, 0));
    let only_local = prepare(&db, devices.collect(&items), no_fetch)?;
    assert_eq!(only_local.rows.len(), 1);
    assert_eq!(only_local.rows[0].0.body(), "Local row");
    let mut files = Selection::new(&items, true);
    assert_eq!((files.count, files.online), (3, 2));
    files.toggle(&items, 0);
    files.toggle(&items, 1);
    assert_eq!((files.count, files.online), (1, 1));
    assert!(!files.contains(0) && files.contains(2));
    let mut fetched = vec![];
    let plan = prepare(&db, files.collect(&items), |url| {
        fetched.push(url.to_owned());
        Ok("Selected online row".into())
    })?;
    assert_eq!(fetched, ["https://example.invalid/b"]);
    assert_eq!(count(&db)?, 0);
    assert!(history(&db)?.is_empty());
    let receipt = persist::commit_from(&db, &plan, "file", "choices.json")?;
    assert_eq!(receipt.imported, 1);
    assert_eq!(
        db.body(crate::store::Section::Library, "shared")?,
        "Selected online row"
    );
    assert_eq!(history(&db)?[0].source, "choices.json");
    Ok(())
}

#[test]
fn review_totals_follow_selection_and_commit_rechecks_concurrent_changes() -> Result<()> {
    let root = tempdir()?;
    let store = Store::open(root.path(), false)?;
    let items = parse(vec![
        resource("a", "prompt", "One"),
        resource("a", "prompt", "Two"),
        resource("b", "prompt", "One"),
    ])?;
    let all = prepare(&store, items.clone(), no_fetch)?;
    assert_eq!((all.new_count, all.duplicates, all.conflicts), (1, 1, 1));
    let mut chosen = Selection::new(&items, true);
    chosen.toggle(&items, 0);
    let plan = prepare(&store, chosen.collect(&items), no_fetch)?;
    assert_eq!((plan.new_count, plan.duplicates, plan.conflicts), (2, 0, 0));
    install(&store, vec![resource("a", "prompt", "Existing")])?;
    let receipt = commit(&store, &plan)?;
    assert_eq!(receipt.imported, 1);
    assert_eq!(receipt.conflicts, ["a"]);
    assert_eq!(store.body(crate::store::Section::Library, "a")?, "Existing");
    Ok(())
}

#[test]
fn old_history_merges_once_with_safe_sources_and_survives_restart() -> Result<()> {
    let root = tempdir()?;
    let from = root.path().join("from");
    let to = root.path().join("to");
    fs::create_dir(&from)?;
    let db = Store::open(&to, false)?;
    install(&db, vec![resource("current", "prompt", "Current entry")])?;
    let prior = history(&db)?[0].at.clone();
    drop(db);
    let records = json!([
        {"kind":"file","source":"/old/private/ideas.json","createdAt":"2025-01-02T12:15:20Z","importedCount":3,"duplicateIds":["b"],"conflictIds":["a"]},
        {"kind":"link","source":"https://example.invalid/private/name?q=discard#ignore","createdAt":"2025-01-04T01:02:03.456Z","onlineTitles":["Atlas","River"]},
        {"kind":"device","source":"Desk","createdAt":"2025-01-03T10:15:20+08:00","importedCount":1}
    ]);
    let path = from.join(HISTORY_FILE);
    fs::write(&path, records.to_string())?;
    let source = Source::selected(from.clone());
    assert_eq!(source.run(&to)?.bundle_history, 3);
    assert_eq!(source.run(&to)?.bundle_history, 0);
    let reopened = Store::open(&to, false)?;
    let rows = history(&reopened)?;
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].at, prior);
    assert_eq!(rows[1].source, "example.invalid");
    assert_eq!(rows[1].online, ["Atlas", "River"]);
    assert_eq!(rows[2].source, "Desk");
    assert_eq!(rows[3].source, "ideas.json");
    assert_eq!(rows[3].imported, 3);
    assert_eq!(rows[3].duplicates, ["b"]);
    assert_eq!(rows[3].conflicts, ["a"]);
    let json = serde_json::to_string(&rows)?;
    assert!(!json.contains("private") && !json.contains("discard"));
    assert_eq!(count(&reopened)?, 1);
    assert_eq!(fs::read_to_string(&path)?, records.to_string());
    fs::write(&path, "invalid")?;
    let result = source.run(&to)?;
    assert!(result.bundle_history_note.is_some());
    assert_eq!(serde_json::to_string(&history(&reopened)?)?, json);
    Ok(())
}

#[test]
fn legacy_history_cannot_evict_existing_receipts_or_overwrite_broken_data() -> Result<()> {
    let root = tempdir()?;
    let to = root.path().join("new");
    let from = root.path().join("old");
    fs::create_dir(&from)?;
    let store = Store::open(&to, false)?;
    let old = (0..50)
        .map(|n| {
            json!({
                "source": format!("{n}.json"),
                "kind": "file",
                "createdAt": format!("2026-01-01T12:00:{n:02}Z")
            })
        })
        .collect::<Vec<_>>();
    fs::write(from.join(HISTORY_FILE), serde_json::to_vec(&old)?)?;
    install(&store, vec![resource("one", "prompt", "Current")])?;
    let source = Source::selected(from);
    let result = source.run(&to)?;
    assert_eq!(result.bundle_history, 49);
    assert!(result.bundle_history_note.is_some());
    assert_eq!(source.run(&to)?.bundle_history, 0);
    let saved = history(&store)?;
    assert_eq!(saved.len(), 50);
    assert!(saved.iter().any(|e| e.source == "JSON 文件"));
    assert!(saved.iter().all(|e| e.source != "0.json"));
    store.set_setting(persist::HISTORY, "malformed")?;
    assert!(source.run(&to)?.bundle_history_note.is_some());
    let plan = prepare(
        &store,
        parse(vec![resource("two", "prompt", "Further entry")])?,
        no_fetch,
    )?;
    let receipt = commit(&store, &plan)?;
    assert!(receipt.history_unavailable);
    assert_eq!(count(&store)?, 2);
    assert_eq!(
        store.setting(persist::HISTORY).as_deref(),
        Some("malformed")
    );
    Ok(())
}

#[test]
fn a_reviewed_skip_cannot_become_an_insert_after_local_deletion() -> Result<()> {
    let root = tempdir()?;
    let db = Store::open(root.path(), false)?;
    let one = resource("keep", "prompt", "Local");
    install(&db, vec![one.clone()])?;
    let plan = prepare(
        &db,
        parse(vec![one, resource("keep", "prompt", "Other")])?,
        no_fetch,
    )?;
    assert_eq!((plan.duplicates, plan.conflicts), (1, 1));
    db.db.execute(
        "DELETE FROM items WHERE section='library' AND id='keep'",
        [],
    )?;
    assert_eq!(commit(&db, &plan)?.imported, 0);
    assert_eq!(count(&db)?, 0);
    Ok(())
}

#[test]
fn history_write_failure_rolls_back_the_upgrade_and_can_be_retried() -> Result<()> {
    let root = tempdir()?;
    let to = root.path().join("new");
    let from = root.path().join("old");
    fs::create_dir(&from)?;
    let db = Store::open(&to, false)?;
    fs::write(
        from.join(HISTORY_FILE),
        br#"[{"createdAt":"2025-01-02T12:15:20Z","source":"demo.json"}]"#,
    )?;
    fs::write(
        from.join("resource-library.json"),
        serde_json::to_vec(&vec![resource("demo", "prompt", "Sample")])?,
    )?;
    let source = Source::selected(from);
    db.db.execute_batch("CREATE TRIGGER reject_test_history BEFORE INSERT ON settings
        WHEN NEW.key='resource_bundle_history_v2' BEGIN SELECT RAISE(ABORT, 'test history failure'); END;")?;
    let error = source.run(&to).expect_err("expected a failed transaction");
    assert!(format!("{error:#}").contains("test history failure"));
    assert!(history(&db)?.is_empty());
    assert_eq!(count(&db)?, 0);
    db.db.execute_batch("DROP TRIGGER reject_test_history")?;
    assert_eq!(source.run(&to)?.bundle_history, 1);
    assert_eq!(count(&db)?, 1);
    assert_eq!(history(&db)?.len(), 1);
    Ok(())
}
