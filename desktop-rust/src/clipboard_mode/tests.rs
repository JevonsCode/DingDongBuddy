use super::{KEY, enabled};
use crate::{
    bridge::{stdio::request, transport::Service},
    platform::Event,
    store::Store,
};
use anyhow::Result;
use serde_json::json;

#[test]
fn clipboard_mode_keeps_history_and_qr_views_and_closes_agent_panels() {
    use crate::{panel::Page, store::Section};
    assert!(Page::Manager.available_in_clipboard_mode());
    assert!(Page::Settings.available_in_clipboard_mode());
    assert!(Page::Devices.available_in_clipboard_mode());
    assert!(
        Page::Qr(
            qrcode::QrCode::new("sample").unwrap().into(),
            Section::Clipboard
        )
        .available_in_clipboard_mode()
    );
    assert!(
        Page::Qr(
            qrcode::QrCode::new("sample").unwrap().into(),
            Section::Archive
        )
        .available_in_clipboard_mode()
    );
    assert!(
        !Page::Qr(
            qrcode::QrCode::new("sample").unwrap().into(),
            Section::Library
        )
        .available_in_clipboard_mode()
    );
    assert!(!Page::Agents.available_in_clipboard_mode());
    assert!(!Page::Reminders.available_in_clipboard_mode());
}

#[test]
fn clipboard_only_live_api_replaces_agent_resources_and_restores_saved_permissions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    store.set_setting(crate::store::clipboard_api::PERMISSION, "true")?;
    store.capture("synthetic example-only clipboard body", "text", "QA")?;
    let (notify, events) = async_channel::unbounded();
    let _service = Service::start(dir.path(), 0, notify)?;
    let call = |method: &str, path: &str, input: &serde_json::Value| {
        request(dir.path(), method, path, input)
    };
    let full = json!({"includeContent":"true"});
    assert_eq!(call("GET", "/clipboard/history", &full)?.0, 200);
    let old = call("POST", "/agent/bridge", &json!({"task":"synthetic task"}))?.1;
    store.set_setting(KEY, "true")?;
    let bridge = call(
        "POST",
        "/agent/bridge",
        &json!({"knownHash":old["hash"],"acceptDelta":true,"task":"withheld"}),
    )?;
    assert_eq!(bridge, (200, super::empty_catalog()));
    assert_eq!(
        call("POST", "/ding", &json!({"message":"hidden activity"}))?.1["status"],
        "suppressed"
    );
    assert_eq!(store.recent_count()?, 0);
    assert!(store.notify(&json!({"message":"offline hook"}))?.is_none());
    assert_eq!(call("GET", "/agent/skills/file", &json!({}))?.0, 403);
    assert_eq!(
        call("POST", "/agent/conversation/opened", &json!({}))?.1["acknowledgedCount"],
        0
    );
    assert_eq!(call("GET", "/clipboard/history", &full)?.0, 403);
    let metadata = call("GET", "/clipboard/history", &json!({}))?;
    assert_eq!(metadata.0, 200);
    assert!(
        !metadata
            .1
            .to_string()
            .contains("synthetic example-only clipboard body")
    );
    assert_eq!(call("POST", "/ui/show", &json!({"tab":"library"}))?.0, 403);
    assert_eq!(
        call("POST", "/ui/show", &json!({"tab":"clipboard"}))?.1["tab"],
        "clipboard"
    );
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::ShowWorkspace(2)))
    );
    assert!(enabled(&Store::reader(dir.path())?));
    store.set_setting(KEY, "false")?;
    assert_eq!(call("GET", "/clipboard/history", &full)?.0, 200);
    assert_ne!(
        call(
            "POST",
            "/agent/bridge",
            &json!({"knownHash":"clipboard-only","acceptDelta":true})
        )?
        .1["hash"],
        "clipboard-only"
    );
    assert_eq!(
        store
            .setting(crate::store::clipboard_api::PERMISSION)
            .as_deref(),
        Some("true")
    );
    Ok(())
}

