use super::*;
use serde_json::json;
use std::fs;
const RAW_SKILL: &[u8] = b"body";
const RAW_PAYLOAD: &[u8] = b"payload";
fn make(old: &Path, id: &str, staged: bool) -> (serde_json::Value, String) {
    make_with_payload(old, id, staged, RAW_PAYLOAD)
}
fn make_with_payload(
    old: &Path,
    id: &str,
    staged: bool,
    payload: &[u8],
) -> (serde_json::Value, String) {
    let entries: Vec<String> = vec![
        format!("F\0SKILL.md\0{}\00\n", sha256_hex(RAW_SKILL)),
        "D\0assets\n".to_owned(),
        format!("F\0assets/p.bin\0{}\00\n", sha256_hex(payload)),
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
    fs::write(root.join("assets/p.bin"), payload).unwrap();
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
#[test]
fn confirmed_upgrade_retries_a_missing_package_without_binding_agents() -> anyhow::Result<()> {
    use crate::legacy::upgrade::Source;
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let (record, hash) = make(&old, "r", true);
    write_library(&old, &[record]);
    let source = Source::selected(old.clone());
    let package = old.join("Skill Packages/.staged").join(hash);
    fs::rename(&package, old.join("pending"))?;
    let first = source.run(&profile)?;
    assert_eq!((first.resources, first.unavailable_skills), (1, 1));
    fs::rename(old.join("pending"), &package)?;
    let retry = source.run(&profile)?;
    assert_eq!((retry.resources, retry.skill_packages), (0, 1));
    let store = crate::store::Store::open(&profile, false)?;
    let doc = crate::skill_store::load(&store, "r")?.unwrap();
    assert!(doc.ledger.rows().is_empty() && doc.bindings.is_empty());
    assert_eq!(
        crate::skill_store::read_active_file(&store, "r", "assets/p.bin", 32)?.unwrap(),
        b"payload"
    );
    assert_eq!(source.run(&profile)?.skill_packages, 0);
    store
        .db
        .execute("DELETE FROM items WHERE section='library' AND id='r'", [])?;
    let final_pass = source.run(&profile)?;
    assert_eq!((final_pass.resources, final_pass.skill_packages), (0, 0));
    Ok(())
}

#[test]
fn upgraded_skill_uses_a_durable_copy_and_retains_its_scope_after_restart() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let project = base.path().join("existing-project");
    let bytes = [0, 128, 255, 0, 8];
    let (mut record, _) = make_with_payload(&old, "r", false, &bytes);
    record["source"] = record["packagePath"].clone();
    write_library(&old, &[record]);
    fs::write(
        old.join("trigger-groups.json"),
        serde_json::to_vec(&json!([{
            "id":"qa-scope","name":"QA","rules":[{"field":"source","operator":"equals","value":"Codex"}]
        }]))?,
    )?;
    let source = crate::legacy::upgrade::Source::selected(old.clone());
    assert_eq!(source.run(&profile)?.skill_packages, 1);
    assert_eq!(source.run(&profile)?.skill_packages, 0);
    fs::rename(&old, base.path().join("offline"))?;
    let store = crate::store::Store::open(&profile, false)?;
    let doc = crate::skill_store::load(&store, "r")?.unwrap();
    assert!(doc.bindings.is_empty() && doc.ledger.rows().is_empty());
    assert!(
        doc.source
            .canonicalize()?
            .starts_with(profile.canonicalize()?.join("api-skill-sources"))
    );
    assert!(doc.source.join("references/empty").is_dir());
    assert_eq!(fs::read(doc.source.join("assets/p.bin"))?, bytes);
    assert_eq!(
        crate::skill_store::read_active_file(&store, "r", "assets/p.bin", 32)?.unwrap(),
        bytes
    );
    let (enabled, src, meta, policy): (bool, String, String, String) = store.db.query_row(
        "SELECT i.enabled,i.source,m.document,p.policy FROM items i
         JOIN item_meta m USING(section,id) JOIN resource_policy p USING(id)
         WHERE i.section='library' AND i.id='r'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    assert!(!enabled);
    let meta: Value = serde_json::from_str(&meta)?;
    assert_eq!(Path::new(&src), doc.source);
    assert_eq!(meta["source"], json!(doc.source));
    assert_eq!(meta["packagePath"], json!(doc.source));
    assert_eq!(meta["skillPackageDigest"], doc.history.current_digest());
    let policy: crate::store::resources::Policy = serde_json::from_str(&policy)?;
    assert!(policy.strict && policy.modes.is_empty());
    assert_eq!(policy.groups, ["qa-scope"]);
    assert_eq!(policy.roots, [project.to_str().unwrap()]);
    assert_eq!(
        store.db.query_row(
            "SELECT count(*) FROM trigger_groups WHERE id='qa-scope'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    assert_eq!(
        fs::read(project.join("native/previous/keep"))?,
        b"preexisting target"
    );
    assert_eq!(fs::read_dir(project.join("native"))?.count(), 1);
    Ok(())
}

#[test]
fn upgrade_rehomes_an_untouched_beta_import_from_objects_without_touching_edits() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let mut store = crate::store::Store::open(&profile, false)?;
    let (original, _) = make(&old, "r", true);
    let (edited, _) = make(&old, "edited", false);
    let (relocated, _) = make(&old, "relocated", false);
    write_library(&old, &[original, edited, relocated]);
    assert_eq!(crate::legacy::import(&mut store, &old)?.skill_packages, 3);
    let before = crate::skill_store::load(&store, "r")?.unwrap();
    assert!(before.source.starts_with(&old));
    store.db.execute(
        "UPDATE dingdong_skill_packages_v2 SET version=2 WHERE id='edited'",
        [],
    )?;
    let chosen = base.path().join("my-chosen-source");
    store.db.execute(
        "UPDATE dingdong_skill_packages_v2 SET source=? WHERE id='relocated'",
        [chosen.to_str().unwrap()],
    )?;
    fs::rename(old.join("Skill Packages"), base.path().join("offline"))?;
    let source = crate::legacy::upgrade::Source::selected(old);
    let report = source.run(&profile)?;
    assert_eq!((report.resources, report.skill_packages), (0, 1));
    assert_eq!(source.run(&profile)?.skill_packages, 0);
    let after = crate::skill_store::load(&store, "r")?.unwrap();
    assert_eq!(
        binding_ids(&after.bindings)?,
        binding_ids(&before.bindings)?
    );
    assert_eq!(
        after.history.current_digest(),
        before.history.current_digest()
    );
    assert!(
        after
            .source
            .canonicalize()?
            .starts_with(profile.canonicalize()?)
    );
    assert_eq!(fs::read(after.source.join("assets/p.bin"))?, RAW_PAYLOAD);
    assert_eq!(
        crate::skill_store::load(&store, "edited")?.unwrap().version,
        2
    );
    assert_eq!(
        crate::skill_store::load(&store, "relocated")?
            .unwrap()
            .source,
        chosen
    );
    Ok(())
}

#[test]
fn flutter_executable_and_empty_directories_are_part_of_the_verified_digest() -> Result<()> {
    const COMMENT: &[u8] = b"# synthetic fixture only\n";
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let (mut row, previous) = make(&old, "r", false);
    let root = old.join("Skill Packages/r");
    let initial = root.join(previous);
    fs::write(initial.join("qa.sh"), COMMENT)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(initial.join("qa.sh"), fs::Permissions::from_mode(0o700))?;
    }
    // Independent Flutter 1.12.0 manifest, including both parent and empty directory.
    let expected = |flag: u8| {
        sha256_hex(format!("dingdong-skill-package-v1\nF\0SKILL.md\0{}\0{}\nD\0assets\nF\0assets/p.bin\0{}\0{}\nF\0qa.sh\0{}\0{flag}\nD\0references\nD\0references/empty\n",sha256_hex(RAW_SKILL),0,sha256_hex(RAW_PAYLOAD),0,sha256_hex(COMMENT)).as_bytes())
    };
    let preview = Snapshot::inspect_selected(&initial)?;
    let exec = BTreeSet::from([String::from("qa.sh")]);
    assert_eq!(
        dart_digest(&preview, &exec, false),
        format!("sha256:{}", expected(1))
    );
    assert_eq!(
        dart_digest(&preview, &exec, true),
        format!("sha256:{}", expected(0))
    );
    assert!(!matches_digest(
        &preview,
        &exec,
        &format!("sha256:{}", expected(0))
    ));
    let hash = expected(u8::from(cfg!(unix)));
    let package = root.join(&hash);
    fs::rename(initial, &package)?;
    row["packagePath"] = json!(package);
    row["skillPackageDigest"] = json!(format!("sha256:{hash}"));
    write_library(&old, &[row]);
    let source = crate::legacy::upgrade::Source::selected(old);
    fs::remove_dir(package.join("references/empty"))?;
    assert_eq!(source.run(&profile)?.unavailable_skills, 1);
    fs::create_dir(package.join("references/empty"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(package.join("qa.sh"), fs::Permissions::from_mode(0o600))?;
        assert_eq!(source.run(&profile)?.unavailable_skills, 1);
        fs::set_permissions(package.join("qa.sh"), fs::Permissions::from_mode(0o700))?;
    }
    fs::write(package.join("qa.sh"), b"# altered")?;
    assert_eq!(source.run(&profile)?.unavailable_skills, 1);
    fs::write(package.join("qa.sh"), COMMENT)?;
    assert_eq!(source.run(&profile)?.skill_packages, 1);
    let store = crate::store::Store::open(&profile, false)?;
    let doc = crate::skill_store::load(&store, "r")?.unwrap();
    assert!(doc.source.join("references/empty").is_dir());
    assert_eq!(fs::read(doc.source.join("qa.sh"))?, COMMENT);
    Ok(())
}

#[test]
fn text_only_skill_is_not_a_missing_package_and_can_gain_attachments_later() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    fs::create_dir(&old)?;
    write_library(
        &old,
        &[json!({"id":"plain","type":"skill","content":"plain text"})],
    );
    let source = crate::legacy::upgrade::Source::selected(old.clone());
    let first = source.run(&profile)?;
    assert_eq!(
        (
            first.resources,
            first.skill_packages,
            first.unavailable_skills
        ),
        (1, 0, 0)
    );
    assert!(first.skill_warnings.is_empty());
    let root = old.join("Skill Packages");
    fs::write(&root, b"not a directory")?;
    assert_eq!(source.run(&profile)?.unavailable_skills, 1);
    fs::remove_file(&root)?;
    let dir = root.join("unrelated");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("SKILL.md"), b"different text")?;
    fs::write(dir.join("example.bin"), RAW_PAYLOAD)?;
    let retry = source.run(&profile)?;
    assert_eq!(
        (
            retry.resources,
            retry.skill_packages,
            retry.unavailable_skills
        ),
        (0, 0, 0)
    );
    assert!(retry.skill_warnings.is_empty());
    let matching = root.join("later");
    fs::create_dir(&matching)?;
    fs::write(matching.join("SKILL.md"), b"plain text")?;
    fs::write(matching.join("example.bin"), [0, 128, 255])?;
    let completed = source.run(&profile)?;
    assert_eq!(
        (
            completed.resources,
            completed.skill_packages,
            completed.unavailable_skills
        ),
        (0, 1, 0)
    );
    assert_eq!(source.run(&profile)?.skill_packages, 0);
    let store = crate::store::Store::open(&profile, false)?;
    assert_eq!(
        crate::skill_store::read_active_file(&store, "plain", "example.bin", 32)?.unwrap(),
        [0, 128, 255]
    );
    Ok(())
}

