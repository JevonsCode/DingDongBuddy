use super::*;
use crate::store::Section;
fn item(id: &str, kind: &str, body: &str) -> Item {
    Item {
        section: Section::Library,
        id: id.into(),
        kind: kind.into(),
        title: "编辑器测试".into(),
        body: body.into(),
        groups: vec![],
        source: "fixture".into(),
        updated: 1,
        pinned: false,
        enabled: true,
        copies: 1,
    }
}
fn options(body: &str, revision: Option<u64>) -> Option<(Template, String, Option<u64>)> {
    Some((
        Template {
            body: body.into(),
            manual: false,
            variables: vec![],
        },
        "taskMatch".into(),
        revision,
    ))
}
#[test]
fn utf8_form_limit_and_dart_persisted_alias_have_separate_character_semantics() {
    let family = "👩‍👩‍👧‍👦";
    assert_eq!(family.chars().count(), 7);
    assert_eq!(
        input_alias(&format!("{family}é🇨🇳𠮷甲乙丙丁")),
        format!("{family}é🇨🇳𠮷甲乙丙")
    );
    assert_eq!(normalized_alias(&format!("  {family}甲  ")), family);
    assert_eq!(normalized_alias(" é🇨🇳𠮷甲乙丙 "), "é🇨🇳𠮷甲乙");
    assert_eq!(normalized_alias("   "), "");
}
#[test]
fn editor_saves_draft_scope_concurrently_changed_other_flags_and_plain_versions_atomically()
-> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = Store::open(tmp.path(), false)?;
    let original = item("p", "prompt", "原样 {{名字}}");
    let now = chrono::Utc::now().to_rfc3339();
    let raw = json!({"id":"p","type":"prompt","title":original.title,"content":original.body,"group":"主分组","tags":["次标签"],"pinned":false,"enabled":true,"createdAt":now,"updatedAt":now,"scope":{"agents":["claude-code"]},"unchanged":{"unknown":17},"triggerGroupIds":["g1"]});
    document::insert_resource(&db.db, &raw)?;
    for id in ["g1", "g2"] {
        db.db.execute(
            "INSERT INTO trigger_groups(id,name,rules) VALUES(?1,?1,'[]')",
            [id],
        )?;
    }
    let base = load(&db, Some("p"))?;
    let mut draft = base.clone();
    draft.alias = "七字以内".into();
    draft.pinned = true;
    draft.groups = vec!["g2".into()];
    assert_eq!(group_choices(&db)?.len(), 2);
    db.db.execute("UPDATE item_meta SET document=json_set(document,'$.hideInAgentConversation',json('true')) WHERE section='library' AND id='p'",[])?;
    save(
        &db,
        Some(&original),
        &original,
        &base,
        &draft,
        options(&original.body, Some(1)),
    )?;
    let saved = document::get(&db.db, "p")?.unwrap();
    assert_eq!(saved["triggerGroupIds"], json!(["g2"]));
    assert_eq!(saved["group"], "主分组");
    assert_eq!(saved["tags"], json!(["次标签"]));
    assert_eq!(saved["scope"], raw["scope"]);
    assert_eq!(saved["unchanged"], raw["unchanged"]);
    assert!(saved["pinned"] == true && saved["hideInAgentConversation"] == true);
    assert_eq!(saved["agentSessionName"], "七字以内");
    let state = prompts::read_state(&db.db, "p")?.unwrap();
    assert_eq!(state.revision, 1);
    assert_eq!(state.template.automatic_body(), Some("原样 {{名字}}"));
    let wrong = Item {
        kind: "mcp".into(),
        ..original.clone()
    };
    assert!(save(&db, Some(&original), &wrong, &draft, &draft, None).is_err());
    let detail = load(&db, Some("p"))?;
    let mut invalid = detail.clone();
    invalid.groups = vec!["missing".into()];
    invalid.alias = "无效".into();
    assert!(
        save(
            &db,
            Some(&original),
            &original,
            &detail,
            &invalid,
            options(&original.body, Some(1))
        )
        .is_err()
    );
    let next = Item {
        body: "第二版".into(),
        ..original.clone()
    };
    save(
        &db,
        Some(&original),
        &next,
        &detail,
        &detail,
        options(&next.body, Some(1)),
    )?;
    let mut stale = detail.clone();
    stale.enabled = false;
    assert!(
        save(
            &db,
            Some(&original),
            &original,
            &detail,
            &stale,
            options(&original.body, Some(1))
        )
        .is_err()
    );
    let last = document::get(&db.db, "p")?.unwrap();
    assert_eq!(last["content"], "第二版");
    assert_eq!(last["enabled"], true);
    assert_eq!(last["agentSessionName"], "七字以内");
    assert_eq!(prompts::read_state(&db.db, "p")?.unwrap().revision, 2);
    Ok(())
}
#[test]
fn new_plain_prompt_and_manual_mcp_repair_keep_their_own_types() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = Store::open(tmp.path(), false)?;
    let defaults = Fields::default();
    let new = item("plain", "prompt", "普通 {{字}}");
    save(
        &db,
        None,
        &new,
        &defaults,
        &defaults,
        options(&new.body, None),
    )?;
    let p = document::get(&db.db, "plain")?.unwrap();
    assert_eq!(p["group"], "Prompts");
    assert_eq!(p["activation"], "taskMatch");
    assert_eq!(p["promptTemplateEnabled"], false);
    let mcp = item(
        "server",
        "mcp",
        r#"{"mcpServers":{"qa":{"type":"http","url":"https://example.invalid/mcp"}}}"#,
    );
    save(&db, None, &mcp, &defaults, &defaults, None)?;
    let concurrent = load(&db, Some("server"))?;
    db.db.execute("UPDATE item_meta SET document=json_set(document,'$.agentSessionName','先保存') WHERE section='library' AND id='server'",[])?;
    let mut changed = concurrent.clone();
    changed.alias = "后保存".into();
    let modified = Item {
        title: "未完成修改".into(),
        ..mcp.clone()
    };
    assert!(save(&db, Some(&mcp), &modified, &concurrent, &changed, None).is_err());
    let kept = document::get(&db.db, "server")?.unwrap();
    assert_eq!(kept["agentSessionName"], "先保存");
    assert_eq!(kept["title"], mcp.title);
    Ok(())
}

