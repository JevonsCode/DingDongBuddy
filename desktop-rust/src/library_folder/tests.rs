use super::*;
use std::fs;

fn setup() -> Result<(tempfile::TempDir, Store, Config)> {
    let tmp = tempfile::tempdir()?;
    let store = Store::open(&tmp.path().join("profile"), false)?;
    let config = Config {
        root: tmp.path().join("ai"),
        auto: false,
    };
    fs::create_dir(&config.root)?;
    config.save(&store)?;
    persist::initialize(&store, &config)?;
    Ok((tmp, store, config))
}
fn rows(store: &Store, config: &Config) -> Result<Vec<Row>> {
    Ok(review(store, config.clone())?.rows)
}
fn local(store: &Store, id: &str, body: &str, enabled: bool) -> Result<()> {
    let mut doc = document::get(&store.db, id)?.unwrap();
    doc["content"] = json!(body);
    doc["enabled"] = json!(enabled);
    document::replace_resource(&store.db, &doc)
}

#[test]
fn packages_prompts_and_multi_server_tools_preserve_identity_and_attachments() -> Result<()> {
    let (_tmp, store, config) = setup()?;
    let root = &config.root;
    fs::create_dir_all(root.join("skills/review/references"))?;
    fs::write(
        root.join("skills/review/SKILL.md"),
        "---\nname: review\ndescription: read carefully\n---\n# Review",
    )?;
    let extra = root.join("skills/review/references/rules.txt");
    fs::write(&extra, "rules v1")?;
    fs::create_dir_all(root.join("prompts/工作"))?;
    fs::write(root.join("prompts/工作/整理.md"), "请整理下面的笔记。")?;
    fs::write(
        root.join("tools/config.json"),
        r#"{"mcpServers":{"alpha":{"command":"never-run-this"},"beta":{"url":"https://example.invalid/api"}}}"#,
    )?;
    fs::write(root.join("unrelated.md"), "private")?;
    let first = rows(&store, &config)?;
    assert_eq!(first.len(), 4);
    for row in &first {
        assert!(row.automatic());
        persist::pull(&store, &config, row, true)?;
    }
    let baseline = rows(&store, &config)?;
    assert!(
        baseline
            .iter()
            .all(|r| r.state == State::Same && !r.enabled)
    );
    assert!(persist::pull(&store, &config, &first[0], true).is_err());
    let skill = baseline.iter().find(|r| r.kind == Kind::Skill).unwrap();
    assert_eq!(skill.files, 2);
    fs::write(&extra, "rules v2")?;
    let delta = rows(&store, &config)?;
    assert_eq!(delta[0].state, State::Changed);
    persist::pull(&store, &config, &delta[0], true)?;
    let record = skill_store::load(&store, &skill.id)?.unwrap();
    assert_eq!(record.history.revision_digests().len(), 2);
    let mut bytes = vec![];
    record
        .history
        .current()
        .copy_file("references/rules.txt", &mut bytes)?;
    assert_eq!(&bytes, b"rules v2");
    assert_eq!(rows(&store, &config)?.len(), 4);
    Ok(())
}

#[test]
fn library_toggle_pauses_watch_and_stale_actions_without_forgetting_folder() -> Result<()> {
    let (_tmp, store, mut config) = setup()?;
    config.auto = true;
    config.save(&store)?;
    fs::write(config.root.join("prompts/notes.md"), "preserved")?;
    let pending = rows(&store, &config)?;
    Modules {
        library: false,
        ..Modules::default()
    }
    .save(&store)?;
    assert!(!automatic(&store.dir)?);
    assert!(review(&store, config.clone()).is_err());
    assert!(persist::pull(&store, &config, &pending[0], true).is_err());
    assert!(persist::initialize(&store, &config).is_err());
    assert!(Config::default().save(&store).is_err());
    assert!(Config::load(&store)? == config);

    Modules {
        notifications: false,
        clipboard: false,
        library: true,
    }
    .save(&store)?;
    assert!(automatic(&store.dir)?);
    assert!(!automatic(&store.dir)?);
    assert_eq!(rows(&store, &config)?[0].state, State::Same);
    Ok(())
}

