use super::*;
use dingdong_device_link::wire::{Cipher, data_frame};
use std::{
    net::{TcpListener, TcpStream},
    thread,
};
use tungstenite::{Message as WireFrame, WebSocket};
mod computers;
#[test]
fn congested_device_queue_keeps_module_changes_without_blocking_the_ui() -> Result<()> {
    let (tx, _rx) = mpsc::sync_channel(1);
    let app = Controller {
        tx,
        state: Arc::default(),
        control: Arc::default(),
    };
    app.send(Command::AgentState)?;
    assert!(app.send(Command::AgentState).is_err());
    app.send(Command::ClipboardModeChanged)?;
    assert!(app.control.reload_modules.load(Ordering::Acquire));
    Ok(())
}

fn start_test(dir: PathBuf) -> Result<(Controller, async_channel::Receiver<()>)> {
    let clipboard = DesktopClipboard::Receipt(dir.join("clipboard-receipts.jsonl"));
    Controller::start(dir, clipboard)
}

#[track_caller]
fn until<T>(mut f: impl FnMut() -> Option<T>) -> Result<T> {
    let stop = Instant::now() + Duration::from_secs(10);
    while Instant::now() < stop {
        if let Some(x) = f() {
            return Ok(x);
        }
        thread::sleep(Duration::from_millis(15));
    }
    anyhow::bail!("回环设备操作超时 ({})", std::panic::Location::caller())
}
fn socket(listener: &TcpListener) -> Result<WebSocket<TcpStream>> {
    let (tcp, _) = until(|| listener.accept().ok())?;
    tcp.set_nonblocking(false)?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(tungstenite::accept(tcp)?)
}
fn send(ws: &mut WebSocket<TcpStream>, cipher: &Cipher, message: Value) -> Result<()> {
    ws.send(WireFrame::Text(data_frame(&cipher.seal(&message)?)?.into()))?;
    Ok(())
}
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "requires a test macOS account with an unlocked Keychain"
)]
fn paired_activity_requires_desktop_permission_and_roundtrips_read_status() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Store::open(root.path(), false)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    store.set_setting("phone.relay", &format!("http://{}", listener.local_addr()?))?;
    store.set_setting("phone.companion", "http://127.0.0.1/qa/")?;
    let msg = |id: &str| {
        json!({"source":"QA agent","task":"synthetic task","message":format!("message {id}"),"detail":"示例细节",
        "conversationId":"qa-conversation","notificationKind":"attention","deliveryId":id})
    };
    let old = store
        .notify(&msg("before"))?
        .context("fixture reminder absent")?;
    let (app, _) = start_test(root.path().into())?;
    app.send(Command::Pair)?;
    let pair = Pairing::parse_input(&until(|| app.snapshot().pairing)?)?;
    let cipher = pair.cipher()?;
    let mut ws = socket(&listener)?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"hello","device":{"id":"phone","name":"test","kind":"phone"},
        "vibrationEnabled":false,"agentNotificationsEnabled":true,"agentNotificationKinds":["completion"]}),
    )?;
    assert_eq!(
        read(&mut ws, &cipher)?["permissions"]["receiveAgentNotifications"],
        false
    );
    assert_eq!(read(&mut ws, &cipher)?["type"], "clipboard.snapshot");
    send(
        &mut ws,
        &cipher,
        json!({"type":"settings.update","sharing":true,"agentNotificationsEnabled":true}),
    )?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"agent.seen","activityIds":[old.id.to_string()]}),
    )?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"clipboard.create","requestId":"ordering-barrier","content":"synthetic sync barrier"}),
    )?;
    until(|| (app.snapshot().history_revision == 1).then_some(()))?;
    app.send(Command::AgentEvent(old.id))?;
    app.send(Command::AgentSharing("phone".into(), true))?;
    assert_eq!(read(&mut ws, &cipher)?["type"], "settings.update");
    let snapshot = read(&mut ws, &cipher)?;
    assert_eq!(snapshot["type"], "agent.state");
    assert_eq!(snapshot["completed"][0]["activityId"], old.id.to_string());
    assert_eq!(snapshot["completed"][0]["unseen"], true);
    let next = store
        .notify(&msg("after"))?
        .context("second fixture reminder absent")?;
    app.send(Command::AgentEvent(next.id))?;
    let live = read(&mut ws, &cipher)?;
    assert_eq!(live["type"], "agent.completed");
    assert_eq!(live["activityId"], next.id.to_string());
    assert_eq!(live["silent"], true);
    assert_eq!(live["vibrate"], false);
    assert_eq!(live["reminderColors"][0], "#966500");
    send(
        &mut ws,
        &cipher,
        json!({"type":"agent.seen","readScope":"events","activityIds":[next.id.to_string()]}),
    )?;
    until(|| (app.snapshot().activity_revision == 1).then_some(()))?;
    let seen = read(&mut ws, &cipher)?;
    assert_eq!(seen["type"], "agent.state");
    assert_eq!(seen["completed"][0]["unseen"], false);
    assert_eq!(seen["completed"][1]["activityId"], old.id.to_string());
    assert_eq!(seen["completed"][1]["unseen"], true);

    let before = Preferences::read(&store.db, "phone")?;
    store.set_setting(crate::clipboard_mode::KEY, "true")?;
    app.send(Command::ClipboardModeChanged)?;
    let quiet = read(&mut ws, &cipher)?;
    assert_eq!(quiet["type"], "settings.update");
    assert_eq!(quiet["agentNotificationsEnabled"], false);
    assert_eq!(
        quiet["agentDelivery"],
        crate::clipboard_mode::silent_delivery()
    );
    let cleared = read(&mut ws, &cipher)?;
    assert_eq!(cleared["running"], json!([]));
    assert_eq!(cleared["completed"], seen["completed"]);
    assert!(store.notify(&msg("while-in-clipboard-only"))?.is_none());
    app.send(Command::AgentEvent(next.id))?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"settings.update","agentNotificationsEnabled":false}),
    )?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"agent.seen","activityIds":[old.id.to_string()]}),
    )?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"clipboard.create","requestId":"clipboard-mode-barrier","content":"synthetic clipboard-only text"}),
    )?;
    until(|| (app.snapshot().history_revision == 2).then_some(()))?;
    assert_eq!(app.snapshot().activity_revision, 1);
    assert_eq!(Preferences::read(&store.db, "phone")?, before);
    store.set_setting(crate::clipboard_mode::KEY, "false")?;
    app.send(Command::ClipboardModeChanged)?;
    let restored = read(&mut ws, &cipher)?;
    assert_eq!(restored["type"], "settings.update");
    assert_eq!(restored["agentNotificationsEnabled"], true);
    assert_eq!(read(&mut ws, &cipher)?["completed"], seen["completed"]);
    // Explicitly disabling notification sync must not include any historical
    // event text in the withdrawal. Re-enabling it restores the saved scope.
    Modules {
        notifications: false,
        ..Modules::default()
    }
    .save(&store)?;
    app.send(Command::ClipboardModeChanged)?;
    assert_eq!(read(&mut ws, &cipher)?["agentNotificationsEnabled"], false);
    let empty = read(&mut ws, &cipher)?;
    assert_eq!(empty["completed"], json!([]));
    assert_eq!(empty["running"], json!([]));
    assert_eq!(Preferences::read(&store.db, "phone")?, before);
    Modules {
        clipboard: false,
        ..Modules::default()
    }
    .save(&store)?;
    app.send(Command::ClipboardModeChanged)?;
    assert_eq!(read(&mut ws, &cipher)?["agentNotificationsEnabled"], true);
    assert_eq!(read(&mut ws, &cipher)?["completed"], seen["completed"]);
    send(
        &mut ws,
        &cipher,
        json!({"type":"clipboard.create","requestId":"off","manual":true,"content":"blocked synthetic text"}),
    )?;
    // The later receipt is an ordering barrier on this same connection.
    send(
        &mut ws,
        &cipher,
        json!({"type":"agent.seen","activityIds":[old.id.to_string()]}),
    )?;
    until(|| (app.snapshot().activity_revision == 2).then_some(()))?;
    assert_eq!(read(&mut ws, &cipher)?["type"], "agent.state");
    assert_eq!(app.snapshot().history_revision, 2);
    assert!(
        store
            .list(Section::Clipboard, "blocked synthetic text", "", 1)?
            .is_empty()
    );
    assert!(!root.path().join("clipboard-receipts.jsonl").exists());
    Modules::default().save(&store)?;
    app.send(Command::AgentSharing("phone".into(), false))?;
    assert_eq!(read(&mut ws, &cipher)?["agentNotificationsEnabled"], false);
    assert!(!Preferences::read(&store.db, "phone")?.sharing);
    Ok(())
}
fn read(ws: &mut WebSocket<TcpStream>, cipher: &Cipher) -> Result<Value> {
    let frame: Value = serde_json::from_str(ws.read()?.to_text()?)?;
    assert_eq!(frame["type"], "data");
    cipher.open(frame["payload"].as_str().context("缺少测试密文")?)
}
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "requires a test macOS account with an unlocked Keychain"
)]
fn real_relay_pairs_exchanges_only_selected_items_and_restores_the_same_phone_after_restart()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Store::open(root.path(), false)?;
    let relay = TcpListener::bind(("127.0.0.1", 0))?;
    relay.set_nonblocking(true)?;
    store.set_setting("phone.relay", &format!("http://{}", relay.local_addr()?))?;
    store.set_setting("phone.companion", "http://127.0.0.1/qa/")?;
    for text in [
        "only elected text",
        "untouched unshared",
        "password=synthetic-fixture",
    ] {
        store.capture(text, crate::classify::classify(text), "test")?;
    }
    let id = |raw: &str| -> Result<String> {
        Ok(store.db.query_row(
            "SELECT id FROM items WHERE section='clip' AND body=?",
            [raw],
            |r| r.get(0),
        )?)
    };
    let (public_id, private_id) = (id("only elected text")?, id("password=synthetic-fixture")?);
    let hello = json!({"type":"hello","device":{"id":"qa-phone","name":"现场手机","platform":"android","kind":"phone"}});
    let (app, _signals) = start_test(root.path().into())?;
    app.send(Command::Pair)?;
    let qr = until(|| app.snapshot().pairing)?;
    let pair = Pairing::parse_input(&qr)?;
    let cipher = pair.cipher()?;
    let mut ws = socket(&relay)?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"clipboard.create","content":"before handshake"}),
    )?;
    send(&mut ws, &cipher, hello.clone())?;
    assert_eq!(read(&mut ws, &cipher)?["type"], "welcome");
    assert_eq!(
        read(&mut ws, &cipher)?,
        json!({"type":"clipboard.snapshot","items":[]})
    );
    until(|| app.snapshot().peers.into_iter().find(|p| p.connected))?;
    for (id, expect_secret) in [(&public_id, false), (&private_id, true)] {
        app.send(Command::Share {
            phone: "qa-phone".into(),
            section: Section::Clipboard,
            item: id.clone(),
        })?;
        let payload = read(&mut ws, &cipher)?;
        assert_eq!(payload["type"], "clipboard.upsert");
        assert_eq!(payload["manual"], true);
        assert_eq!(payload["item"]["id"].as_str(), Some(id.as_str()));
        assert_eq!(payload["item"]["sensitive"], expect_secret);
        if expect_secret {
            assert!(
                payload["item"].get("content").is_none()
                    && !payload.to_string().contains("synthetic-fixture")
            );
        } else {
            assert_eq!(payload["item"]["content"], "only elected text");
        }
    }
    let incoming = json!({"type":"clipboard.create","requestId":"request-1","manual":true,"content":"  正文来自手机\n"});
    send(&mut ws, &cipher, incoming.clone())?;
    send(&mut ws, &cipher, incoming)?;
    until(|| (app.snapshot().history_revision == 1).then_some(()))?;
    assert_eq!(store.count(Section::Clipboard)?, 4);
    assert!(id("before handshake").is_err());
    assert!(id("  正文来自手机\n").is_ok());
    for body in [
        json!({"type":"clipboard.create","requestId":"legacy","content":"history only"}),
        json!({"type":"clipboard.create","manual":true,"requestId":"secret","content":"password=synthetic-fixture"}),
        json!({"type":"clipboard.create","manual":true,"content":"untracked"}),
    ] {
        send(&mut ws, &cipher, body)?;
    }
    until(|| (app.snapshot().history_revision == 4).then_some(()))?;
    let receipts = std::fs::read_to_string(root.path().join("clipboard-receipts.jsonl"))?;
    assert_eq!(receipts.lines().count(), 1);
    use sha2::{Digest, Sha256};
    assert_eq!(
        serde_json::from_str::<Value>(&receipts)?["sha256"],
        format!("{:x}", Sha256::digest("  正文来自手机\n"))
    );
    app.send(Command::Pause("qa-phone".into(), true))?;
    until(|| {
        app.snapshot()
            .peers
            .into_iter()
            .find(|p| p.paused && !p.connected)
    })?;
    drop(ws);
    drop(app);
    let (second, _signals) = start_test(root.path().into())?;
    until(|| second.snapshot().peers.into_iter().find(|p| p.paused))?;
    second.send(Command::Pause("qa-phone".into(), false))?;
    let mut ws = socket(&relay)?;
    let mut wrong = hello.clone();
    wrong["device"]["id"] = json!("other");
    send(&mut ws, &cipher, wrong)?;
    send(
        &mut ws,
        &cipher,
        json!({"type":"clipboard.create","content":"wrong identity"}),
    )?;
    send(&mut ws, &cipher, hello)?;
    assert_eq!(read(&mut ws, &cipher)?["type"], "welcome");
    assert_eq!(
        read(&mut ws, &cipher)?,
        json!({"type":"clipboard.snapshot","items":[]})
    );
    for expected in [&public_id, &private_id] {
        let payload = read(&mut ws, &cipher)?;
        assert_eq!(payload["snapshot"], true);
        assert_eq!(payload["manual"], false);
        assert_eq!(payload["item"]["id"].as_str(), Some(expected.as_str()));
        assert!(!payload.to_string().contains("untouched unshared"));
    }
    assert!(id("wrong identity").is_err());
    second.send(Command::Forget("qa-phone".into()))?;
    until(|| second.snapshot().peers.is_empty().then_some(()))?;
    assert!(host::snapshot_ids(&store.db, "qa-phone")?.is_empty());
    Ok(())
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "requires a test macOS account with an unlocked Keychain"
)]
fn reply_withdraws_same_thread_on_wire_and_after_reconnect() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Store::open(root.path(), false)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    store.set_setting("phone.relay", &format!("http://{}", listener.local_addr()?))?;
    store.set_setting("phone.companion", "http://127.0.0.1/qa/")?;
    let (app, _signals) = start_test(root.path().into())?;
    app.send(Command::Pair)?;
    let pair = Pairing::parse_input(&until(|| app.snapshot().pairing)?)?;
    let cipher = pair.cipher()?;
    let connect = || -> Result<_> {
        let mut ws = socket(&listener)?;
        send(
            &mut ws,
            &cipher,
            json!({"type":"hello","device":{"id":"fixture","name":"test","kind":"phone"},
            "agentNotificationsEnabled":true,"agentNotificationKinds":["attention"]}),
        )?;
        assert_eq!(read(&mut ws, &cipher)?["type"], "welcome");
        assert_eq!(read(&mut ws, &cipher)?["type"], "clipboard.snapshot");
        Ok(ws)
    };
    let mut ws = connect()?;
    app.send(Command::AgentSharing("fixture".into(), true))?;
    assert_eq!(read(&mut ws, &cipher)?["type"], "settings.update");
    assert_eq!(read(&mut ws, &cipher)?["type"], "agent.state");
    let mut ids = vec![];
    let start = Instant::now();
    for key in ["one", "two"] {
        let n=store.notify(&json!({"source":"Codex","conversationId":"synthetic","kind":"attention","requestKind":"question",
            "deliveryId":key,"requestId":key,"turnId":key,"message":format!("Question {key}"),"createdAt":chrono::Utc::now()}))?.context("missing attention")?;
        app.send(Command::AgentEvent(n.id))?;
        let live = read(&mut ws, &cipher)?;
        assert_eq!(live["type"], "agent.completed");
        assert_eq!(live["activityId"], n.id.to_string());
        if ids.is_empty() {
            assert_eq!(live["silent"], false);
        }
        ids.push(n.id.to_string());
    }
    assert_eq!(store.pending_count(&store.active_attention()?)?, 1);
    let reply = json!({"source":"Codex","conversationId":"synthetic","phase":"continued","createdAt":chrono::Utc::now()+chrono::Duration::milliseconds(1)});
    let (doc, changed) = store.conversation_progress(&reply)?;
    assert!(changed);
    assert_eq!(doc["affectedCount"], 2);
    assert!(store.active_attention()?.is_empty());
    app.send(Command::AgentState)?;
    let verify = |frame: Value| {
        assert_eq!(frame["type"], "agent.state");
        for id in &ids {
            assert!(
                frame["resolvedActivityIds"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(id))
            );
        }
    };
    verify(read(&mut ws, &cipher)?);
    eprintln!(
        "two live questions and one withdrawal on loopback: {:?}",
        start.elapsed()
    );
    drop(ws);
    until(|| {
        app.snapshot()
            .peers
            .iter()
            .any(|p| !p.connected)
            .then_some(())
    })?;
    let mut reconnected = connect()?;
    verify(read(&mut reconnected, &cipher)?);
    Ok(())
}
