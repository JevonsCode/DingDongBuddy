use super::{
    query::{Query, columns, plan},
    *,
};
use crate::store::{Store, refresh_search};
use rusqlite::params;
use serde_json::{Value, json};
fn fixtures(s: &crate::store::Store) -> anyhow::Result<()> {
    let mut stmt = s.db.prepare(
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )?;
    stmt.execute(params![
        "clip",
        "normal",
        "text",
        "ordinary",
        "NORMAL-ONLY-819",
        "[]",
        "QA",
        100,
        0,
        1,
        1,
    ])?;
    stmt.execute(params![
        "clip",
        "private",
        "sensitive",
        "PRIVATE-TITLE-914",
        "sk-test-PRIVATE-MARKER-914",
        "[]",
        "QA",
        101,
        0,
        1,
        1,
    ])?;
    stmt.execute(params![
        "archive",
        "arch",
        "text",
        "archive note",
        "archive-only",
        "[\"Work\"]",
        "QA",
        102,
        1,
        1,
        1,
    ])?;
    drop(stmt);

    let mut stmt =
        s.db.prepare("INSERT INTO item_meta(section,id,tags) VALUES (?1,?2,?3)")?;
    stmt.execute(params![
        "clip",
        "normal",
        "[\"clipboard\",\"text\",\"alias:qa\"]",
    ])?;
    stmt.execute(params![
        "clip",
        "private",
        "[\"clipboard\",\"text\",\"sensitive\"]",
    ])?;
    stmt.execute(params!["archive", "arch", "[\"clipboard\",\"text\"]",])?;
    drop(stmt);

    crate::store::search::refresh(&s.db)?;
    Ok(())
}
#[test]
fn private_history_requires_all_three_gates() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    fixtures(&store)?;

    let call = |permission: &str,
                sensitive: &str,
                content: &str,
                text: &str|
     -> anyhow::Result<(u16, Value)> {
        store.set_setting(PERMISSION, permission)?;
        history(
            &store,
            &json!({"q":text,"includeSensitiveClipboard":sensitive,"includeContent":content}),
        )
    };
    // Content requested without permission -> 403.
    let (status, value) = call("false", "true", "true", "PRIVATE-MARKER-914")?;
    assert_eq!(value["setting"], "allowAgentClipboardContent");
    assert_eq!(value["status"], "forbidden");
    assert_eq!(status, 403);

    // Permitted AND both gates -> matched 1, exactly secret content.
    let (status, value) = call("true", "true", "true", "PRIVATE-MARKER-914")?;
    assert_eq!(status, 200);
    assert_eq!(value["counts"]["matched"].as_u64(), Some(1));
    let items = value["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0]["content"].as_str(),
        Some("sk-test-PRIVATE-MARKER-914")
    );
    assert_eq!(items[0]["title"].as_str(), Some("PRIVATE-TITLE-914"));

    // All other combos: matched 0, hiddenSensitive 0, no private body/title in output.
    let combos = [
        ("true", "false", "true"),
        ("true", "true", "false"),
        ("true", "false", "false"),
        ("false", "true", "false"),
        ("false", "false", "false"),
    ];
    for (permission, include_sensitive, include_content) in combos {
        for term in ["PRIVATE-MARKER-914", "PRIVATE-TITLE-914"] {
            let (status, value) = call(permission, include_sensitive, include_content, term)?;
            assert_eq!(status, 200);
            assert_eq!(value["counts"]["matched"].as_u64(), Some(0));
            assert_eq!(value["counts"]["hiddenSensitive"].as_u64(), Some(0));
            let items = value["items"].as_array().unwrap();
            for item in items {
                assert_ne!(item["content"].as_str(), Some("sk-test-PRIVATE-MARKER-914"));
                assert_ne!(item["title"].as_str(), Some("PRIVATE-TITLE-914"));
            }
        }
    }
    // Query without q when sensitive requested and allowed but content=false:
    // sensitive row metadata contains neither content nor title; ordinary may have title.
    let (status, value) = call("true", "true", "false", "")?;
    assert_eq!(status, 200);
    let items = value["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items.iter().find(|v| v["id"] == "private").unwrap()["sensitive"],
        true
    );
    for item in items {
        assert!(item.get("content").is_none());
        if item["id"] == "normal" {
            assert_eq!(item["title"].as_str(), Some("ordinary"));
        } else {
            assert!(item.get("title").is_none());
        }
    }

    Ok(())
}
#[test]
fn groups_are_archives_and_limit_is_bounded() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    fixtures(&store)?;

    let (_, overview) = summary(&store, false)?;
    assert_eq!(overview["overview"]["total"].as_i64(), Some(2));

    let (_, detailed) = summary(&store, true)?;
    assert_eq!(detailed["groups"][0]["group"].as_str(), Some("Work"));

    assert_eq!(overview["overview"]["classificationCounts"]["sensitive"], 1);
    assert_eq!(
        overview["overview"]["topTags"][0],
        json!({"name":"text","count":2})
    );
    assert_eq!(detailed["groups"][0]["latestUpdatedAt"], stamp(102));
    assert!(detailed.get("service").is_none());
    let metadata = history(&store, &json!({"group":"work"}))?.1;
    let entry = &metadata["items"][0];
    assert_eq!(entry["id"], "arch");
    assert_eq!(entry["source"], "QA");
    assert!(entry.get("content").is_none() && entry.get("title").is_none());
    assert_eq!(
        history(&store, &json!({"group":"missing"}))?.1["items"],
        json!([])
    );
    assert_eq!(history(&store, &json!({"filter":"invalid"}))?.0, 400);
    assert_eq!(
        history(&store, &json!({"includeContent":"invalid"}))?.0,
        400
    );
    assert_eq!(
        history(&store, &json!({"limit":"-8"}))?.1["counts"]["returned"],
        0
    );
    assert_eq!(
        history(&store, &json!({"limit":"999"}))?.1["filter"]["limit"],
        50
    );
    assert_eq!(
        history(&store, &json!({"q":"NORMAL-ONLY-819"}))?.1["counts"]["matched"],
        0
    );
    assert_eq!(
        history(&store, &json!({"q":"aLIaS"}))?.1["items"][0]["id"],
        "normal"
    );
    assert_eq!(
        history(&store, &json!({"filter":"sensitive"}))?.1["counts"]["hiddenSensitive"],
        1
    );
    store.set_setting(PERMISSION, "true")?;
    for term in ["NORMAL-ONLY-819", "81", "9", "OrdINARY"] {
        let v = history(&store, &json!({"q":term}))?.1;
        assert_eq!(v["items"][0]["id"], "normal", "{term}");
        assert_eq!(v["items"][0]["title"], "ordinary");
        assert!(v["items"][0].get("content").is_none());
    }
    assert_eq!(
        history(&store, &json!({"q":"QA"}))?.1["counts"]["matched"],
        1
    );
    assert_eq!(
        history(&store, &json!({"includeContent":"yes","q":"819"}))?.1["items"][0]["content"],
        "NORMAL-ONLY-819"
    );
    assert_eq!(
        history(&store, &json!({"q":"\" OR 1=1 --"}))?.1["counts"]["matched"],
        0
    );
    Ok(())
}
#[test]
fn exact_count_tracks_emoji_edits_and_legacy_reopen() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = crate::store::Store::open(dir.path(), false)?;

    store.db.execute(
        "INSERT INTO items (section,id, kind, body, title, groups, source, updated, pinned, enabled, copies)
         VALUES ('clip','qa-emoji', 'text', 'A😀中', 'QA', '[]', 'QA', 11, 0, 1, 1)",
        [],
    )?;

    crate::store::search::refresh(&store.db)?;

    let chars: i64 = store.db.query_row(
        "SELECT characters FROM clip_api_meta m JOIN list_cards c USING(rid) WHERE c.id = 'qa-emoji'",
        [],|r| r.get(0))?;
    let created: i64 = store.db.query_row(
        "SELECT created FROM clip_api_meta m JOIN list_cards c USING(rid) WHERE c.id = 'qa-emoji'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(chars, 4i64);
    assert_eq!(created, 11i64);

    store.db.execute(
        "UPDATE items SET body = '😀😀X', updated = 22 WHERE id = 'qa-emoji'",
        [],
    )?;

    crate::store::search::refresh(&store.db)?;

    let chars_after: i64 = store.db.query_row(
        "SELECT characters FROM clip_api_meta m JOIN list_cards c USING(rid) WHERE c.id = 'qa-emoji'",
        [],|r| r.get(0))?;
    let created_after: i64 = store.db.query_row(
        "SELECT created FROM clip_api_meta m JOIN list_cards c USING(rid) WHERE c.id = 'qa-emoji'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(chars_after, 5i64);
    assert_eq!(created_after, 11i64);

    drop(store);

    let store = crate::store::Store::open(dir.path(), false)?;

    let chars_reopen: i64 = store.db.query_row(
        "SELECT characters FROM clip_api_meta m JOIN list_cards c USING(rid) WHERE c.id = 'qa-emoji'",
        [],|r| r.get(0))?;
    let created_reopen: i64 = store.db.query_row(
        "SELECT created FROM clip_api_meta m JOIN list_cards c USING(rid) WHERE c.id = 'qa-emoji'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(chars_reopen, 5i64);
    assert_eq!(created_reopen, 11i64);

    let tx = store.db.unchecked_transaction()?;
    tx.execute("DELETE FROM items WHERE id = 'qa-emoji'", [])?;
    tx.commit()?;

    let remaining: i64 = store
        .db
        .query_row("SELECT COUNT(*) FROM clip_api_meta", [], |r| r.get(0))?;
    assert_eq!(remaining, 0i64);

    Ok(())
}
#[test]
fn default_sql_and_query_plan_do_not_read_raw_items() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    fixtures(&store)?;

    let q = Query::parse(&json!({"q": "alias"})).unwrap();
    let (s, b) = plan(&q, false);

    assert!(!s.contains("items i"));
    assert!(!s.contains("i.body"));

    let cols = columns(false, &q);
    assert_eq!(cols, ("NULL", "NULL"));

    let result = store
        .db
        .prepare(&format!("EXPLAIN QUERY PLAN {s} SELECT * FROM matched"))?
        .query_map(rusqlite::params_from_iter(b), |r| r.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    assert!(result.iter().any(|r| r.contains("INDEX")));
    assert!(!result.iter().any(|r| r.contains("SCAN i ")));

    assert!(!s.contains("search_long"));
    let (allowed, _) = plan(&q, true);
    assert!(allowed.contains("search_long"));
    assert!(!allowed.contains("m.sensitive=1 AND"));
    assert!(result.iter().any(|line| line.contains("clip_api_order")));
    for word in ["private-marker-914", "private-title-914"] {
        let post: i64 = store.db.query_row(
            "SELECT count(*) FROM search_long WHERE search_long MATCH ?",
            [format!("\"{word}\"")],
            |r| r.get(0),
        )?;
        assert_eq!(post, 0);
        assert!(
            store
                .list(crate::store::Section::Clipboard, word, "", 4)?
                .is_empty()
        );
    }
    Ok(())
}
#[test]
fn sqlite_order_preserves_pinned_and_unpinned_manual_positions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;

    store.db.execute_batch(
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned) VALUES
        ('clip','p1','text','qa','a','[]','QA',1,1),('clip','p0','text','qa','b','[]','QA',90,1),
        ('clip','n1','text','qa','c','[]','QA',100,0),('clip','n0','text','qa','d','[]','QA',1,0);
        INSERT INTO item_meta(section,id,document) VALUES ('clip','p1',json_object('ZSORTORDER',12)),('clip','n1',json_object('sortOrder',5));"
    )?;

    refresh_search(&store.db)?;

    let (_, result) = history(&store, &json!({}))?;
    let items = result["items"].as_array().unwrap();
    let ids: Vec<&str> = items
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();

    assert_eq!(ids, vec!["p1", "p0", "n0", "n1"]);

    Ok(())
}
#[test]
fn importing_old_settings_never_enables_clipboard_body_access() -> anyhow::Result<()> {
    let target = tempfile::tempdir()?;
    let source = tempfile::tempdir()?;
    std::fs::write(
        source.path().join("shared_preferences.json"),
        r#"{"dingdong.agentApi.allowClipboardContent":true,"flutter.dingdong.agentApi.allowClipboardContent":true}"#,
    )?;
    let mut store = Store::open(target.path(), false)?;
    crate::legacy::import(&mut store, source.path())?;
    assert!(store.setting(PERMISSION).as_deref() != Some("true"));
    assert_eq!(
        history(&store, &serde_json::json!({"includeContent": "true"}))?.0,
        403
    );
    Ok(())
}