#[test]
fn simultaneous_changes_and_removals_are_never_automatic() -> Result<()> {
    let (_tmp, store, mut config) = setup()?;
    let file = config.root.join("prompts/notes.md");
    fs::write(&file, "start")?;
    assert!(!automatic(&store.dir)?);
    config.auto = true;
    config.save(&store)?;
    assert!(automatic(&store.dir)?);
    let id = rows(&store, &config)?[0].id.clone();
    local(&store, &id, "edited", false)?;
    let edited = &rows(&store, &config)?[0];
    assert_eq!(edited.state, State::LocalEdit);
    fs::write(&file, "different")?;
    assert!(persist::publish(&store, &config, edited).is_err());
    assert!(!automatic(&store.dir)?);
    let conflict = &rows(&store, &config)?[0];
    assert_eq!(conflict.state, State::Conflict);
    persist::pull(&store, &config, conflict, true)?;
    assert_eq!(store.prompt_version(&id, 2)?.body, "edited");
    local(&store, &id, "different", true)?;
    fs::write(&file, "change")?;
    assert!(!automatic(&store.dir)?);
    let changed = &rows(&store, &config)?[0];
    assert!(!changed.automatic());
    persist::pull(&store, &config, changed, true)?;
    assert!(rows(&store, &config)?[0].enabled);
    fs::remove_file(&file)?;
    assert_eq!(rows(&store, &config)?[0].state, State::Missing);
    assert_eq!(document::get(&store.db, &id)?.unwrap()["content"], "change");
    fs::write(&file, "change")?;
    store.remove(crate::store::Section::Library, &id)?;
    assert!(!automatic(&store.dir)?);
    assert_eq!(rows(&store, &config)?[0].state, State::Removed);
    Config::default().save(&store)?;
    assert_eq!(fs::read_to_string(file)?, "change");
    Ok(())
}

#[test]
fn deleting_a_linked_resource_leaves_an_explicit_disabled_reimport() -> Result<()> {
    use crate::resource_manager::Removal;
    let (_tmp, store, mut config) = setup()?;
    let source = config.root.join("prompts/brief.md");
    let bytes = "Meeting notes\r\nKeep source bytes.\r\n";
    fs::write(&source, bytes)?;
    config.auto = true;
    config.save(&store)?;
    assert!(automatic(&store.dir)?);
    let item = rows(&store, &config)?.remove(0);
    let previous = LinkedSource::find(&store, &item.id)?.unwrap();
    let review_delete = Removal::review(&store, vec![item.id.clone()])?;
    assert!(review_delete.effects().is_some());
    review_delete.verify(&store)?;
    crate::bridge::library_api::remove_editor_resource(&store, &item.id)?;
    assert!(review_delete.verify(&store).is_err());
    assert!(!automatic(&store.dir)?);
    let removed = rows(&store, &config)?.remove(0);
    assert_eq!(removed.state, State::Removed);
    assert!(!removed.automatic());
    assert!(persist::pull(&store, &config, &removed, false).is_err());
    persist::pull(&store, &config, &removed, true)?;
    let plan = review(&store, config)?;
    let [fresh] = plan.rows.as_slice() else {
        panic!("expected a single relinked resource")
    };
    assert_ne!(item.id, fresh.id);
    assert_eq!(fresh.state, State::Same);
    assert!(!fresh.enabled);
    assert!(previous.resolve(&plan).is_none());
    assert_eq!(
        LinkedSource::find(&store, &fresh.id)?
            .unwrap()
            .resolve(&plan),
        Some(fresh)
    );
    assert_eq!(fs::read(&source)?, bytes.as_bytes());
    Ok(())
}

