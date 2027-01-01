use super::*;
use std::fs;
fn catalog(home: &Path) -> Catalog {
    Catalog {
        home: home.into(),
        app_data: None,
        config: home.join(".config"),
        targets: serde_json::from_str(include_str!("../../crates/agent-discovery/clients.json"))
            .unwrap(),
    }
}
#[test]
fn preview_lists_shared_edits_once_with_both_clients_and_normalized_paths() -> Result<()> {
    let t = tempfile::tempdir()?;
    let home = t.path();
    let exe = home.join("DingDong.exe");
    let mut catalog = catalog(home);
    for id in ["alpha", "beta"] {
        catalog.targets.insert(id.into(),json!({"name":format!("Client {id}"),"mcp":{"file":"~/.fixture/mcp.json","format":"mcpServers-json"}}));
    }
    let mut plan = Plan::default();
    for id in ["alpha", "beta"] {
        catalog.plan(id, Operation::Install, &exe, home, &mut plan)?;
    }
    let groups = plan.groups();
    assert_eq!(groups.len(), 1);
    let (owners, changes) = groups.into_iter().next().unwrap();
    assert_eq!(
        owners.values().collect::<Vec<_>>(),
        ["Client alpha", "Client beta"]
    );
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].display_path(home), "~/.fixture/mcp.json");
    assert_eq!(changes[0].action(), "预计创建");
    assert!(!home.join(".fixture").exists());
    Ok(())
}
#[test]
fn unchanged_components_do_not_take_credit_for_another_clients_edits() -> Result<()> {
    let t = tempfile::tempdir()?;
    let path = t.path().join("settings.json");
    fs::write(&path, "\u{feff}{}")?;
    let mut plan = Plan::default();
    for id in ["before", "owner", "after"] {
        plan.mutate((id, id), path.clone(), "MCP", |raw| {
            assert!(!raw.starts_with('\u{feff}'));
            Ok(if id == "owner" {
                "{\"on\":true}".into()
            } else {
                raw.to_owned()
            })
        })?;
    }
    plan.mutate(("permissions", "permissions"), path, "工具权限", |raw| {
        Ok(raw.to_owned())
    })?;
    let change = plan.changed().next().unwrap();
    assert_eq!(change.owners.keys().collect::<Vec<_>>(), ["owner"]);
    assert_eq!(change.action(), "预计更新");
    Ok(())
}
#[test]
fn removal_preserves_unmanaged_empty_sections_verbatim() -> Result<()> {
    for (format, key) in [("opencode-json", "mcp"), ("mcpServers-json", "mcpServers")] {
        let original = format!("{{\n // keep this empty\n \"{key}\": {{}}\n}}");
        assert_eq!(
            edits::mcp(&original, format, "app", "profile", true)?,
            original
        );
    }
    let original = r#"{"permissions":{"allow":[]}}"#;
    assert_eq!(edits::permissions(original, true)?, original);
    Ok(())
}
#[test]
fn selected_clients_preview_apply_and_remove_only_owned_components() -> Result<()> {
    let t = tempfile::tempdir()?;
    let home = t.path();
    let profile = home.join("profile");
    fs::create_dir(&profile)?;
    let exe = home.join("DingDong.exe");
    let agent = catalog(home);
    fs::create_dir(home.join(".claude"))?;
    let settings = home.join(".claude/settings.json");
    let original = "{\n // keep the user's comment\n \"permissions\":{\"allow\":[\"Read\"]},\"theme\":\"dark\",\"hooks\":{\"Stop\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"other-handler\"}]}]}}";
    fs::write(&settings, original)?;
    let mut install = Plan::default();
    agent.plan(
        "claude-code",
        Operation::Install,
        &exe,
        &profile,
        &mut install,
    )?;
    agent.plan("cursor", Operation::Install, &exe, &profile, &mut install)?;
    assert!(install.changed().count() >= 5);
    assert!(persist::apply(&install, &profile, true).is_err());
    assert_eq!(fs::read_to_string(&settings)?, original);
    assert!(!home.join(".cursor").exists() && !profile.join("agent-install-backups").exists());
    let saved = persist::apply(&install, &profile, false)?.unwrap();
    assert!(saved.join("manifest.json").is_file());
    let configured = fs::read_to_string(&settings)?;
    assert!(
        configured.contains("keep the user's comment")
            && configured.contains("other-handler")
            && configured.contains("--notify-stop")
    );
    let mut again = Plan::default();
    agent.plan(
        "claude-code",
        Operation::Install,
        &exe,
        &profile,
        &mut again,
    )?;
    assert!(again.groups().is_empty());
    let mut remove = Plan::default();
    agent.plan(
        "claude-code",
        Operation::Remove,
        &exe,
        &profile,
        &mut remove,
    )?;
    agent.plan("cursor", Operation::Remove, &exe, &profile, &mut remove)?;
    persist::apply(&remove, &profile, false)?;
    let after = fs::read_to_string(settings)?;
    assert!(
        after.contains("other-handler")
            && after.contains("keep the user's comment")
            && after.contains("Read")
    );
    assert!(!after.contains("dingdong") && !home.join(".cursor/mcp.json").exists());
    Ok(())
}
#[test]
fn refuses_foreign_servers_and_does_not_apply_stale_preview() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let home = folder.path();
    let profile = home.join("profile");
    fs::create_dir(&profile)?;
    let exe = home.join("DingDong.exe");
    let catalog = catalog(home);
    fs::create_dir(home.join(".cursor"))?;
    let file = home.join(".cursor/mcp.json");
    let foreign = r#"{"mcpServers":{"dingdong":{"command":"unrelated"}}}"#;
    fs::write(&file, foreign)?;
    assert!(
        catalog
            .plan(
                "cursor",
                Operation::Remove,
                &exe,
                &profile,
                &mut Plan::default()
            )
            .is_err()
    );
    fs::write(&file, "{}")?;
    let mut plan = Plan::default();
    catalog.plan("cursor", Operation::Install, &exe, &profile, &mut plan)?;
    fs::write(&file, foreign)?;
    assert!(persist::apply(&plan, &profile, false).is_err());
    assert_eq!(fs::read_to_string(&file)?, foreign);
    assert!(!home.join(".cursor/hooks.json").exists());
    Ok(())
}
#[test]
fn codex_toml_preserves_foreign_hooks_and_recognizes_old_mcp_executable() -> Result<()> {
    let exe = "C:/DingDong/DingDong.exe";
    let profile = "C:/temporary";
    let old = r#"# keep
[mcp_servers.dingdong]
command="C:/older/dingdong_mcp.exe"
args=[]
enabled=true
[[hooks.Stop]]
[[hooks.Stop.hooks]]
type="command"
command="another-tool"
"#;
    let m = edits::mcp(old, "codex-toml", exe, profile, false)?;
    let events = json!({"sessionStart":"SessionStart","stop":"Stop"});
    let desired = hooks::desired("codex-hooks", &events, exe, profile, "Codex")?;
    let with = hooks::edit_toml(&m, &desired, exe)?;
    assert!(
        with.contains("another-tool")
            && with.contains("--acknowledge-session-start")
            && with.contains("# keep")
            && with.contains("enabled=true")
    );
    assert_eq!(hooks::edit_toml(&with, &desired, exe)?, with);
    let after = hooks::edit_toml(&with, &BTreeMap::new(), exe)?;
    assert!(after.contains("another-tool") && !after.contains("--notify-stop"));
    Ok(())
}
#[test]
fn instructions_preserve_existing_line_endings_across_repeated_installation() -> Result<()> {
    for start in ["", "Original\r\n", "Original\n"] {
        let first = edits::instructions(start, false)?;
        assert!(!first.contains("\r\r"));
        assert_eq!(edits::instructions(&first, false)?, first);
    }
    Ok(())
}

