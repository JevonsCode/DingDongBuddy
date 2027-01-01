use super::{
    files::{export, fetch_online, read_file},
    format::{Candidate, content_key, parse_bundle},
    persist::{Outcome, commit, history, inspect, prepare},
};
use crate::store::Store;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
};
use tempfile::tempdir;

mod selection_history;
const OLD: &[u8] = include_bytes!("fixtures/flutter-library-v2.json");
const TS: &str = "2026-07-13T00:00:00.000Z";
fn resource(id: &str, kind: &str, body: &str) -> Value {
    json!({"id":id,"type":kind,"group":"QA","title":id,"content":body,"createdAt":TS,"updatedAt":TS,"tags":[]})
}
fn bundle(items: Vec<Value>) -> Value {
    json!({"service":"DingDongBuddy","schemaVersion":2,"items":items})
}
fn parse(items: Vec<Value>) -> Result<Vec<Candidate>> {
    parse_bundle(&serde_json::to_vec(&bundle(items))?)
}
fn no_fetch(_: &str) -> Result<String> {
    bail!("unexpected network request")
}
fn install(store: &Store, items: Vec<Value>) -> Result<usize> {
    Ok(commit(store, &prepare(store, parse(items)?, no_fetch)?)?.imported)
}
fn count(store: &Store) -> Result<i64> {
    Ok(store.db.query_row(
        "SELECT count(*) FROM items WHERE section='library'",
        [],
        |r| r.get(0),
    )?)
}