#[test]
fn malicious_paths_stale_previews_and_invalid_files_do_not_change_the_library() -> Result<()> {
    let (tmp, store, config) = setup()?;
    assert!(scan::check_root(&store, tmp.path()).is_err());
    let file = config.root.join("prompts/sample.txt");
    fs::write(&file, "before")?;
    fs::write(
        config.root.join("tools/broken.json"),
        "not a valid json secret value",
    )?;
    let result = rows(&store, &config)?;
    assert_eq!(result[0].state, State::Invalid);
    assert!(!result[0].detail.contains("secret value"));
    fs::write(&file, "after")?;
    assert!(persist::pull(&store, &config, &result[1], true).is_err());
    assert_eq!(store.count(crate::store::Section::Library)?, 0);
    fs::hard_link(&file, config.root.join("prompts/link.md"))?;
    assert!(
        rows(&store, &config)?
            .iter()
            .all(|r| r.state == State::Invalid)
    );
    Ok(())
}

#[test]
fn exporting_local_items_creates_independent_files_and_follows_later_edits() -> Result<()> {
    let (_tmp, store, config) = setup()?;
    let now = chrono::Utc::now().to_rfc3339();
    for (key, title, body) in [
        (
            "skill",
            "笔记",
            "---\nname: notes\ndescription: read notes\n---\n# Hello",
        ),
        ("prompt", "写作", "我的文稿"),
        (
            "mcp",
            "工具",
            r#"{"mcpServers":{"notes":{"command":"test-only"}}}"#,
        ),
    ] {
        document::insert_resource(
            &store.db,
            &json!({"id":key,"type":key,"title":title,"updatedAt":now,"content":body,"enabled":false}),
        )?;
    }
    for item in &review(&store, config.clone())?.library {
        persist::publish(&store, &config, item)?;
        assert!(persist::publish(&store, &config, item).is_err());
    }
    let all = rows(&store, &config)?;
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|v| v.state == State::Same), "{all:?}");
    let prompt = config.root.join("prompts/写作.md");
    assert_eq!(fs::read_to_string(&prompt)?, "我的文稿");
    local(&store, "prompt", "本地变更", false)?;
    let edited = &rows(&store, &config)?[0];
    assert_eq!(edited.state, State::LocalEdit);
    persist::publish(&store, &config, edited)?;
    assert_eq!(fs::read_to_string(&prompt)?, "本地变更");
    local(&store, "prompt", "同时编辑", false)?;
    fs::write(&prompt, "文件夹变更")?;
    persist::keep_both(&store, &config, &rows(&store, &config)?[0])?;
    let plan = review(&store, config.clone())?;
    assert_eq!(plan.library.len(), 1);
    assert_eq!(plan.library[0].id, "prompt");
    assert_eq!(
        document::get(&store.db, "prompt")?.unwrap()["content"],
        "同时编辑"
    );
    assert!(
        plan.rows
            .iter()
            .all(|r| r.state == State::Same && !r.enabled)
    );
    Ok(())
}

#[test]
fn source_lookup_follows_the_exact_member_and_never_a_reassigned_link() -> Result<()> {
    let (_tmp, store, config) = setup()?;
    let file = config.root.join("tools/shared.json");
    let all = json!({"mcpServers":{"Docs":{"command":"node"},"docs":{"command":"python"}}});
    fs::write(&file, all.to_string())?;
    for row in rows(&store, &config)? {
        persist::pull(&store, &config, &row, true)?;
    }
    let mut plan = review(&store, config.clone())?;
    let selected = plan.rows.iter().find(|r| r.key.member == "Docs").unwrap();
    let id = selected.id.clone();
    let source = LinkedSource::find(&store, &id)?.unwrap();
    assert!(source.description().ends_with("shared.json · Docs"));
    assert_eq!(source.resolve(&plan).unwrap().id, id);
    plan.config.root = config.root.join("other");
    assert!(source.resolve(&plan).is_none());
    plan.config.root = config.root.clone();
    plan.rows.iter_mut().find(|r| r.id == id).unwrap().id = "new owner".into();
    assert!(source.resolve(&plan).is_none());
    let mut other = source.clone();
    other.key.member = "docs".into();
    assert!(other.resolve(&review(&store, config)?).is_none());
    assert!(LinkedSource::find(&store, "not a resource")?.is_none());
    Ok(())
}

