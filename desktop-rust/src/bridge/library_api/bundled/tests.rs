use super::*;
use crate::bridge::Bridge;
use tempfile::tempdir;

fn count(store: &Store) -> i64 {
    store
        .db
        .query_row(
            "SELECT count(*) FROM items WHERE section='library'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn desktop_installs_once_and_agent_can_read_hidden_skill_and_references() -> Result<()> {
    let tmp = tempdir()?;
    let store = Store::open(tmp.path(), false)?;
    assert_eq!(count(&store), 0); // No setup during background access.
    drop(store);
    let store = Store::open_desktop(tmp.path(), false, &Default::default())?;
    on_start(&store, true)?;
    let saved = document::get(&store.db, CONFIGURE)?.unwrap();
    assert_eq!(saved["hideInAgentConversation"], true);
    assert_eq!(saved["updateURL"], SOURCE);
    assert_eq!(saved["enabled"], true);
    assert_eq!(saved["activation"], "manual");
    assert!(
        skill_store::load(&store, CONFIGURE)?
            .unwrap()
            .bindings
            .is_empty()
    );
    let mut bridge = Bridge::default();
    let request = json!({"source":"codex", "id":CONFIGURE});
    let catalog = bridge.catalog(&store, &request)?;
    assert_eq!(catalog["active"]["prompts"], json!([]));
    assert_eq!(catalog["active"]["skills"][0]["name"], NAME);
    assert!(catalog.get("footer").is_none());
    let (status, loaded) = bridge.load_skill(&store, &request)?;
    assert_eq!(status, 200);
    assert!(loaded.get("footerMark").is_none());
    assert_eq!(
        loaded["skill"]["content"].as_str().unwrap().as_bytes(),
        FILES[0].1
    );
    assert_eq!(loaded["skill"]["package"]["fileCount"], 2);
    for &(path, data) in &FILES[1..] {
        let (status, file) =
            bridge.read_file(&store, &json!({"source":"codex","name":NAME,"path":path}))?;
        assert_eq!(status, 200);
        assert_eq!(file["file"]["content"].as_str().unwrap().as_bytes(), data);
    }
    assert_eq!(count(&store), 2);
    assert_eq!(restore(&store)?, Added::default());
    assert_eq!(document::get(&store.db, CONFIGURE)?.unwrap(), saved);
    super::super::crud::delete(&store, CONFIGURE)?;
    super::super::crud::delete(&store, MARKER)?;
    drop(store);
    let store = Store::open(tmp.path(), false)?;
    on_start(&store, true)?;
    assert_eq!(count(&store), 0);
    assert_eq!(
        restore(&store)?,
        Added {
            skill: true,
            prompt: true
        }
    );
    assert_eq!(bridge.load_skill(&store, &request)?.0, 200);
    Ok(())
}

#[test]
fn upgrade_empty_and_preexisting_databases_do_not_seed_on_later_launch() -> Result<()> {
    for case in ["upgrade", "empty", "imported", "existing", "custom"] {
        let tmp = tempdir()?;
        if case == "existing" {
            let db = rusqlite::Connection::open(tmp.path().join("dingdong.sqlite3"))?;
            db.execute_batch("CREATE TABLE items(section TEXT NOT NULL,id TEXT NOT NULL,kind TEXT NOT NULL,title TEXT NOT NULL,body TEXT NOT NULL,groups TEXT NOT NULL,source TEXT NOT NULL,updated INTEGER NOT NULL,pinned INTEGER NOT NULL DEFAULT 0,enabled INTEGER NOT NULL DEFAULT 1,copies INTEGER NOT NULL DEFAULT 1,PRIMARY KEY(section,id))")?;
        }
        let store = Store::open(tmp.path(), false)?;
        match case {
            "imported" => {
                store
                    .db
                    .execute("INSERT INTO imported VALUES('library',?)", [CONFIGURE])?;
            }
            "upgrade" => store.set_setting(crate::legacy::upgrade::CHOICE, "later")?,
            "custom" => {
                let mut doc = marker("2026-01-01T00:00:00Z");
                doc["id"] = json!("user");
                document::insert_resource(&store.db, &doc)?;
            }
            _ => {}
        }
        on_start(&store, case != "empty")?;
        drop(store);
        let store = Store::open(tmp.path(), false)?;
        on_start(&store, true)?;
        assert_eq!(count(&store), i64::from(case == "custom"), "{case}");
    }
    Ok(())
}

#[test]
fn restore_preserves_custom_names_disabled_entries_and_alternate_source_urls() -> Result<()> {
    for (name, link) in [
        ("DingDong-Configure", ""),
        (
            "custom",
            "https://github.com/JevonsCode/DingDongBuddy/blob/main/skills/dingdong-configure/SKILL.md",
        ),
    ] {
        let tmp = tempdir()?;
        let store = Store::open(tmp.path(), false)?;
        let time = "2026-01-01T00:00:00Z";
        let doc = json!({"id":"other", "type":"skill","title":"Private",
            "content":format!("---\nname: {name}\ndescription: Sample\n---\n# QA"),
            "enabled":false,"updateURL":link,"updatedAt":time,"createdAt":time});
        document::insert_resource(&store.db, &doc)?;
        let mut prompt = marker(time);
        prompt["title"] = json!("User version");
        prompt["content"] = json!("User text");
        prompt["enabled"] = json!(false);
        document::insert_resource(&store.db, &prompt)?;
        let before = document::get(&store.db, "other")?;
        assert_eq!(restore(&store)?, Added::default(), "{name}");
        assert_eq!(document::get(&store.db, "other")?, before);
        assert_eq!(
            document::get(&store.db, MARKER)?.unwrap()["content"],
            "User text"
        );
        assert_eq!(count(&store), 2);
    }
    Ok(())
}

#[test]
fn incomplete_package_rolls_back_and_later_desktop_retries() -> Result<()> {
    let tmp = tempdir()?;
    let store = Store::open(tmp.path(), false)?;
    let conflict = tmp.path().join("api-skill-sources");
    std::fs::write(&conflict, b"keep")?;
    assert!(on_start(&store, true).is_err());
    assert_eq!(count(&store), 0);
    assert_eq!(std::fs::read(&conflict)?, b"keep");
    std::fs::rename(&conflict, tmp.path().join("old"))?;
    on_start(&store, true)?;
    assert_eq!(count(&store), 2);
    Ok(())
}

#[test]
fn title_collisions_are_per_kind_but_identity_is_global() -> Result<()> {
    let tmp = tempdir()?;
    let store = Store::open(tmp.path(), false)?;
    let mut user = marker("2026-01-01T00:00:00Z");
    user["id"] = json!("private");
    user["title"] = json!(TITLE);
    document::insert_resource(&store.db, &user)?;
    assert_eq!(
        restore(&store)?,
        Added {
            skill: true,
            prompt: true
        }
    );
    assert_eq!(count(&store), 3);
    super::super::crud::delete(&store, CONFIGURE)?;
    user["id"] = json!(CONFIGURE);
    user["title"] = json!("Another title");
    document::insert_resource(&store.db, &user)?;
    assert_eq!(restore(&store)?, Added::default());
    Ok(())
}

#[test]
fn restore_rechecks_concurrent_creation_and_does_not_reverse_deletion() -> Result<()> {
    let tmp = tempdir()?;
    let store = Store::open(tmp.path(), false)?;
    super::super::crud::seed(&store)?;
    let plan = Plan::prepare(&store)?;
    assert!(!plan.prompt && plan.skill.is_some());
    let peer = Store::open(tmp.path(), false)?;
    super::super::crud::delete(&peer, MARKER)?;
    let mut doc = marker("2026-01-01T00:00:00Z");
    doc["type"] = json!("skill");
    doc["id"] = json!("user");
    doc["title"] = json!(TITLE);
    document::insert_resource(&peer.db, &doc)?;
    assert_eq!(plan.commit(&store, false)?, Added::default());
    assert_eq!(count(&store), 1);
    assert!(document::get(&store.db, "user")?.is_some());
    Ok(())
}

#[test]
fn failed_second_insert_leaves_no_partial_resources_and_can_retry() -> Result<()> {
    let tmp = tempdir()?;
    let store = Store::open(tmp.path(), false)?;
    store.db.execute_batch(
        "CREATE TEMP TRIGGER fail_skill BEFORE INSERT ON items WHEN NEW.kind='skill'
        BEGIN SELECT RAISE(ABORT, 'forced failure'); END;",
    )?;
    assert!(on_start(&store, true).is_err());
    assert_eq!(count(&store), 0);
    store.db.execute_batch("DROP TRIGGER fail_skill")?;
    on_start(&store, true)?;
    assert_eq!(count(&store), 2);
    Ok(())
}