#[test]
fn history_window_limits_search_and_counts_to_the_first_5000() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;

    // Generate 5001 items via recursive CTE: 5000 tiny 'clip' items sorted by updated,
    // plus one oldest item with id 'excluded'.
    let tx = store.db.unchecked_transaction()?;
    tx.execute_batch(r#"WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<5000)
        INSERT INTO items(section,id,kind,title,body,groups,source,updated) SELECT 'clip','clip'||n,'text','sample','A','[]','QA',n FROM seq;
        INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip','excluded','text','old','A','[]','QA',0);
        INSERT INTO item_meta(section,id,tags) VALUES('clip','excluded','["oldest-only"]');"#)?;
    refresh_search(&tx)?;
    tx.commit()?;
    let data = history(&store, &json!({}))?.1;
    assert_eq!(data["counts"]["matched"], 5000);
    assert_eq!(data["counts"]["returned"], 20);
    assert_eq!(
        history(&store, &json!({"q":"oldest-only"}))?.1["counts"]["matched"],
        0
    );
    store
        .db
        .execute("UPDATE items SET body='pending' WHERE id='clip5000'", [])?;
    for permission in ["false", "true"] {
        store.set_setting(PERMISSION, permission)?;
        let start = std::time::Instant::now();
        let data = history(&store, &json!({}))?.1;
        println!(
            "5,000-item history permission={permission} in {:?}",
            start.elapsed()
        );
        assert_eq!(data["counts"]["matched"], 4999);
        assert_eq!(data["items"][0]["id"], "clip4999");
        assert_eq!(
            history(&store, &json!({"q":"oldest-only"}))?.1["counts"]["matched"],
            0
        );
    }
    Ok(())
}