#[test]
fn a_reviewed_change_rechecks_scope_in_both_directions() -> Result<()> {
    let (_tmp, store, config) = setup()?;
    let file = config.root.join("prompts/shared.md");
    fs::write(&file, "first")?;
    persist::pull(&store, &config, &rows(&store, &config)?[0], true)?;
    let item = rows(&store, &config)?.remove(0);
    local(&store, &item.id, "first", true)?;
    let initial = store.local_scope(&item.id)?;
    let mut audience = initial.clone();
    audience.agents = vec!["codex".into(), "claude".into()];
    audience.projects = vec![config.name().to_owned()];
    store.save_local_scope(&item.id, &initial, &audience)?;
    let reviewed = || -> Result<Row> {
        let mut row = rows(&store, &config)?.remove(0);
        let doc = persist::local_document(&store.db, &row)?.unwrap();
        row.reviewed = Some(Box::new(ReviewedTarget::from_document(&doc)));
        Ok(row)
    };
    fs::write(&file, "second")?;
    let incoming = reviewed()?;
    store.save_local_scope(&item.id, &audience, &initial)?;
    assert!(persist::pull(&store, &config, &incoming, true).is_err());
    assert_eq!(
        document::get(&store.db, &item.id)?.unwrap()["content"],
        "first"
    );
    persist::pull(&store, &config, &reviewed()?, true)?;
    local(&store, &item.id, "third", true)?;
    let outgoing = reviewed()?;
    store.save_local_scope(&item.id, &initial, &audience)?;
    assert!(persist::publish(&store, &config, &outgoing).is_err());
    assert_eq!(fs::read_to_string(&file)?, "second");
    persist::publish(&store, &config, &reviewed()?)?;
    assert_eq!(fs::read_to_string(&file)?, "third");
    assert_eq!(store.local_scope(&item.id)?, audience);
    assert_eq!(rows(&store, &config)?.len(), 1);
    Ok(())
}

#[test]
fn changed_or_new_file_after_review_is_never_overwritten() -> Result<()> {
    let (_tmp, store, config) = setup()?;
    let file = config.root.join("prompts/shared.md");
    fs::write(&file, "first")?;
    persist::pull(&store, &config, &rows(&store, &config)?[0], true)?;
    let item = rows(&store, &config)?.remove(0);
    local(&store, &item.id, "local", false)?;
    let outgoing = rows(&store, &config)?.remove(0);
    fs::write(&file, "external")?;
    assert!(persist::publish(&store, &config, &outgoing).is_err());
    assert_eq!(fs::read_to_string(&file)?, "external");
    assert_eq!(rows(&store, &config)?[0].state, State::Conflict);
    document::insert_resource(
        &store.db,
        &json!({"id":"copy","type":"prompt","title":"unrelated","updatedAt":chrono::Utc::now().to_rfc3339(),"content":"never replace","enabled":false}),
    )?;
    let pending = review(&store, config.clone())?.library.remove(0);
    let new_file = config.root.join("prompts/unrelated.md");
    fs::write(&new_file, "created by another client")?;
    assert!(persist::publish(&store, &config, &pending).is_err());
    assert_eq!(fs::read_to_string(&new_file)?, "created by another client");
    Ok(())
}

#[test]
fn updating_a_single_tool_preserves_its_siblings_and_unrelated_settings() -> Result<()> {
    let (_tmp, store, config) = setup()?;
    let file = config.root.join("tools/config.json");
    let mut all =
        json!({"mcpServers":{"a":{"command":"first"},"b":{"command":"second"}},"other":true});
    fs::write(&file, all.to_string())?;
    let first = &rows(&store, &config)?[0];
    persist::pull(&store, &config, first, true)?;
    let imported = rows(&store, &config)?
        .into_iter()
        .find(|r| r.key.member == "a")
        .unwrap();
    local(
        &store,
        &imported.id,
        r#"{"mcpServers":{"a":{"command":"updated"}}}"#,
        false,
    )?;
    all["mcpServers"]["b"]["command"] = json!("also edited");
    fs::write(&file, all.to_string())?;
    let edit = rows(&store, &config)?
        .into_iter()
        .find(|r| r.key.member == "a")
        .unwrap();
    assert_eq!(edit.state, State::LocalEdit);
    persist::publish(&store, &config, &edit)?;
    all["mcpServers"]["a"]["command"] = json!("updated");
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(file)?)?, all);
    Ok(())
}