#[test]
fn explicit_package_clues_still_warn_when_the_package_store_is_absent() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    fs::create_dir(&old)?;
    write_library(
        &old,
        &[
            json!({"id":"plain","type":"skill","content":"body"}),
            json!({"id":"missing","type":"skill","content":"body","packagePath":"Skill Packages/missing"}),
            json!({"id":"digest","type":"skill","content":"body","skillPackageDigest":format!("sha256:{}","0".repeat(64))}),
            json!({"id":"malformed","type":"skill","content":"body","packagePath":42}),
        ],
    );
    let report = crate::legacy::upgrade::Source::selected(old).run(&base.path().join("profile"))?;
    assert_eq!(
        (
            report.resources,
            report.skill_packages,
            report.unavailable_skills
        ),
        (4, 0, 3)
    );
    assert_eq!(report.skill_warnings.len(), 3);
    Ok(())
}

#[test]
fn flat_packages_require_unique_exact_bodies_and_can_complete_a_beta_import() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let root = old.join("Skill Packages");
    let first = root.join("legacy-name");
    let duplicate = root.join("duplicate");
    fs::create_dir_all(&first)?;
    let row = json!({"id":"other-id","type":"skill","title":"Local","content":"sample","tags":["QA"],
        "triggerGroupIds":["group"],"strictProjectSkill":true,"skillProjectPaths":["synthetic-project"]});
    write_library(&old, &[row]);
    let mut store = crate::store::Store::open(&profile, false)?;
    assert_eq!(crate::legacy::import(&mut store, &old)?.skill_packages, 0);
    let source = crate::legacy::upgrade::Source::selected(old.clone());
    fs::write(first.join("SKILL.md"), b"sample\n")?;
    let unmatched = source.run(&profile)?;
    assert_eq!(
        (unmatched.skill_packages, unmatched.unavailable_skills),
        (0, 0)
    );
    fs::write(first.join("SKILL.md"), b"sample")?;
    assert_eq!(source.run(&profile)?.unavailable_skills, 1);
    fs::write(first.join("input.bin"), [0, 128, 255])?;
    fs::create_dir(&duplicate)?;
    fs::write(duplicate.join("SKILL.md"), b"sample")?;
    fs::write(duplicate.join("input.bin"), b"wrong")?;
    assert_eq!(source.run(&profile)?.unavailable_skills, 1);
    fs::rename(duplicate, base.path().join("outside"))?;
    fs::hard_link(first.join("input.bin"), base.path().join("link"))?;
    assert_eq!(source.run(&profile)?.unavailable_skills, 1);
    fs::remove_file(base.path().join("link"))?;
    store
        .db
        .execute("UPDATE items SET body='edited' WHERE id='other-id'", [])?;
    assert_eq!(source.run(&profile)?.skill_packages, 0);
    store
        .db
        .execute("UPDATE items SET body='sample' WHERE id='other-id'", [])?;
    store.db.execute("UPDATE item_meta SET document=json_set(document,'$.strictProjectSkill',json('false')) WHERE id='other-id'",[])?;
    assert_eq!(source.run(&profile)?.skill_packages, 0);
    store.db.execute("UPDATE item_meta SET document=json_set(document,'$.strictProjectSkill',json('true')) WHERE id='other-id'",[])?;
    assert_eq!(source.run(&profile)?.skill_packages, 1);
    assert_eq!(source.run(&profile)?.skill_packages, 0);
    let doc = crate::skill_store::load(&store, "other-id")?.unwrap();
    assert!(doc.bindings.is_empty() && doc.ledger.rows().is_empty());
    assert_eq!(fs::read(doc.source.join("input.bin"))?, [0, 128, 255]);
    Ok(())
}

