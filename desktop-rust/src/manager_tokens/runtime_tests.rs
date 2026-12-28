use super::{
    background::{self, TokenUsageBackground},
    data,
    model::Source,
    scan,
};
use anyhow::Result;
use std::{
    ffi::OsString,
    fs,
    io::Write,
    path::Path,
    sync::{Arc, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;
fn observed(profile: &Path) -> i64 {
    data::read_native(profile)
        .map(|s| s.days.iter().map(|d| d.events).sum())
        .unwrap_or(-1)
}
fn until(mut valid: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if valid() {
            return;
        }
        thread::sleep(Duration::from_millis(15))
    }
    assert!(valid());
}

#[test]
fn isolated_profile_scans_only_individually_selected_subdirectories() -> Result<()> {
    let p = tempdir()?;
    let elsewhere = tempdir()?;
    let candidates = |k: &str| -> Option<OsString> { Some(p.path().join(k).into_os_string()) };
    let allowed = scan::roots_for(p.path(), true, candidates);
    assert_eq!(allowed.len(), 3);
    assert_eq!(
        allowed[0].1,
        vec![
            p.path().join("CODEX_HOME/sessions"),
            p.path().join("CODEX_HOME/archived_sessions")
        ]
    );
    let ambient = |k: &str| -> Option<OsString> { Some(elsewhere.path().join(k).into_os_string()) };
    assert!(scan::roots_for(p.path(), true, ambient).is_empty());
    let single = scan::roots_for(p.path(), true, |key| {
        if key == "CLAUDE_CONFIG_DIR" {
            return candidates(key);
        }
        if key == "CODEX_HOME" {
            return Some(p.path().join("../private").into_os_string());
        }
        None
    });
    assert_eq!(
        single,
        vec![(
            Source::Claude,
            vec![p.path().join("CLAUDE_CONFIG_DIR/projects")]
        )]
    );
    let two = scan::roots_for(p.path(), true, |key| {
        if key == "CLAUDE_CONFIG_DIR" {
            ambient(key)
        } else {
            candidates(key)
        }
    });
    assert_eq!(two.len(), 2);
    assert!(two.iter().all(|(source, _)| *source != Source::Claude));
    assert!(scan::roots_for(p.path(), true, |_| None).is_empty());
    let default = scan::roots_for(p.path(), false, |k| {
        if k == "USERPROFILE" {
            Some(elsewhere.path().into())
        } else {
            None
        }
    });
    assert_eq!(
        default[1].1,
        vec![elsewhere.path().join(".claude/projects")]
    );
    let guard =
        TokenUsageBackground::with_roots(p.path().into(), vec![], false, Duration::from_millis(25));
    background::refresh(p.path(), &Arc::new(AtomicBool::new(false)))?;
    drop(guard);
    assert!(!p.path().join("manager-token-usage.sqlite").exists());
    Ok(())
}
#[test]
fn held_background_metering_starts_pauses_and_resumes_without_opening_token_page() -> Result<()> {
    let p = tempdir()?;
    let source = p.path().join("synthetic");
    fs::create_dir(&source)?;
    let file = source.join("messages.jsonl");
    let append = |id: usize| -> Result<()> {
        let v = serde_json::json!({"type":"assistant","sessionId":"temporary","requestId":format!("response-{id}"),"timestamp":"2026-02-05T11:01:00Z","message":{"usage":{"input_tokens":3,"output_tokens":1}}});
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)?;
        writeln!(f, "{v}")?;
        Ok(())
    };
    append(1)?;
    let mut service = TokenUsageBackground::with_roots(
        p.path().into(),
        vec![(Source::Claude, vec![source])],
        true,
        Duration::from_millis(40),
    );
    background::refresh(p.path(), &Arc::new(AtomicBool::new(false)))?;
    assert!(!p.path().join("manager-token-usage.sqlite").exists());
    service.set_clipboard_only(false);
    until(|| observed(p.path()) == 1);
    service.set_clipboard_only(true);
    append(2)?;
    background::refresh(p.path(), &Arc::new(AtomicBool::new(false)))?;
    thread::sleep(Duration::from_millis(180));
    assert_eq!(observed(p.path()), 1);
    service.set_clipboard_only(false);
    until(|| observed(p.path()) == 2);
    service.set_clipboard_only(false);
    append(3)?;
    until(|| observed(p.path()) == 3);
    drop(service);
    append(4)?;
    background::refresh(p.path(), &Arc::new(AtomicBool::new(false)))?;
    thread::sleep(Duration::from_millis(100));
    assert_eq!(observed(p.path()), 3);
    Ok(())
}
#[test]
fn legacy_global_inclusion_is_independent_of_model_configuration_and_never_reverts() -> Result<()> {
    let old = tempdir()?;
    let native = tempdir()?;
    let mut store = crate::store::Store::open(native.path(), false)?;
    let fake = serde_json::json!({"includeInternalInGlobal":true,"providerEndpoint":"synthetic-invalid","unrelated":"DO-NOT-IMPORT-AS-A-PREFERENCE"});
    fs::write(
        old.path().join("shared_preferences.json"),
        serde_json::to_vec(
            &serde_json::json!({"dingdong.aiCompanion.settings.v1":fake.to_string()}),
        )?,
    )?;
    let a = crate::legacy::import(&mut store, old.path())?;
    assert_eq!(a.presentation_count, 1);
    assert_eq!(
        store.setting("tokens.includeInternalInGlobal").as_deref(),
        Some("true")
    );
    assert!(store.setting("dingdong.aiCompanion.settings.v1").is_none());
    store.set_setting("tokens.includeInternalInGlobal", "false")?;
    let b = crate::legacy::import(&mut store, old.path())?;
    assert_eq!(b.presentation_count, 0);
    assert_eq!(
        store.setting("tokens.includeInternalInGlobal").as_deref(),
        Some("false")
    );
    store.db.execute(
        "DELETE FROM settings WHERE key='tokens.includeInternalInGlobal'",
        [],
    )?;
    crate::legacy::import(&mut store, old.path())?;
    assert!(store.setting("tokens.includeInternalInGlobal").is_none());
    Ok(())
}
