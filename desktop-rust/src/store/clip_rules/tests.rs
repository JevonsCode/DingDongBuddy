use super::*;
use crate::store::{Filters, Section};
#[test]
fn rule_filter_matches_existing_and_new_without_archiving() -> anyhow::Result<()> {
    let d = tempfile::tempdir()?;
    let s = Store::open(d.path(), false)?;
    s.capture("prefix\nCase-17📘", "text", "Editor")?;

    let record = s.list(Section::Clipboard, "", "", 1)?.remove(0);
    let old = s.clip_rules()?;
    assert_eq!(old.len(), 4);

    let mut new: Vec<CategoryRule> = serde_json::from_value(serde_json::json!([
        {"id":"ticket","name":"工单","contentPattern":"(?<=Case-)17(?=📘)","sourcePattern":"^Editor$","minCharacters":17,"maxCharacters":17},
        {"id":"all","name":"后备"}
    ]))?;
    let native_len = "prefix\nCase-17📘".encode_utf16().count();
    for rule in &mut new {
        if rule.id == "ticket" {
            rule.min_characters = Some(native_len as u32);
            rule.max_characters = Some(native_len as u32);
        }
    }

    s.replace_clip_rules(&old, &new)?;

    let reader = Store::reader(d.path())?;
    let filter = Filters {
        rule_id: "ticket".into(),
        ..Default::default()
    };
    let rows = reader.page(Section::Clipboard, &filter, None, 50)?.rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, record.id);

    s.capture("prefix\nCase-17📘", "text", "Other")?;
    let history = reader.page(Section::Clipboard, &filter, None, 50)?.rows;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].copies, 2);
    assert_eq!(history[0].source, "Editor · Other");

    assert_eq!(s.count(Section::Archive)?, 0);

    let reordered: Vec<CategoryRule> = vec![new[1].clone(), new[0].clone()];
    s.replace_clip_rules(&new, &reordered)?;

    let filter_ticket = Filters {
        rule_id: "ticket".into(),
        ..Default::default()
    };
    let ticket_rows = reader
        .page(Section::Clipboard, &filter_ticket, None, 50)?
        .rows;
    assert!(ticket_rows.is_empty());

    let stale_result = s.replace_clip_rules(&old, &reordered);
    assert!(stale_result.is_err());

    let mut bad = reordered.clone();
    bad[0].content_pattern = "[".into();
    assert!(s.replace_clip_rules(&reordered, &bad).is_err());
    assert_eq!(s.clip_rules()?, reordered);
    assert_eq!(s.count(Section::Archive)?, 0);
    Ok(())
}

#[test]
fn only_unchanged_builtin_rule_names_follow_the_ui_language() {
    assert_eq!(
        CategoryRule::label("links", "Links"),
        crate::locale::ui("链接")
    );
    assert_eq!(CategoryRule::label("links", "Text"), "Text");
    assert_eq!(CategoryRule::label("other", "Links"), "Links");
    assert_eq!(CategoryRule::label("text", "正文"), "正文");
}

#[test]
fn test_import_repairs_invalid_rules_and_keeps_native_rules() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let old_dir = temp.path().join("old");
    let new_dir = temp.path().join("new");
    std::fs::create_dir_all(&old_dir)?;
    std::fs::create_dir_all(&new_dir)?;

    let rules_path = old_dir.join("clipboard-category-rules.json");
    let groups_path = old_dir.join("clipboard-group-order.json");

    std::fs::write(&rules_path, "{invalid json}")?;
    std::fs::write(
        &groups_path,
        include_str!("fixtures/clipboard-group-order.json"),
    )?;

    let mut store = Store::open(&new_dir, false)?;
    let report = crate::legacy::import(&mut store, &old_dir)?;

    assert_eq!(report.clip_group_count, 3);
    assert_eq!(report.clip_rule_count, 0);
    assert_eq!(report.clip_warnings.len(), 1);

    std::fs::write(
        &rules_path,
        include_str!("fixtures/clipboard-category-rules.json"),
    )?;
    let report = crate::legacy::import(&mut store, &old_dir)?;

    assert_eq!(report.clip_group_count, 0);
    assert_eq!(report.clip_rule_count, 2);
    assert_eq!(report.clip_warnings.len(), 0);

    let native_rules = store.clip_rules()?;
    assert_eq!(native_rules.len(), 2);
    assert_eq!(native_rules[0].id, "ticket");

    store.delete_clip_group("空项目")?;
    store.replace_clip_rules(&store.clip_rules()?, &[])?;

    let report = crate::legacy::import(&mut store, &old_dir)?;
    assert_eq!(
        (
            report.clip_group_count,
            report.clip_rule_count,
            report.clip_warnings.len()
        ),
        (0, 0, 0)
    );
    assert_eq!(store.groups(Section::Clipboard)?, ["客户A", "临时"]);
    assert!(store.clip_rules()?.is_empty());
    Ok(())
}