#[test]
fn flat_fallback_never_accepts_an_external_hint_or_bypasses_a_digest() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let dir = old.join("Skill Packages/name");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("SKILL.md"), RAW_SKILL)?;
    fs::write(dir.join("input.bin"), RAW_PAYLOAD)?;
    write_library(
        &old,
        &[
            json!({"id":"bad","type":"skill","content":"body","skillPackageDigest":format!("sha256:{}","0".repeat(64))}),
            json!({"id":"escape","type":"skill","content":"body","packagePath":"../Skill Packages/name"}),
            json!({"id":"external","type":"skill","content":"body","packagePath":"outside/name"}),
        ],
    );
    let report = crate::legacy::upgrade::Source::selected(old).run(&profile)?;
    assert_eq!((report.unavailable_skills, report.skill_packages), (3, 0));
    Ok(())
}

fn flutter_history(old: &Path) -> Result<(PathBuf, PathBuf)> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let root = old.join("Skill History");
    fs::create_dir_all(root.join("manifests"))?;
    fs::create_dir_all(root.join("snapshots"))?;
    let store = |v: Value| -> Result<String> {
        let bytes = serde_json::to_vec(&v)?;
        let key = sha256_hex(&bytes);
        fs::write(root.join(format!("snapshots/{key}.json")), bytes)?;
        Ok(key)
    };
    let plain = store(
        json!({"document":"draft","title":"Draft","sourceUrl":null,"hasPackage":false,"directories":[],"files":{}}),
    )?;
    let package = |body: &str, bytes: &[u8], exec: bool| {
        json!({
        "document":body,"title":"Sample","sourceUrl":"https://example.invalid/not-imported",
        "hasPackage":true,"directories":["assets","references","references/empty"],
        "files":{"SKILL.md":{"executable":false,"data":STANDARD.encode(body)},
                 "assets/p.bin":{"executable":exec,"data":STANDARD.encode(bytes)}}})
    };
    let mut previous = package("earlier", &[0, 255, 1], true);
    previous["sourceUrl"] = json!("https://github.com/sample/tide/tree/main/skills/demo");
    let earlier = store(previous)?;
    let head = store(package("body", RAW_PAYLOAD, false))?;
    let entry = |n: usize, source: &str, key: &str| json!({"number":n,"source":source,"snapshotId":key,"createdAt":format!("2026-12-0{n}T01:02:03.000Z")});
    let mut again = entry(4, "restored", &head);
    again["restoredFrom"] = json!(2);
    let index = json!({"resourceId":"r","format":1,"versions":[entry(1,"initial",&plain),entry(2,"online",&head),entry(3,"manual",&earlier),again]});
    let path = root.join(format!("manifests/{}.json", sha256_hex(b"r")));
    fs::write(&path, serde_json::to_vec(&index)?)?;
    Ok((path, root.join(format!("snapshots/{earlier}.json"))))
}

