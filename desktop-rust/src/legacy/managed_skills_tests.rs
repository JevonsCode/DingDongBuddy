use super::*;
use serde_json::json;
use std::fs;
const RAW_SKILL: &[u8] = b"body";
const RAW_PAYLOAD: &[u8] = b"payload";
fn make(old: &Path, id: &str, staged: bool) -> (serde_json::Value, String) {
    let entries: Vec<String> = vec![
        format!("F\0SKILL.md\0{}\00\n", sha256_hex(RAW_SKILL)),
        "D\0assets\n".to_owned(),
        format!("F\0assets/p.bin\0{}\00\n", sha256_hex(RAW_PAYLOAD)),
        "D\0references\n".to_owned(),
        "D\0references/empty\n".to_owned(),
    ];

    let mut hasher = Sha256::new();
    hasher.update(b"dingdong-skill-package-v1\n");
    for entry in &entries {
        hasher.update(entry.as_bytes());
    }
    let hash = hex_encode(&hasher.finalize());

    let root = old
        .join("Skill Packages")
        .join(if staged { ".staged" } else { id })
        .join(&hash);
    fs::create_dir_all(root.join("assets")).unwrap();
    fs::create_dir_all(root.join("references/empty")).unwrap();
    fs::write(root.join("SKILL.md"), RAW_SKILL).unwrap();
    fs::write(root.join("assets/p.bin"), RAW_PAYLOAD).unwrap();
    let scoped_project = old.parent().unwrap().join("existing-project");
    fs::create_dir_all(scoped_project.join("native/previous")).unwrap();
    fs::write(
        scoped_project.join("native/previous/keep"),
        b"preexisting target",
    )
    .unwrap();
    let package_path = format!(
        "Z:\\oldhost\\Skill Packages\\{}\\{}",
        if staged { ".staged" } else { id },
        hash
    );

    let trigger_group_ids = json!(["qa-scope"]);

    let entry = json!({
        "id": id,
        "type": "skill",
        "title": format!("Skill {}", id),
        "content": "body",
        "packagePath": package_path,
        "skillPackageDigest": format!("sha256:{}", hash),
        "triggerGroupIds": trigger_group_ids,
        "strictProjectSkill": true,
        "skillProjectPaths": json!([scoped_project]),
        "skillDeliveryByAgent": json!({
            "claude-code":"nativeUser", "cursor":"nativeProject", "codex":"dynamic"
        })
    });

    (entry, hash)
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_encode(&hasher.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Creates the resource-library.json file inside `old`.
fn write_library(old: &Path, entries: &[serde_json::Value]) {
    let library = json!(entries);
    fs::write(
        old.join("resource-library.json"),
        serde_json::to_string_pretty(&library).unwrap(),
    )
    .unwrap();
}

#[test]
fn migration_preserves_bindings_and_tombstone() {
    let base = tempfile::tempdir().unwrap();
    let old = base.path().join("old");
    let mut store = crate::store::Store::open(&base.path().join("profile"), false).unwrap();

    let (record, hash) = make(&old, "r", true);
    write_library(&old, &[record]);

    let imported = crate::legacy::import(&mut store, &old).unwrap();
    assert_eq!(imported.skill_packages, 1);
    assert!(imported.skill_warnings.is_empty());

    let mut doc = crate::skill_store::load(&store, "r").unwrap().unwrap();
    assert_eq!(doc.id, "r");
    assert_eq!(doc.source, old.join("Skill Packages/.staged").join(&hash));
    assert_eq!(doc.ledger.rows().len(), 0);
    assert_eq!(doc.bindings.len(), 3);
    assert!(doc.bindings.iter().any(|b| b.agent == "claude-code"
        && b.mode == DeliveryMode::NativeGlobal
        && b.folder.is_none()));
    assert!(doc.bindings.iter().any(|b| b.agent == "cursor"
        && b.mode == DeliveryMode::NativeProject
        && b.folder.is_none()));
    assert!(
        doc.bindings
            .iter()
            .any(|b| b.agent == "codex" && b.mode == DeliveryMode::OnDemand)
    );
    let content = crate::skill_store::read_active_file(&store, "r", "assets/p.bin", 32)
        .unwrap()
        .unwrap();
    assert_eq!(content, b"payload");
    assert_eq!(
        fs::read(base.path().join("existing-project/native/previous/keep")).unwrap(),
        b"preexisting target"
    );
    assert_eq!(
        fs::read(doc.source.join("assets/p.bin")).unwrap(),
        b"payload"
    );
    assert_eq!(
        crate::legacy::import(&mut store, &old)
            .unwrap()
            .skill_packages,
        0
    );

    let outcome =
        crate::skill_store::save(&store, &mut doc, crate::skill_store::WriteAction::Deliver)
            .unwrap();
    assert_eq!(outcome.len(), 3);
    assert_eq!(
        outcome
            .iter()
            .filter(|r| r.status == crate::skill_packages::DeliveryStatus::Failed)
            .count(),
        2
    );
    assert_eq!(
        outcome
            .iter()
            .filter(|r| r.status == crate::skill_packages::DeliveryStatus::AwaitingMatch)
            .count(),
        1
    );
    let cursor = doc
        .bindings
        .iter()
        .find(|b| b.agent == "cursor")
        .unwrap()
        .clone();
    let target = base.path().join("existing-project/chosen");
    fs::create_dir(&target).unwrap();
    let target_id = cursor.id();
    doc.bind(Binding {
        folder: Some(target.clone()),
        ..cursor
    })
    .unwrap();
    let retry = crate::skill_store::save(
        &store,
        &mut doc,
        crate::skill_store::WriteAction::Retry(target_id),
    )
    .unwrap();
    assert_eq!(retry.len(), 1);
    assert_eq!(
        retry[0].status,
        crate::skill_packages::DeliveryStatus::Installed
    );
    assert_eq!(
        fs::read(target.join(&doc.slug).join("assets/p.bin")).unwrap(),
        b"payload"
    );
    assert_eq!(
        fs::read(base.path().join("existing-project/native/previous/keep")).unwrap(),
        b"preexisting target"
    );
    let stored = store
        .db
        .query_row(
            "SELECT bindings FROM managed_skill_heads WHERE id='r'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap();
    assert_eq!(stored, "null");

    store
        .db
        .execute("DELETE FROM items WHERE section='library' AND id='r'", [])
        .unwrap();
    assert!(
        crate::skill_store::active_manifest(&store, "r")
            .unwrap()
            .is_none()
    );

    assert_eq!(
        crate::legacy::import(&mut store, &old)
            .unwrap()
            .skill_packages,
        0
    );
    assert!(crate::skill_store::load(&store, "r").unwrap().is_none());
}

#[test]
fn retry_repaired_legacy_asset() {
    let base = tempfile::tempdir().unwrap();
    let old = base.path().join("old");
    let mut store = crate::store::Store::open(&base.path().join("profile"), false).unwrap();

    let (record, hash) = make(&old, "r", false);
    write_library(&old, &[record]);

    let tampered_path = old
        .join("Skill Packages")
        .join("r")
        .join(&hash)
        .join("assets")
        .join("p.bin");
    std::fs::create_dir_all(tampered_path.parent().unwrap()).unwrap();
    std::fs::write(&tampered_path, b"tampered").unwrap();

    let imported = crate::legacy::import(&mut store, &old).unwrap();
    assert_eq!(imported.skill_packages, 0);
    assert_eq!(imported.skill_warnings.len(), 1);
    assert!(!store.dir.join("skill-objects-v2").exists());
    assert!(
        crate::skill_store::active_manifest(&store, "r")
            .unwrap()
            .is_none()
    );

    std::fs::write(&tampered_path, b"payload").unwrap();

    let imported = crate::legacy::import(&mut store, &old).unwrap();
    assert_eq!(imported.skill_packages, 1);
    assert!(imported.skill_warnings.is_empty());

    let content = crate::skill_store::read_active_file(&store, "r", "assets/p.bin", 32)
        .unwrap()
        .unwrap();
    assert_eq!(content, b"payload");
}

#[test]
fn no_external_path() {
    let base = tempfile::tempdir().unwrap();
    let old = base.path().join("old");
    let mut store = crate::store::Store::open(&base.path().join("profile"), false).unwrap();

    let outside_file = base.path().join("outside_file");
    std::fs::write(&outside_file, b"payload").unwrap();

    let (record, hash) = make(&old, "r", false);
    let artifact_dir = old.join("Skill Packages").join("r").join(&hash);
    std::fs::create_dir_all(&artifact_dir).unwrap();
    std::fs::hard_link(&outside_file, artifact_dir.join("outside.bin")).unwrap();

    let mut row = record.clone();
    row["packagePath"] = serde_json::Value::String(outside_file.to_string_lossy().to_string());
    write_library(&old, &[row]);

    let imported = crate::legacy::import(&mut store, &old).unwrap();
    assert_eq!(imported.skill_warnings.len(), 1);
    assert!(!store.dir.join("skill-objects-v2").exists());
    assert!(
        crate::skill_store::active_manifest(&store, "r")
            .unwrap()
            .is_none()
    );

    assert_eq!(std::fs::read(&outside_file).unwrap(), b"payload");
}

#[test]
#[ignore = "requires the explicit synthetic fixture emitted by Flutter 1.12.0"]
fn original_flutter_packages_and_scope() -> anyhow::Result<()> {
    let fixture = PathBuf::from(
        std::env::var_os("DINGDONG_TEST_FLUTTER_LEGACY").context("fixture required")?,
    );
    let old = fixture.join("old-data");
    let project = fixture.join("sample-project");
    let marker = project.join("native/demo/keep.txt");
    let bytes = fs::read(&marker)?;
    let modified = fs::metadata(&marker)?.modified()?;

    let fresh = tempfile::tempdir()?;
    let mut store = crate::store::Store::open(fresh.path(), false)?;
    let report = crate::legacy::import(&mut store, &old)?;
    assert_eq!(report.skill_packages, 2, "{:?}", report.skill_warnings);

    let bridge = crate::bridge::Bridge::default();
    for id in ["flutter-managed-id", "flutter-staged-id"] {
        let entry = crate::skill_store::load(&store, id)?.unwrap();
        assert_eq!(entry.slug, "migrated-review");
        assert!(entry.ledger.rows().is_empty());
        assert_eq!(entry.bindings.len(), 3);

        let mut req = json!({
            "id": id,
            "source": "Codex",
            "workspacePath": project,
            "path": "assets/logo.bin"
        });

        assert_eq!(bridge.load_skill(&store, &req)?.0, 200);
        assert_eq!(bridge.read_file(&store, &req)?.1["file"]["content"], "AID/");

        req["source"] = json!("OpenCode");
        assert_eq!(bridge.load_skill(&store, &req)?.0, 200);

        req["source"] = json!("Cursor");
        assert_eq!(bridge.load_skill(&store, &req)?.0, 404);

        req["source"] = json!("Claude Code");
        assert_eq!(bridge.load_skill(&store, &req)?.0, 404);

        req["source"] = json!("Codex");
        req["workspacePath"] = json!(fresh.path());
        assert_eq!(bridge.load_skill(&store, &req)?.0, 404);
    }

    assert_eq!(fs::read(&marker)?, bytes);
    assert_eq!(fs::metadata(&marker)?.modified()?, modified);

    let report2 = crate::legacy::import(&mut store, &old)?;
    assert_eq!(report2.skill_packages, 0);

    Ok(())
}