#[test]
fn test_local_customized_before_import_never_replaced() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let old_dir = temp.path().join("old");
    std::fs::create_dir_all(&old_dir)?;

    let rules_path = old_dir.join("clipboard-category-rules.json");
    let groups_path = old_dir.join("clipboard-group-order.json");

    std::fs::write(
        &rules_path,
        include_str!("fixtures/clipboard-category-rules.json"),
    )?;
    std::fs::write(
        &groups_path,
        include_str!("fixtures/clipboard-group-order.json"),
    )?;

    let mut store = Store::open(&temp.path().join("new"), false)?;
    store.create_clip_group("A")?;
    store.replace_clip_rules(&store.clip_rules()?, &[])?;

    let report = crate::legacy::import(&mut store, &old_dir)?;

    assert_eq!(report.clip_group_count, 0);
    assert_eq!(store.groups(Section::Clipboard)?, ["A"]);
    assert!(store.clip_rules()?.is_empty());
    assert_eq!(report.clip_rule_count, 0);
    assert_eq!(report.clip_warnings.len(), 0);

    Ok(())
}

#[test]
fn indexed_rule_pages_avoid_payload_reads() -> anyhow::Result<()> {
    use anyhow::anyhow;
    use rusqlite::ffi::sqlite3_set_authorizer;
    use serde_json::json;
    use std::collections::HashSet;
    use std::ffi::CStr;
    use std::os::raw::c_char;
    use std::time::Instant;

    unsafe extern "C" fn authorizer(
        _user_data: *mut std::os::raw::c_void,
        action: i32,
        table_name: *const c_char,
        column_name: *const c_char,
        _database_name: *const c_char,
        _trigger_name: *const c_char,
    ) -> i32 {
        if action != rusqlite::ffi::SQLITE_READ {
            return rusqlite::ffi::SQLITE_OK;
        }
        if table_name.is_null() || column_name.is_null() {
            return rusqlite::ffi::SQLITE_OK;
        }
        let table = unsafe { CStr::from_ptr(table_name) };
        let column = unsafe { CStr::from_ptr(column_name) };
        let table_str = table.to_str().unwrap_or("");
        let column_str = column.to_str().unwrap_or("");
        if table_str == "items" && column_str == "body" {
            return rusqlite::ffi::SQLITE_DENY;
        }
        if table_str == "clipboard_formats" {
            return rusqlite::ffi::SQLITE_DENY;
        }
        if table_str == "thumbnails" {
            return rusqlite::ffi::SQLITE_DENY;
        }
        rusqlite::ffi::SQLITE_OK
    }

    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let tx = store.db.unchecked_transaction()?;
    tx.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 6000)
         INSERT INTO items(section,id,kind,title,body,groups,source,updated)
         SELECT 'clip', printf('item-%05d', i), 'text', 'fixture',
                CASE WHEN i % 2 = 0 THEN 'CASE-17' ELSE 'misc' END || printf('%0500d', i),
                '[]', 'Editor', i
         FROM n;",
        [],
    )?;
    super::super::refresh_search(&tx)?;
    tx.commit()?;

    let rules: Vec<CategoryRule> =
        serde_json::from_value(json!([{"id":"ticket","name":"工单","contentPattern":"^CASE-"}]))?;
    let start = Instant::now();
    store.replace_clip_rules(&store.clip_rules()?, &rules)?;
    let save_elapsed = start.elapsed();
    let reader = Store::reader(dir.path())?;
    let handle = unsafe { reader.db.handle() };
    let rc = unsafe { sqlite3_set_authorizer(handle, Some(authorizer), std::ptr::null_mut()) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(anyhow!("authorizer registration failed"));
    }

    println!("reindexed 6000 cards in {save_elapsed:?}");
    let mut cursor = None;
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut total_pages = 0;
    let mut total_items = 0;

    let page_start = Instant::now();
    loop {
        let filters = Filters {
            rule_id: "ticket".into(),
            ..Default::default()
        };
        let page = reader.page(Section::Clipboard, &filters, cursor.as_ref(), 50)?;
        for item in &page.rows {
            if !seen_ids.insert(item.id.clone()) {
                return Err(anyhow!("duplicate item id: {}", item.id));
            }
            if item.body.chars().count() > 180 {
                return Err(anyhow!("preview exceeds 180 chars"));
            }
            total_items += 1;
        }
        total_pages += 1;
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    let loop_elapsed = page_start.elapsed();
    println!("{total_pages} pages and {total_items} matches in {loop_elapsed:?}");
    assert_eq!(total_pages, 60);

    if total_items != 3000 {
        return Err(anyhow!("expected 3000 matching items, got {}", total_items));
    }
    if seen_ids.len() != total_items {
        return Err(anyhow!("unique ids mismatch"));
    }

    let body_result = reader.body(Section::Clipboard, "item-00002");
    assert!(format!("{:#}", body_result.as_ref().unwrap_err()).contains("prohibited"));
    if body_result.is_ok() {
        return Err(anyhow!("body read should have been denied by authorizer"));
    }

    Ok(())
}