#[test]
fn flutter_versions_keep_order_duplicate_restores_and_survive_removing_source() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let (row, _) = make(&old, "r", false);
    write_library(&old, &[row]);
    flutter_history(&old)?;
    let source = crate::legacy::upgrade::Source::selected(old.clone());
    let first = source.run(&profile)?;
    assert_eq!(
        (
            first.skill_packages,
            first.skill_versions,
            first.deferred_skill_histories
        ),
        (1, 4, 0)
    );
    assert_eq!(source.run(&profile)?.skill_versions, 0);
    fs::rename(&old, base.path().join("removed"))?;
    let store = crate::store::Store::open(&profile, false)?;
    let mut doc = crate::skill_store::load(&store, "r")?.unwrap();
    assert_eq!(doc.version, 2);
    assert!(doc.bindings.is_empty());
    assert_eq!(doc.body, "body");
    let h = &mut doc.history;
    assert_eq!(h.revision_digests().len(), 4);
    assert_eq!(h.revision_digests()[1], h.revision_digests()[3]);
    assert_eq!(h.revision(0)?.body()?, "draft");
    assert_eq!(
        h.imported_at(2).unwrap().to_rfc3339(),
        "2026-12-03T01:02:03+00:00"
    );
    let earlier = h.revision_digests()[2].clone();
    assert!(h.restore(&earlier)?);
    let mut bytes = Vec::new();
    h.current().copy_file("assets/p.bin", &mut bytes)?;
    assert_eq!(bytes, [0, 255, 1]);
    assert_eq!(h.current().body()?, "earlier");
    assert!(h.current().empty_directories().contains("references/empty"));
    let header = h.to_header()?;
    assert!(!header.contains("example.invalid"));
    let saved: Value = serde_json::from_str(&header)?;
    assert_eq!(saved["flutter"][2]["executable"], json!(["assets/p.bin"]));
    assert_eq!(saved["events"].as_array().unwrap().len(), 5);
    assert_eq!(
        fs::read(base.path().join("existing-project/native/previous/keep"))?,
        b"preexisting target"
    );
    Ok(())
}

