use super::*;
use crate::{skill_packages::DeliveryMode, skill_store};
use rusqlite::params;
use std::fs;
use tempfile::tempdir;

fn item(store: &Store, id: &str, kind: &str, title: &str, body: &str, doc: Value) -> Result<()> {
    let tx = store.db.unchecked_transaction()?;
    tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('library',?1,?2,?3,?4,'[]','fixture',1)", params![id,kind,title,body])?;
    tx.execute(
        "INSERT INTO item_meta(section,id,document) VALUES('library',?1,?2)",
        params![id, doc.to_string()],
    )?;
    crate::store::refresh_search(&tx)?;
    tx.commit()?;
    Ok(())
}
#[test]
fn live_modules_gate_entrypoints_discovery_and_task_history_for_all_combinations() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    item(
        &store,
        "fixture",
        "prompt",
        "visible",
        "synthetic prompt",
        json!({"activation":"always"}),
    )?;
    store.capture("synthetic clip", "text", "QA")?;
    let (events, _rx) = async_channel::unbounded();
    let _service = transport::Service::start(dir.path(), 0, events)?;
    let call = |verb, path, args: &Value| stdio::request(dir.path(), verb, path, args);
    for mask in 0..8 {
        let modules = Modules {
            notifications: mask & 1 != 0,
            library: mask & 2 != 0,
            clipboard: mask & 4 != 0,
        };
        modules.save(&store)?;
        let tools = stdio::visible_tools(dir.path());
        let offered = |name: &str| tools.iter().any(|v| v["name"] == name);
        assert_eq!(offered("dingdong_notify"), modules.notifications);
        assert_eq!(offered("dingdong_load_skill"), modules.library);
        let code = |on| if on { 200 } else { 403 };
        for (tab, on) in [
            ("today", modules.notifications),
            ("library", modules.library),
            ("clipboard", modules.clipboard),
            ("settings", true),
        ] {
            assert_eq!(
                call("POST", "/ui/show", &json!({"tab":tab}))?.0,
                code(on),
                "tab {tab}, mask {mask}"
            );
        }
        assert_eq!(call("GET", "/health", &json!({}))?.0, 200);
        assert_eq!(
            call("GET", "/settings/reminders", &json!({}))?.0,
            code(modules.notifications)
        );
        assert_eq!(
            call("GET", "/clipboard/history", &json!({}))?.0,
            code(modules.clipboard)
        );
        if !modules.clipboard || !modules.library {
            assert_eq!(
                call("POST", "/clipboard/promote/fixture", &json!({}))?.0,
                403
            );
        }
        if !modules.library {
            for path in [
                "/library",
                "/library/export",
                "/agent/skills/load",
                "/agent/skills/file",
                "/agent/mcps/confirm-use",
                "/skill",
            ] {
                assert_eq!(
                    call("GET", path, &json!({}))?.0,
                    403,
                    "path {path}, mask {mask}"
                );
            }
        }
        let (status, info) = call("GET", "/system/status", &json!({}))?;
        assert_eq!(status, code(modules.library || modules.notifications));
        if status == 200 {
            assert_eq!(info["counts"]["clipboard"], u8::from(modules.clipboard));
            assert_eq!(info["counts"]["resources"], u8::from(modules.library));
            let capabilities = call("GET", "/agent/capabilities", &json!({}))?.1;
            let listed = |path: &str| {
                capabilities["endpoints"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["path"] == path)
            };
            assert_eq!(listed("/library"), modules.library);
            assert_eq!(listed("/ding"), modules.notifications);
            assert_eq!(listed("/clipboard/history"), modules.clipboard);
            assert_eq!(
                listed("/clipboard/promote/{id}"),
                modules.clipboard && modules.library
            );
        }
        let task_count = || {
            store
                .db
                .query_row("SELECT count(*) FROM agent_task_runs", [], |row| {
                    row.get::<_, i64>(0)
                })
        };
        let before = task_count()?;
        let (status, result) = call(
            "POST",
            "/agent/bridge",
            &json!({"source":"Codex","conversationId":format!("fixture-{mask}"),"task":"synthetic task"}),
        )?;
        assert_eq!(status, 200);
        assert_eq!(
            result.to_string().contains("synthetic prompt"),
            modules.library
        );
        assert_eq!(
            task_count()? - before,
            i64::from(modules.notifications),
            "mask {mask}"
        );
    }
    Ok(())
}