#[test]
fn durable_manual_group_and_organize() -> anyhow::Result<()> {
    let tempdir = tempfile::TempDir::new()?;
    let store = Store::open(tempdir.path(), false)?;

    let mut payload = crate::clipboard::Payload::text("original".into());
    payload.formats = vec![(crate::clipboard::RTF.into(), vec![0, 255])];
    store.capture_payload(&payload, "editor")?;

    let i = store.list(Section::Clipboard, "", "", 1)?.remove(0);

    store.create_clip_group("A")?;
    store.create_clip_group("空")?;
    store.move_clip_group("空", -1)?;
    store.assign_groups(&i, &["a".into(), "A".into(), "B".into()])?;
    store.assign_groups(&i, &["a".into(), "A".into(), "B".into()])?;

    let archive = store.list(Section::Clipboard, "", ":group:A", 1)?.remove(0);
    let formats = store.formats(&archive)?;
    assert!(formats.contains(&(crate::clipboard::RTF.into(), vec![0, 255])));

    let re: Vec<CategoryRule> = serde_json::from_value(
        serde_json::json!([{"id":"original","name":"原文","contentPattern":"^original$"}]),
    )?;
    store.replace_clip_rules(&store.clip_rules()?, &re)?;
    let both = Filters {
        category: ":group:A".into(),
        rule_id: "original".into(),
        ..Default::default()
    };
    assert_eq!(
        store.page(Section::Clipboard, &both, None, 50)?.rows[0].id,
        archive.id
    );
    let expected = store.clip_edit(&i)?;
    let mut next = expected.clone();
    next.body = "after".into();
    next.tags = vec!["tag".into()];
    store.organize_clip(&i, &expected, &next)?;

    assert_eq!(store.count(Section::Archive)?, 1);
    assert_eq!(store.body(Section::Archive, &archive.id)?, "original");
    assert_eq!(store.body(Section::Clipboard, &i.id)?, "after");
    assert_eq!(
        store.page(Section::Clipboard, &both, None, 50)?.rows[0].id,
        archive.id
    );
    let source_formats = store.formats(&i)?;
    assert!(source_formats.is_empty());
    let archive_formats = store.formats(&archive)?;
    assert!(archive_formats.contains(&(crate::clipboard::RTF.into(), vec![0, 255])));

    let mut stale = expected.clone();
    stale.body = "stale".into();
    assert!(store.organize_clip(&i, &stale, &next).is_err());

    store.rename_clip_group("A", "项目")?;
    store.remove(Section::Clipboard, &i.id)?;
    store.delete_clip_group("项目")?;

    let b_archives = store.list(Section::Clipboard, "", ":group:B", 1)?;
    assert_eq!(b_archives.len(), 1);
    store.delete_clip_group("B")?;
    assert_eq!(store.list(Section::Clipboard, "", ":group:B", 1)?.len(), 0);

    let reader = Store::reader(tempdir.path())?;
    assert_eq!(reader.groups(Section::Clipboard)?, ["空"]);

    Ok(())
}

#[test]
fn clip_store_defensive_availability_large_text_tiny_budget() {
    use serde_json::json;
    use std::time::Instant;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let huge = "A".repeat(4 * 1024 * 1024);
    store.capture(&huge, "text", "source").unwrap();
    let start = Instant::now();
    let mut rules: Vec<CategoryRule> = serde_json::from_value(json!([
       {"id":"advanced","name":"高级","contentPattern":"(?<=X)Y"},
       {"id":"fallback","name":"兜底"}]))
    .unwrap();
    super::PROJECTION_BYTES.with(|count| count.set(0));
    store
        .replace_clip_rules(&store.clip_rules().unwrap(), &rules)
        .unwrap();
    assert_eq!(super::PROJECTION_BYTES.with(|count| count.get()), 0);
    let elapsed = start.elapsed();
    eprintln!("4 MiB advanced input classified as undetermined in {elapsed:?}");
    assert_eq!(store.clip_rule_limited().unwrap(), 1);
    let select = |id: &str| {
        store
            .page(
                Section::Clipboard,
                &Filters {
                    rule_id: id.into(),
                    ..Default::default()
                },
                None,
                50,
            )
            .unwrap()
            .rows
            .len()
    };
    assert_eq!(select("fallback"), 0);
    store.capture("XYY", "text", "source").unwrap();
    assert_eq!(select("advanced"), 1);
    rules[0].content_pattern = "^A".into();
    store
        .replace_clip_rules(&store.clip_rules().unwrap(), &rules)
        .unwrap();
    assert_eq!(store.clip_rule_limited().unwrap(), 0);
    assert_eq!(select("advanced"), 1);
    rules[0].content_pattern = r"(Y)\1".into();
    store
        .replace_clip_rules(&store.clip_rules().unwrap(), &rules)
        .unwrap();
    assert_eq!(select("advanced"), 1);
    assert_eq!(store.clip_rule_limited().unwrap(), 1);
    assert_eq!(store.count(Section::Archive).unwrap(), 0);
}