#[test]
fn flutter_versions_corruption_is_atomic_and_repair_does_not_reimport_package() -> Result<()> {
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let (row, _) = make(&old, "r", false);
    write_library(&old, &[row]);
    let (path, prior) = flutter_history(&old)?;
    let source = crate::legacy::upgrade::Source::selected(old.clone());
    let bytes = fs::read(&prior)?;
    fs::write(&prior, b"{}")?;
    let first = source.run(&profile)?;
    assert_eq!(
        (
            first.skill_packages,
            first.skill_versions,
            first.deferred_skill_histories
        ),
        (1, 0, 1)
    );
    fs::write(&prior, bytes)?;
    let original: Value = serde_json::from_slice(&fs::read(&path)?)?;
    for (pointer, value) in [
        ("/resourceId", json!("other")),
        ("/versions/0/number", json!(2)),
        ("/versions/3/restoredFrom", json!(4)),
        ("/versions/1/snapshotId", json!("../x")),
        (
            "/versions/3/snapshotId",
            original["versions"][2]["snapshotId"].clone(),
        ),
    ] {
        let mut bad = original.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        fs::write(&path, serde_json::to_vec(&bad)?)?;
        let report = source.run(&profile)?;
        assert_eq!(
            (report.deferred_skill_histories, report.skill_versions),
            (1, 0),
            "{pointer}"
        );
    }
    fs::write(&path, serde_json::to_vec(&original)?)?;
    {
        let store = crate::store::Store::open(&profile, false)?;
        assert_eq!(
            crate::skill_store::load(&store, "r")?
                .unwrap()
                .history
                .revision_digests()
                .len(),
            1
        );
        store.db.execute(
            "UPDATE items SET title='Local title',pinned=1 WHERE section='library' AND id='r'",
            [],
        )?;
    }
    let fixed = source.run(&profile)?;
    assert_eq!(
        (
            fixed.skill_packages,
            fixed.skill_versions,
            fixed.deferred_skill_histories
        ),
        (0, 4, 0)
    );
    let store = crate::store::Store::open(&profile, false)?;
    let doc = crate::skill_store::load(&store, "r")?.unwrap();
    assert_eq!(doc.title, "Local title");
    assert_eq!(doc.history.revision_digests().len(), 4);
    Ok(())
}
#[test]
fn upgrade_restore_only_the_selected_github_source_and_block_duplicates() -> Result<()> {
    use crate::bridge::library_api::document;
    use crate::skill_store::{
        load,
        revision::{Expected, Restored, restore},
    };
    let base = tempfile::tempdir()?;
    let old = base.path().join("old");
    let profile = base.path().join("profile");
    let (row, _) = make(&old, "r", false);
    write_library(&old, &[row]);
    flutter_history(&old)?;
    let first = crate::legacy::upgrade::Source::selected(old.clone()).run(&profile)?;
    assert_eq!(first.skill_versions, 4);
    fs::rename(old, base.path().join("offline"))?;
    let store = crate::store::Store::open(&profile, false)?;
    let get = || Ok::<_, anyhow::Error>(document::get(&store.db, "r")?.unwrap());
    let pack = load(&store, "r")?.unwrap();
    assert!(get()?["updateURL"].is_null());
    let url = "https://github.com/sample/tide/tree/main/skills/demo";
    assert_eq!(pack.history.update_source(2), Some(url));
    assert_eq!(pack.history.update_source(3), Some(""));
    assert!(pack.history.comparison_snapshot(2)?.files()["assets/p.bin"].executable);
    let Restored::Package(prev) = restore(&store, Expected::Package(&pack), 2)? else {
        panic!()
    };
    assert_eq!(get()?["updateURL"], url);
    let snap = Snapshot::inspect_selected(Path::new(get()?["packagePath"].as_str().unwrap()))?;
    assert_eq!(snap.digest(), prev.history.current_digest());
    assert_eq!(snap.files()["assets/p.bin"].executable, cfg!(unix));
    let Restored::Package(local) = restore(&store, Expected::Package(&prev), 3)? else {
        panic!()
    };
    assert!(get()?["updateURL"].is_null());
    document::insert_resource(
        &store.db,
        &json!({"id":"other","type":"skill","title":"Other","content":"test","updatedAt":"2026-12-03T01:02:03Z",
        "updateURL":"https://github.com/SAMPLE/tide/blob/dev/skills/demo/SKILL.md"}),
    )?;
    let before = get()?;
    assert!(
        restore(&store, Expected::Package(&local), 2)
            .err()
            .unwrap()
            .to_string()
            .contains("已关联其他 Skill")
    );
    assert_eq!(get()?, before);
    assert_eq!(load(&store, "r")?.unwrap().version, local.version);
    Ok(())
}
