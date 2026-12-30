use super::{FILENAME, Imported, MAX_FILE_SIZE, Prefs, Values, load};
use crate::skill_packages::open_selected_child;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::io::{Cursor, ErrorKind, Read};
use std::path::Path;

const DOMAIN: &str = "com.dingdongbuddy.app.plist";

fn read_file(path: &Path) -> Result<Values> {
    let parent = path.parent().context("偏好目录无效")?;
    match path.file_name().and_then(|name| name.to_str()) {
        Some(FILENAME) => load::<true>(parent),
        Some(DOMAIN) => {
            // Binary plist decoding seeks. Bound both the initial and the actual read.
            let file = open_selected_child(parent, DOMAIN)?;
            ensure!(file.metadata()?.len() <= MAX_FILE_SIZE, "文件过大");
            let mut bytes = Vec::new();
            file.take(MAX_FILE_SIZE + 1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 <= MAX_FILE_SIZE, "文件过大");
            let Prefs::<true>(values) = plist::from_reader(Cursor::new(bytes))?;
            Ok(values)
        }
        _ => anyhow::bail!("偏好文件名无效"),
    }
}

// Only the automatic locator supplies a second source. Never look up HOME or
// APPDATA here, so a selected backup cannot acquire the local user's settings.
pub(super) fn merged(folder: &Path, native: Option<&Path>, report: &mut Imported) -> Values {
    let json = folder.join(FILENAME);
    let mut sources = [Some(json.as_path()), native.filter(|p| *p != json)];
    if native
        .and_then(Path::file_name)
        .is_some_and(|name| name == DOMAIN)
    {
        sources.swap(0, 1);
    }
    let mut values = Values::new();
    for path in sources.into_iter().flatten() {
        match read_file(path) {
            Ok(source) => {
                for (key, value) in source {
                    values.entry(key).or_insert(value);
                }
            }
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == ErrorKind::NotFound) => {}
            Err(_) => report
                .presentation_warnings
                .push("无法读取一份旧版偏好设置，其他数据仍可导入。修复后可重试。".into()),
        }
    }
    omit_subscriptions(&mut values, report);
    values
}

fn public_sound(path: &Value) -> bool {
    path.as_str()
        .and_then(|s| s.trim().rsplit(['/', '\\']).next())
        .is_some_and(|name| name.starts_with("voice-"))
}

// The existing audio importer can subscribe to public voices. Upgrades keep
// these profiles with a local default tone, leaving subscription choices alone.
fn omit_subscriptions(values: &mut Values, report: &mut Imported) {
    let mut skipped = false;
    if values
        .get("dingdong.customSoundPath")
        .is_some_and(public_sound)
    {
        values.remove("dingdong.customSoundPath");
        if let Some(sound) = values.get_mut("dingdong.selectedSound")
            && sound.as_str() == Some("custom")
        {
            *sound = Value::from("default");
            skipped = true;
        }
    }
    if let Some(Value::String(raw)) = values.get_mut("dingdong.agentActivity.notificationRules")
        && let Ok(mut rules) = serde_json::from_str::<Value>(raw)
    {
        if let Some(library) = rules.get_mut("audioLibrary").and_then(Value::as_array_mut) {
            let before = library.len();
            library.retain(|item| !public_sound(&item["path"]));
            skipped |= library.len() != before;
        }
        if public_sound(&rules["attentionCustomSoundPath"]) && rules["attentionSound"] == "custom" {
            rules["attentionSound"] = Value::from("default");
            skipped = true;
        }
        if let Some(profiles) = rules.get_mut("profiles").and_then(Value::as_array_mut) {
            for profile in profiles {
                if public_sound(&profile["customSoundPath"])
                    && profile["sound"]
                        .as_str()
                        .is_some_and(|s| s.trim() == "custom")
                {
                    profile["sound"] = Value::from("default");
                    skipped = true;
                }
            }
        }
        if skipped {
            *raw = rules.to_string();
        }
    }
    if skipped {
        report
            .reminder_warnings
            .push("未迁移公共铃声订阅，引用这些铃声的提醒改用默认声音。".into());
    }
}

#[cfg(test)]
mod tests {
    use super::super::read_upgrade;
    use super::*;
    use crate::shortcuts::model::{GLOBAL_KEY, WORKSPACE_KEY, parse_global};
    use crate::store::{Store, activity_policy};
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn run(store: &Store, folder: &Path, native: Option<&Path>) -> Result<Imported> {
        let tx = store.db.unchecked_transaction()?;
        let mut report = Imported::default();
        read_upgrade(&tx, folder, &store.dir, native, false, &mut report)?;
        tx.commit()?;
        Ok(report)
    }

