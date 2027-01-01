mod revisions {
    use super::super::*;
    use std::fs;
    fn bytes(s: &Snapshot, path: &str) -> Vec<u8> {
        let mut v = Vec::new();
        s.copy_file(path, &mut v).unwrap();
        v
    }

    #[cfg(unix)]
    #[test]
    fn execute_bit_follows_revision_not_blob_or_source() -> anyhow::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        let script = root.path().join("qa.sh");
        fs::write(root.path().join("SKILL.md"), "qa")?;
        fs::write(&script, "# comment only")?;
        fs::write(root.path().join("readme"), "# comment only")?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o600))?;
        let mut h = PackageHistory::import_selected(root.path())?;
        let old = h.current_digest().to_owned();
        let perm =
            |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o601))?;
        let review = h.check_selected(root.path())?;
        assert_eq!(review.changes().len(), 1);
        assert_eq!(review.changes()[0].path, "qa.sh");
        assert!(h.apply_reviewed(&review, review.digest())?);
        let new = h.current_digest().to_owned();
        assert_ne!(old, new);
        let snapshot = h.current();
        let blob = snapshot
            .objects()?
            .directory()
            .join("blobs")
            .join(&snapshot.files()["qa.sh"].hash);
        assert_eq!(
            snapshot.files()["readme"].hash,
            snapshot.files()["qa.sh"].hash
        );
        let installed = publish_owned(snapshot, target.path(), "test", None)?;
        assert_eq!(perm(&installed.join("qa.sh")), 0o700);
        assert_eq!(perm(&installed.join("readme")) & 0o111, 0);
        assert_eq!(perm(&blob) & 0o111, 0);
        assert_eq!(perm(&script), 0o601);
        assert_eq!(Snapshot::inspect_selected(&installed)?.digest(), new);
        assert!(h.restore(&old)?);
        publish_owned(h.current(), target.path(), "test", Some(&new))?;
        assert_eq!(perm(&installed.join("qa.sh")) & 0o111, 0);
        assert!(h.restore(&new)?);
        assert!(h.current().files()["qa.sh"].executable);
        Ok(())
    }

    #[test]
    fn incomplete_native_header_compares_with_current_event_only() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("SKILL.md"), "same")?;
        let mut h = PackageHistory::import_selected(dir.path())?;
        h.note_package_source("same", Some("https://github.com/example/tide"));
        let mut header: serde_json::Value = serde_json::from_str(&h.to_header()?)?;
        header["events"] = serde_json::json!([h.current_digest(), h.current_digest()]);
        let read = |v: &serde_json::Value| {
            PackageHistory::from_header(h.current().objects()?, &v.to_string())
        };
        header["flutter"][0]["update"] = serde_json::json!("");
        let local = read(&header)?;
        assert!(local.is_distinct_version(0, "same", true));
        let restored = local.restored_event(0, "same", true)?;
        assert_eq!(restored.update_source(2), Some(""));
        assert!(!restored.is_distinct_version(0, "same", true));
        header["flutter"][0]
            .as_object_mut()
            .unwrap()
            .remove("update");
        assert!(!read(&header)?.is_distinct_version(0, "same", true));
        if !cfg!(unix) {
            header["flutter"][0]["executable"] = serde_json::json!(["SKILL.md"]);
            let flagged = read(&header)?;
            assert!(flagged.is_distinct_version(0, "same", true));
            assert!(flagged.comparison_snapshot(0)?.files()["SKILL.md"].executable);
            assert!(!flagged.comparison_snapshot(1)?.files()["SKILL.md"].executable);
        }
        Ok(())
    }

    #[test]
    fn native_update_after_restore_remembers_its_own_source() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("SKILL.md");
        fs::write(&path, "first")?;
        let mut h = PackageHistory::import_selected(dir.path())?;
        let first = "https://github.com/sample/repo/tree/first";
        let second = "https://github.com/sample/repo/tree/second";
        h.note_package_source("test", Some(first));
        fs::write(path, "next")?;
        let review = h.check_selected(dir.path())?;
        assert!(h.apply_reviewed(&review, review.digest())?);
        h.note_package_source("test", Some(second));
        let h = h.restored_event(0, "test", true)?;
        assert_eq!(h.update_source(2), Some(first));
        let mut header: serde_json::Value = serde_json::from_str(&h.to_header()?)?;
        header["flutter"][0]["update"] = serde_json::json!(second);
        let loaded = PackageHistory::from_header(h.current().objects()?, &header.to_string())?;
        assert!(loaded.is_distinct_version(0, "test", true));
        assert_eq!(loaded.update_source(1), Some(second));
        assert_eq!(loaded.update_source(2), Some(first));
        header["flutter"][0]["update"] = serde_json::json!("file:///bad");
        let loaded = PackageHistory::from_header(h.current().objects()?, &header.to_string())?;
        assert_eq!(loaded.update_source(0), Some(""));
        Ok(())
    }

    #[test]
    fn staged_bytes_restore_and_history() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("scripts")).unwrap();
        std::fs::create_dir_all(d.path().join("references")).unwrap();
        std::fs::create_dir_all(d.path().join("assets")).unwrap();
        std::fs::write(d.path().join("SKILL.md"), b"v1").unwrap();
        std::fs::write(d.path().join("scripts/go"), b"a").unwrap();
        std::fs::write(d.path().join("references/old"), b"ref").unwrap();
        std::fs::write(d.path().join("assets/icon.bin"), [255, 0]).unwrap();
        let mut h = PackageHistory::import_selected(d.path()).unwrap();
        let first = h.current_digest().to_owned();
        std::fs::write(d.path().join("scripts/go"), b"b").unwrap();
        std::fs::remove_file(d.path().join("references/old")).unwrap();
        std::fs::write(d.path().join("assets/new"), b"new").unwrap();
        let review = h.check_selected(d.path()).unwrap();
        assert_eq!(h.revision_digests().len(), 1);
        assert!(review.changes().iter().any(|f| f.path == "scripts/go"
            && f.change == ChangeKind::Modified
            && f.category == Category::Script));
        assert!(review.changes().iter().any(|f| f.path == "references/old"
            && f.change == ChangeKind::Removed
            && f.category == Category::Reference));
        assert!(review.changes().iter().any(|f| f.path == "assets/new"
            && f.change == ChangeKind::Added
            && f.category == Category::Asset));
        assert!(h.apply_reviewed(&review, "wrong").is_err());
        std::fs::write(d.path().join("scripts/go"), b"late").unwrap();
        assert!(h.apply_reviewed(&review, review.digest()).unwrap());
        assert_eq!(bytes(h.current(), "scripts/go"), b"b");
        assert!(h.restore(&first).unwrap());
        assert_eq!(bytes(h.current(), "scripts/go"), b"a");
        assert_eq!(bytes(h.current(), "references/old"), b"ref");
        assert_eq!(bytes(h.current(), "assets/icon.bin"), [255, 0]);
        assert!(!h.current().files().contains_key("assets/new"));
        let json = h.to_header().unwrap();
        let h2 = PackageHistory::from_header(h.current().objects().unwrap(), &json).unwrap();
        assert_eq!(h2.revision_digests().len(), 3);
    }
    #[test]
    fn stale_and_unchanged_are_distinct() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("SKILL.md"), b"v1").unwrap();
        let mut h = PackageHistory::import_selected(d.path()).unwrap();
        let first = h.current_digest().to_owned();
        let same = h.check_selected(d.path()).unwrap();
        assert!(!h.apply_reviewed(&same, same.digest()).unwrap());
        std::fs::write(d.path().join("SKILL.md"), b"v2").unwrap();
        let two = h.check_selected(d.path()).unwrap();
        std::fs::write(d.path().join("SKILL.md"), b"v3").unwrap();
        let three = h.check_selected(d.path()).unwrap();
        assert!(h.apply_reviewed(&two, two.digest()).unwrap());
        assert!(h.apply_reviewed(&three, three.digest()).is_err());
        assert!(h.restore(&first).unwrap());
        std::fs::write(d.path().join("SKILL.md"), b"v2").unwrap();
        let back = h.check_selected(d.path()).unwrap();
        assert!(h.apply_reviewed(&back, back.digest()).unwrap());
        assert_eq!(h.revision_digests().len(), 4);
    }
    #[test]
    fn boundaries() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("pkg");
        std::fs::create_dir_all(&root).unwrap();
        assert!(Snapshot::read_selected(&root).is_err());
        std::fs::write(root.join("SKILL.md"), b"v1").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("out");
        std::fs::write(&outside_file, b"data").unwrap();
        std::fs::hard_link(&outside_file, root.join("leak")).unwrap();
        assert!(Snapshot::read_selected(&root).is_err());
        assert_eq!(std::fs::read(&outside_file).unwrap(), b"data");
        std::fs::remove_file(root.join("leak")).unwrap();
        assert!(Snapshot::read_selected(&root.join("..").join("pkg")).is_err());
    }
    #[test]
    fn tampered_manifest_is_rejected() {
        let tempdir = tempfile::TempDir::new().unwrap();
        let root = tempdir.path();
        std::fs::write(root.join("SKILL.md"), b"valid skill content").unwrap();

        let h = PackageHistory::import_selected(root).unwrap();
        let objects = h.current().objects().unwrap();
        let header = h.to_header().unwrap();

        assert!(PackageHistory::from_header(objects, &header).is_ok());

        // Invalid/missing version header
        let invalid_header = r#"{"events":[]}"#;
        assert!(PackageHistory::from_header(objects, invalid_header).is_err());

        let manifest_path = objects
            .directory()
            .join("manifests")
            .join(h.current_digest());
        let content = std::fs::read_to_string(&manifest_path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&content).unwrap();
        let mut modified = parsed.clone();
        modified["files"]["SKILL.md"]["bytes"] =
            serde_json::Value::Number(serde_json::Number::from(88));

        std::fs::write(&manifest_path, serde_json::to_string(&modified).unwrap()).unwrap();

        assert!(PackageHistory::from_header(objects, &header).is_err());
    }

    #[test]
    fn empty_directories_are_tracked() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        fs::write(root.join("SKILL.md"), "test").unwrap();
        fs::create_dir_all(root.join("assets/blank")).unwrap();

        let mut h = PackageHistory::import_selected(root).unwrap();
        let first = h.current_digest().to_string();

        fs::remove_dir(root.join("assets/blank")).unwrap();

        let r = h.check_selected(root).unwrap();
        assert!(
            r.changes()
                .iter()
                .any(|c| c.path == "assets/blank/" && c.change == ChangeKind::Removed)
        );

        assert!(r.changes().iter().all(|c| c.path != "assets/"));
        h.apply_reviewed(&r, r.digest()).unwrap();
        h.restore(&first).unwrap();

        let empty_dirs = h.current().empty_directories();
        assert!(empty_dirs.iter().any(|d| d == "assets/blank"));
    }
}