#[test]
fn installs_only_supported_attention_hooks_alongside_completion() -> Result<()> {
    let targets: serde_json::Value =
        serde_json::from_str(include_str!("../../crates/agent-discovery/clients.json"))?;
    for (id, expected) in [
        ("claude-code", "Notification"),
        ("codex", "PermissionRequest"),
        ("cursor", "afterAgentResponse"),
    ] {
        let config = &targets[id]["hooks"];
        let plan = hooks::desired(
            config["format"].as_str().unwrap(),
            &config["events"],
            "C:/test/dingdong.exe",
            "C:/test/data",
            id,
        )?;
        assert!(plan.contains_key(expected));
        assert_eq!(plan.contains_key("Notification"), id == "claude-code");
        assert_eq!(plan.contains_key("PermissionRequest"), id != "cursor");
        let submit = if id == "cursor" {
            &plan["beforeSubmitPrompt"][0]
        } else {
            &plan["UserPromptSubmit"][0]["hooks"][0]
        };
        assert!(
            submit["command"]
                .as_str()
                .unwrap()
                .contains("--agent-progress")
        );
        assert!(!plan.contains_key("PostToolUse"));
        if id != "cursor" {
            assert!(plan.contains_key("Stop"));
            let handler = &plan[expected][0]["hooks"][0];
            assert_eq!(handler["timeout"], 3);
            assert!(
                handler["command"]
                    .as_str()
                    .unwrap()
                    .contains("--notify-stop")
            );
        }
        if id == "claude-code" {
            let pattern = regex::Regex::new(plan[expected][0]["matcher"].as_str().unwrap())?;
            for kind in [
                "elicitation_dialog",
                "elicitation_url_dialog",
                "agent_needs_input",
            ] {
                assert!(pattern.is_match(kind));
            }
            for kind in [
                "idle_prompt",
                "auth_success",
                "agent_completed",
                "permission_prompt",
            ] {
                assert!(!pattern.is_match(kind));
            }
        }
    }
    Ok(())
}