#[test]
fn flutter_encoder_fixture_roundtrips_counts_ids_conditions_and_links() -> Result<()> {
    let temp = tempdir()?;
    let db = Store::open(&temp.path().join("profile"), false)?;
    let items = parse_bundle(OLD)?;
    assert_eq!(
        items.iter().map(Candidate::id).collect::<Vec<_>>(),
        ["prompt-old", "skill-old", "online-old"]
    );
    assert_eq!(items[0].doc["usageCount"], 6);
    assert_eq!(
        items[1].rules,
        [json!({"field":"source","operator":"equals","value":"Codex"})]
    );
    assert!(items[1].review);
    assert_eq!(items[1].doc["enabled"], false);
    assert_eq!(items[2].body(), "");
    assert_eq!(
        inspect(&db, &items)?,
        [Outcome::New, Outcome::New, Outcome::Online]
    );
    assert_eq!(count(&db)?, 0);
    assert!(history(&db)?.is_empty());
    let mut calls = 0;
    let plan = prepare(&db, items, |url| {
        assert_eq!(url, "https://example.invalid/knowledge.md");
        calls += 1;
        Ok("Only fetched on explicit review".to_owned())
    })?;
    assert_eq!(calls, 1);
    assert_eq!(count(&db)?, 0);
    let r = commit(&db, &plan)?;
    assert_eq!(r.imported, 3);
    assert_eq!(r.online, ["online-old"]);
    assert_eq!(history(&db)?.len(), 1);
    assert_eq!(
        db.db
            .query_row("SELECT COUNT(*) FROM resource_policy", [], |r| r
                .get::<_, i64>(0))?,
        3
    );
    let file = temp.path().join("roundtrip.json");
    assert_eq!(export(&Store::reader(&db.dir)?, None, &file)?, 3);
    let bytes = fs::read(&file)?;
    let result: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(result["service"], "DingDongBuddy");
    assert_eq!(result["schemaVersion"], 2);
    assert!(!String::from_utf8(bytes.clone())?.contains("Only fetched"));
    let restored = read_file(&file)?;
    let skill = restored.iter().find(|x| x.id() == "skill-old").unwrap();
    assert!(!skill.doc.to_string().contains("sender-scope"));
    assert!(skill.review);
    assert_eq!(skill.rules.len(), 1);
    assert_eq!(commit(&db, &plan)?.duplicates.len(), 3);
    assert_eq!(count(&db)?, 3);
    Ok(())
}
#[test]
fn complete_skill_backup_restores_attachments_offline_and_rejects_changed_copy() -> Result<()> {
    use crate::skill_store::{self, SkillRecord, WriteAction};
    let temp = tempdir()?;
    let profile = Store::open(&temp.path().join("profile"), false)?;
    let src = temp.path().join("local-skill");
    fs::create_dir_all(src.join("refs"))?;
    fs::write(
        src.join("SKILL.md"),
        "---\nname: example\ndescription: test\n---\nwords",
    )?;
    fs::write(src.join("refs/manual"), "attachment")?;
    let mut skill = SkillRecord::draft(&profile, None, &src)?;
    skill_store::save(&profile, &mut skill, WriteAction::Save)?;
    let folder = super::backup_resource(&profile, &skill.id)?.keep();
    assert_eq!(
        fs::read(folder.join("skill-package/refs/manual"))?,
        b"attachment"
    );
    profile.remove(crate::store::Section::Library, &skill.id)?;
    let path = folder.join("restore-bundle.json");
    let restored = read_file(&path)?;
    let plan = prepare(&profile, restored, no_fetch)?;
    fs::write(folder.join("skill-package/refs/manual"), "changed")?;
    assert!(commit(&profile, &plan).is_err());
    assert_eq!(profile.count(crate::store::Section::Library)?, 0);
    fs::write(folder.join("skill-package/refs/manual"), "attachment")?;
    assert_eq!(commit(&profile, &plan)?.imported, 1);
    assert_eq!(
        skill_store::read_active_file(&profile, &skill.id, "refs/manual", 100)?.unwrap(),
        b"attachment"
    );
    assert_eq!(commit(&profile, &plan)?.imported, 0);
    Ok(())
}
#[test]
fn both_sender_and_recipient_selections_precede_resolution() -> Result<()> {
    let temp = tempdir()?;
    let db = Store::open(&temp.path().join("db"), false)?;
    let mut source: Value = serde_json::from_slice(OLD)?;
    source["selectedIds"] = json!(["prompt-old", "online-old"]);
    source["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"ignored","type":"unknown"}));
    let mut selected = parse_bundle(&serde_json::to_vec(&source)?)?;
    assert_eq!(selected.len(), 2);
    selected.retain(|c| c.id() == "prompt-old");
    assert_eq!(commit(&db, &prepare(&db, selected, no_fetch)?)?.imported, 1);
    let choice = ["missing".to_owned()];
    let file = temp.path().join("empty.json");
    assert_eq!(export(&db, Some(&choice), &file)?, 0);
    assert!(read_file(&file)?.is_empty());
    assert_eq!(export(&db, Some(&[]), &file)?, 0);
    Ok(())
}
#[test]
fn flutter_whitespace_duplicates_stable_id_conflicts_and_concurrent_edits() -> Result<()> {
    let temp = tempdir()?;
    let db = Store::open(temp.path(), false)?;
    assert_eq!(
        content_key("prompt", "  中文\t\t text \r\n second  "),
        content_key("prompt", "中文 text \n second")
    );
    assert_ne!(
        content_key("prompt", "中文"),
        content_key("prompt", "中文\n句")
    );
    assert_ne!(content_key("prompt", "A"), content_key("skill", "A"));
    let original = resource("keep", "prompt", "A\t B");
    assert_eq!(install(&db, vec![original.clone()])?, 1);
    let items = vec![
        resource("keep", "prompt", "different"),
        resource("same-body", "prompt", " A B "),
        resource("was-new", "skill", "A B"),
        resource("was-new", "skill", "other"),
        resource("was-new", "skill", "A B"),
    ];
    let parsed = parse(items)?;
    assert_eq!(
        inspect(&db, &parsed)?,
        [
            Outcome::Conflict,
            Outcome::Duplicate,
            Outcome::New,
            Outcome::New,
            Outcome::New
        ]
    );
    let plan = prepare(&db, parsed, no_fetch)?;
    assert_eq!(
        plan.rows
            .iter()
            .map(|(_, outcome)| *outcome)
            .collect::<Vec<_>>(),
        [
            Outcome::Conflict,
            Outcome::Duplicate,
            Outcome::New,
            Outcome::Conflict,
            Outcome::Duplicate
        ]
    );
    let concurrent = Store::open(temp.path(), false)?;
    assert_eq!(
        install(
            &concurrent,
            vec![resource("was-new", "skill", "changed after preview")]
        )?,
        1
    );
    let r = commit(&db, &plan)?;
    assert_eq!(r.imported, 0);
    assert_eq!(r.conflicts, ["keep", "was-new", "was-new"]);
    assert_eq!(r.duplicates, ["same-body", "was-new"]);
    assert_eq!(
        db.db
            .query_row("SELECT body FROM items WHERE id='was-new'", [], |row| {
                row.get::<_, String>(0)
            })?,
        "changed after preview"
    );
    Ok(())
}
#[test]
fn rules_are_local_disabled_and_reused_and_target_paths_are_stripped() -> Result<()> {
    let temp = tempdir()?;
    let db = Store::open(temp.path(), false)?;
    let mut one = resource("a", "skill", "A");
    one["packagePath"] = json!("Z:/other/private");
    one["scope"] = json!({"projects":["Z:/other/private"]});
    one["source"] = json!("Z:/other/private");
    one["skillDeliveryByAgent"] = json!({"claude":"nativeProject","codex":"dynamic"});
    one["triggerGroupIds"] = json!(["sender-group"]);
    one["portableRules"] = json!([
        {"field":"projectPath","operator":"equals","value":"Z:/other/private"},
        {"field":"repositoryUrl","operator":"equals","value":"https://example.invalid/team/test"},
        {"field":"source","operator":"contains","value":"file:///Z:/other/private"},
        {"field":"source","operator":"equals","value":"Codex"}]);
    let mut two = one.clone();
    two["id"] = json!("b");
    two["content"] = json!("B");
    two["portableRules"].as_array_mut().unwrap().reverse();
    assert_eq!(install(&db, vec![one, two])?, 2);
    let mut q = db
        .db
        .prepare("SELECT document FROM item_meta WHERE section='library' ORDER BY id")?;
    let docs = q
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(docs.len(), 2);
    let mut keys = Vec::new();
    for doc in docs {
        assert!(
            !doc.contains("Z:/other/private")
                && !doc.contains("sender-group")
                && !doc.contains("nativeProject")
        );
        let data: Value = serde_json::from_str(&doc)?;
        keys.push(data["triggerGroupIds"][0].clone());
        assert_eq!(data["enabled"], false);
    }
    assert_eq!(keys[0], keys[1]);
    assert_eq!(
        db.db
            .query_row("SELECT count(*) FROM trigger_groups", [], |r| r
                .get::<_, i64>(0))?,
        1
    );
    assert_eq!(
        db.db.query_row(
            "SELECT json_array_length(rules) FROM trigger_groups",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    Ok(())
}
#[test]
fn failed_commit_rolls_back_groups_rows_search_and_history() -> Result<()> {
    let temp = tempdir()?;
    let db = Store::open(temp.path(), false)?;
    let selected = parse_bundle(OLD)?
        .into_iter()
        .filter(|i| i.link.is_none())
        .collect();
    let plan = prepare(&db, selected, no_fetch)?;
    db.db.execute_batch("CREATE TRIGGER fixture_reject BEFORE INSERT ON item_meta WHEN new.id='skill-old' BEGIN SELECT raise(abort,'fixture'); END;")?;
    assert!(commit(&db, &plan).is_err());
    assert_eq!(count(&db)?, 0);
    assert!(history(&db)?.is_empty());
    for table in ["trigger_groups", "resource_policy", "list_cards"] {
        assert_eq!(
            db.db
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
    }
    db.db.execute_batch("DROP TRIGGER fixture_reject")?;
    assert_eq!(commit(&db, &plan)?.imported, 2);
    Ok(())
}
#[test]
fn local_paths_and_mcp_credentials_never_escape_a_failed_or_successful_export() -> Result<()> {
    let temp = tempdir()?;
    let db = Store::open(&temp.path().join("db"), false)?;
    let source = temp.path().join("private.txt");
    fs::write(&source, "private credential fixture")?;
    let server = json!({"mcpServers":{"qa":{"url":"https://example.invalid/run?token=private-query","headers":{"Authorization":"Bearer one-private-secret"}}}});
    assert_eq!(
        install(
            &db,
            vec![
                resource("file", "knowledge", source.to_str().unwrap()),
                resource("server", "mcp", &server.to_string())
            ]
        )?,
        2
    );
    let out = temp.path().join("target.json");
    fs::write(&out, b"unchanged")?;
    assert!(export(&db, None, &out).is_err());
    assert_eq!(fs::read(&out)?, b"unchanged");
    assert!(export(&db, Some(&[]), &db.dir.join("dingdong.sqlite3")).is_err());
    assert_eq!(export(&db, Some(&["server".into()]), &out)?, 1);
    let data = fs::read_to_string(&out)?;
    for hidden in [
        "one-private-secret",
        "private-query",
        "private credential fixture",
    ] {
        assert!(!data.contains(hidden));
    }
    assert_eq!(read_file(&out)?.len(), 1);
    Ok(())
}
#[test]
fn malformed_or_oversized_files_and_non_http_links_are_rejected() -> Result<()> {
    let mut doc = resource("bad", "prompt", "body");
    doc["updatedAt"] = json!("yesterday");
    assert!(parse(vec![doc]).is_err());
    assert!(parse_bundle(br#"{"service":"Other","schemaVersion":2,"items":[]}"#).is_err());
    assert!(parse_bundle(br#"{"schemaVersion":1,"items":[]}"#).is_err());
    assert!(parse_bundle(br#"{"schemaVersion":2,"items":{}}"#).is_err());
    assert!(parse_bundle(br#"{"schemaVersion":2,"items":[false]}"#).is_err());
    let temp = tempdir()?;
    let file = temp.path().join("large.json");
    fs::File::create(&file)?.set_len(super::files::MAX_BYTES as u64 + 1)?;
    assert!(read_file(&file).is_err());
    assert!(read_file(temp.path()).is_err());
    for url in [
        "file:///z:/private",
        "http://example.invalid/test",
        "https://private:secret@example.invalid/x",
    ] {
        assert!(fetch_online(url).is_err());
    }
    Ok(())
}
#[test]
fn explicit_local_http_resolution_checks_redirect_and_response_bounds() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    let peer = std::thread::spawn(move || {
        for path in ["/old", "/body", "/too-big", "/escape"] {
            let (mut client, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let n = client.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..n]).starts_with(&format!("GET {path} ")));
            let (status, headers, body) = match path {
                "/old" => ("302 Found", "Location: /body\r\n", vec![]),
                "/body" => ("200 OK", "", b"selected online text".to_vec()),
                "/too-big" => ("200 OK", "", vec![b'X'; 100 * 1024 + 1]),
                _ => ("302 Found", "Location: file:///Z:/private\r\n", vec![]),
            };
            write!(
                client,
                "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            client.write_all(&body).unwrap();
        }
    });
    assert_eq!(
        fetch_online(&(base.clone() + "/old"))?,
        "selected online text"
    );
    assert!(fetch_online(&(base.clone() + "/too-big")).is_err());
    assert!(fetch_online(&(base + "/escape")).is_err());
    peer.join().unwrap();
    Ok(())
}

#[test]
fn submitted_link_fetches_the_bundle_and_online_body_before_explicit_commit() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("profile");
    let store = Store::open(&path, false)?;
    let server = TcpListener::bind("127.0.0.1:0")?;
    let addr = server.local_addr()?;
    let mut remote = resource("from-link", "prompt", "");
    remote["updateURL"] = json!(format!("http://{addr}/body"));
    let body = serde_json::to_vec(&bundle(vec![remote]))?;
    let worker = std::thread::spawn(move || -> std::io::Result<()> {
        for (expected, data) in [
            ("/bundle", body),
            ("/body", "线上合成正文".as_bytes().to_vec()),
        ] {
            let (mut socket, _) = server.accept()?;
            socket.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
            let mut req = std::io::BufReader::new(socket.try_clone()?);
            let mut start = String::new();
            std::io::BufRead::read_line(&mut req, &mut start)?;
            assert_eq!(start.split_whitespace().nth(1), Some(expected));
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                data.len()
            )?;
            socket.write_all(&data)?;
        }
        Ok(())
    });
    let plan = super::sharing::prepare_link(&path, &format!("http://{addr}/bundle"))?;
    worker.join().unwrap()?;
    assert_eq!(count(&store)?, 0);
    assert_eq!(plan.rows[0].0.body(), "线上合成正文");
    super::persist::commit_from(&store, &plan, "link", "127.0.0.1")?;
    drop(store);
    let reopened = Store::open(&path, false)?;
    assert_eq!(count(&reopened)?, 1);
    assert_eq!(
        reopened.body(crate::store::Section::Library, "from-link")?,
        "线上合成正文"
    );
    let hist = history(&reopened)?;
    assert_eq!(hist[0].kind, "link");
    assert_eq!(hist[0].source, "127.0.0.1");
    Ok(())
}
#[test]
fn paired_computer_export_only_includes_choices_and_never_lands_secret_values() -> Result<()> {
    let temp = tempdir()?;
    let store = Store::open(&temp.path().join("profile"), false)?;
    let mcp = resource(
        "shared-mcp",
        "mcp",
        r#"{"mcpServers":{"demo":{"type":"http","url":"https://example.org/mcp","headers":{"Authorization":"Bearer SYNTHETIC_ONLY_BUNDLE"}}}}"#,
    );
    let hidden = resource("unselected", "prompt", "UNSELECTED_BODY");
    install(&store, vec![mcp, hidden])?;
    let output = super::sharing::outbox(&store, &["shared-mcp".into()])?;
    assert!(output.starts_with(store.dir.join("bundle-outbox")));
    assert_eq!(output.file_name().unwrap(), "dingdong-resources.json");
    let raw = fs::read_to_string(&output)?;
    assert!(!raw.contains("SYNTHETIC_ONLY_BUNDLE"));
    assert!(!raw.contains("UNSELECTED_BODY"));
    let prepared = parse_bundle(raw.as_bytes())?;
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].id(), "shared-mcp");
    assert!(super::sharing::outbox(&store, &[]).is_err());
    let personal = temp.path().join("other-file");
    fs::write(&personal, "untouched")?;
    super::sharing::discard_outbox(&store.dir, &personal);
    assert!(personal.is_file());
    super::sharing::discard_outbox(&store.dir, &output);
    assert!(!output.exists());
    Ok(())
}
