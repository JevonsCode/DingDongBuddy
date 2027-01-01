use super::model::*;
use crate::store::Store;
use serde_json::json;
use tempfile::tempdir;
const MAC: bool = cfg!(target_os = "macos");
fn native_label<'a>(mac: &'a str, other: &'a str) -> &'a str {
    if MAC { mac } else { other }
}
fn make_chord(key: &str, first: &str, second: &str, third: &str, fourth: &str) -> Chord {
    let flags = [first, second, third, fourth];
    Chord::from_physical(
        key,
        flags.contains(&"Ctrl"),
        flags.contains(&"Win"),
        flags.contains(&"Alt"),
        flags.contains(&"Shift"),
    )
    .unwrap()
}
#[test]
fn native_default_primary_shift_v() {
    let chord = make_chord("V", native_label("Win", "Ctrl"), "Shift", "", "");
    assert_eq!(chord.label(), native_label("⌘⇧V", "Ctrl+Shift+V"));
    assert_eq!(chord, Chord::global_default());
    assert_eq!(chord.vk(), Some(0x56));
    assert_eq!(chord.modifiers(), if MAC { 8 | 4 } else { 2 | 4 });
    let secondary = make_chord("V", native_label("Ctrl", "Win"), "Shift", "", "");
    assert!(secondary.secondary && !secondary.primary);
    assert_eq!(secondary.label(), native_label("⌃⇧V", "Win+Shift+V"));
    assert!(!chord.matches(&secondary));
}
#[test]
fn exact_focus_chords_not_shift_alt() {
    let alt_q = make_chord("Q", "Alt", "", "", "");
    let shift_alt_q = make_chord("Q", "Alt", "", "", "Shift");
    assert_eq!(alt_q.label(), native_label("⌥Q", "Alt+Q"));
    assert_eq!(shift_alt_q.label(), native_label("⌥⇧Q", "Alt+Shift+Q"));
    assert!(!alt_q.matches(&shift_alt_q));
    assert!(!shift_alt_q.matches(&alt_q));

    let alt_w = make_chord("W", "Alt", "", "", "");
    let alt_e = make_chord("E", "Alt", "", "", "Shift");
    assert_eq!(alt_w.label(), native_label("⌥W", "Alt+W"));
    assert_eq!(alt_e.label(), native_label("⌥⇧E", "Alt+Shift+E"));
    assert_eq!(alt_e.vk(), Some(0x45));
    assert_eq!(alt_e.modifiers(), 1 | 4);
    assert!(!alt_w.matches(&alt_e));
    for (i, key) in ["Q", "W", "E"].iter().enumerate() {
        assert!(Chord::workspace_default(i).matches(&make_chord(
            key,
            native_label("Ctrl", "Alt"),
            "",
            "",
            ""
        )));
        assert_eq!(
            Chord::workspace_default(i).label(),
            format!("{}{key}", native_label("⌃", "Alt+"))
        );
    }
}
#[test]
fn supported_map_upper_lower_and_function_keys() {
    let supported = [
        "F1",
        "F2",
        "F3",
        "F4",
        "F5",
        "F6",
        "F7",
        "F8",
        "F9",
        "F10",
        "F11",
        "F12",
        "Return",
        "numpadenter",
        "Space",
        " ",
        "0",
        "1",
        "2",
        "3",
        "4",
        "5",
        "6",
        "7",
        "8",
        "9",
        "Up",
        "Down",
        "Left",
        "Right",
        "A",
        "B",
        "C",
        "D",
        "E",
        "F",
        "G",
        "H",
        "I",
        "J",
        "K",
        "L",
        "M",
        "N",
        "O",
        "P",
        "Q",
        "R",
        "S",
        "T",
        "U",
        "V",
        "W",
        "X",
        "Y",
        "Z",
        "a",
        "b",
        "c",
        "d",
        "e",
        "f",
        "g",
        "h",
        "i",
        "j",
        "k",
        "l",
        "m",
        "n",
        "o",
        "p",
        "q",
        "r",
        "s",
        "t",
        "u",
        "v",
        "w",
        "x",
        "y",
        "z",
    ];
    for key in ["F0", "F01", "F13", "tab", "-"] {
        assert!(Chord::record(key, true, false, false, false).is_err());
    }
    for key in supported {
        let chord = make_chord(key, "Ctrl", "", "", "");
        assert!(chord.vk().is_some(), "vk missing for {}", key);
        assert_eq!(parse_global(&chord.global_json().unwrap()).unwrap(), chord);
    }
}
#[test]
fn reserved_and_overlapping_workspace_chords() {
    let cfg = Config::default();
    let primary = native_label("Win", "Ctrl");
    for (key, a, b) in [
        ("F", primary, ""),
        ("R", primary, ""),
        ("1", primary, "Shift"),
        ("9", primary, "Alt"),
        ("Up", "Alt", ""),
        ("Down", "Win", ""),
        ("Return", "Ctrl", ""),
        ("Space", "Alt", ""),
        (native_label("Q", "F4"), native_label("Win", "Alt"), ""),
    ] {
        assert!(
            cfg.validate_change(Some(0), &make_chord(key, a, b, "", ""))
                .is_err(),
            "{key}"
        );
    }
    for (key, a, b) in [
        ("F", "Ctrl", "Shift"),
        ("F4", "Alt", "Shift"),
        ("0", "Ctrl", ""),
        ("Left", "Win", ""),
        (native_label("F4", "Q"), native_label("Alt", "Win"), ""),
    ] {
        assert!(
            cfg.validate_change(Some(0), &make_chord(key, a, b, "", ""))
                .is_ok(),
            "{key}"
        );
    }
    assert!(
        cfg.validate_change(
            None,
            &make_chord("Q", native_label("Ctrl", "Alt"), "", "", "")
        )
        .is_err()
    );
    assert!(
        cfg.validate_change(
            Some(1),
            &make_chord("Q", native_label("Ctrl", "Alt"), "", "", "")
        )
        .is_err()
    );
    assert!(cfg.validate_change(Some(0), &cfg.global).is_err());
    assert!(cfg.validate_change(Some(0), &cfg.workspaces[0]).is_ok());
    assert!(cfg.validate_change(Some(9), &cfg.workspaces[0]).is_err());
    assert!(
        parse_workspaces(native_label(
            r#"{"today":{"key":"W","secondary":true}}"#,
            r#"{"today":{"key":"W","alt":true}}"#
        ))
        .is_err()
    );
    assert!(parse_global(r#"{"key":"A","automaticModifier":true}"#).is_err());
}
#[test]
fn numbered_paste_and_workspace_bindings_survive_upgrade() {
    for digit in 1..=9 {
        let key = digit.to_string();
        for alt in [false, true] {
            assert!(
                Chord::record(&key, true, false, alt, false)
                    .unwrap()
                    .reserved_workspace()
            );
        }
        let settings =
            json!({"today":{"key":key, "primary":true}, "library":{"key":"F8","alt":true}})
                .to_string();
        assert!(parse_workspaces(&settings).is_err());
        assert_eq!(saved_workspaces(&settings).is_ok(), MAC);
        if MAC {
            assert_eq!(saved_workspaces(&settings).unwrap()[1].label(), "⌥F8");
        }
    }
    assert_eq!(make_chord("W", "Win", "", "", "").reserved_workspace(), MAC);
    assert!(
        !Chord::record("1", false, true, false, false)
            .unwrap()
            .reserved_workspace()
    );
}
#[test]
fn only_mac_global_binding_allows_explicit_disable() {
    let disabled = Chord::default();
    let config = Config::default();
    assert_eq!(config.validate_change(None, &disabled).is_ok(), MAC);
    assert!(config.validate_change(Some(0), &disabled).is_err());
    assert_eq!(parse_global(r#"{"disabled": true}"#).is_ok(), MAC);
    if MAC {
        assert_eq!(
            parse_global(&disabled.global_json().unwrap()).unwrap(),
            disabled
        );
    }
    for raw in ["{}", r#"{"disabled":false}"#, r#"{"key":""}"#] {
        assert!(parse_global(raw).is_err());
    }
}
fn source() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/shared_preferences.json")).unwrap()
}
#[test]
fn original_flutter_migrates_only_selected_two_keys_and_remains_idempotent() -> anyhow::Result<()> {
    let old = tempdir()?;
    let profile = tempdir()?;
    let mut store = Store::open(profile.path(), false)?;
    let path = old.path().join("shared_preferences.json");
    let original = include_bytes!("fixtures/shared_preferences.json");
    std::fs::write(&path, original)?;
    let result = crate::legacy::import(&mut store, old.path())?;
    assert_eq!(result.shortcut_count, 2);
    assert!(result.shortcut_warnings.is_empty());
    assert!(result.shortcut_global_written && result.shortcut_workspaces_written);
    let ws = parse_workspaces(&store.setting(WORKSPACE_KEY).unwrap())?;
    assert_eq!(
        parse_global(&store.setting(GLOBAL_KEY).unwrap())?.label(),
        native_label("⌘⌥⇧F8", "Ctrl+Alt+Shift+F8")
    );
    assert_eq!(
        ws.iter().map(Chord::label).collect::<Vec<_>>(),
        if MAC {
            ["⌃⇧←", "⌘⌥F10", "⌃E"]
        } else {
            ["Win+Shift+←", "Ctrl+Alt+F10", "Alt+E"]
        }
    );
    assert_eq!(store.setting("synthetic_unrelated"), None);
    let leaked:bool=store.db.query_row("SELECT EXISTS(SELECT 1 FROM settings WHERE instr(value,'synthetic-unrelated-data')>0 OR instr(key,'synthetic_unrelated')>0)",[],|r|r.get(0))?;
    assert!(!leaked);
    assert_eq!(std::fs::read(&path)?, original);
    store
        .db
        .execute("DELETE FROM settings WHERE key=?", [GLOBAL_KEY])?;
    assert_eq!(
        crate::legacy::import(&mut store, old.path())?.shortcut_count,
        0
    );
    assert!(store.setting(GLOBAL_KEY).is_none());
    Ok(())
}
#[test]
fn malformed_values_stay_retryable_and_native_customization_wins() -> anyhow::Result<()> {
    let old = tempdir()?;
    let profile = tempdir()?;
    let mut store = Store::open(profile.path(), false)?;
    let path = old.path().join("shared_preferences.json");
    let mut input = source();
    input[GLOBAL_KEY] = json!(17);
    std::fs::write(&path, serde_json::to_vec(&input)?)?;
    let first = crate::legacy::import(&mut store, old.path())?;
    assert_eq!(first.shortcut_count, 1);
    assert_eq!(first.shortcut_warnings.len(), 1);
    assert!(!first.to_string().contains("synthetic-unrelated-data"));
    std::fs::write(&path, serde_json::to_vec(&source())?)?;
    assert_eq!(
        crate::legacy::import(&mut store, old.path())?.shortcut_count,
        1
    );
    let other = tempdir()?;
    let mut custom = Store::open(other.path(), false)?;
    let chosen = Chord::record("F7", false, true, false, true)?.global_json()?;
    custom.set_setting(GLOBAL_KEY, &chosen)?;
    assert_eq!(
        crate::legacy::import(&mut custom, old.path())?.shortcut_count,
        1
    );
    assert_eq!(custom.setting(GLOBAL_KEY), Some(chosen));
    std::fs::write(&path, b"{broken")?;
    let third = tempdir()?;
    let mut malformed = Store::open(third.path(), false)?;
    assert_eq!(
        crate::legacy::import(&mut malformed, old.path())?
            .shortcut_warnings
            .len(),
        1
    );
    Ok(())
}

#[test]
fn live_import_rolls_back_only_shortcuts_that_cannot_be_activated() -> anyhow::Result<()> {
    use super::{Shortcuts, Target};
    let old = tempdir()?;
    let profile = tempdir()?;
    let mut store = Store::open(profile.path(), false)?;
    let path = old.path().join("shared_preferences.json");
    let mut input = source();
    let previous = Config::default();
    let mut trial = previous.clone();
    trial.workspaces[0] = previous.global.clone();
    input[WORKSPACE_KEY] = json!(trial.workspace_json()?);
    std::fs::write(&path, serde_json::to_vec(&input)?)?;
    let report = crate::legacy::import(&mut store, old.path())?;
    assert_eq!(report.shortcut_count, 2);
    let mut runtime = Shortcuts {
        config: previous.clone(),
        host: None,
        problem: String::new(),
        failed_registration: None,
    };
    assert!(runtime.apply_imported(&store, true, true).is_err());
    assert_eq!(runtime.config, previous);
    assert!(store.setting(GLOBAL_KEY).is_none() && store.setting(WORKSPACE_KEY).is_none());
    std::fs::write(&path, serde_json::to_vec(&source())?)?;
    assert_eq!(
        crate::legacy::import(&mut store, old.path())?.shortcut_count,
        2
    );
    assert!(runtime.apply_imported(&store, true, true).is_err());
    assert!(store.setting(GLOBAL_KEY).is_none());
    let saved = parse_workspaces(&store.setting(WORKSPACE_KEY).unwrap())?;
    assert_eq!(runtime.config.workspaces, saved);
    let new = Chord::record("F7", true, false, true, false)?;
    runtime.change(&store, Target::Workspace(2), new.clone())?;
    assert_eq!(
        parse_workspaces(&store.setting(WORKSPACE_KEY).unwrap())?[2],
        new
    );
    runtime.change(&store, Target::Workspace(2), Chord::workspace_default(2))?;
    assert!(parse_workspaces(&store.setting(WORKSPACE_KEY).unwrap())?[2].automatic_modifier);
    assert_eq!(
        crate::legacy::import(&mut store, old.path())?.shortcut_count,
        1
    );
    Ok(())
}