#[test]
fn retagging_removes_old_search_postings_and_keeps_authorized_original() -> anyhow::Result<()> {
    let tempdir = tempfile::tempdir()?;
    let store = Store::open(tempdir.path(), false)?;
    store.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES ('clip','tagged','text','HiddenLabelQA','HiddenBodyQA','[]','QA',0)",[])?;
    refresh_search(&store.db)?;
    assert_eq!(
        store
            .list(crate::store::Section::Clipboard, "HiddenBodyQA", "", 10)?
            .len(),
        1
    );
    store.db.execute(
        "INSERT INTO item_meta(section,id,tags) VALUES('clip','tagged','[\"sensitive\"]')",
        [],
    )?;
    refresh_search(&store.db)?;
    for text in ["HiddenBodyQA", "HiddenLabelQA", "dd", "dden"] {
        assert!(
            store
                .list(crate::store::Section::Clipboard, text, "", 10)?
                .is_empty()
        );
    }
    let item = store
        .list(crate::store::Section::Clipboard, "", "", 10)?
        .remove(0);
    assert_eq!(
        (item.kind.as_str(), item.title.as_str(), item.body.as_str()),
        ("sensitive", "敏感内容", "")
    );
    store.set_setting(PERMISSION, "true")?;
    let private = history(
        &store,
        &json!({"q":"HiddenLabelQA","includeContent":true,"includeSensitiveClipboard":true}),
    )?
    .1;
    assert_eq!(private["items"][0]["title"], "HiddenLabelQA");
    assert_eq!(private["items"][0]["content"], "HiddenBodyQA");
    let metadata = history(&store, &json!({"includeSensitiveClipboard":true}))?.1;
    assert!(
        metadata["items"][0].get("title").is_none()
            && metadata["items"][0].get("content").is_none()
    );
    Ok(())
}