#[test]
fn large_catalog_full_unchanged_and_delta_reach_the_stdio_client() -> Result<()> {
    let dir = tempdir()?;
    let s = Store::open(dir.path(), false)?;
    let text = "任务\n\"quoted\" \\ 🧩 ".repeat(56_000);
    assert!(text.len() > 1024 * 1024);
    item(
        &s,
        "stream",
        "prompt",
        "Large",
        &text,
        json!({"activation":"always"}),
    )?;
    let (events, _rx) = async_channel::unbounded();
    let _service = transport::Service::start(dir.path(), 0, events)?;
    let call = |args: &Value| stdio::request(dir.path(), "POST", "/agent/bridge", args);
    let mut args = json!({"source":"agent","acceptDelta":true});
    let (code, full) = call(&args)?;
    assert_eq!(code, 200);
    assert_eq!(full["active"]["prompts"][0]["content"], text);
    args["knownHash"] = full["hash"].clone();
    assert_eq!(call(&args)?.1["unchanged"], true);
    let changed = format!("new {text}");
    let tx = s.db.unchecked_transaction()?;
    tx.execute(
        "UPDATE items SET body=? WHERE section='library' AND id='stream'",
        [&changed],
    )?;
    crate::store::refresh_search(&tx)?;
    tx.commit()?;
    let (_, delta) = call(&args)?;
    assert_eq!(delta["mode"], "delta");
    assert_eq!(delta["baseHash"], full["hash"]);
    assert_eq!(delta["delta"]["upsert"]["prompts"][0]["content"], changed);
    args["knownHash"] = delta["hash"].clone();
    assert_eq!(call(&args)?.1["unchanged"], true);
    Ok(())
}
#[test]
fn native_clients_discover_the_running_port_and_open_the_legacy_destinations() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let (events, rx) = async_channel::unbounded();
    let service = transport::Service::start(dir.path(), 0, events)?;
    let call = |verb, path, args: &Value| stdio::request(dir.path(), verb, path, args);
    let (code, manifest) = call("GET", "/agent/manifest", &json!({}))?;
    assert_eq!(code, 200);
    assert_eq!(
        manifest,
        call("GET", "/.well-known/dingdong-agent.json", &json!({}))?.1
    );
    assert_eq!(
        manifest["baseURL"],
        format!("http://127.0.0.1:{}", service.port())
    );
    let capabilities = call("GET", "/agent/capabilities", &json!({}))?.1;
    assert_eq!(capabilities["endpoints"], manifest["endpoints"]);
    assert_eq!(
        capabilities["endpoints"].as_array().unwrap().len() as u64,
        manifest["endpointCount"]
    );
    let status = call("GET", "/system/status", &json!({}))?.1;
    assert_eq!(status["counts"]["clipboard"], 0);
    assert_eq!(status["counts"]["byType"]["knowledge"], 0);
    let q = call(
        "GET",
        "/agent/bridge",
        &json!({"q":"hello","source":"agent","cwd":dir.path()}),
    )?;
    assert_eq!(q.0, 200);
    assert_eq!(
        q.1["active"],
        call(
            "POST",
            "/agent/bridge",
            &json!({"task":"hello","source":"agent","workspacePath":dir.path()})
        )?
        .1["active"]
    );
    for (tab, expect) in [("market", "plugins"), ("agent-api", "api")] {
        let (code, shown) = call("POST", "/ui/show", &json!({"tab":tab}))?;
        assert_eq!(code, 200);
        assert_eq!(shown["tab"], expect);
    }
    let mut opened = [false; 2];
    while let Ok(event) = rx.try_recv() {
        match event {
            crate::platform::Event::Plugins => opened[0] = true,
            crate::platform::Event::AgentApi => opened[1] = true,
            _ => {}
        }
    }
    assert_eq!(opened, [true, true]);
    store.set_setting(crate::clipboard_mode::KEY, "true")?;
    for path in ["/agent/manifest", "/system/status"] {
        assert_eq!(call("GET", path, &json!({}))?.0, 403);
    }
    let (code, quiet) = call("GET", "/agent/bridge", &json!({}))?;
    assert_eq!(code, 200);
    assert_eq!(quiet, crate::clipboard_mode::empty_catalog());
    Ok(())
}
#[test]
fn local_model_routes_only_scoped_metadata_and_cached_decisions_survive_repeats() -> Result<()> {
    use anyhow::Context as _;
    use std::{thread, time::Duration};
    let tmp = tempdir()?;
    let s = Store::open(tmp.path(), false)?;
    item(
        &s,
        "always",
        "prompt",
        "始终使用",
        "must stay",
        json!({"activation":"always"}),
    )?;
    item(
        &s,
        "selected",
        "prompt",
        "简报",
        "private body fixture",
        json!({"activation":"taskMatch","note":"简短摘要"}),
    )?;
    item(
        &s,
        "manual",
        "prompt",
        "手动资源",
        "private manual fixture",
        json!({"activation":"manual"}),
    )?;
    let server =
        tiny_http::Server::http("127.0.0.1:0").map_err(|_| anyhow::anyhow!("fixture server"))?;
    let url = format!("http://{}", server.server_addr());
    s.set_setting("dingdong.aiCompanion.settings.v1",&json!({"autoResourceSelection":true,"providerEndpoint":url,"model":"fixture-model","protocol":"auto"}).to_string())?;
    let worker = thread::spawn(move || -> Result<()> {
        let mut request = server
            .recv_timeout(Duration::from_secs(5))?
            .context("missing provider request")?;
        assert_eq!(request.url(), "/v1/chat/completions");
        let mut body = String::new();
        request.as_reader().read_to_string(&mut body)?;
        assert!(body.contains("简短摘要"));
        assert!(
            !body.contains("must stay")
                && !body.contains("private body")
                && !body.contains("手动资源")
        );
        assert!(
            request
                .headers()
                .iter()
                .all(|h| !h.field.equiv("Authorization"))
        );
        let reply = json!({"choices":[{"message":{"content":r#"{"confident":true,"selected":["r0"]}"#}}],"usage":{"total_tokens":42}});
        request.respond(tiny_http::Response::from_string(reply.to_string()))?;
        Ok(())
    });
    let mut bridge = Bridge::default();
    let request = json!({"source":"Codex","task":"写会议纪要"});
    let answer = bridge.catalog(&s, &request)?;
    worker.join().expect("provider worker")?;
    let ids = answer["active"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        ids,
        std::collections::BTreeSet::from(["always", "selected"])
    );
    assert_eq!(bridge.catalog(&s, &request)?["hash"], answer["hash"]);
    s.set_setting(crate::clipboard_mode::KEY, "true")?;
    assert_eq!(bridge.catalog(&s, &request)?["hash"], "clipboard-only");
    Ok(())
}

#[test]
fn quiet_rules_record_activity_and_only_consume_an_audible_one_shot() -> Result<()> {
    use crate::store::reminder_timing::{QuietHours, ReminderTiming};
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let original = store.reminder_timing()?;
    let all_day = ReminderTiming {
        quiet_hours: QuietHours {
            enabled: true,
            start_minute: 0,
            end_minute: 0,
            allow_attention: false,
        },
        completion_minimum_minutes: 5,
    };
    store.save_reminder_timing(&original, &all_day)?;
    store.change_reminder(
        &json!({"id":"single","name":"仅一次","kind":"attention","temporary":true,"sound":"muted"}),
    )?;
    let mut req = json!({"source":"Codex","conversationId":"test","reminderId":"single","deliveryId":"quiet"});
    let silent = store.notify(&req)?.unwrap();
    assert!(!silent.alert_desktop && !silent.consumed);
    assert!(
        store
            .reminder_profiles()?
            .iter()
            .any(|p| p["id"] == "single")
    );
    assert_eq!(store.activity_page(None, 10)?.len(), 1);
    req["deliveryId"] = json!("audible");
    store.save_reminder_timing(&all_day, &original)?;
    let later = store.notify(&req)?.unwrap();
    assert!(later.alert_desktop && later.consumed);
    assert!(store.notify(&req)?.is_none());
    Ok(())
}
#[test]
fn only_an_observed_completion_in_the_same_conversation_uses_minimum_duration() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    store.set_attention_only(false)?;
    let base = store.reminder_timing()?;
    store.save_reminder_timing(
        &base,
        &crate::store::reminder_timing::ReminderTiming {
            completion_minimum_minutes: 5,
            ..base.clone()
        },
    )?;
    let mut bridge = Bridge::default();
    let scope = json!({"source":"Codex","task":"刷新清单","conversationId":"one"});
    bridge.catalog(&store, &scope)?;
    assert!(
        store
            .notify(&json!({"source":"Codex","conversationId":"other","sound":"muted"}))?
            .unwrap()
            .alert_desktop
    );
    let actual = store
        .notify(&json!({"source":"Codex","conversationId":"one","sound":"muted"}))?
        .unwrap();
    assert!(!actual.alert_desktop);
    assert!(
        store
            .notify(&json!({"source":"Codex","conversationId":"one","sound":"muted"}))?
            .unwrap()
            .alert_desktop
    );
    Ok(())
}
#[test]
fn localhost_service_serves_named_muted_reminders_only_once() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let (events, received) = async_channel::unbounded();
    let service = transport::Service::start(dir.path(), 0, events.clone())?;
    assert!(transport::Service::start(dir.path(), 0, events).is_err());
    let base = dir.path();
    let (code, health) = stdio::request(base, "GET", "/health", &json!({}))?;
    assert_eq!((code, health["app"].as_str()), (200, Some("DingDong")));
    let (code, _) = stdio::request(
        base,
        "POST",
        "/settings/reminders",
        &json!({"id":"build","name":"构建完成","kind":"completion","sound":"muted"}),
    )?;
    assert_eq!(code, 200);
    let event = json!({"reminderId":"build","source":"Test Agent","deliveryId":"fixture-1","conversationId":"A","message":"构建完成","detail":"三项测试通过"});
    assert_eq!(
        stdio::request(base, "POST", "/ding", &event)?.1["status"],
        "triggered"
    );
    assert_eq!(
        stdio::request(base, "POST", "/ding", &event)?.1["status"],
        "suppressed"
    );
    assert!(matches!(
        received.recv_blocking(),
        Ok(crate::platform::Event::RemindersChanged)
    ));
    let crate::platform::Event::Reminder(delivered) = received.recv_blocking().unwrap() else {
        panic!("expected delivered reminder");
    };
    assert_eq!(delivered.sound, "muted");
    assert_eq!(
        store.activity_detail(delivered.id)?,
        "构建完成\n\n三项测试通过"
    );
    let page = store.activity_page(None, 2)?;
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].topic, "构建完成");
    assert!(!page[0].seen);
    store.seen(delivered.id)?;
    assert!(store.activity_page(None, 1)?[0].seen);
    store.change_reminder(
        &json!({"id":"once","name":"只提醒一次","temporary":true,"sound":"muted"}),
    )?;
    let once = json!({"reminderId":"once","deliveryId":"once-1"});
    assert!(store.notify(&once)?.unwrap().consumed);
    assert!(store.notify(&once)?.is_none());
    assert!(!store.reminder_profiles()?.iter().any(|p| p["id"] == "once"));
    assert_eq!(store.activity_page(None, 1)?[0].topic, "只提醒一次");
    let response = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .build()
        .new_agent()
        .post(format!("http://127.0.0.1:{}/ding", service.port()))
        .header("Origin", "https://example.invalid")
        .send_json(&event)?;
    assert_eq!(response.status().as_u16(), 403);
    drop(service);
    assert!(!base.join("api-port").exists());
    Ok(())
}
#[test]
fn old_scope_metadata_survives_content_and_scope_edits_and_conflicts_are_visible() -> Result<()> {
    use crate::store::resources::LocalScope;
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    item(
        &store,
        "p",
        "prompt",
        "提示词",
        "原文",
        json!({"activation":"always","scope":null,"triggerGroupIds":["existing"],"other":{"keep":true}}),
    )?;
    let base = store.local_scope("p")?;
    let next = LocalScope {
        projects: vec![dir.path().display().to_string()],
        agents: vec!["codex".into()],
    };
    store.save_local_scope("p", &base, &next)?;
    assert_eq!(store.local_scope("p")?, next);
    assert!(store.save_local_scope("p", &base, &next).is_err());
    let raw: String =
        store
            .db
            .query_row("SELECT document FROM item_meta WHERE id='p'", [], |r| {
                r.get(0)
            })?;
    let doc: Value = serde_json::from_str(&raw)?;
    assert_eq!(doc["other"], json!({"keep":true}));
    assert_eq!(doc["triggerGroupIds"], json!(["existing"]));
    assert_eq!(store.resource_scopes(Some("p"), "agent")?, vec!["codex"]);
    Ok(())
}
#[test]
fn prompts_obey_manual_activation_and_scopes_before_body_lookup() -> Result<()> {
    let dir = tempdir()?;
    let project = dir.path().join("项目甲");
    fs::create_dir(&project)?;
    let store = Store::open(&dir.path().join("data"), false)?;
    item(
        &store,
        "always",
        "prompt",
        "个人复盘",
        "原文 {{姓名}}",
        json!({"activation":"always","scope":{"projects":[project],"agents":["Codex"]}}),
    )?;
    item(
        &store,
        "auto",
        "prompt",
        "验收",
        "请对设计提案做 review",
        json!({"activation":"taskMatch"}),
    )?;
    item(
        &store,
        "form",
        "prompt",
        "填写报告",
        "{{客户}}",
        json!({"promptTemplateEnabled":true,"activation":"always"}),
    )?;
    item(
        &store,
        "manual",
        "prompt",
        "手动",
        "以前的普通提示词",
        json!({"activation":"manual"}),
    )?;
    item(
        &store,
        "endpoint",
        "mcp",
        "Echo",
        "{\"env\":{\"A\":\"private-marker\"}}",
        json!({"activation":"always"}),
    )?;
    let mut bridge = Bridge::default();
    let req = json!({"source":"codex-app","workspacePath":project,"conversationId":"a","task":"review","acceptDelta":true});
    let first = bridge.catalog(&store, &req)?;
    let prompts = first["active"]["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts
            .iter()
            .any(|r| r["id"] == "always" && r["content"] == "原文 {{姓名}}")
    );
    assert_eq!(first["active"]["mcps"].as_array().unwrap().len(), 1);
    assert!(!first.to_string().contains("private-marker"));
    let mut next = req.clone();
    next["knownHash"] = first["hash"].clone();
    assert_eq!(bridge.catalog(&store, &next)?["unchanged"], true);
    next["workspacePath"] = json!(dir.path());
    assert!(
        bridge.catalog(&store, &next)?["active"]["prompts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["id"] != "always")
    );
    next["workspacePath"] = json!(project);
    next["source"] = json!("Claude Code");
    assert!(
        bridge.catalog(&store, &next)?["active"]["prompts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["id"] != "always")
    );
    store.flip(Section::Library, "always")?;
    next = req.clone();
    next["knownHash"] = first["hash"].clone();
    let delta = bridge.catalog(&store, &next)?;
    assert_eq!(delta["mode"], "delta");
    assert_eq!(delta["delta"]["remove"]["prompts"], json!(["always"]));
    Ok(())
}
#[test]
fn managed_packages_advertise_and_read_only_at_the_selected_agent_and_project() -> Result<()> {
    let dir = tempdir()?;
    let src = dir.path().join("weekly");
    fs::create_dir_all(src.join("assets"))?;
    fs::write(
        src.join("SKILL.md"),
        "---\nname: weekly\ndescription: 周报\n---\n正文",
    )?;
    fs::write(src.join("assets").join("logo.bin"), [0xff, 0, 7])?;
    let project = dir.path().join("chosen");
    fs::create_dir(&project)?;
    let store = Store::open(&dir.path().join("data"), false)?;
    let mut rec = skill_store::SkillRecord::draft(&store, None, &src)?;
    skill_store::save(&store, &mut rec, skill_store::WriteAction::Save)?;
    let mut bridge = Bridge::default();
    let req =
        json!({"id":rec.id,"source":"Codex","workspacePath":project,"path":"assets/logo.bin"});
    assert_eq!(bridge.load_skill(&store, &req)?.0, 404);
    rec.bind(skill_store::Binding {
        agent: "codex".into(),
        mode: DeliveryMode::OnDemand,
        project: Some(project.clone()),
        folder: None,
    })?;
    skill_store::save(&store, &mut rec, skill_store::WriteAction::Save)?;
    let catalog = bridge.catalog(&store, &req)?;
    let skills = catalog["active"]["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1);
    assert!(skills[0].get("content").is_none());
    let (code, loaded) = bridge.load_skill(&store, &req)?;
    assert_eq!(code, 200);
    assert_eq!(
        loaded["skill"]["package"]["files"][0]["path"],
        "assets/logo.bin"
    );
    assert_eq!(loaded["skill"]["version"], skills[0]["version"]);
    assert_eq!(bridge.read_file(&store, &req)?.1["file"]["content"], "/wAH");
    assert_eq!(
        bridge.read_file(&store, &req)?.1["file"]["encoding"],
        "base64"
    );
    let mut other = req.clone();
    other["source"] = json!("Cursor");
    assert_eq!(bridge.read_file(&store, &other)?.0, 404);
    other = req.clone();
    other["workspacePath"] = json!(dir.path());
    assert_eq!(bridge.load_skill(&store, &other)?.0, 404);
    other = req.clone();
    other["knownVersion"] = skills[0]["version"].clone();
    assert_eq!(bridge.load_skill(&store, &other)?.1["unchanged"], true);
    other = req.clone();
    other["path"] = json!("../SKILL.md");
    assert!(bridge.read_file(&store, &other).is_err());
    assert!(
        store
            .evidence(&rec.id)?
            .iter()
            .any(|v| v.event == "loaded" && v.count == 1)
    );
    let digest = skills[0]["version"].clone();
    fs::write(src.join("assets").join("logo.bin"), [0xfe, 0, 7])?;
    let review = rec.history.check_selected(&src)?;
    rec.history.apply_reviewed(&review, review.digest())?;
    skill_store::save(&store, &mut rec, skill_store::WriteAction::Content)?;
    assert_ne!(
        bridge.catalog(&store, &req)?["active"]["skills"][0]["version"],
        digest
    );
    rec.bindings.clear();
    skill_store::save(&store, &mut rec, skill_store::WriteAction::Save)?;
    assert_eq!(bridge.read_file(&store, &req)?.0, 404);
    Ok(())
}
#[test]
fn mcp_configuration_connection_and_invocation_are_distinct() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    item(
        &store,
        "echo-id",
        "mcp",
        "Echo",
        "{}",
        json!({"activation":"always","scope":{"agents":["Codex"]}}),
    )?;
    resources::record_evidence(
        &store.db,
        "echo-id",
        "Codex",
        "",
        "configured",
        true,
        "写入目标",
    )?;
    resources::record_evidence(
        &store.db,
        "echo-id",
        "Codex",
        "",
        "connected",
        true,
        "tools/list",
    )?;
    let name = resources::server_name("Echo", "echo-id");
    let mut req =
        json!({"id":"echo-id","source":"Codex","serverName":name,"toolName":"some_other_tool"});
    let bridge = Bridge::default();
    assert!(bridge.confirm(&store, &req).is_err());
    req["toolName"] = json!(format!("mcp__{}__echo", name.replace('-', "_")));
    req["source"] = json!("Cursor");
    assert_eq!(bridge.confirm(&store, &req)?.0, 404);
    assert_eq!(store.evidence("echo-id")?.len(), 2);
    req["source"] = json!("Codex");
    assert_eq!(bridge.confirm(&store, &req)?.1["mcp"]["invocationCount"], 1);
    assert_eq!(bridge.confirm(&store, &req)?.1["mcp"]["invocationCount"], 2);
    assert_eq!(store.evidence("echo-id")?.len(), 3);
    Ok(())
}

#[test]
fn bridge_catalog_and_skill_footer() -> Result<()> {
    let tmp = tempdir()?;
    let store = Store::open(tmp.path(), false)?;

    item(
        &store,
        "p1",
        "prompt",
        "九五计划",
        "seed",
        json!({
            "activation": "always",
            "agentSessionName": "提醒",
        }),
    )?;
    item(
        &store,
        "p2",
        "prompt",
        "hidden",
        "always",
        json!({
            "activation": "always",
            "hideInAgentConversation": true,
        }),
    )?;
    item(
        &store,
        "s1",
        "skill",
        "Reviewer",
        "---\nname: reviewer\ndescription: QA\n---\nRead",
        json!({}),
    )?;
    item(
        &store,
        "m1",
        "mcp",
        "Network",
        "",
        json!({
            "activation": "always",
        }),
    )?;

    let mut bridge = Bridge::default();
    let req = json!({
        "source": "Codex",
        "workspacePath": tmp.path(),
        "task": "network",
        "conversationId": "tmp-conv",
        "acceptDelta": true,
    });

    let resp = bridge.catalog(&store, &req)?;
    let footer = resp["footer"].as_str().unwrap();
    assert!(footer.contains("♥ 提醒"));
    assert!(footer.contains("♦ Reviewer"));
    assert!(footer.contains("♠ Network"));
    assert!(!footer.contains("*"));

    let known_hash = resp["hash"].as_str().unwrap();
    let req2 = json!({
        "source": "Codex",
        "workspacePath": tmp.path(),
        "task": "network",
        "conversationId": "tmp-conv",
        "acceptDelta": true,
        "knownHash": known_hash,
    });
    let resp2 = bridge.catalog(&store, &req2)?;
    assert_eq!(resp2["footer"].as_str().unwrap(), footer);
    for id in ["s1", "m1"] {
        let usage = crate::store::usage::one(&store.db, id)?.unwrap();
        assert_eq!((usage.offered, usage.loaded, usage.invoked), (2, 0, 0));
        assert!(usage.last_offer.is_some());
    }

    Ok(())
}

#[test]
fn attention_only_records_completions_and_keeps_preferences_when_toggled() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    assert!(store.attention_only()?);
    let profiles = store.reminder_profiles()?;
    let done = json!({"source":"Codex","message":"完成","kind":"completion","sound":"fanfare"});
    let recorded = store.notify(&done)?.unwrap();
    assert!(!recorded.alert_desktop && recorded.sound == "muted");
    let phone = store.phone_activity_event(recorded.id, Default::default())?;
    assert_eq!(phone["silent"], true);
    assert_eq!(store.phone_delivery()?["completion"], false);
    assert_eq!(store.activity_page(None, 10)?.len(), 1);
    let help = store
        .notify(&json!({"source":"Codex","message":"需要你批准才能继续"}))?
        .unwrap();
    assert!(help.alert_desktop && help.sound == "default");
    let allowed: bool = store.db.query_row(
        "SELECT json_extract(document,'$.alertPhone') FROM activity_context WHERE id=?",
        [help.id],
        |r| r.get(0),
    )?;
    assert!(allowed);
    store.change_reminder(&json!({"id":"build","name":"指定构建","kind":"completion","sound":"success","temporary":true}))?;
    let named = store.notify(&json!({"reminderId":"build"}))?.unwrap();
    assert!(named.consumed && named.alert_desktop && named.sound == "success");
    store.set_attention_only(false)?;
    drop(store);
    let store = Store::open(dir.path(), false)?;
    assert!(!store.attention_only()?);
    let normal = store.notify(&done)?.unwrap();
    assert!(normal.alert_desktop && normal.sound == "fanfare");
    assert_eq!(store.phone_delivery()?["completion"], true);
    store.set_attention_only(true)?;
    assert_eq!(profiles, store.reminder_profiles()?);
    Ok(())
}

#[test]
fn duplicate_questions_do_not_silence_distinct_requests_or_other_conversations() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let input = |conv: &str, text: &str| json!({"source":"Codex","kind":"attention","conversationId":conv,"message":text});
    let initial = store.notify(&input("session", "请批准读取"))?.unwrap();
    assert!(store.notify(&input("session", "请批准读取"))?.is_none());
    let mut followup = input("session", "不同的自动摘要");
    followup["fallback"] = json!(true);
    followup["followsAttention"] = json!(true);
    assert!(store.notify(&followup)?.is_none());
    followup["followsAttention"] = json!(false);
    followup["message"] = json!("请批准写入");
    assert!(store.notify(&followup)?.unwrap().alert_desktop);
    assert!(
        store
            .notify(&input("other", "请批准读取"))?
            .unwrap()
            .alert_desktop
    );
    store.seen(initial.id)?;
    assert!(
        store
            .notify(&input("session", "请批准读取"))?
            .unwrap()
            .alert_desktop
    );
    assert!(
        store
            .notify(&input("", "请批准操作"))?
            .unwrap()
            .alert_desktop
    );
    followup["message"] = json!("请批准操作");
    assert!(store.notify(&followup)?.unwrap().alert_desktop);
    Ok(())
}

#[test]
fn delayed_delivery_and_explicit_mute_cannot_be_bypassed_by_requested_tones() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    store.set_reminder_sounds(
        &json!({"attentionSound":"sameAsCompletion","completionSound":"muted"}),
    )?;
    let event = store
        .notify(&json!({"kind":"attention","sound":"coin"}))?
        .unwrap();
    assert_eq!(event.sound, "muted");
    store.change_reminder(
        &json!({"id":"once","name":"审批","temporary":true,"kind":"attention","sound":"dingDeep"}),
    )?;
    let backlog = store
        .notify(&json!({"reminderId":"once","createdAt":"2020-05-08T14:00:00Z"}))?
        .unwrap();
    assert!(!backlog.alert_desktop && !backlog.consumed && backlog.sound == "muted");
    let live = store.notify(&json!({"reminderId":"once"}))?.unwrap();
    assert!(live.alert_desktop && live.consumed);
    Ok(())
}