    #[test]
    fn xml_and_binary_without_json_import_only_allowed_fields_and_respect_deletions() -> Result<()>
    {
        for binary in [false, true] {
            let old = tempdir()?;
            let preferences = tempdir()?;
            let target = tempdir()?;
            let store = Store::open(target.path(), false)?;
            let file = preferences.path().join(DOMAIN);
            let doc = json!({
                "flutter.dingdong.panel.themeMode": "light",
                "dingdong.panel.themeMode": "dark",
                "flutter.dingdong.language": "en",
                "dingdong.panel.backgroundOpacity": 0.91,
                "dingdong.agentActivity.groupRepeatedSessions": false,
                "dingdong.agentActivity.countHours": 12,
                "flutter.dingdong.shortcut.openClipboard": r#"{"key":"F8","primary":true}"#,
                "dingdong.shortcut.workspaces": r#"{"library":{"key":"F9","shift":true}}"#,
                "dingdong.agentActivity.notificationRules": json!({
                    "quietHours":{"enabled":true,"startMinute":1300},
                    "profiles":[{"id":"fixture","name":"合成提醒","sound":"muted"}]
                }).to_string(),
                "flutter.dingdong.agentActivity.notifyCompletions": false,
                "dingdong.clipboard.monitoring": true,
                "dingdong.agentApi.allowClipboardContent": true,
                "dingdong.launchAtLogin": true,
                "dingdong.api.port": 4321,
                "dingdong.telemetry.lifecycleConsent": "enabled",
                "dingdong.selection.enabled": true,
                "flutter.dingdong.selection.endpoint": "synthetic-private",
                "dingdong.device.credentials": {"payload":["synthetic-private"]},
                "dingdong.clipboard.maxItems": 20,
                "dingdong.agentActivity.remember": false
            });
            let mut bytes = Vec::new();
            if binary {
                plist::to_writer_binary(&mut bytes, &doc)?;
            } else {
                plist::to_writer_xml(&mut bytes, &doc)?;
            }
            fs::write(&file, &bytes)?;
            assert_eq!(read_file(&file)?.len(), 11);
            let first = run(&store, old.path(), Some(&file))?;
            assert!(first.old_activity_disabled);
            assert!(store.setting(activity_policy::REMEMBER).is_none());
            assert_eq!(first.presentation_count, 6);
            assert_eq!(first.shortcut_count, 2);
            assert_eq!(first.reminder_count, 3);
            assert_eq!(store.setting("theme").as_deref(), Some("dark"));
            assert_eq!(store.setting(crate::locale::KEY).as_deref(), Some("en"));
            assert_eq!(
                store.setting(activity_policy::GROUP).as_deref(),
                Some("false")
            );
            assert_eq!(parse_global(&store.setting(GLOBAL_KEY).unwrap())?.key, "F8");
            assert!(
                store
                    .reminder_profiles()?
                    .iter()
                    .any(|p| p["id"] == "completion" && p["enabled"] == false)
            );
            assert!(!format!("{first:?}").contains("synthetic-private"));
            store.set_setting("theme", "system")?;
            store.db.execute(
                "DELETE FROM settings WHERE key IN (?,?)",
                [crate::locale::KEY, WORKSPACE_KEY],
            )?;
            store.change_reminder(&json!({"action":"delete","id":"fixture"}))?;
            drop(store);
            let store = Store::open(target.path(), false)?;
            assert_eq!(
                run(&store, old.path(), Some(&file))?,
                Imported {
                    old_activity_disabled: true,
                    ..Imported::default()
                }
            );
            assert_eq!(store.setting("theme").as_deref(), Some("system"));
            assert!(store.setting(crate::locale::KEY).is_none());
            assert!(store.setting(WORKSPACE_KEY).is_none());
            assert!(
                store
                    .reminder_profiles()?
                    .iter()
                    .all(|p| p["id"] != "fixture")
            );
            assert_eq!(fs::read(&file)?, bytes);
        }
        Ok(())
    }

    #[test]
    fn manual_backup_is_isolated_and_later_mac_upgrade_only_fills_gaps() -> Result<()> {
        let old = tempdir()?;
        let target = tempdir()?;
        let store = Store::open(target.path(), false)?;
        let file = old.path().join(DOMAIN);
        plist::to_file_xml(
            &file,
            &json!({
                "dingdong.panel.themeMode":"dark", "flutter.dingdong.language":"es"
            }),
        )?;
        fs::write(
            old.path().join(FILENAME),
            json!({
                "dingdong.panel.themeMode":"light","dingdong.panel.defaultTab":"library"
            })
            .to_string(),
        )?;
        let merged = merged(old.path(), Some(&file), &mut Imported::default());
        assert_eq!(merged["dingdong.panel.themeMode"], "dark");
        assert_eq!(merged["dingdong.panel.defaultTab"], "library");
        assert_eq!(run(&store, old.path(), None)?.presentation_count, 2);
        assert!(store.setting(crate::locale::KEY).is_none());
        assert_eq!(run(&store, old.path(), Some(&file))?.presentation_count, 1);
        assert_eq!(store.setting("theme").as_deref(), Some("light"));
        assert_eq!(store.setting(crate::locale::KEY).as_deref(), Some("es"));
        Ok(())
    }