#[cfg(windows)]
mod delivery {
    use super::super::*;
    use std::fs;

    #[test]
    fn failed_target_retries_independently() {
        let source = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("assets")).unwrap();
        fs::write(source.path().join("SKILL.md"), b"source").unwrap();
        fs::create_dir_all(source.path().join("assets/empty")).unwrap();
        fs::write(source.path().join("assets/a.bin"), [0u8, 255u8]).unwrap();
        let snap = Snapshot::read_selected(source.path()).unwrap();

        let work = tempfile::tempdir().unwrap();
        let good = work.path().join("good");
        fs::create_dir_all(&good).unwrap();
        let bad = work.path().join("bad");

        let good_target = DeliveryTarget {
            id: "good".into(),
            mode: DeliveryMode::NativeProject,
            skills_root: Some(good.clone()),
        };
        let bad_target = DeliveryTarget {
            id: "bad".into(),
            mode: DeliveryMode::NativeGlobal,
            skills_root: Some(bad.clone()),
        };
        let on_demand = DeliveryTarget {
            id: "on-demand".into(),
            mode: DeliveryMode::OnDemand,
            skills_root: None,
        };

        let mut ledger = DeliveryLedger::default();
        let rows = ledger.deliver_selected(
            &snap,
            "demo",
            &[good_target.clone(), bad_target, on_demand, good_target],
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].status, DeliveryStatus::Installed);
        assert_eq!(rows[1].status, DeliveryStatus::Failed);
        assert_eq!(rows[2].status, DeliveryStatus::AwaitingMatch);

        assert_eq!(
            fs::read(good.join("demo/assets/a.bin")).unwrap(),
            [0u8, 255u8]
        );
        assert!(good.join("demo/assets/empty").is_dir());
        fs::write(good.join("demo/SKILL.md"), b"outside edit").unwrap();
        fs::create_dir_all(&bad).unwrap();

        let receipt = ledger.retry_failed(&snap, "demo", "bad").unwrap();
        assert_eq!(receipt.status, DeliveryStatus::Installed);
        assert_eq!(fs::read(bad.join("demo/SKILL.md")).unwrap(), b"source");
        assert_eq!(
            fs::read(good.join("demo/SKILL.md")).unwrap(),
            b"outside edit"
        );
        assert!(ledger.retry_failed(&snap, "demo", "good").is_err());
    }

    #[test]
    fn edited_target_is_preserved_until_baseline_is_restored() {
        let source = tempfile::tempdir().unwrap();
        fs::write(source.path().join("SKILL.md"), b"v1").unwrap();
        let first = Snapshot::read_selected(source.path()).unwrap();

        fs::write(source.path().join("SKILL.md"), b"v2").unwrap();
        let second = Snapshot::read_selected(source.path()).unwrap();

        let destination = tempfile::tempdir().unwrap();
        let target = DeliveryTarget {
            id: "target".into(),
            mode: DeliveryMode::NativeProject,
            skills_root: Some(destination.path().to_path_buf()),
        };

        let mut ledger = DeliveryLedger::default();
        let row = ledger
            .deliver_selected(&first, "demo", std::slice::from_ref(&target))
            .remove(0);
        assert_eq!(row.status, DeliveryStatus::Installed);
        assert_eq!(
            fs::read(destination.path().join("demo/SKILL.md")).unwrap(),
            b"v1"
        );

        fs::write(destination.path().join("demo/SKILL.md"), b"user edit").unwrap();
        let row = ledger
            .deliver_selected(&second, "demo", std::slice::from_ref(&target))
            .remove(0);
        assert_eq!(row.status, DeliveryStatus::Conflict);
        assert_eq!(row.installed_digest, Some(first.digest()));

        fs::write(destination.path().join("demo/SKILL.md"), b"v1").unwrap();
        let receipt = ledger.retry_failed(&second, "demo", "target").unwrap();
        assert_eq!(receipt.status, DeliveryStatus::Installed);
        assert_eq!(
            fs::read(destination.path().join("demo/SKILL.md")).unwrap(),
            b"v2"
        );
    }

    #[test]
    fn foreign_target_never_overwritten() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("SKILL.md"), b"mine").unwrap();
        let s = Snapshot::read_selected(src.path()).unwrap();

        let target_root = tempfile::tempdir().unwrap();
        let dest = target_root.path().join("demo");
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(dest.join("SKILL.md"), b"foreign").unwrap();
        std::fs::write(dest.join("unrelated.txt"), b"keep").unwrap();

        let t = DeliveryTarget {
            id: "native".into(),
            mode: DeliveryMode::NativeProject,
            skills_root: Some(target_root.path().to_path_buf()),
        };
        let mut ledger = DeliveryLedger::default();

        let a = ledger.deliver_selected(&s, "demo", std::slice::from_ref(&t));
        assert_eq!(a[0].status, DeliveryStatus::Conflict);

        assert_eq!(std::fs::read(dest.join("SKILL.md")).unwrap(), b"foreign");
        assert_eq!(std::fs::read(dest.join("unrelated.txt")).unwrap(), b"keep");

        let b = ledger.deliver_selected(&s, "../escape", std::slice::from_ref(&t));
        assert_eq!(b[0].status, DeliveryStatus::Failed);
        assert!(!target_root.path().join("escape").exists());
    }
}

