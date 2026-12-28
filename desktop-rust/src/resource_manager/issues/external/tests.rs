use super::super::{
    Issue,
    cleanup::{Choice, Conflict, remove_with},
    inspect::collect_with,
};
use crate::{
    agent_adapters::Repository,
    store::{self, Section, Store},
};
use anyhow::{Context, Result};
use rusqlite::params;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Fixture {
    _root: tempfile::TempDir,
    store: Store,
    repo: Repository,
}
impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("synthetic-home");
        fs::create_dir(&home)?;
        let store = Store::open(&root.path().join("profile"), false)?;
        let repo = Repository {
            profile: store.dir.clone(),
            home,
        };
        Ok(Self {
            _root: root,
            store,
            repo,
        })
    }
    fn file(&self, path: &str, bytes: &str) -> Result<PathBuf> {
        let path = self.repo.home.join(path);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, bytes)?;
        Ok(path)
    }
    fn resource(&self, id: &str, kind: &str, body: &str, metadata: Value) -> Result<()> {
        self.store.db.execute(
            "INSERT INTO items(section,id,kind,title,body,groups,source,updated)
             VALUES('library',?1,?2,?1,?3,'[]','fixture',1)",
            params![id, kind, body],
        )?;
        self.store.db.execute(
            "INSERT INTO item_meta(section,id,document) VALUES('library',?,?)",
            params![id, metadata.to_string()],
        )?;
        store::refresh_search(&self.store.db)
    }
    fn issues(&self) -> Result<Vec<Issue>> {
        collect_with(&self.store, &self.repo)
    }
    fn choice(&self, key: &str) -> Result<Choice> {
        self.issues()?
            .into_iter()
            .filter_map(|issue| issue.duplicate)
            .find(|c| c.name == key)
            .context("synthetic issue missing")
    }
    fn clean(&self, choice: &Choice) -> Result<Option<PathBuf>> {
        remove_with(&self.store, &self.repo, choice)
    }
}
const HTTP: &str = r#"{"url":"https://example.invalid/mcp?view=1","headers":{"Authorization":"library-only-secret"}}"#;
const CURSOR: &str = r#"{
    // keep this client preference and sibling entry
    "keep":{"setting":true},
    "mcpServers":{
        "Figma":{"httpUrl":"https://EXAMPLE.invalid/mcp/?view=1#fragment","headers":{"Authorization":"qa-only-secret"}},
        "Figma-2":{"serverUrl":"https://example.invalid/mcp?view=1"},
        "other":{"url":"https://example.invalid/mcp?view=2"},
        "dingdong-local-local":{"url":"https://example.invalid/mcp?view=1"}
    }
}"#;
fn http_fixture() -> Result<(Fixture, PathBuf)> {
    let f = Fixture::new()?;
    f.resource("local", "mcp", HTTP, json!({}))?;
    let path = f.file(".cursor/mcp.json", CURSOR)?;
    Ok((f, path))
}
#[test]
fn agent_choice_removes_exact_key_preserves_siblings_comments_and_backs_up_original_bytes()
-> Result<()> {
    let (f, path) = http_fixture()?;
    let raw = format!("\u{feff}{}\r\n", CURSOR.replace('\n', "\r\n"));
    fs::write(&path, &raw)?;
    let issues = f.issues()?;
    assert_eq!(issues.len(), 2);
    assert!(issues.iter().all(|i| !i.detail.contains("secret")
        && !i.detail.contains("https:")
        && !i.detail.contains("view=1")));
    let choice = f.choice("Figma")?;
    assert!(choice.backup && choice.remove_external);
    let backup = f.clean(&choice)?.unwrap();
    assert_eq!(fs::read(backup.join("agent-config.json"))?, raw.as_bytes());
    let how = fs::read_to_string(backup.join("restore.txt"))?;
    assert!(
        how.contains("mcpServers")
            && how.contains("\"Figma\"")
            && how.contains("mcp.json")
            && !how.contains("qa-only-secret")
    );
    let remaining = fs::read_to_string(&path)?;
    assert!(
        remaining.starts_with('\u{feff}')
            && remaining.contains("// keep this")
            && remaining.contains("Figma-2")
            && !remaining.contains("qa-only-secret")
    );
    let doc: Value = jsonc_parser::parse_to_serde_value(
        remaining.trim_start_matches('\u{feff}'),
        &Default::default(),
    )?;
    assert_eq!(doc["keep"]["setting"], true);
    assert_eq!(doc["mcpServers"].as_object().unwrap().len(), 3);
    assert_eq!(f.store.count(Section::Library)?, 1);
    assert!(f.clean(&choice).is_err());
    let mut last = f.choice("Figma-2")?;
    last.backup = false;
    assert!(f.clean(&last)?.is_none());
    assert_eq!(fs::read_dir(f.store.dir.join("issue-backups"))?.count(), 1);
    assert!(f.issues()?.is_empty());
    assert!(!path.parent().unwrap().join(".anchor").exists());
    Ok(())
}
#[test]
fn stale_endpoint_changed_credentials_disabled_resource_and_backup_failure_leave_both_copies()
-> Result<()> {
    let (f, path) = http_fixture()?;
    let choice = f.choice("Figma")?;
    for changed in [
        CURSOR.replace("?view=1#fragment", "?view=2"),
        CURSOR.replace("qa-only-secret", "new-secret"),
    ] {
        fs::write(&path, &changed)?;
        assert!(f.clean(&choice).is_err());
        assert_eq!(fs::read_to_string(&path)?, changed);
        assert!(!f.store.dir.join("issue-backups").exists());
    }
    fs::write(&path, CURSOR)?;
    f.store
        .db
        .execute("UPDATE items SET enabled=0 WHERE id='local'", [])?;
    assert!(f.clean(&choice).is_err());
    f.store
        .db
        .execute("UPDATE items SET enabled=1 WHERE id='local'", [])?;
    fs::write(f.store.dir.join("issue-backups"), "blocked")?;
    assert!(f.clean(&choice).is_err());
    let mut local = choice.clone();
    local.remove_external = false;
    assert!(f.clean(&local).is_err());
    assert_eq!(f.store.count(Section::Library)?, 1);
    assert_eq!(fs::read_to_string(&path)?, CURSOR);
    Ok(())
}
#[test]
fn dingdong_choice_backs_up_only_local_mcp_and_never_changes_agent_config() -> Result<()> {
    let (f, path) = http_fixture()?;
    let mut choice = f.choice("Figma")?;
    choice.remove_external = false;
    let backup = f.clean(&choice)?.unwrap();
    let raw = fs::read_to_string(backup.join("resource.json"))?;
    let doc: Value = serde_json::from_str(&raw)?;
    assert_eq!(doc["id"], "local");
    assert_eq!(doc["content"], HTTP);
    assert!(backup.join("restore-bundle.json").is_file());
    assert!(!backup.join("agent-config.json").exists());
    assert_eq!(fs::read_to_string(&path)?, CURSOR);
    assert_eq!(f.store.count(Section::Library)?, 0);
    Ok(())
}
fn skill_body(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: fixture\n---\n{body}")
}