#[test]
fn exporting_to_a_missing_link_cannot_reassign_another_resource() -> Result<()> {
    let (_tmp, store, mut config) = setup()?;
    config.auto = true;
    config.save(&store)?;
    let file = config.root.join("prompts/notes.md");
    fs::write(&file, "original")?;
    assert!(automatic(&store.dir)?);
    let original = rows(&store, &config)?[0].id.clone();
    fs::remove_file(&file)?;
    fs::remove_dir(file.parent().unwrap())?;
    let title = if cfg!(windows) { "NOTES" } else { "notes" };
    document::insert_resource(
        &store.db,
        &json!({
            "id":"second", "type":"prompt", "title":title, "content":"different",
            "updatedAt":chrono::Utc::now().to_rfc3339(), "enabled":false
        }),
    )?;
    let other = &review(&store, config.clone())?.library[0];
    assert!(persist::publish(&store, &config, other).is_err());
    assert!(!file.parent().unwrap().exists());
    assert!(!automatic(&store.dir)?);
    assert_eq!(
        document::get(&store.db, &original)?.unwrap()["content"],
        "original"
    );
    assert_eq!(rows(&store, &config)?[0].state, State::Missing);
    Ok(())
}

#[test]
fn identical_independent_edits_become_the_new_common_version() -> Result<()> {
    let (_tmp, store, mut config) = setup()?;
    config.auto = true;
    config.save(&store)?;
    let file = config.root.join("prompts/notes.md");
    fs::write(&file, "A")?;
    assert!(automatic(&store.dir)?);
    let id = rows(&store, &config)?[0].id.clone();
    local(&store, &id, "B", false)?;
    fs::write(&file, "B")?;
    assert!(!automatic(&store.dir)?);
    local(&store, &id, "A", false)?;
    assert!(!automatic(&store.dir)?);
    assert_eq!(document::get(&store.db, &id)?.unwrap()["content"], "A");
    assert_eq!(rows(&store, &config)?[0].state, State::LocalEdit);
    fs::write(&file, "A")?;
    let reader = Store::reader(&store.dir)?;
    assert_eq!(rows(&reader, &config)?[0].state, State::Same);
    fs::write(&file, "C")?;
    assert_eq!(rows(&reader, &config)?[0].state, State::Changed);
    assert!(automatic(&store.dir)?);
    assert_eq!(document::get(&store.db, &id)?.unwrap()["content"], "C");
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_mixed_case_folders_and_case_only_renames_keep_the_link() -> Result<()> {
    let (_tmp, store, mut config) = setup()?;
    config.auto = true;
    config.save(&store)?;
    fs::remove_dir(config.root.join("prompts"))?;
    let dir = config.root.join("Prompts");
    fs::create_dir(&dir)?;
    document::insert_resource(
        &store.db,
        &json!({
            "id":"local", "type":"prompt", "title":"Notes", "content":"first",
            "updatedAt":chrono::Utc::now().to_rfc3339(), "enabled":false
        }),
    )?;
    let item = &review(&store, config.clone())?.library[0];
    persist::publish(&store, &config, item)?;
    assert!(!automatic(&store.dir)?);
    let initial = rows(&store, &config)?;
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].state, State::Same);
    assert_eq!(initial[0].key.path, "Prompts/Notes.md");
    fs::rename(dir.join("Notes.md"), dir.join("NOTES.md"))?;
    fs::write(dir.join("NOTES.md"), "second")?;
    assert!(automatic(&store.dir)?);
    assert_eq!(
        document::get(&store.db, "local")?.unwrap()["content"],
        "second"
    );
    assert_eq!(store.count(crate::store::Section::Library)?, 1);
    assert_eq!(rows(&store, &config)?.len(), 1);
    Ok(())
}