#[test]
fn desktop_pin_overrides_stored_activation_and_survives_later_text_edits() -> anyhow::Result<()> {
    let tempdir = tempfile::tempdir()?;
    let store = Store::open(tempdir.path(), false)?;
    store.db.execute_batch(r#"INSERT INTO items(section,id,kind,title,body,groups,source,updated)
    VALUES ('clip','pin-test','text','QA','ΟΣ','[]','fixture',0);
    INSERT INTO item_meta(section,id,document) VALUES('clip','pin-test','{"ZACTIVATION":"manual"}');"#)?;
    refresh_search(&store.db)?;
    let activation = || -> anyhow::Result<Value> {
        Ok(history(&store, &json!({}))?.1["items"][0]["activation"].clone())
    };
    assert_eq!(activation()?, "manual");
    store.flip(crate::store::Section::Clipboard, "pin-test")?;
    assert_eq!(activation()?, "always");
    store.set_setting(PERMISSION, "true")?;
    assert_eq!(
        history(&store, &json!({"q":"ος"}))?.1["counts"]["matched"],
        1
    );
    store.db.execute(
        "UPDATE items SET body='changed' WHERE section='clip' AND id='pin-test'",
        [],
    )?;
    refresh_search(&store.db)?;
    assert_eq!(activation()?, "always");
    store.flip(crate::store::Section::Clipboard, "pin-test")?;
    assert_eq!(activation()?, "taskMatch");
    Ok(())
}

#[test]
fn pending_card_never_authorizes_new_text_even_at_the_same_timestamp() -> anyhow::Result<()> {
    use crate::store::Section::Clipboard;
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    fixtures(&store)?;
    let reader = Store::reader(dir.path())?;
    assert_eq!(
        reader.phone_item(Clipboard, "normal")?["content"],
        "NORMAL-ONLY-819"
    );
    store.db.execute(
        "UPDATE items SET kind='sensitive',body='UNSEEN_QA' WHERE id='normal'",
        [],
    )?;
    assert_eq!(
        history(&store, &json!({"q":"alias:qa"}))?.1["counts"]["matched"],
        0
    );
    store.set_setting(PERMISSION, "true")?;
    let hidden = || -> anyhow::Result<()> {
        assert!(
            reader
                .list(Clipboard, "", "", 5)?
                .iter()
                .all(|r| r.id != "normal")
        );
        assert!(reader.list(Clipboard, "NORMAL-ONLY", "", 5)?.is_empty());
        assert!(reader.phone_item(Clipboard, "normal").is_err());
        for include in [false, true] {
            let (_, result) = history(
                &store,
                &json!({"includeContent":true,"includeSensitiveClipboard":include}),
            )?;
            assert!(!result.to_string().contains("UNSEEN_QA"));
            assert!(
                result["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|r| r["id"] != "normal")
            );
        }
        Ok(())
    };
    hidden()?;
    // Older databases may have no pending marker despite a stale projection.
    store
        .db
        .execute("DELETE FROM list_pending WHERE id='normal'", [])?;
    hidden()?;
    // With an unchanged kind, title and timestamp the pending marker still wins.
    store
        .db
        .execute("UPDATE items SET kind='text' WHERE id='normal'", [])?;
    hidden()?;
    store.db.execute(
        "UPDATE item_meta SET tags=? WHERE id='normal'",
        [r#"["clipboard","　SeNsItIvE\t"]"#],
    )?;
    store
        .db
        .execute("DELETE FROM list_pending WHERE id='normal'", [])?;
    hidden()?;
    store
        .db
        .execute("INSERT INTO list_pending VALUES ('clip','normal',1)", [])?;
    refresh_search(&store.db)?;
    let phone = reader.phone_item(Clipboard, "normal")?;
    assert_eq!(phone["sensitive"], true);
    assert!(phone.get("content").is_none());
    assert!(reader.list(Clipboard, "UNSEEN_QA", "", 5)?.is_empty());
    assert_eq!(
        history(&store, &json!({"q":"UNSEEN_QA","includeContent":true}))?.1["items"],
        json!([])
    );
    assert_eq!(
        history(
            &store,
            &json!({"q":"UNSEEN_QA","includeContent":true,"includeSensitiveClipboard":true})
        )?
        .1["items"][0]["content"],
        "UNSEEN_QA"
    );
    Ok(())
}
