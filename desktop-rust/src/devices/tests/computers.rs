use super::*;
use rusqlite::params;
use sha2::{Digest, Sha256};
use std::{fs, net::SocketAddrV4, path::Path};
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "requires a test macOS account with an unlocked Keychain"
)]
fn original_flutter_saved_devices_import_transactionally_and_keep_permissions() -> Result<()> {
    let old = tempfile::tempdir()?;
    let dir = tempfile::tempdir()?;
    let source = include_bytes!("fixtures/flutter-device-v1.json");
    fs::write(old.path().join(legacy::FILE), source)?;
    let (mut db, _) = fixture(dir.path(), "new-unused-id", "Native chosen name")?;
    db.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip','shared-history','text','fixture','stored text','[]','QA',1)",[])?;
    let imported = crate::legacy::import(&mut db, old.path())?;
    assert_eq!(imported.device_links, 2, "{:?}", imported.device_warning);
    assert!(imported.device_identity);
    assert_eq!(
        db.setting("phone.host_id").as_deref(),
        Some("old-desktop-fixture")
    );
    assert_eq!(
        db.setting("device.localName").as_deref(),
        Some("Native chosen name")
    );
    assert_eq!(storage::identity_name(&db), "Old Windows");
    let computers = storage::computers(&db.db)?;
    let pc = &computers["old-computer"];
    assert!(!pc.credential.host && pc.paused);
    assert_eq!(pc.address.to_string(), "192.168.201.17:45893");
    let detail = &storage::details(&db.db)?["old-computer"];
    assert_eq!(detail.remark, "Machine label");
    assert!(detail.auto && detail.seen > 0);
    let phone = host::phones(&db.db)?.pop().context("restored phone")?;
    assert!(phone.paused);
    assert_eq!(host::credential(&db.db, &phone)?.host_name, "Old Windows");
    let prefs = Preferences::read(&db.db, &phone.id)?;
    assert!(prefs.sharing && prefs.attention && !prefs.vibrate && !prefs.completion);
    assert_eq!(
        legacy::phone_preference(&db.db, &phone.id)?,
        Preference::LocalNetwork
    );
    assert_eq!(
        host::snapshot_ids(&db.db, &phone.id)?,
        vec![("clip".into(), "shared-history".into())]
    );
    let (controller, _) = start_test(dir.path().into())?;
    until(|| (controller.snapshot().peers.len() == 2).then_some(()))?;
    assert!(
        controller
            .snapshot()
            .peers
            .iter()
            .all(|p| !p.connected && p.paused)
    );
    controller.send(Command::Pause(phone.id.clone(), false))?;
    until(|| {
        controller
            .snapshot()
            .peers
            .into_iter()
            .find(|p| p.id == phone.id && !p.paused && !p.connected)
    })?;
    controller.send(Command::Forget("old-computer".into()))?;
    until(|| (controller.snapshot().peers.len() == 1).then_some(()))?;
    let rerun = crate::legacy::import(&mut db, old.path())?;
    assert_eq!(rerun.device_links, 0);
    assert!(storage::computers(&db.db)?.is_empty());
    assert_eq!(fs::read(old.path().join(legacy::FILE))?, source);
    let clean = tempfile::tempdir()?;
    let (mut other, _) = fixture(clean.path(), "unpaired-host", "Empty")?;
    let mut broken: Value = serde_json::from_slice(source)?;
    broken["devices"][1]["secret"] = json!("invalid");
    fs::write(old.path().join(legacy::FILE), serde_json::to_vec(&broken)?)?;
    let invalid = crate::legacy::import(&mut other, old.path())?;
    assert!(invalid.device_warning.is_some());
    assert_eq!(invalid.device_links, 0);
    assert_eq!(
        other.setting("phone.host_id").as_deref(),
        Some("unpaired-host")
    );
    assert_eq!(
        other.db.query_row(
            "SELECT count(*) FROM imported WHERE section LIKE 'device-%'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    Ok(())
}
fn fixture(dir: &Path, id: &str, name: &str) -> Result<(Store, SocketAddrV4)> {
    let addr = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?;
    let store = Store::open(dir, false)?;
    store.set_setting("monitoring", "false")?;
    store.set_setting("device.loopback", &addr.to_string())?;
    store.set_setting("phone.host_id", id)?;
    store.set_setting("device.localName", name)?;
    Ok((store, addr.to_string().parse()?))
}
#[test]
fn hidden_device_history_survives_visible_clear_and_reload() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    storage::init(&store.db)?;
    let mut files = files::Files::load(&store)?;
    for (filename, item) in [
        ("dingdong-resources.json", None),
        ("fixture.json", Some(files::BUNDLE.to_string())),
    ] {
        let path = dir.path().join(filename);
        fs::write(&path, b"synthetic payload")?;
        let frame = files.start(
            &store,
            files::Route {
                peer: "fixture",
                device: "PC",
                version: 2,
                lan: true,
            },
            path,
            item,
        )?;
        files.control(
            &store,
            "fixture",
            frame.value["id"].as_str().unwrap(),
            "cancel",
            false,
        )?;
    }
    drop(files);
    let mut files = files::Files::load(&store)?;
    assert_eq!(files.views().len(), 2);
    for mask in 0..8 {
        let modules = Modules {
            notifications: mask & 1 != 0,
            library: mask & 2 != 0,
            clipboard: mask & 4 != 0,
        };
        assert_eq!(allows_peer(modules, true), mask & 6 != 0);
        assert_eq!(allows_peer(modules, false), mask & 5 != 0);
        for job in files.views() {
            assert_eq!(job.name, "dingdong-resources.json");
            assert_eq!(
                job.visible(modules),
                if job.bundle {
                    modules.library
                } else {
                    modules.clipboard
                }
            );
        }
    }
    Modules {
        library: false,
        ..Modules::default()
    }
    .save(&store)?;
    files.clear_history(&store)?;
    assert_eq!(files.views().len(), 1);
    assert!(files.views()[0].bundle);
    drop(files);
    let mut files = files::Files::load(&store)?;
    assert_eq!(files.views().len(), 1);
    assert!(files.views()[0].bundle);
    Modules {
        clipboard: false,
        ..Modules::default()
    }
    .save(&store)?;
    files.clear_history(&store)?;
    assert!(files.views().is_empty());
    assert_eq!(
        fs::read(dir.path().join("dingdong-resources.json"))?,
        b"synthetic payload"
    );
    Ok(())
}

#[test]
fn queued_files_pause_only_for_their_own_module_and_never_cross_routes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    storage::init(&store.db)?;
    let mut files = files::Files::load(&store)?;
    let route = || files::Route {
        peer: "fixture",
        device: "PC",
        version: 2,
        lan: true,
    };
    let path = dir.path().join("example.txt");
    fs::write(&path, b"synthetic payload")?;
    let clip = files.start(&store, route(), path.clone(), Some("clip".into()))?;
    let bundle = files.start(&store, route(), path.clone(), Some(files::BUNDLE.into()))?;
    let offer = json!({"type":"transfer.offer","id":"incoming","request":"one","name":"fixture.txt","size":8,"fingerprint":"test","resume":true});
    assert_eq!(
        files.handle(&store, "peer", "PC", true, &offer)?[0].value["offset"],
        0
    );
    let modules = Modules {
        clipboard: false,
        ..Modules::default()
    };
    modules.save(&store)?;
    assert!(!files.can_send(&store, &clip, true)?);
    assert!(files.can_send(&store, &bundle, true)?);
    assert!(files.start(&store, route(), path.clone(), None).is_err());
    let chunk =
        json!({"type":"transfer.chunk","id":"incoming","request":"two","itemId":files::BUNDLE});
    assert_eq!(
        files.handle(&store, "peer", "PC", true, &chunk)?[0].value["error"],
        "item_unavailable"
    );
    let mut queued = VecDeque::new();
    files.pause_disabled(&store, modules, &mut queued)?;
    assert_eq!(
        files.views().iter().filter(|j| j.state == "paused").count(),
        2
    );
    assert!(
        files
            .control(
                &store,
                "fixture",
                clip.value["id"].as_str().unwrap(),
                "resume",
                false
            )?
            .is_empty()
    );
    Modules {
        library: false,
        ..Modules::default()
    }
    .save(&store)?;
    assert!(!files.can_send(&store, &bundle, true)?);
    assert!(
        files
            .start(&store, route(), path.clone(), Some(files::BUNDLE.into()))
            .is_err()
    );
    let resumed = files.control(
        &store,
        "fixture",
        clip.value["id"].as_str().unwrap(),
        "resume",
        false,
    )?;
    assert_eq!(resumed.len(), 1);
    assert!(files.can_send(&store, &resumed[0], true)?);
    assert_eq!(fs::read(path)?, b"synthetic payload");
    Ok(())
}

