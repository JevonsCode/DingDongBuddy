use super::*;
use anyhow::Context;
use repository::{Entry, normalized};
use std::{
    fs,
    sync::{Arc, Barrier},
    thread,
};

fn repo() -> Result<(tempfile::TempDir, Repository)> {
    let tmp = tempfile::tempdir()?;
    let repo = Repository {
        profile: tmp.path().join("profile"),
        home: tmp.path().join("home"),
    };
    fs::create_dir(&repo.profile)?;
    fs::create_dir(&repo.home)?;
    Ok((tmp, repo))
}
fn get(repo: &Repository, id: &str) -> Result<Entry> {
    repo.entries(false)?
        .into_iter()
        .find(|v| v.id == id)
        .context("missing test adapter")
}
fn yaml(id: &str, name: &str) -> String {
    format!("schemaVersion: 1\nid: {id}\ndisplayName: {name}\ndetect:\n  directory: ~/.fixture\n")
}
#[test]
fn twelve_flutter_definitions_and_custom_detection_use_the_selected_paths() -> Result<()> {
    let (_tmp, repo) = repo()?;
    assert_eq!(repo.effective()?.len(), 12);
    assert!(!repo.profile.join(HISTORY).exists());
    let codex = get(&repo, "codex")?.adapter.unwrap();
    assert_eq!(codex.skills.as_ref().unwrap().project, ".agents/skills");
    assert_eq!(codex.mcp.unwrap().format, "codex-toml");
    assert!(codex.prompt.unwrap().include_bridge_routing_instructions);
    fs::create_dir(repo.home.join(".fixture"))?;
    let override_ = get(&repo, "cursor")?;
    repo.save(Some(&override_), &yaml("cursor", "Overridden Cursor"))?;
    repo.save(None, &yaml("local-agent", "Synthetic Custom"))?;
    let mut native = vec![
        agent_discovery::Client {
            id: "cursor".into(),
            name: "Cursor".into(),
            supported: true,
            evidence: vec!["stale command".into()],
            manual_env: None,
        },
        agent_discovery::Client {
            id: "qwen-code".into(),
            name: "Qwen".into(),
            supported: true,
            evidence: vec!["Qwen sample".into()],
            manual_env: None,
        },
    ];
    native = compose(&repo, native)?;
    assert!(native.iter().any(|r| r.id == "local-agent"
        && r.name == "Synthetic Custom"
        && r.evidence == ["~/.fixture"]));
    assert!(native.iter().any(|r| r.id == "cursor"
        && r.name == "Overridden Cursor"
        && r.evidence == ["~/.fixture"]));
    assert!(
        native
            .iter()
            .any(|r| r.id == "qwen-code" && r.evidence == ["Qwen sample"])
    );
    assert_eq!(native.iter().filter(|r| r.id == "gemini-cli").count(), 1);
    Ok(())
}
#[test]
fn panel_quarantines_invalid_overrides_without_falling_back_to_native_entries() -> Result<()> {
    let (_tmp, repo) = repo()?;
    let dir = repo.profile.join(DIRECTORY);
    fs::create_dir(&dir)?;
    fs::create_dir(repo.home.join(".fixture"))?;
    fs::write(dir.join("gemini.yaml"), "detect: [")?;
    fs::write(dir.join("first.yaml"), yaml("cursor", "One"))?;
    fs::write(dir.join("second.yaml"), yaml("cursor", "Two"))?;
    fs::write(dir.join("mixed.yaml"), yaml("valid-local", "Valid"))?;
    let native = ["gemini-cli", "cursor", "other"]
        .map(|id| agent_discovery::Client {
            id: id.into(),
            name: id.into(),
            supported: true,
            evidence: vec!["native".into()],
            manual_env: None,
        })
        .to_vec();
    assert!(compose(&repo, native.clone()).is_err());
    let clients = panel_clients(&repo, native)?;
    assert!(
        !clients
            .iter()
            .any(|c| matches!(c.id.as_str(), "gemini-cli" | "cursor"))
    );
    assert!(
        clients
            .iter()
            .any(|c| c.id == "other" && c.evidence == ["native"])
    );
    assert!(
        clients
            .iter()
            .any(|c| c.id == "valid-local" && c.evidence == ["~/.fixture"])
    );
    assert!(!repo.profile.join(HISTORY).exists());
    Ok(())
}
#[test]
fn invalid_or_duplicate_files_are_repairable_and_never_become_a_discovery_rule() -> Result<()> {
    let (_tmp, repo) = repo()?;
    let dir = repo.profile.join(DIRECTORY);
    fs::create_dir(&dir)?;
    fs::write(dir.join("renamed.yml"), yaml("local-agent", "First"))?;
    fs::write(dir.join("second.yaml"), yaml("local-agent", "Other"))?;
    fs::write(dir.join(".damaged.yaml"), "detect: [")?;
    let entries = repo.entries(true)?;
    assert_eq!(
        entries
            .iter()
            .filter(|v| v.id == "local-agent" && v.error.is_some())
            .count(),
        2
    );
    assert!(get(&repo, ".damaged")?.error.is_some());
    assert!(repo.effective().is_err());
    assert!(compose(&repo, vec![]).is_err());
    fs::remove_file(dir.join("second.yaml"))?;
    fs::remove_file(dir.join(".damaged.yaml"))?;
    let entry = get(&repo, "local-agent")?;
    repo.save(Some(&entry), &yaml("local-agent", "Saved"))?;
    assert!(dir.join("renamed.yml").is_file() && !dir.join("local-agent.yaml").exists());
    assert!(repo.save(Some(&entry), &yaml("renamed", "Other")).is_err());
    Ok(())
}
#[test]
fn checked_yaml_rejects_absolute_escapes_empty_objects_unknown_fields_and_invalid_ids() -> Result<()>
{
    let (_tmp, repo) = repo()?;
    for raw in [
        yaml("no--double", "N"),
        yaml("Upper", "N"),
        yaml("123", "N"),
        yaml("test", "123"),
        yaml(&"x".repeat(65), "N"),
        yaml("test", "N") + "mcp: null\n",
        yaml("test", "N") + "skills: {global: '~/ok', project: '../escape'}\n",
        yaml("test", "N") + "prompt: {file: '../outside'}\n",
        yaml("test", "N") + "commands: ['unrecognized']\n",
        yaml("test", "N") + "mcp: {file: '~/safe', format: other}\n",
        yaml("test", "N").replace("~/.fixture", "~/../outside"),
    ] {
        assert!(AgentAdapter::parse(&raw, &repo.home).is_err(), "{raw}");
    }
    let approved = yaml("test", "N") + "prompt: {file: '~/safe.md'}\n";
    assert!(
        AgentAdapter::parse(&approved, &repo.home)?
            .prompt
            .unwrap()
            .include_bridge_routing_instructions
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&_tmp.path(), repo.home.join("outside"))?;
        assert!(model::user_path(&repo.home, "~/outside/missing").is_err());
    }
    Ok(())
}
#[test]
fn file_snapshots_protect_writers_and_exactly_three_revisions_support_restore() -> Result<()> {
    let (_tmp, repo) = repo()?;
    let builtin = get(&repo, "cursor")?;
    repo.save(Some(&builtin), &yaml("cursor", "One").replace('\n', "\r\n"))?;
    let one = get(&repo, "cursor")?;
    assert!(!one.document.contains('\r'));
    let first_history = repo.history("cursor")?;
    assert_eq!(first_history.len(), 2);
    assert_eq!(first_history[0].document, normalized(&builtin.document));
    let two = yaml("cursor", "External Two");
    let path = repo.profile.join(DIRECTORY).join("cursor.yaml");
    fs::write(&path, &two)?;
    assert!(repo.save(Some(&one), &yaml("cursor", "Stale")).is_err());
    assert!(repo.remove(&one, true).is_err());
    assert_eq!(fs::read_to_string(&path)?, two);
    repo.entries(true)?;
    let before = get(&repo, "cursor")?;
    let gate = Arc::new(Barrier::new(2));
    let workers = ["Three", "Four"].map(|name| {
        let repo = repo.clone();
        let row = before.clone();
        let gate = gate.clone();
        thread::spawn(move || {
            gate.wait();
            repo.save(Some(&row), &yaml("cursor", name))
        })
    });
    let writes = workers.map(|job| job.join().unwrap());
    assert_eq!(writes.iter().filter(|r| r.is_ok()).count(), 1, "{writes:?}");
    let changed = get(&repo, "cursor")?;
    assert_ne!(changed.document, two);
    assert_eq!(repo.history("cursor")?.len(), 3);
    repo.save(Some(&changed), &one.document)?;
    let restored = get(&repo, "cursor")?;
    assert_eq!(restored.document, one.document);
    repo.remove(&restored, true)?;
    assert!(!path.exists());
    assert_eq!(get(&repo, "cursor")?.document, builtin.document);
    let history = repo.history("cursor")?;
    assert_eq!(history.len(), 3);
    assert_eq!(history[2].document, normalized(&builtin.document));
    assert!(
        history
            .windows(2)
            .all(|p| p[0].recorded_at <= p[1].recorded_at)
    );
    Ok(())
}
#[test]
fn restore_checks_revision_identity_under_lock_before_writing() -> Result<()> {
    let (_tmp, repo) = repo()?;
    let id = "qa-local";
    let docs = ["First", "Second", "Current"].map(|name| yaml(id, name));
    repo.save(None, &docs[0])?;
    for text in &docs[1..] {
        repo.save(Some(&get(&repo, id)?), text)?;
    }
    let selected = get(&repo, id)?;
    let history_file = repo
        .profile
        .join(HISTORY)
        .join(repository::history_name(id));
    let original = repo.history(id)?;
    let expected = &original[1];
    let verify_no_write = |replacement: repository::Revision| -> Result<()> {
        let mut history = original.clone();
        history[1] = replacement;
        fs::write(&history_file, repository::encode(history.clone())?)?;
        assert!(repo.restore(&selected, expected).is_err());
        assert_eq!(repo.history(id)?, history);
        assert_eq!(get(&repo, id)?.document, docs[2]);
        Ok(())
    };
    verify_no_write(repository::Revision {
        document: yaml(id, "Replaced"),
        ..expected.clone()
    })?;
    verify_no_write(repository::Revision {
        recorded_at: expected.recorded_at + chrono::Duration::seconds(1),
        ..expected.clone()
    })?;
    // A retained revision is safe even when its position changes.
    fs::write(&history_file, repository::encode(original[1..].to_vec())?)?;
    repo.restore(&selected, expected)?;
    assert_eq!(get(&repo, id)?.document, docs[1]);
    assert_eq!(repo.history(id)?.len(), 3);
    assert!(repo.restore(&selected, &original[2]).is_err());
    assert_eq!(get(&repo, id)?.document, docs[1]);
    Ok(())
}
#[test]
fn diff_keeps_both_line_numbers_and_reconstructs_both_sources() {
    for (old, new) in [
        ("a\nb\na\nc", "a\nc\nb\nc"),
        ("", "just"),
        ("a\nb", ""),
        ("repeat\nrepeat", "repeat\nmiddle\nrepeat"),
    ] {
        let lines = diff::lines(old, new);
        let before = lines
            .iter()
            .filter(|v| v.before.is_some())
            .collect::<Vec<_>>();
        let after = lines
            .iter()
            .filter(|v| v.after.is_some())
            .collect::<Vec<_>>();
        assert_eq!(
            before.iter().map(|v| v.text).collect::<Vec<_>>(),
            old.lines().collect::<Vec<_>>()
        );
        assert_eq!(
            after.iter().map(|v| v.text).collect::<Vec<_>>(),
            new.lines().collect::<Vec<_>>()
        );
        assert!(
            before
                .iter()
                .enumerate()
                .all(|(i, v)| v.before == Some(i + 1))
        );
        assert!(
            after
                .iter()
                .enumerate()
                .all(|(i, v)| v.after == Some(i + 1))
        );
    }
}
#[test]
fn public_legacy_import_preserves_flutter_history_local_edits_source_and_user_deletions()
-> Result<()> {
    let (tmp, repo) = repo()?;
    let legacy = tmp.path().join("Flutter");
    fs::create_dir_all(legacy.join(DIRECTORY))?;
    fs::create_dir_all(legacy.join(HISTORY))?;
    let old = yaml("local-agent", "Old").replace('\n', "\r\n");
    let source = legacy.join(DIRECTORY).join("named by user.yml");
    fs::write(&source, &old)?;
    let previous = yaml("local-agent", "Before");
    let raw=serde_json::json!({"schemaVersion":1,"revisions":[{"recordedAt":"2022-04-05T12:30:00.123Z","document":previous},{"recordedAt":"2022-05-01T10:10:00Z","document":normalized(&old)}]}).to_string();
    let history_file = repository::history_name("local-agent");
    fs::write(legacy.join(HISTORY).join(&history_file), &raw)?;
    let mtime = source.metadata()?.modified()?;
    let mut store = crate::store::Store::open(&repo.profile, false)?;
    assert_eq!(crate::legacy::import(&mut store, &legacy)?.adapter_files, 2);
    assert_eq!(
        fs::read_to_string(repo.profile.join(DIRECTORY).join("named by user.yml"))?,
        old
    );
    assert_eq!(
        fs::read_to_string(repo.profile.join(HISTORY).join(history_file))?,
        raw
    );
    let row = get(&repo, "local-agent")?;
    repo.save(Some(&row), &yaml("local-agent", "New local"))?;
    assert_eq!(crate::legacy::import(&mut store, &legacy)?.adapter_files, 0);
    assert_eq!(get(&repo, "local-agent")?.name, "New local");
    repo.remove(&get(&repo, "local-agent")?, false)?;
    assert_eq!(crate::legacy::import(&mut store, &legacy)?.adapter_files, 0);
    assert!(get(&repo, "local-agent").is_err());
    assert_eq!(fs::read_to_string(&source)?, old);
    assert_eq!(source.metadata()?.modified()?, mtime);
    Ok(())
}

#[test]
fn failed_legacy_batch_rolls_back_new_files_and_import_claims() -> Result<()> {
    let (tmp, repo) = repo()?;
    let old = tmp.path().join("old");
    let history = old.join(HISTORY);
    fs::create_dir_all(&history)?;
    let first = repository::history_name("a");
    fs::write(
        history.join(&first),
        r#"{"schemaVersion":1,"revisions":[]}"#,
    )?;
    fs::write(history.join("zzz.json"), "damaged test fixture")?;
    let mut store = crate::store::Store::open(&repo.profile, false)?;
    assert!(crate::legacy::import(&mut store, &old).is_err());
    assert!(!repo.profile.join(HISTORY).join(first).exists());
    assert_eq!(
        store.db.query_row(
            "SELECT COUNT(*) FROM imported WHERE section='agent-adapter'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn user_path_rejects_a_real_junction_leading_outside_the_test_home() -> Result<()> {
    let (tmp, repo) = repo()?;
    fs::create_dir(tmp.path().join("outside"))?;
    let result = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", "home\\junction", "outside"])
        .current_dir(tmp.path())
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(model::user_path(&repo.home, "~/junction/new/mcp.json").is_err());
    Ok(())
}
