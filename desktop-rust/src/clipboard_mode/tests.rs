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
    assert!(Page::Qr("sample".into(), Section::Clipboard).available_in_clipboard_mode());
    assert!(Page::Qr("sample".into(), Section::Archive).available_in_clipboard_mode());
    assert!(!Page::Qr("sample".into(), Section::Library).available_in_clipboard_mode());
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