#[test]
fn modules_roundtrip_restart_preserves_pause_permissions_and_existing_records() -> Result<()> {
    use super::{Mode, Modules};
    let profile = tempfile::tempdir()?;
    let store = Store::open(profile.path(), false)?;
    store.set_setting(KEY, "true")?;
    store.set_setting("monitoring", "false")?;
    store.set_setting(crate::store::clipboard_api::PERMISSION, "true")?;
    store.capture("module fixture", "text", "QA")?;
    let mode = Mode::new(Modules::load(&store));
    assert_eq!(mode.modules(), Modules::legacy(true));
    assert!(!Modules::explicit(&store.db)?);
    for bits in 0..8 {
        let modules = Modules::from_bits(bits);
        let live = mode.clone();
        modules.save(&store)?;
        mode.set_modules(modules);
        assert_eq!(live.modules(), modules);
        let reader = Store::reader(profile.path())?;
        assert_eq!(Modules::read(&reader.db)?, modules);
        assert!(!modules.monitoring(&reader));
        assert_eq!(
            reader
                .setting(crate::store::clipboard_api::PERMISSION)
                .as_deref(),
            Some("true")
        );
        assert_eq!(reader.setting("monitoring").as_deref(), Some("false"));
        assert_eq!(reader.setting(KEY).as_deref(), Some("true"));
        assert_eq!(
            reader
                .db
                .query_row("SELECT COUNT(*) FROM items WHERE section='clip'", [], |r| r
                    .get::<_, i64>(0))?,
            1
        );
        if !modules.clipboard {
            store.capture("disabled test", "text", "QA")?;
            assert_eq!(
                store
                    .db
                    .query_row("SELECT COUNT(*) FROM items WHERE section='clip'", [], |r| r
                        .get::<_, i64>(0))?,
                1
            );
        }
    }
    assert!(Modules::explicit(&store.db)?);
    store.set_setting("monitoring", "true")?;
    for bits in 0..8 {
        let m = Modules::from_bits(bits);
        assert_eq!(m.monitoring(&store), m.clipboard);
    }
    store.set_setting(super::MODULES, "8")?;
    assert!(Modules::read(&store.db).is_err());
    assert_eq!(Modules::load(&store).count(), 0);
    Ok(())
}

#[test]
fn module_navigation_never_routes_to_a_disabled_page() {
    use super::Modules;
    use crate::{panel::Page, store::Section};
    for bits in 0..8 {
        let m = Modules::from_bits(bits);
        let tabs: Vec<_> = (0..3).filter(|i| m.allows(*i)).collect();
        assert_eq!(m.count(), tabs.len());
        for i in 0..=3 {
            assert_eq!(
                m.active(i),
                if tabs.contains(&i) {
                    Some(i)
                } else {
                    tabs.first().copied()
                }
            );
        }
        for (n, tab) in tabs.into_iter().enumerate() {
            assert_eq!(m.position(tab), n as f32);
        }
        assert!(Page::Settings.available(m));
        assert_eq!(Page::Reminders.available(m), m.notifications);
        assert_eq!(Page::Manager.available(m), bits != 0);
        assert_eq!(
            Page::Qr(
                qrcode::QrCode::new("fixture").unwrap().into(),
                Section::Archive
            )
            .available(m),
            m.clipboard
        );
        assert_eq!(Page::New.available(m), m.library);
        assert_eq!(Page::AgentApi.available(m), m.library || m.notifications);
    }
}

#[test]
fn flutter_mode_import_survives_reopen_and_explicit_local_change() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let source = tempfile::tempdir()?;
    std::fs::write(
        source.path().join("shared_preferences.json"),
        r#"{"dingdong.mode.clipboardOnly":true}"#,
    )?;
    let mut store = Store::open(profile.path(), false)?;
    assert!(!enabled(&store));
    crate::legacy::import(&mut store, source.path())?;
    assert!(enabled(&Store::reader(profile.path())?));
    store.set_setting(KEY, "false")?;
    crate::legacy::import(&mut store, source.path())?;
    assert!(!enabled(&Store::reader(profile.path())?));
    Ok(())
}