#[test]
fn stale_staging_keeps_the_previous_index_and_the_new_capture() -> anyhow::Result<()> {
    let d = tempfile::tempdir()?;
    let store = Store::open(d.path(), false)?;
    store.capture("one", "text", "Editor")?;
    let old = store.clip_rules()?;
    let new: Vec<CategoryRule> =
        serde_json::from_value(serde_json::json!([{"id":"all","name":"任意文本"}]))?;
    let compiled = CompiledRules::new(&new)?;
    let version = store.stage_clip_rules(&compiled)?;
    let writer = Store::open(d.path(), false)?;
    writer.capture("two", "text", "Editor")?;
    assert!(!store.publish_clip_rules(&old, &new, version)?);
    assert_eq!(store.clip_rules()?, old);
    store.replace_clip_rules(&old, &new)?;
    assert_eq!(
        store
            .page(
                Section::Clipboard,
                &Filters {
                    rule_id: "all".into(),
                    ..Default::default()
                },
                None,
                50
            )?
            .rows
            .len(),
        2
    );
    Ok(())
}

#[test]
fn protected_records_never_enter_content_rules_or_the_organize_form() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    store.capture("public sample", "text", "Editor")?;
    let source = store.list(Section::Clipboard, "", "", 1)?.remove(0);
    let original = store.clip_edit(&source)?;
    let mut changed = original.clone();
    changed.body = "token=synthetic_only_private".to_owned();
    changed.groups = vec!["手工".to_owned()];
    store.organize_clip(&source, &original, &changed)?;
    let fresh = store.list(Section::Clipboard, "", "", 1)?.remove(0);
    assert_eq!(fresh.kind, "sensitive");
    assert!(fresh.body.is_empty());
    assert!(store.clip_edit(&source).is_err());
    assert!(
        store
            .list(Section::Clipboard, "synthetic_only", "", 20)?
            .is_empty()
    );
    let rules: Vec<CategoryRule> = serde_json::from_value(
        serde_json::json!([{"id":"contents","name":"按正文","contentPattern":"synthetic_only"},{"id":"all","name":"任意"}]),
    )?;
    super::PROJECTION_BYTES.with(|count| count.set(0));
    store.replace_clip_rules(&store.clip_rules()?, &rules)?;
    assert_eq!(super::PROJECTION_BYTES.with(|count| count.get()), 0);
    assert!(
        store
            .page(
                Section::Clipboard,
                &Filters {
                    rule_id: "contents".into(),
                    ..Default::default()
                },
                None,
                50
            )?
            .rows
            .is_empty()
    );
    assert_eq!(store.count(Section::Archive)?, 1);
    Ok(())
}

#[test]
fn desktop_reopens_an_empty_category_list_without_reviving_deleted_custom_rules()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let s = Store::open(dir.path(), false)?;
    s.capture("sample body", "text", "Editor")?;
    s.replace_clip_rules(&s.clip_rules()?, &[])?;
    assert!(Store::open(dir.path(), false)?.clip_rules()?.is_empty());
    let app = Store::open_desktop(dir.path(), false, &Default::default())?;
    assert_eq!(app.clip_rules()?, super::defaults());
    assert!(app.setting(super::KEY).is_none());
    let query = crate::store::Filters {
        rule_id: "text".into(),
        ..Default::default()
    };
    assert_eq!(app.page(Section::Clipboard, &query, None, 5)?.rows.len(), 1);
    assert!(app.db.query_row("SELECT EXISTS(SELECT 1 FROM imported WHERE section='clip-settings' AND id='clipboard-category-rules.json')",[],|r|r.get::<_,bool>(0))?);
    Ok(())
}
#[test]
fn desktop_keeps_disabled_categories_and_custom_order() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let s = Store::open(dir.path(), false)?;
    let mut rules = s.clip_rules()?;
    rules.reverse();
    for rule in &mut rules {
        rule.enabled = false;
    }
    s.replace_clip_rules(&s.clip_rules()?, &rules)?;
    let desktop = Store::open_desktop(dir.path(), false, &Default::default())?;
    assert_eq!(desktop.clip_rules()?, rules);
    Ok(())
}