fn count(app: &Controller) -> usize {
    app.snapshot()
        .peers
        .into_iter()
        .filter(|p| p.connected)
        .count()
}
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "requires a test macOS account with an unlocked Keychain"
)]
fn two_desktop_profiles_pair_transfer_reconnect_and_revoke_on_real_tcp() -> Result<()> {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    let (db, addr) = fixture(a.path(), "left", "Synthetic Left")?;
    let (remote, _) = fixture(b.path(), "right", "Synthetic Right")?;
    let (left, _) = start_test(a.path().into())?;
    let (right, _) = start_test(b.path().into())?;
    left.send(Command::ComputerPair)?;
    let first = until(|| left.snapshot().lan_code)?;
    left.send(Command::ComputerCancel)?;
    until(|| left.snapshot().lan_code.is_none().then_some(()))?;
    left.send(Command::ComputerPair)?;
    let code = until(|| left.snapshot().lan_code)?;
    let wrong = if first != code {
        first
    } else {
        format!("{:06}", (code.parse::<u32>()? + 1) % 1_000_000)
    };
    right.send(Command::ComputerJoin {
        address: addr.to_string(),
        code: wrong,
        nearby: None,
    })?;
    until(|| right.snapshot().notice.contains("配对未成功").then_some(()))?;
    assert_eq!(count(&right), 0);
    assert!(left.snapshot().peers.is_empty());
    right.send(Command::ComputerJoin {
        address: addr.to_string(),
        code,
        nearby: None,
    })?;
    until(|| (count(&left) == 1 && count(&right) == 1).then_some(())).with_context(|| {
        let a = left.snapshot();
        let b = right.snapshot();
        format!(
            "host peers {} notice {}; joining peers {} notice {}",
            a.peers.len(),
            a.notice,
            b.peers.len(),
            b.notice
        )
    })?;
    assert!(left.snapshot().lan_code.is_none());
    assert!(left.snapshot().peers[0].computer);
    left.send(Command::Remark("right".into(), "QA desk".into()))?;
    left.send(Command::RenameLocal("Updated Left".into()))?;
    until(|| {
        (left.snapshot().peers[0].remark == "QA desk"
            && left.snapshot().local_name == "Updated Left")
            .then_some(())
    })?;
    left.send(Command::Address("right".into(), "8.8.8.8".into()))?;
    until(|| left.snapshot().notice.contains("IPv4").then_some(()))?;
    let message = "Isolated 2048-bit / AES receipt · synthetic";
    db.capture(message, "text", "fixture")?;
    let id = db.list(Section::Clipboard, message, "", 1)?.remove(0).id;
    left.send(Command::Share {
        phone: "right".into(),
        section: Section::Clipboard,
        item: id.clone(),
    })?;
    until(|| {
        remote
            .list(Section::Clipboard, message, "", 2)
            .ok()
            .filter(|v| v.len() == 1)
    })?;
    let source = a.path().join("witness.bin");
    let content: Vec<u8> = (0..146715).map(|n| ((n * 13) % 251) as u8).collect();
    fs::write(&source, &content)?;
    left.send(Command::SendFile("right".into(), source))?;
    until(|| {
        left.snapshot()
            .transfers
            .into_iter()
            .find(|t| t.state == "completed" && t.sending)
    })?;
    let inbound = until(|| {
        right
            .snapshot()
            .transfers
            .into_iter()
            .find(|t| t.state == "completed" && !t.sending)
    })?;
    assert_eq!(inbound.name, "witness.bin");
    assert_eq!(inbound.version, 2);
    assert_eq!(inbound.bytes, content.len() as u64);
    let receipt = b.path().join("clipboard-receipts.jsonl");
    let receipt = until(|| {
        fs::read_to_string(&receipt)
            .ok()
            .filter(|r| r.lines().count() == 2)
    })?;
    let events = receipt
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(events[0]["kind"], "text");
    assert_eq!(
        events[0]["sha256"],
        format!("{:x}", Sha256::digest(message.as_bytes()))
    );
    assert_eq!(events[1]["kind"], "file");
    assert_eq!(events[1]["formats"], json!(["CF_HDROP"]));
    let file: String = remote.db.query_row(
        "SELECT body FROM items WHERE kind='file' AND title='witness.bin'",
        [],
        |r| r.get(0),
    )?;
    assert!(Path::new(&file).starts_with(b.path()));
    assert_eq!(Sha256::digest(fs::read(file)?), Sha256::digest(&content));
    assert_eq!(
        remote.db.query_row(
            "SELECT count(*) FROM item_meta m WHERE m.section='clip' AND
        EXISTS(SELECT 1 FROM json_each(m.tags) WHERE value='device-origin:left') AND
        EXISTS(SELECT 1 FROM json_each(m.tags) WHERE value='device-origin-computer')",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    let bundle = include_bytes!("../../resource_transfer/fixtures/flutter-library-v2.json");
    let managed = a.path().join("bundle-outbox").join(db.new_id()?);
    fs::create_dir_all(&managed)?;
    let bundle_file = managed.join("dingdong-resources.json");
    fs::write(&bundle_file, bundle)?;
    until(|| left.snapshot().peers[0].bundles.then_some(()))?;
    left.send(Command::SendBundle("right".into(), bundle_file.clone()))?;
    until(|| {
        (right.snapshot().bundle_revision > 0
            && left
                .snapshot()
                .transfers
                .iter()
                .any(|job| job.name == "dingdong-resources.json" && job.state == "completed"))
        .then_some(())
    })?;
    assert_eq!(
        remote.db.query_row(
            "SELECT body FROM library_bundle_inbox WHERE peer='left'",
            [],
            |r| r.get::<_, Vec<u8>>(0)
        )?,
        bundle
    );
    assert!(!bundle_file.exists());
    assert_eq!(
        fs::read_to_string(b.path().join("clipboard-receipts.jsonl"))?
            .lines()
            .count(),
        2
    );
    assert!(!remote.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM items WHERE title='dingdong-resources.json')",
        [],
        |r| r.get::<_, bool>(0)
    )?);
    let key: Vec<u8> = db.db.query_row(
        "SELECT credential FROM computer_devices WHERE id='right'",
        [],
        |r| r.get(0),
    )?;
    assert!(!String::from_utf8_lossy(&key).contains("Synthetic Right"));
    let secret = dingdong_device_link::protected::unprotect(&key)?;
    assert!(
        serde_json::from_slice::<Value>(&secret)?["secret"]
            .as_str()
            .unwrap()
            .len()
            >= 43
    );
    right.send(Command::Pause("left".into(), true))?;
    until(|| (count(&left) == 0 && count(&right) == 0).then_some(()))?;
    right.send(Command::Pause("left".into(), false))?;
    until(|| (count(&left) == 1 && count(&right) == 1).then_some(()))?;
    until(|| {
        right
            .snapshot()
            .peers
            .first()
            .is_some_and(|p| p.name == "Updated Left")
            .then_some(())
    })?;
    drop(left);
    drop(right);
    thread::sleep(Duration::from_millis(850));
    let (left, _) = start_test(a.path().into())?;
    let (right, _) = start_test(b.path().into())?;
    until(|| (count(&left) == 1 && count(&right) == 1).then_some(()))?;
    assert_eq!(left.snapshot().peers[0].remark, "QA desk");
    assert!(
        left.snapshot()
            .transfers
            .iter()
            .any(|t| t.state == "completed")
    );
    left.send(Command::Auto("right".into(), true))?;
    until(|| left.snapshot().peers[0].auto.then_some(()))?;
    db.capture("auto synthetic witness", "text", "fixture")?;
    let auto = db
        .list(Section::Clipboard, "auto synthetic witness", "", 1)?
        .remove(0);
    left.send(Command::NewClipboard(auto.id))?;
    until(|| {
        remote
            .list(Section::Clipboard, "auto synthetic witness", "", 2)
            .ok()
            .filter(|v| v.len() == 1)
    })?;
    // Reverse after reconnect. Origin-tagged receipts must not echo back.
    right.send(Command::Auto("left".into(), true))?;
    until(|| right.snapshot().peers[0].auto.then_some(()))?;
    let receipt = remote
        .list(Section::Clipboard, "auto synthetic witness", "", 1)?
        .remove(0);
    right.send(Command::NewClipboard(receipt.id))?;
    remote.capture("return synthetic witness", "text", "fixture")?;
    let back = remote
        .list(Section::Clipboard, "return synthetic witness", "", 1)?
        .remove(0);
    right.send(Command::NewClipboard(back.id))?;
    until(|| {
        db.list(Section::Clipboard, "return synthetic witness", "", 2)
            .ok()
            .filter(|v| v.len() == 1)
    })?;
    assert_eq!(
        db.list(Section::Clipboard, "auto synthetic witness", "", 2)?
            .len(),
        1
    );
    left.send(Command::Forget("right".into()))?;
    until(|| (left.snapshot().peers.is_empty() && count(&right) == 0).then_some(()))?;
    assert!(!db.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM computer_devices WHERE id=?)",
        ["right"],
        |r| r.get::<_, bool>(0)
    )?);
    left.send(Command::ClearTransfers)?;
    until(|| left.snapshot().transfers.is_empty().then_some(()))?;
    assert_eq!(
        remote.db.query_row(
            "SELECT count(*) FROM items WHERE title='witness.bin'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    Ok(())
}
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "requires a test macOS account with an unlocked Keychain"
)]
fn resume_checks_identity_offsets_hashes_and_receipts_on_disk() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (store, _) = fixture(dir.path(), "window", "Window")?;
    storage::init(&store.db)?;
    let mut files = files::Files::load(&store)?;
    let large = json!({"type":"transfer.offer","id":"large","request":"big-offer","name":"large.bin","size":files::CAP+1,"fingerprint":"qa","resume":true});
    assert_eq!(
        files.handle(&store, "verified", "PC", true, &large)?[0].value["offset"],
        0
    );
    let resumed =
        json!({"type":"transfer.chunk","id":"large","request":"on-a-new-route","offset":0});
    assert_eq!(
        files.handle(&store, "verified", "PC", false, &resumed)?[0].value["error"],
        "waiting_lan"
    );
    let waiting = files.views().into_iter().find(|t| t.id == "large").unwrap();
    assert_eq!(waiting.bytes, 0);
    assert_eq!(waiting.state, "waiting");
    files.control(&store, "verified", "large", "cancel", false)?;
    let large_source = dir.path().join("temporary-large-file.bin");
    fs::File::create(&large_source)?.set_len(files::CAP + 1)?;
    let outbound = files.start(
        &store,
        files::Route {
            peer: "verified",
            device: "PC",
            version: 2,
            lan: true,
        },
        large_source,
        None,
    )?;
    assert!(!files.can_send(&store, &outbound, false)?);
    let blocked = files
        .views()
        .into_iter()
        .find(|t| t.sending && t.peer == "verified")
        .unwrap();
    assert_eq!(blocked.state, "waiting");
    assert!(!blocked.lan);
    files.control(&store, "verified", &blocked.id, "cancel", false)?;
    let payload = vec![42u8; 32 * 1024];
    let mut total = payload.clone();
    total.extend([7, 9]);
    let offer = json!({"type":"transfer.offer","id":"task","request":"offer","name":"../out.bin","size":total.len(),"fingerprint":"synthetic","resume":true});
    let chunk = |off: u64, data: &[u8], req: &str| json!({"type":"transfer.chunk","id":"task","request":req,"offset":off,"data":base64::Engine::encode(&base64::engine::general_purpose::STANDARD,data),"digest":format!("{:x}",Sha256::digest(data))});
    assert_eq!(
        files.handle(&store, "alpha", "Phone", false, &offer)?[0].value["offset"],
        0
    );
    let first = chunk(0, &payload, "chunk-a");
    assert_eq!(
        files.handle(&store, "alpha", "Phone", false, &first)?[0].value["offset"],
        32768
    );
    assert_eq!(
        files.handle(&store, "alpha", "Phone", false, &first)?[0].value["offset"],
        32768
    );
    files.control(&store, "alpha", "task", "pause", false)?;
    assert_eq!(
        files.handle(
            &store,
            "alpha",
            "Phone",
            false,
            &chunk(32768, &[7, 9], "late")
        )?[0]
            .value["error"],
        "paused"
    );
    drop(files);
    let mut files = files::Files::load(&store)?;
    assert_eq!(
        files.handle(&store, "alpha", "Phone", false, &offer)?[0].value["offset"],
        32768
    );
    let mut corrupt = chunk(32768, &[7, 9], "corrupt");
    corrupt["digest"] = json!("wrong");
    assert_eq!(
        files.handle(&store, "alpha", "Phone", false, &corrupt)?[0].value["error"],
        "checksum_failed"
    );
    files.handle(&store, "alpha", "Phone", false, &offer)?;
    assert_eq!(
        files.handle(
            &store,
            "beta",
            "Unpaired",
            false,
            &chunk(32768, &[7, 9], "foreign")
        )?[0]
            .value["error"],
        "restart_required"
    );
    files.handle(
        &store,
        "alpha",
        "Phone",
        false,
        &chunk(32768, &[7, 9], "good"),
    )?;
    let end = json!({"type":"transfer.finish","id":"task","request":"done"});
    assert_eq!(
        files.handle(&store, "alpha", "Phone", false, &end)?[0].value["done"],
        true
    );
    assert_eq!(
        files.handle(&store, "alpha", "Phone", false, &end)?[0].value["done"],
        true
    );
    let path: String = store.db.query_row(
        "SELECT body FROM items WHERE kind='file' AND title='out.bin'",
        [],
        |r| r.get(0),
    )?;
    assert!(Path::new(&path).starts_with(dir.path().join("device-transfers")));
    assert_eq!(fs::read(path)?, total);
    assert_eq!(
        store.db.query_row(
            "SELECT count(*) FROM device_receipts WHERE peer=? AND id=?",
            params!["alpha", "task"],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    Ok(())
}