    #[test]
    fn windows_prefers_shared_json_and_supplements_roaming_without_grants() -> Result<()> {
        let old = tempdir()?;
        let appdata = tempdir()?;
        let file = appdata
            .path()
            .join("Jevons")
            .join("DingDong")
            .join(FILENAME);
        let mut report = Imported::default();
        assert!(merged(old.path(), Some(&file), &mut report).is_empty());
        assert_eq!(report, Imported::default());
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(
            &file,
            json!({
                "flutter.dingdong.language":"es", "dingdong.panel.themeMode":"system",
                "dingdong.selection.enabled": true
            })
            .to_string(),
        )?;
        fs::write(
            old.path().join(FILENAME),
            r#"{"flutter.dingdong.panel.themeMode":"light","dingdong.panel.themeMode":"dark","flutter.dingdong.launchAtLogin":true}"#,
        )?;
        let prefs = merged(old.path(), Some(&file), &mut report);
        assert_eq!(prefs.len(), 2);
        assert_eq!(prefs["dingdong.panel.themeMode"], "dark");
        assert_eq!(prefs["dingdong.language"], "es");
        assert_eq!(report, Imported::default());
        Ok(())
    }

    #[test]
    fn public_voices_do_not_subscribe_or_discard_profiles_and_local_sounds() -> Result<()> {
        use sha2::{Digest, Sha256};
        let old = tempdir()?;
        let target = tempdir()?;
        let store = Store::open(target.path(), false)?;
        let wave = include_bytes!("../../assets/Sounds/ding-soft.wav");
        let digest = format!("{:x}", Sha256::digest(wave));
        let public = format!("Reminder Sounds/voice-28-{digest}.wav");
        let local = format!("Reminder Sounds/{digest}.wav");
        fs::create_dir(old.path().join("Reminder Sounds"))?;
        fs::write(old.path().join(&public), wave)?;
        fs::write(old.path().join(&local), wave)?;
        let rules = json!({
            "attentionSound":"custom","attentionCustomSoundPath":public,
            "audioLibrary":[
                {"name":"synthetic-public","path":public,"audioSha256":digest,
                    "sourceIssue":"https://github.com/JevonsCode/dingdong-voices/issues/28"},
                {"name":"synthetic-local","path":local,"audioSha256":digest}
            ],
            "profiles":[{"id":"bell","name":"示例","sound":"custom","customSoundPath":public}]
        });
        fs::write(
            old.path().join(FILENAME),
            json!({
                "dingdong.selectedSound":"custom", "dingdong.customSoundPath":public,
                "dingdong.agentActivity.notificationRules":rules.to_string()
            })
            .to_string(),
        )?;
        let result = run(&store, old.path(), None)?;
        assert_eq!(result.reminder_count, 3);
        assert_eq!(result.reminder_audio_count, 1);
        assert_eq!(result.reminder_warnings.len(), 1);
        assert!(!format!("{result:?}").contains("synthetic-public"));
        assert!(
            store
                .reminder_profiles()?
                .iter()
                .all(|p| p["sound"] == "default")
        );
        assert_eq!(store.sound_catalog()?[0]["name"], "synthetic-local");
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM voice_subscriptions", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }

    #[test]
    fn broken_native_file_warns_without_content_and_allows_repair() -> Result<()> {
        let old = tempdir()?;
        let target = tempdir()?;
        let store = Store::open(target.path(), false)?;
        let file = old.path().join(DOMAIN);
        assert_eq!(run(&store, old.path(), Some(&file))?, Imported::default());
        fs::write(&file, b"bplist00synthetic-private")?;
        fs::write(old.path().join(FILENAME), br#"{"dingdong.language":"en"}"#)?;
        let report = run(&store, old.path(), Some(&file))?;
        assert_eq!(report.presentation_count, 1);
        assert_eq!(report.presentation_warnings.len(), 1);
        assert!(!format!("{report:?}").contains("synthetic-private"));
        fs::File::create(&file)?.set_len(MAX_FILE_SIZE + 1)?;
        assert!(read_file(&file).is_err());
        plist::to_file_binary(&file, &json!({"dingdong.panel.themeMode":"dark"}))?;
        assert_eq!(run(&store, old.path(), Some(&file))?.presentation_count, 1);
        let other = old.path().join("com.dingdongbuddy.app.dev.plist");
        fs::copy(&file, &other)?;
        assert!(read_file(&other).is_err());
        Ok(())
    }
}