#[cfg(windows)]
mod reparse {
    use super::super::*;
    #[cfg(windows)]
    #[test]
    #[ignore = "requires the explicitly prepared synthetic junction fixture"]
    fn windows_junction_boundary() {
        let fixture = std::path::PathBuf::from(
            std::env::var_os("DINGDONG_SKILL_LINK_FIXTURE")
                .expect("DINGDONG_SKILL_LINK_FIXTURE must be set"),
        );

        let snapshot = Snapshot::read_selected(&fixture.join("ordinary"))
            .expect("ordinary must read successfully");

        assert!(Snapshot::read_selected(&fixture.join("junction")).is_err());
        assert!(Snapshot::read_selected(&fixture.join("selected")).is_err());

        let target = DeliveryTarget {
            id: "linked".into(),
            mode: DeliveryMode::NativeProject,
            skills_root: Some(fixture.join("junction")),
        };

        let mut ledger = DeliveryLedger::default();
        let rows = ledger.deliver_selected(&snapshot, "probe", &[target]);
        assert_eq!(rows[0].status, DeliveryStatus::Failed);

        assert!(!fixture.join("ordinary/probe").exists());
    }
}
mod concurrent {
    use super::super::*;
    #[test]
    fn two_imports_publish_one_complete_object_set() {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path();
        let profile = base.join("profile");
        let source = base.join("source");
        std::fs::create_dir(&profile).unwrap();
        std::fs::create_dir(&source).unwrap();

        std::fs::write(source.join("SKILL.md"), "body").unwrap();
        let asset_path = source.join("assets.bin");
        let deterministic_data = vec![0u8; 131072];
        std::fs::write(&asset_path, &deterministic_data).unwrap();

        let barrier = std::sync::Barrier::new(2);

        let (t1, t2) = std::thread::scope(|scope| {
            let run = || {
                barrier.wait();
                let objects = Objects::profile(&profile).unwrap();
                PackageHistory::import_into(&objects, &source)
                    .unwrap()
                    .current_digest()
                    .to_owned()
            };
            let a = scope.spawn(run);
            let b = scope.spawn(run);
            (a.join().unwrap(), b.join().unwrap())
        });

        assert_eq!(t1, t2);

        let blob_dir = profile.join("skill-objects-v2").join("blobs");
        let entries: Vec<_> = std::fs::read_dir(&blob_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .collect();

        assert_eq!(entries.len(), 2);
        let total_size: u64 = entries
            .iter()
            .map(|e| std::fs::metadata(e.path()).unwrap().len())
            .sum();
        assert_eq!(total_size, 131076);

        let staging = profile.join("skill-objects-v2/staging");
        assert_eq!(std::fs::read(source.join("SKILL.md")).unwrap(), b"body");

        let assets_path = source.join("assets.bin");
        assert_eq!(std::fs::read(&assets_path).unwrap(), deterministic_data);
        assert_eq!(deterministic_data.len(), 131072);

        let snapshot =
            Snapshot::load_manifest(&Objects::open_profile(&profile).unwrap(), &t1).unwrap();

        let mut restored = Vec::new();
        snapshot.copy_file("assets.bin", &mut restored).unwrap();
        assert_eq!(restored, deterministic_data);
        assert_eq!(snapshot.body().unwrap(), "body");

        assert!(staging.exists());
        let entries = std::fs::read_dir(&staging)
            .unwrap()
            .map(|e| e.unwrap())
            .collect::<Vec<_>>();
        assert!(
            entries.iter().all(|e| e.file_type().unwrap().is_dir()),
            "staging must contain only marker directories, no ordinary files"
        );
    }
}
