use super::super::storage::{self, from_doc};
use super::*;
use crate::store::{Item, Section};
use tempfile::tempdir;
const BODY: &str = "---\nname: tide\ndescription: sample\n---\n\nQA";

#[test]
fn invalid_batch_does_not_save_an_unrelated_edit_or_remove_bindings() -> Result<()> {
    let root = tempdir()?;
    let store = Store::open(root.path(), false)?;
    let item = Item {
        section: Section::Library,
        id: "qa".into(),
        kind: "skill".into(),
        title: "Test".into(),
        body: BODY.into(),
        groups: vec![],
        source: "QA".into(),
        updated: 1,
        pinned: false,
        enabled: true,
        copies: 1,
    };
    let base = Fields::default();
    storage::save(&store, None, &item, &base, &base, None)?;
    let read = || storage::load(&store, Some("qa"));
    let initial = read()?;
    let mut draft = initial.clone();
    draft.note = "do not persist".into();
    draft.delivery.select("codex", "nativeProject");
    draft.delivery.select("claude-code", "nativeUser");
    assert!(
        storage::save(&store, Some(&item), &item, &initial, &draft, None)
            .unwrap_err()
            .to_string()
            .contains("同时")
    );
    assert_eq!(read()?, initial);
    draft.delivery.select("codex", "dynamic");
    assert!(
        storage::save(&store, Some(&item), &item, &initial, &draft, None)
            .unwrap_err()
            .to_string()
            .contains("完整")
    );
    assert_eq!(read()?, initial);
    store.db.execute("UPDATE item_meta SET document=json_set(document,'$.skillDeliveryByAgent',json('{\"old\":\"nativeUser\"}')) WHERE id='qa'",[])?;
    assert!(
        storage::save(&store, Some(&item), &item, &initial, &draft, None)
            .unwrap_err()
            .to_string()
            .contains("重新打开")
    );
    let persisted = read()?;
    assert_eq!(persisted.delivery.mode("old"), "nativeUser");
    assert_eq!(persisted.note, initial.note);
    let mut retire = persisted.clone();
    retire.delivery.select("old", "dynamic");
    assert!(!storage::save(
        &store,
        Some(&item),
        &item,
        &persisted,
        &retire,
        None
    )?);
    assert_eq!(read()?.delivery, Settings::default());
    Ok(())
}
#[test]
fn project_modes_require_exact_existing_folders_and_share_the_same_scope() -> Result<()> {
    let root = tempdir()?;
    let project = tempdir()?;
    let store = Store::open(root.path(), false)?;
    let mut doc = json!({"id":"qa","type":"skill","content":BODY,"skillDeliveryByAgent":{"codex":"nativeProject","cursor":"nativeProject"}});
    let before = from_doc(&doc);
    let mut draft = before.clone();
    draft.groups.push("g".into());
    for (field, op) in [
        ("source", "equals"),
        ("projectPath", "contains"),
        ("projectPath", "equals"),
    ] {
        let rules = json!([{"field":field,"operator":op,"value":project.path()}]);
        store.db.execute(
            "INSERT OR REPLACE INTO trigger_groups(id,name,rules) VALUES('g','QA',?)",
            [rules.to_string()],
        )?;
        let result = apply(&store, &mut doc, &before, &draft);
        if field == "projectPath" && op == "equals" {
            result?;
        } else {
            assert!(result.is_err());
        }
    }
    assert_eq!(doc["strictProjectSkill"], true);
    assert_eq!(doc["skillProjectPaths"].as_array().unwrap().len(), 1);
    assert_eq!(
        std::path::Path::new(doc["skillProjectPaths"][0].as_str().unwrap()).canonicalize()?,
        project.path().canonicalize()?
    );
    doc["triggerGroupIds"] = json!(["g"]);
    let before = from_doc(&doc);
    let mut retire = before.clone();
    retire.delivery.select("codex", "dynamic");
    retire.delivery.select("cursor", "dynamic");
    apply(&store, &mut doc, &before, &retire)?;
    assert_eq!(doc["strictProjectSkill"], false);
    assert_eq!(doc["skillProjectPaths"], json!([]));
    assert_eq!(doc["triggerGroupIds"], json!(["g"]));
    Ok(())
}
#[test]
fn hooks_are_scoped_and_retired_with_the_agent() -> Result<()> {
    let impeccable = BODY.replace("tide", "impeccable");
    assert!(library_api::supports_skill_hooks(&impeccable, "codex"));
    assert!(!library_api::supports_skill_hooks(&impeccable, "cursor"));
    assert!(!library_api::supports_skill_hooks(BODY, "codex"));
    let root = tempdir()?;
    let store = Store::open(root.path(), false)?;
    let mut doc =
        json!({"type":"skill","content":BODY,"skillDeliveryByAgent":{"codex":"nativeProject"}});
    let before = from_doc(&doc);
    let mut draft = before.clone();
    draft.delivery.hooks.insert("codex".into(), true);
    assert!(
        apply(&store, &mut doc, &before, &draft)
            .unwrap_err()
            .to_string()
            .contains("Hooks")
    );
    draft.delivery.select("codex", "dynamic");
    assert!(draft.delivery.hooks.is_empty());
    assert!(!draft.delivery.project());
    Ok(())
}
#[test]
fn renaming_legacy_skill_without_a_name_moves_only_its_own_native_copy() -> Result<()> {
    let root = tempdir()?;
    let project = root.path().join("project");
    std::fs::create_dir(&project)?;
    let store = Store::open(&root.path().join("profile"), false)?;
    let doc = json!({"id":"legacy","title":"Old name","type":"skill","enabled":true,
        "content":"Plain instructions","createdAt":"2026-12-31T00:00:00Z","updatedAt":"2026-12-31T00:00:00Z",
        "skillDeliveryByAgent":{"codex":"nativeProject"},"skillProjectPaths":[project],"strictProjectSkill":true});
    library_api::document::insert_resource(&store.db, &doc)?;
    library_api::sync_editor_delivery(&store, &doc)?;
    let dir = project.join(".agents/skills");
    assert!(dir.join("old-name/SKILL.md").is_file());
    let original = Item {
        section: Section::Library,
        id: "legacy".into(),
        kind: "skill".into(),
        title: "Old name".into(),
        body: "Plain instructions".into(),
        groups: vec![],
        source: "qa".into(),
        updated: 1,
        pinned: false,
        enabled: true,
        copies: 1,
    };
    let fields = storage::load(&store, Some("legacy"))?;
    let mut next = original.clone();
    next.title = "New name".into();
    assert!(!storage::save(
        &store,
        Some(&original),
        &next,
        &fields,
        &fields,
        None
    )?);
    assert!(!dir.join("old-name").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("new-name/SKILL.md"))?,
        "Plain instructions"
    );
    Ok(())
}
