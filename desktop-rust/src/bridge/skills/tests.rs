use crate::{
    bridge::{Bridge, library_api::document},
    skill_packages::DeliveryMode,
    skill_store::{self, Binding, SkillRecord, WriteAction},
    store::Store,
};
use anyhow::Result;
use serde_json::{Value, json};
use tempfile::tempdir;
const BODY: &str = "---\nname: reviewer\ndescription: Sample reviewer\n---\n# Instructions\n";

fn insert(store: &Store, id: &str, body: &str, extra: Value) -> Result<()> {
    let mut doc = json!({"id":id,"title":id,"type":"skill","enabled":true,
        "content":body,"updatedAt":"2026-12-31T00:00:00Z","createdAt":"2026-12-31T00:00:00Z"});
    doc.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    document::insert_resource(&store.db, &doc)?;
    Ok(())
}

#[test]
fn conflict_is_consistent_across_cached_catalog_id_name_and_files() -> Result<()> {
    let dir = tempdir()?;
    let s = Store::open(dir.path(), false)?;
    let mut bridge = Bridge::default();
    insert(&s, "z", BODY, json!({}))?;
    let req = json!({"source":"Codex","acceptDelta":true});
    let before = bridge.catalog(&s, &req)?;
    let version = &before["active"]["skills"][0]["version"];
    insert(&s, "a", &format!("{BODY}different"), json!({}))?;
    let mut cached = req.clone();
    cached["knownHash"] = before["hash"].clone();
    let result = bridge.catalog(&s, &cached)?;
    assert_eq!(result["active"]["skills"], json!([]));
    assert_eq!(
        result["active"]["skillConflicts"],
        json!([{"name":"reviewer","candidateIds":["a","z"],"reason":"different-artifacts-share-one-skill-name"}])
    );
    assert!(result.get("footer").is_none());
    assert!(s.evidence("a")?.is_empty());
    for mut query in [
        json!({"id":"a"}),
        json!({"id":"z"}),
        json!({"name":"REVIEWER"}),
    ] {
        query["knownVersion"] = version.clone();
        query["path"] = json!("test.md");
        for (status, error) in [
            bridge.load_skill(&s, &query)?,
            bridge.read_file(&s, &query)?,
        ] {
            assert_eq!(status, 409);
            assert_eq!(error["candidateIds"], json!(["a", "z"]));
            assert_eq!(error["name"], "reviewer");
            assert!(error.get("skill").is_none());
        }
    }
    for query in [
        json!({"id":"hidden","name":"reviewer"}),
        json!({"id":"a","name":"wrong"}),
    ] {
        assert_eq!(bridge.load_skill(&s, &query)?.0, 404);
    }
    cached["knownHash"] = result["hash"].clone();
    assert_eq!(bridge.catalog(&s, &cached)?["unchanged"], true);
    s.flip(crate::store::Section::Library, "a")?;
    let after = bridge.catalog(&s, &cached)?;
    assert_eq!(after["active"], before["active"]);
    Ok(())
}

#[test]
fn scope_precedes_dedup_and_the_winner_is_stable_across_rebuilds() -> Result<()> {
    let dir = tempdir()?;
    let project = dir.path().join("A");
    std::fs::create_dir(&project)?;
    let s = Store::open(dir.path(), false)?;
    insert(&s, "z", BODY, json!({}))?;
    insert(&s, "a", BODY, json!({"scope":{"projects":[project]}}))?;
    insert(
        &s,
        "hidden",
        &format!("{BODY}other"),
        json!({"scope":{"agents":["Cursor"]}}),
    )?;
    insert(
        &s,
        "disabled",
        &format!("{BODY}unused"),
        json!({"enabled":false}),
    )?;
    insert(
        &s,
        "invalid",
        "---\nname: reviewer\n---\nmissing description",
        json!({"note":"fallback"}),
    )?;
    let mut b = Bridge::default();
    let req = json!({"source":"Codex","workspacePath":project,"name":"reviewer"});
    let check = |b: &mut Bridge, s: &Store| -> Result<()> {
        let active = b.catalog(s, &req)?["active"].clone();
        assert_eq!(active["skills"].as_array().unwrap().len(), 1);
        assert_eq!(active["skills"][0]["id"], "a");
        assert!(active.get("skillConflicts").is_none());
        assert_eq!(b.load_skill(s, &req)?.1["skill"]["id"], "a");
        for id in ["disabled", "invalid", "hidden", "z"] {
            let mut other = req.clone();
            other["id"] = json!(id);
            assert_eq!(b.load_skill(s, &other)?.0, 404);
        }
        let other = json!({"source":"Codex","name":"reviewer"});
        assert_eq!(b.load_skill(s, &other)?.1["skill"]["id"], "z");
        assert_eq!(
            b.load_skill(s, &json!({"source":"Cursor","name":"reviewer"}))?
                .1["candidateIds"],
            json!(["hidden", "z"])
        );
        Ok(())
    };
    check(&mut b, &s)?;
    s.db.execute_batch(
        "UPDATE resource_policy SET policy=json_remove(policy,'$.skill_artifact');
        DELETE FROM settings WHERE key='library-policy-v2';
        INSERT OR IGNORE INTO settings VALUES('library-policy-v1','1');",
    )?;
    drop(s);
    let reopened = Store::open(dir.path(), false)?;
    check(&mut b, &reopened)
}