#[test]
fn deleting_a_trigger_group_keeps_the_form_in_sync_with_persisted_scope() -> Result<()> {
    use crate::bridge::library_api::editor_groups;

    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let mut groups = Vec::new();
    for name in ["Alpha", "Beta"] {
        let payload =
            json!({"name": name, "rules": [{"field":"source", "operator":"equals", "value":name}]});
        let result = editor_groups(&store, "POST", None, &payload, None)?;
        groups.push(result["group"]["id"].as_str().unwrap().to_owned());
    }

    let mut forms = Vec::new();
    for (id, count) in [("all", 2), ("only", 1), ("unrelated", 0)] {
        let prompt = item(id, "prompt", "Keep my body");
        let draft = Fields {
            groups: groups[..count].to_vec(),
            ..Fields::default()
        };
        save(
            &store,
            None,
            &prompt,
            &Fields::default(),
            &draft,
            options(&prompt.body, None),
        )?;
        if id == "only" {
            // Imported prompts can have a body but no materialized history yet.
            store
                .db
                .execute("DELETE FROM prompt_versions WHERE id=?1", [id])?;
        }
        let revision = store.prompt_state(id)?.unwrap().revision;
        forms.push((prompt, load(&store, Some(id))?, revision));
    }
    let deleted = editor_groups(&store, "DELETE", Some(&groups[0]), &Value::Null, None)?;
    assert_eq!(deleted["detachedResourceCount"], 2);
    for (prompt, mut form, revision) in forms {
        let id = &prompt.id;
        assert_eq!(form.detach_group(&groups[0]), id == "only");
        assert_eq!(form.enabled, id != "only");
        assert_eq!(form, load(&store, Some(id))?);
        assert_eq!(form.groups.contains(&groups[1]), id == "all");
        let mut edited = form.clone();
        edited.alias = "新简称".into();
        assert_eq!(store.prompt_state(id)?.unwrap().revision, revision);
        let next = Item {
            body: "Edited after detaching".into(),
            ..prompt.clone()
        };
        save(
            &store,
            Some(&prompt),
            &next,
            &form,
            &edited,
            options(&next.body, Some(revision)),
        )?;
        assert_eq!(edited, load(&store, Some(id))?);
        assert_eq!(store.prompt_version(id, 1)?.body, prompt.body);
        assert_eq!(store.prompt_version(id, 2)?.body, next.body);
        assert!(
            save(
                &store,
                Some(&prompt),
                &prompt,
                &form,
                &edited,
                options(&prompt.body, Some(revision))
            )
            .is_err()
        );
    }
    Ok(())
}