#[test]
fn hook_upgrade_scopes_changes_and_keeps_existing_trust_and_foreign_groups() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let exe = home.join("DingDong.exe");
    let profile = home.join("profile");
    fs::create_dir(&profile)?;
    fs::create_dir(home.join(".codex"))?;
    let config = home.join(".codex/config.toml");
    let other = home.join(".codex/hooks.json");
    let toml = r#"[mcp_servers.dingdong]
command = "unrelated"
[[hooks.Stop]]
[[hooks.Stop.hooks]]
type = "command"
command = "other-handler"
[[hooks.Stop.hooks]]
type = "command"
command = '"C:/old/dingdong_mcp.exe" --notify-stop --source "Codex"'
[hooks.state."sample/path"]
trusted_hash = "unchanged"
"#;
    fs::write(&config, toml)?;
    let foreign = r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"command":"foreign-prompt"}]}]}}"#;
    fs::write(&other, foreign)?;
    let plan = || {
        let mut cat = catalog(home);
        cat.targets.get_mut("codex").unwrap()["home"]["env"] = Value::Null;
        cat.hooks_only("codex", &exe, &profile)
    };
    let change = plan()?;
    assert_eq!(change.changed().count(), 1);
    let next = change.changed().next().unwrap().after.as_deref().unwrap();
    assert!(
        next.contains("other-handler")
            && next.contains("--agent-progress")
            && !next.contains("dingdong_mcp.exe")
    );
    assert!(
        next.contains("trusted_hash = \"unchanged\"") && next.contains("command = \"unrelated\"")
    );
    assert_eq!(fs::read_to_string(&config)?, toml);
    let backup = persist::apply(&change, &profile, false)?.unwrap();
    assert_eq!(fs::read_to_string(backup.join("config-0"))?, toml);
    assert_eq!(fs::read_to_string(&other)?, foreign);
    assert_eq!(plan()?.changed().count(), 0);
    assert!(!home.join(".codex/AGENTS.md").exists());
    assert!(catalog(home).hooks_only("cursor", &exe, &profile).is_err());
    Ok(())
}

#[test]
fn legacy_notification_matchers_and_mixed_cursor_handlers_survive_upgrade() -> Result<()> {
    let exe = "C:/new/DingDong.exe";
    let legacy = hooks::desired(
        "claude-hooks",
        &json!({"notification":"Notification","stop":"Stop"}),
        exe,
        "C:/data",
        "Claude Code",
    )?;
    let pattern = regex::Regex::new(legacy["Notification"][0]["matcher"].as_str().unwrap())?;
    assert!(pattern.is_match("permission_prompt"));
    assert!(!legacy.contains_key("PermissionRequest"));
    let old = r#"{"version":1,"hooks":{
        "beforeSubmitPrompt":[{"command":"external-check"}],
        "afterAgentResponse":[{"command":"\"C:/old/dingdong_mcp.exe\" --notify-stop --source Cursor"},{"command":"external-tool"}],
        "preCompact":[{"command":"other-check"}]
    }}"#;
    let desired = hooks::desired(
        "cursor-hooks",
        &json!({"userPromptSubmit":"beforeSubmitPrompt","agentResponse":"afterAgentResponse"}),
        exe,
        "C:/data",
        "Cursor",
    )?;
    let next = hooks::edit_json(old, &desired, exe, true)?;
    let updated: Value = serde_json::from_str(&next)?;
    assert_eq!(
        updated["hooks"]["beforeSubmitPrompt"][0]["command"],
        "external-check"
    );
    assert_eq!(
        updated["hooks"]["afterAgentResponse"][1]["command"],
        "external-tool"
    );
    assert_eq!(updated["hooks"]["preCompact"][0]["command"], "other-check");
    assert_eq!(next.matches("--notify-stop").count(), 1);
    assert_eq!(next.matches("--agent-progress").count(), 1);
    assert!(!next.contains("dingdong_mcp.exe"));
    assert_eq!(hooks::edit_json(&next, &desired, exe, true)?, next);
    Ok(())
}