#[test]
fn project_global_and_enabled_plugin_skills_are_independent_foreign_files() -> Result<()> {
    let f = Fixture::new()?;
    let project = f.repo.home.join("project");
    let raw = skill_body("shared", "local");
    f.resource(
        "project-skill",
        "skill",
        &raw,
        json!({"skillProjectPaths":[project]}),
    )?;
    f.resource(
        "global-skill",
        "skill",
        &skill_body("global", "local"),
        json!({}),
    )?;
    let global = f.file(".cursor/skills/global/SKILL.md", "global-owner")?;
    f.file(".cursor/skills/shared/SKILL.md", "wrong-scope")?;
    let scoped = f.file("project/.cursor/skills/shared/SKILL.md", "project-owner")?;
    let plugin = f.file(
        "packages/approved/skills/tool-folder/SKILL.md",
        &skill_body("shared", "plugin-owned"),
    )?;
    f.file(
        "packages/disabled/skills/tool-folder/SKILL.md",
        &skill_body("shared", "disabled-plugin"),
    )?;
    f.file("packages/approved/skills/broken/SKILL.md", "bad")?;
    f.file(
        ".claude/settings.json",
        r#"{"enabledPlugins":{"helper@qa":true,"disabled@qa":false,"missing@qa":true}}"#,
    )?;
    f.file(
        ".claude/plugins/installed_plugins.json",
        &json!({"plugins":{
            "helper@qa":[{"installPath":f.repo.home.join("packages/approved")}],
            "disabled@qa":[{"installPath":f.repo.home.join("packages/disabled")}],
        }})
        .to_string(),
    )?;
    let issues = f.issues()?;
    assert_eq!(issues.len(), 3);
    let plugin_choice = issues
        .into_iter()
        .filter_map(|i| i.duplicate)
        .find(|c| matches!(&c.conflict,Conflict::Skill{plugin:Some(p),..} if p=="helper@qa"))
        .unwrap();
    assert!(plugin_choice.backup && !plugin_choice.remove_external);
    f.file(".claude/settings.json", r#"{"enabledPlugins":{}}"#)?;
    assert!(f.clean(&plugin_choice).is_err());
    f.file(
        ".claude/settings.json",
        r#"{"enabledPlugins":{"helper@qa":true}}"#,
    )?;
    let backup = f.clean(&plugin_choice)?.unwrap();
    assert!(backup.join("restore-bundle.json").is_file());
    assert_eq!(
        fs::read_to_string(plugin)?,
        skill_body("shared", "plugin-owned")
    );
    assert_eq!(fs::read_to_string(scoped)?, "project-owner");
    assert_eq!(fs::read_to_string(global)?, "global-owner");
    assert_eq!(f.issues()?.len(), 1);
    Ok(())
}
#[test]
fn external_commands_use_exact_arguments_and_shared_files_require_every_reader_in_scope()
-> Result<()> {
    let f = Fixture::new()?;
    f.resource(
        "echo",
        "mcp",
        r#"{"command":"qa-echo","args":["hello","two words"]}"#,
        json!({"triggerGroupIds":["limited"]}),
    )?;
    f.store.db.execute(
        "INSERT INTO trigger_groups VALUES('limited','test',?)",
        [json!([
            {"field":"source","operator":"contains","value":"OpenCode"},
            {"field":"source","operator":"equals","value":"Unmatched Client"}
        ])
        .to_string()],
    )?;
    let raw = r#"{"mcp":{"same":{"command":["qa-echo","hello","two words"]},"different":{"command":"qa-echo","args":["hello two","words"]}}}"#;
    let path = f.file(".config/opencode/opencode.json", raw)?;
    let mut initial = f.choice("same")?;
    let custom = f.store.dir.join("Agent Adapters");
    fs::create_dir_all(&custom)?;
    fs::write(
        custom.join("other.yaml"),
        "schemaVersion: 1\nid: other\ndisplayName: Future Client\ndetect:\n  directory: ~/.uninstalled\nmcp:\n  file: ~/.config/opencode/opencode.json\n  format: opencode-json\n",
    )?;
    let issues = f.issues()?;
    assert_eq!(issues.len(), 1);
    assert!(issues[0].duplicate.is_none() && issues[0].kind.contains("共享"));
    assert!(f.clean(&initial).is_err());
    f.store.db.execute(
        "UPDATE trigger_groups SET rules=?",
        [json!([{"field":"projectPath","operator":"equals","value":"fixture"}]).to_string()],
    )?;
    initial = f.choice("same")?;
    initial.backup = false;
    assert!(f.clean(&initial)?.is_none());
    assert_eq!(
        super::config::json(&path).unwrap()["mcp"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}
#[test]
#[cfg(windows)]
fn legacy_receipt_and_actual_native_delivery_digest_distinguish_owned_and_foreign_skill()
-> Result<()> {
    use crate::{
        skill_packages::DeliveryMode,
        skill_store::{self, Binding, SkillRecord, WriteAction},
    };
    let f = Fixture::new()?;
    let source = f.file("sources/owned/SKILL.md", &skill_body("owned", "original"))?;
    let root = f.repo.home.join(".cursor/skills");
    fs::create_dir_all(&root)?;
    let mut record = SkillRecord::draft(&f.store, None, source.parent().unwrap())?;
    record.bindings.push(Binding {
        agent: "Cursor".into(),
        mode: DeliveryMode::NativeGlobal,
        project: None,
        folder: Some(root.clone()),
    });
    let delivered = skill_store::save(&f.store, &mut record, WriteAction::Deliver)?;
    assert_eq!(
        delivered[0].status,
        crate::skill_packages::DeliveryStatus::Installed
    );
    assert!(f.issues()?.is_empty());
    let target = root.join("owned");
    fs::write(
        target.join("SKILL.md"),
        skill_body("owned", "edited externally"),
    )?;
    assert_eq!(f.issues()?.len(), 1);
    let receipt = target.join(".dingdong-skill-deployment.json");
    let mut ownership = json!({
        "schemaVersion":1, "managedBy":"DingDong", "resourceId":"wrong",
        "deploymentKey":"d", "destinationKey":"t", "contentDigest":"a"
    });
    fs::write(&receipt, ownership.to_string())?;
    assert_eq!(f.issues()?.len(), 1);
    ownership["resourceId"] = json!(record.id);
    fs::write(&receipt, ownership.to_string())?;
    assert!(f.issues()?.is_empty());
    fs::remove_file(receipt)?;
    fs::write(target.join(".dingdong-managed"), "")?;
    assert!(f.issues()?.is_empty());
    Ok(())
}
#[test]
fn repeated_table_keys_and_linked_configs_have_no_cleanup_action() -> Result<()> {
    let (f, path) = http_fixture()?;
    let choice = f.choice("Figma")?;
    for duplicate in [
        CURSOR.replace("\"Figma-2\"", "\"Figma\""),
        CURSOR.replace(
            "\"setting\":true",
            r#""nested":[{"setting":true,"setting":false}]"#,
        ),
    ] {
        fs::write(&path, &duplicate)?;
        assert!(f.issues()?.iter().all(|i| i.duplicate.is_none()));
        assert!(f.clean(&choice).is_err());
        assert_eq!(fs::read_to_string(&path)?, duplicate);
    }
    fs::write(&path, CURSOR)?;
    let linked = f.repo.home.join("untouched.json");
    fs::hard_link(&path, &linked)?;
    assert!(f.clean(&choice).is_err());
    assert_eq!(fs::read_to_string(linked)?, CURSOR);
    Ok(())
}
#[test]
fn malformed_library_package_id_cannot_trigger_cleanup_or_backup() -> Result<()> {
    let f = Fixture::new()?;
    let raw = skill_body("same", "owned externally");
    f.resource("../outside", "skill", &raw, json!({}))?;
    let outside = f.file(".cursor/skills/same/SKILL.md", &raw)?;
    let choice = f.choice("same")?;
    assert!(f.clean(&choice).is_err());
    assert_eq!(fs::read_to_string(outside)?, raw);
    assert_eq!(f.store.count(Section::Library)?, 1);
    assert!(!f.store.dir.join("issue-backups").exists());
    Ok(())
}
#[test]
fn adapter_change_invalidates_selection_without_hiding_local_library_problems() -> Result<()> {
    let (f, path) = http_fixture()?;
    let choice = f.choice("Figma")?;
    let defs = f.store.dir.join("Agent Adapters");
    fs::create_dir(&defs)?;
    let adapter = defs.join("cursor.yaml");
    let builtin = include_str!("../../../../assets/agent-adapters/cursor.yaml");
    fs::write(
        &adapter,
        builtin.replace("~/.cursor/mcp.json", "~/.cursor/moved.json"),
    )?;
    assert!(f.issues()?.is_empty());
    assert!(f.clean(&choice).is_err());
    assert_eq!(fs::read_to_string(&path)?, CURSOR);
    f.resource("bad-skill", "skill", "no front matter", json!({}))?;
    fs::write(adapter, "malformed: [")?;
    let found = f.issues()?;
    assert!(
        found
            .iter()
            .any(|i| i.title == "bad-skill" && i.kind == "Skill 格式无效")
    );
    assert!(
        found
            .iter()
            .any(|i| i.id.is_empty() && i.kind == "无法检查 Agent 配置")
    );
    assert!(found.iter().all(|i| i.duplicate.is_none()));
    assert!(!f.store.dir.join("issue-backups").exists());
    Ok(())
}