#[test]
fn aliases_native_routes_and_uncertain_presence_do_not_become_dynamic() -> Result<()> {
    let dir = tempdir()?;
    let s = Store::open(dir.path(), false)?;
    let mut b = Bridge::default();
    insert(
        &s,
        "route",
        BODY,
        json!({"skillDeliveryByAgent":{"codex":"nativeUser","claude-code":"nativeUser","gemini":"nativeUser"}}),
    )?;
    insert(&s, "ok", &format!("{BODY}other"), json!({}))?;
    for source in [
        "Codex",
        "codex_cli",
        "OpenAI Codex",
        "Claude Desktop",
        "Gemini CLI",
        "unknown",
        "",
    ] {
        let req = json!({"source":source,"id":"route"});
        let active = b.catalog(&s, &req)?["active"].clone();
        assert_eq!(active["skills"][0]["id"], "ok");
        let reason = if matches!(source, "unknown" | "") {
            "unknownAgentWithNativeRoute"
        } else {
            "nativeDelivery"
        };
        assert_eq!(
            active["skillSuppressions"],
            json!([{"resourceId":"route","reason":reason}]),
            "{source}"
        );
        assert_eq!(b.load_skill(&s, &req)?.0, 404);
    }
    assert_eq!(
        b.load_skill(&s, &json!({"source":"Cursor","id":"ok"}))?.0,
        409
    );
    s.db.execute("UPDATE resource_policy SET policy=json_set(policy,'$.modes',json('{}'),'$.native_present',json(?1)) WHERE id='route'", [json!([["codex","user"]]).to_string()])?;
    let req = json!({"source":"Codex","id":"route"});
    assert_eq!(
        b.catalog(&s, &req)?["active"]["skillSuppressions"][0]["reason"],
        "nativePresenceUncertain"
    );
    assert_eq!(b.load_skill(&s, &req)?.0, 404);
    Ok(())
}

#[test]
fn same_entry_document_with_different_attachments_is_a_conflict() -> Result<()> {
    let dir = tempdir()?;
    let s = Store::open(&dir.path().join("profile"), false)?;
    let project = dir.path().join("project");
    std::fs::create_dir(&project)?;
    let mut b = Bridge::default();
    let mut ids = vec![];
    for id in ["a", "b"] {
        let src = dir.path().join(id);
        std::fs::create_dir(&src)?;
        std::fs::write(src.join("SKILL.md"), BODY)?;
        std::fs::write(src.join("sample.bin"), [0, 255, id.as_bytes()[0]])?;
        let mut rec = SkillRecord::draft(&s, None, &src)?;
        rec.bind(Binding {
            agent: "codex".into(),
            mode: DeliveryMode::OnDemand,
            project: Some(project.clone()),
            folder: None,
        })?;
        skill_store::save(&s, &mut rec, WriteAction::Save)?;
        ids.push(rec.id);
    }
    ids.sort();
    let req = json!({"source":"Codex","workspacePath":project,"path":"sample.bin","id":ids[0]});
    assert_eq!(
        b.catalog(&s, &req)?["active"]["skillConflicts"][0]["candidateIds"],
        json!(ids)
    );
    assert_eq!(b.read_file(&s, &req)?.0, 409);
    assert_eq!(b.load_skill(&s, &req)?.0, 409);
    assert_eq!(
        b.catalog(&s, &json!({"source":"Codex"}))?["active"],
        json!({"prompts":[],"skills":[],"mcps":[]})
    );
    Ok(())
}

#[test]
fn only_explicit_absence_without_a_pending_operation_restores_delivery() -> Result<()> {
    let dir = tempdir()?;
    let s = Store::open(dir.path(), false)?;
    let mut b = Bridge::default();
    insert(&s, "a", BODY, json!({}))?;
    s.db.execute("INSERT INTO api_skill_targets(key,resource_id,destination,target) VALUES('t','a','test',?1)",
        [json!({"agent":"codex","workspace":"user"}).to_string()])?;
    let req = json!({"source":"Codex","id":"a"});
    let absent = r#"{"status":"absent"}"#;
    for (observed, operation, visible) in [
        (None, None, false),
        (Some("{}"), None, false),
        (Some(r#"{"status":null}"#), None, false),
        (Some(absent), Some("{}"), false),
        (Some(absent), None, true),
    ] {
        s.db.execute(
            "UPDATE api_skill_targets SET observed=?1,operation=?2 WHERE key='t'",
            (observed, operation),
        )?;
        crate::store::resources::project(&s.db, "a")?;
        let active = &b.catalog(&s, &req)?["active"];
        assert_eq!(
            active["skills"].as_array().unwrap().len(),
            usize::from(visible)
        );
        assert_eq!(b.load_skill(&s, &req)?.0, if visible { 200 } else { 404 });
        if !visible {
            assert_eq!(
                active["skillSuppressions"][0]["reason"],
                "nativePresenceUncertain"
            );
        }
        assert_eq!(
            b.load_skill(&s, &json!({"source":"Cursor","id":"a"}))?.0,
            200
        );
    }
    Ok(())
}
