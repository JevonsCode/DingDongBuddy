use super::{FILENAME, Imported, MAX_FILE_SIZE, Prefs, Values, load};
use crate::skill_packages::open_selected_child;
use anyhow::{Context, Result, ensure};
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
    values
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
    fn voice_and_subagent_preferences_import_without_overwriting_local_choices() -> Result<()> {
        use crate::store::reminders::sources::{SUBAGENTS, Sources, VOICE};
        let old = tempdir()?;
        let target = tempdir()?;
        let store = Store::open(target.path(), false)?;
        let file = old.path().join(DOMAIN);
        let prefs = json!({"flutter.dingdong.agentActivity.notifyCodexVoice":true,
            "flutter.dingdong.agentActivity.notifySubagents":true});
        let mut bytes = Vec::new();
        plist::to_writer_binary(&mut bytes, &prefs)?;
        fs::write(&file, bytes)?;
        store.set_setting(SUBAGENTS, "false")?;
        let original = run(&store, old.path(), Some(&file))?;
        assert_eq!(original.presentation_count, 1);
        assert_eq!(
            Sources::read(&store.db)?,
            Sources {
                voice: true,
                subagents: false
            }
        );
        store.set_setting(VOICE, "false")?;
        assert_eq!(run(&store, old.path(), Some(&file))?.presentation_count, 0);
        assert_eq!(Sources::read(&store.db)?, Sources::default());
        Ok(())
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
        assert!(result.reminder_warnings.is_empty());
        assert!(!format!("{result:?}").contains("synthetic-public"));
        for profile in store.reminder_profiles()? {
            assert_eq!(profile["sound"], "custom");
            let path = store.managed_sound(profile["customSoundPath"].as_str().unwrap())?;
            assert_eq!(
                path,
                target.path().join("sounds").join(format!("{digest}.wav"))
            );
            assert_eq!(fs::read(path)?, wave.as_slice());
        }
        assert_eq!(store.sound_catalog()?[0]["name"], "synthetic-local");
        assert_eq!(run(&store, old.path(), None)?, Imported::default());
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
    fn native_upgrade_keeps_the_download_locally_and_retries_invalid_wavs() -> Result<()> {
        use sha2::{Digest, Sha256};
        let base = tempdir()?;
        let old = base.path().join("legacy");
        let target = base.path().join("profile");
        let prefs = base.path().join(DOMAIN);
        let wave = include_bytes!("../../assets/Sounds/ding-soft.wav");
        let digest = format!("{:x}", Sha256::digest(wave));
        let filename = format!("voice-11-{digest}.wav");
        let file = old.join("Reminder Sounds").join(&filename);
        let reference = format!("/old/mac/Reminder Sounds/{filename}");
        fs::create_dir_all(file.parent().unwrap())?;
        let mut rules = json!({
            "audioLibrary":[{"name":"Fixture","path":format!("Reminder Sounds/{filename}"),"audioSha256":digest,
               "sourceIssue":"https://github.com/JevonsCode/dingdong-voices/issues/11",
               "sourceAuthor":"untrusted-source"}],
            "attentionSound":"sameAsCompletion",
            "profiles":[{"id":"silent","name":"静音","sound":"muted"},
                {"id":"queue","name":"排队","sound":"queueCall"}]
        });
        let write = |rules: &serde_json::Value| {
            plist::to_file_binary(
                &prefs,
                &json!({"flutter.dingdong.selectedSound":"custom","flutter.dingdong.customSoundPath":reference,
                    "flutter.dingdong.agentActivity.notificationRules":rules.to_string()}),
            )
        };
        let store = Store::open(&target, false)?;
        write(&rules)?;
        for bogus in [
            &[][..],
            &wave[..40],
            include_bytes!("../../assets/Sounds/ding-bright.wav").as_slice(),
        ] {
            fs::write(&file, bogus)?;
            let r = run(&store, &old, Some(&prefs))?;
            assert_eq!(r.reminder_audio_count, 0);
            assert!(!r.reminder_warnings.is_empty());
            assert!(!format!("{r:?}").contains("untrusted-source"));
            assert!(store.sound_catalog()?.is_empty());
        }
        fs::write(&file, wave)?;
        rules["audioLibrary"][0]["audioSha256"] = json!("0".repeat(64));
        write(&rules)?;
        assert_eq!(run(&store, &old, Some(&prefs))?.reminder_audio_count, 0);
        rules["audioLibrary"][0]["audioSha256"] = json!(digest);
        write(&rules)?;
        let r = run(&store, &old, Some(&prefs))?;
        assert_eq!((r.reminder_audio_count, r.reminder_count), (1, 1));
        assert!(r.reminder_warnings.is_empty());
        drop(store);
        let store = Store::open(&target, false)?;
        let catalog = store.sound_catalog()?;
        assert_eq!(catalog.len(), 1);
        assert!(catalog[0].get("sourceIssue").is_none());
        assert!(!catalog[0].to_string().contains("untrusted-source"));
        assert_eq!(run(&store, &old, Some(&prefs))?, Imported::default());
        fs::remove_file(file)?;
        let (sound, path) = store.resolve_sound("sameAsCompletion", "", "")?;
        assert_eq!(sound, "custom");
        assert_eq!(fs::read(path.unwrap())?, wave.as_slice());
        let profiles = store.reminder_profiles()?;
        assert!(
            profiles
                .iter()
                .any(|p| p["id"] == "attention" && p["sound"] == "sameAsCompletion")
        );
        assert!(
            profiles
                .iter()
                .any(|p| p["id"] == "silent" && p["sound"] == "muted")
        );
        assert!(
            profiles
                .iter()
                .any(|p| p["id"] == "queue" && p["sound"] == "queueCall")
        );
        Ok(())
    }

    #[test]
    fn reimport_repairs_only_exact_beta2_fallbacks_without_native_edits() -> Result<()> {
        use crate::legacy::upgrade::Source;
        use sha2::{Digest, Sha256};
        let tmp = tempdir()?;
        let old = tmp.path().join("old");
        let dst = tmp.path().join("rust");
        let source = Source::selected(old.clone());
        let wave = include_bytes!("../../assets/Sounds/ding-soft.wav");
        let digest = format!("{:x}", Sha256::digest(wave));
        let public = format!("Reminder Sounds/voice-42-{digest}.wav");
        fs::create_dir_all(old.join("Reminder Sounds"))?;
        let prefs = |sound: &str| {
            let profiles: Vec<_> = ["repair", "changed", "deleted", "unmarked", "later"]
                .into_iter()
                .map(|id| json!({"name":id,"id":id,"sound":sound,"customSoundPath":public}))
                .collect();
            json!({"dingdong.selectedSound":sound,"dingdong.customSoundPath":public,
                "dingdong.agentActivity.notificationRules":json!({
                    "attentionSound":sound,"attentionCustomSoundPath":public,
                    "profiles":profiles
                }).to_string()})
            .to_string()
        };
        fs::write(old.join(FILENAME), prefs("default"))?;
        assert_eq!(source.run(&dst)?.reminder_count, 7);
        let store = Store::open(&dst, false)?;
        // Recreate Beta 2 provenance. One profile was imported after the fix.
        store.db.execute(
            "DELETE FROM imported WHERE section='legacy-reminder-audio-v2' AND id!='later'",
            [],
        )?;
        store.db.execute("UPDATE reminder_profiles SET document=json_set(document,'$.name','本地改名') WHERE id='unmarked'",[])?;
        store.set_reminder_sounds(&json!({"attentionSound":"default"}))?;
        store.change_reminder(&json!({"id":"changed","sound":"muted"}))?;
        store.change_reminder(&json!({"action":"delete","id":"deleted"}))?;
        drop(store);
        fs::write(old.join(FILENAME), prefs("custom"))?;
        let missing = source.run(&dst)?;
        assert_eq!(missing.reminder_count, 0);
        assert_eq!(missing.reminder_warnings.len(), 2);
        fs::write(old.join(&public), wave)?;
        let repaired = source.run(&dst)?;
        assert_eq!(
            (repaired.reminder_count, repaired.reminder_audio_count),
            (2, 1)
        );
        let repeated = source.run(&dst)?;
        assert_eq!(
            (repeated.reminder_count, repeated.reminder_audio_count),
            (0, 0)
        );
        let store = Store::open(&dst, false)?;
        let docs = store.reminder_profiles()?;
        assert_eq!(docs.len(), 6);
        for (id, sound) in [
            ("completion", "custom"),
            ("attention", "default"),
            ("repair", "custom"),
            ("changed", "muted"),
            ("unmarked", "default"),
            ("later", "default"),
        ] {
            let p = docs.iter().find(|p| p["id"] == id).unwrap();
            assert_eq!(p["sound"], sound);
            if sound == "custom" {
                assert_eq!(
                    fs::read(store.managed_sound(p["customSoundPath"].as_str().unwrap())?)?,
                    wave.as_slice()
                );
            }
        }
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
