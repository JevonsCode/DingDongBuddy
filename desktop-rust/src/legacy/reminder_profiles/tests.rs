use crate::{legacy, store::Store};
use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use tempfile::tempdir;

fn fixture(storage: &Path, rules: &Value) -> Result<()> {
    fs::create_dir_all(storage)?;
    fs::write(
        storage.join("shared_preferences.json"),
        json!({"dingdong.agentActivity.notificationRules": rules.to_string()}).to_string(),
    )?;
    Ok(())
}

fn pcm() -> Vec<u8> {
    include_bytes!("../../../assets/Sounds/ding-soft.wav").to_vec()
}

fn hash(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    let digest = h.finalize();
    format!("{:x}", digest)
}

#[test]
fn retained_native_changes_order_and_once() -> Result<()> {
    let tmp = tempdir()?;
    let old = tmp.path().join("old");
    let mut store = Store::open(&tmp.path().join("native"), false)?;
    store.change_reminder(
        &json!({"id": "local_only", "name": "相同名称", "description": "本地说明"}),
    )?;
    store.set_reminder_sounds(&json!({"completionSound": "muted"}))?;
    fixture(
        &old,
        &json!({"profiles": [{"id": "one", "name": "一次", "temporary": true}, {"id": "long", "name": "长期"}, {"id": "foreign", "name": "相同名称"}, {"id": "local_only", "name": "外来名字"}, {"id": "bad#BODY_SECRET", "name": "private mistake"}], "profileOrder": ["one", "attention", "long", "completion"]}),
    )?;
    let result = legacy::import(&mut store, &old)?;
    assert_eq!(result.reminder_count, 3);
    assert_eq!(result.reminder_warnings.len(), 1);
    assert!(!result.reminder_warnings[0].contains("BODY_SECRET"));
    assert!(!result.reminder_warnings[0].contains("private"));
    let docs = store.reminder_profiles()?;
    let ids: Vec<&str> = docs.iter().map(|d| d["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        ["one", "attention", "long", "completion", "local_only"]
    );
    assert_eq!(
        docs.iter().find(|d| d["id"] == "completion").unwrap()["sound"]
            .as_str()
            .unwrap(),
        "muted"
    );
    assert_eq!(
        docs.iter()
            .find(|d| d["id"].as_str().unwrap() == "local_only")
            .unwrap()["description"]
            .as_str()
            .unwrap(),
        "本地说明"
    );
    store.change_reminder(&json!({"action": "delete", "id": "long"}))?;
    assert!(store.notify(&json!({"source": "OpenCode", "kind": "attention", "reminderId": "one", "message": "合成"}))?.unwrap().consumed);
    let mut store = Store::open(&tmp.path().join("native"), false)?;
    let result = legacy::import(&mut store, &old)?;
    assert_eq!(result.reminder_count, 0);
    let docs = store.reminder_profiles()?;
    let ids: Vec<&str> = docs.iter().map(|d| d["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["attention", "completion", "local_only"]);
    Ok(())
}

#[test]
fn rejected_sound_preserves_success_and_can_retry() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let old = root.join("old");
    let digest = hash(&pcm());
    let managed = old.join("Reminder Sounds").join(format!("{digest}.wav"));
    let wrong = old
        .join("Reminder Sounds")
        .join(format!("{}.wav", "0".repeat(64)));
    let outside = root.join(format!("{digest}.wav"));
    fs::create_dir_all(old.join("Reminder Sounds"))?;
    fs::write(&managed, pcm())?;
    fs::write(&wrong, pcm())?;
    fs::write(&outside, pcm())?;
    let mut rules = json!({"profiles":[{"id":"good","name":"good","sound":"custom","customSoundPath":managed},{"id":"retry","name":"secret-name","description":"secret-body","sound":"custom","customSoundPath":wrong},{"id":"external","name":"external","sound":"custom","customSoundPath":outside}],"audioLibrary":[{"name":"Original","path":managed,"audioSha256":digest},{"name":"wrong","path":wrong}],"profileOrder":["retry","good"]});
    fixture(&old, &rules)?;
    let mut store = Store::open(&root.join("native"), false)?;
    let first = legacy::import(&mut store, &old)?;
    assert_eq!(first.reminder_audio_count, 1);
    assert!(first.reminder_warnings.len() >= 3);
    assert!(
        !first
            .to_string()
            .contains(&old.to_string_lossy().to_string())
    );
    assert!(!first.to_string().contains("secret-name"));
    assert!(!first.to_string().contains("secret-body"));
    let docs = store.reminder_profiles()?;
    assert_eq!(
        docs.iter().find(|d| d["id"] == json!("good")).unwrap()["customSoundPath"],
        json!(
            root.join("native")
                .join("sounds")
                .join(format!("{digest}.wav"))
        )
    );
    assert!(docs.iter().find(|d| d["id"] == json!("retry")).is_none());
    assert!(docs.iter().find(|d| d["id"] == json!("external")).is_none());
    store.import_sound(&managed, "我的命名")?;
    assert_eq!(store.sound_catalog()?[0]["name"], json!("我的命名"));
    rules["profiles"][1]["customSoundPath"] = json!(managed);
    rules["audioLibrary"].as_array_mut().unwrap().pop();
    fixture(&old, &rules)?;
    let second = legacy::import(&mut store, &old)?;
    assert_eq!(second.reminder_audio_count, 0);
    assert_eq!(second.reminder_count, 1);
    let docs2 = store.reminder_profiles()?;
    assert_eq!(
        docs2
            .iter()
            .position(|d| d["id"] == json!("retry"))
            .unwrap(),
        0
    );
    assert_eq!(
        docs2.iter().position(|d| d["id"] == json!("good")).unwrap(),
        1
    );
    assert_eq!(hash(&fs::read(&managed)?), digest);
    assert_eq!(store.sound_catalog()?[0]["name"], json!("我的命名"));
    let third = legacy::import(&mut store, &old)?;
    assert_eq!(third.reminder_count, 0);
    assert_eq!(third.reminder_audio_count, 0);
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_only_test_disallow_ntfs_hardlink_and_junction() -> Result<()> {
    let tmp = tempdir()?;
    let old = tmp.path().join("old");
    let sounds_dir = old.join("Reminder Sounds");
    fs::create_dir_all(&sounds_dir)?;

    let data = pcm();
    let digest = hash(&data);
    let outside_dir = tmp.path().join("outside");
    fs::create_dir_all(&outside_dir)?;

    let outside_file = outside_dir.join(format!("{}.wav", digest));
    fs::write(&outside_file, &data)?;

    let candidate = sounds_dir.join(format!("{}.wav", digest));
    fs::hard_link(&outside_file, &candidate)?;

    let rules = json!({
        "profiles": [
            {"id": "custom", "name": "custom", "sound":"custom","customSoundPath":candidate}
        ]
    });

    fixture(&old, &rules)?;

    let mut store = Store::open(&tmp.path().join("native"), false)?;

    let report = legacy::import(&mut store, &old)?;

    let warnings = &report.reminder_warnings;
    assert_eq!(warnings.len(), 1);
    assert!(
        !store
            .reminder_profiles()?
            .iter()
            .any(|p| p["id"] == "custom")
    );
    assert!(store.sound_catalog()?.is_empty());

    fs::remove_file(&candidate)?;

    fs::remove_dir(&sounds_dir)?;

    let status = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(old.join("Reminder Sounds"))
        .arg(&outside_dir)
        .output()?;
    assert!(status.status.success());

    let report = legacy::import(&mut store, &old)?;

    let warnings = &report.reminder_warnings;
    assert_eq!(warnings.len(), 1);
    assert!(store.sound_catalog()?.is_empty());

    fs::remove_dir(old.join("Reminder Sounds"))?;

    assert_eq!(fs::read(&outside_file)?, data);

    Ok(())
}

#[test]
fn unmarked_r6_ids_and_declared_sha_mismatch() -> Result<()> {
    let tmp = tempdir()?;
    let old = tmp.path().join("old");
    let true_sha = hash(&pcm());
    let sounds = old.join("Reminder Sounds");
    fs::create_dir_all(&sounds)?;
    let managed = sounds.join(format!("{true_sha}.wav"));
    fs::write(&managed, pcm())?;
    let mut rules = json!({
        "profiles": [
            {"id": "pre_r7", "name": "other"},
            {"id": "shadow", "name": "owned name"},
            {"id": "pinned", "name": "checked", "sound": "custom", "customSoundPath": managed},
            {"id": "traverse", "name": "escape", "sound": "custom", "customSoundPath": old.join("ignored").join("..").join("Reminder Sounds").join(format!("{}.wav", true_sha))}
        ],
        "audioLibrary": [{"name": "managed", "path": managed, "audioSha256": "0".repeat(64)}]
    });
    fixture(&old, &rules)?;
    let mut store = Store::open(&tmp.path().join("db"), false).unwrap();
    store
        .db
        .execute(
            "INSERT INTO reminder_profiles(id,document) VALUES(?1,?2)",
            rusqlite::params![
                "pre_r7",
                json!({"id":"pre_r7","name":"owned name","description":"local"}).to_string()
            ],
        )
        .unwrap();
    let report = legacy::import(&mut store, &old)?;
    assert_eq!(
        store
            .db
            .query_row(
                "SELECT document FROM reminder_profiles WHERE id='pre_r7'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        json!({"id":"pre_r7","name":"owned name","description":"local"}).to_string()
    );
    for id in ["shadow", "pinned", "traverse"] {
        assert_eq!(
            store
                .db
                .query_row(
                    "SELECT count(*) FROM reminder_profiles WHERE id=?",
                    [id],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    }
    assert_eq!(
        store
            .db
            .query_row("SELECT count(*) FROM reminder_audio", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(report.reminder_warnings.len(), 3);
    assert!(!report.to_string().contains("owned name"));
    rules["audioLibrary"][0]["audioSha256"] = json!(true_sha);
    fixture(&old, &rules)?;
    let report = legacy::import(&mut store, &old)?;
    assert_eq!(
        store
            .db
            .query_row(
                "SELECT count(*) FROM reminder_profiles WHERE id='pinned'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .db
            .query_row("SELECT count(*) FROM reminder_audio", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(report.reminder_count, 1);
    assert_eq!(report.reminder_audio_count, 1);
    Ok(())
}

#[test]
fn invalid_builtin_sound_is_private_and_retried() -> Result<()> {
    let tmp = tempdir()?;
    let old = tmp.path().join("old");
    fs::create_dir_all(&old)?;
    let mut store = Store::open(&tmp.path().join("native"), false)?;
    let mut prefs = json!({"dingdong.selectedSound": "PRIVATE_UNSUPPORTED_RING", "dingdong.agentActivity.notificationRules": json!({"attentionSound": "dingDeep", "profiles": []}).to_string()});
    fs::write(old.join("shared_preferences.json"), prefs.to_string())?;
    let report = legacy::import(&mut store, &old)?;
    assert_eq!(report.reminder_count, 1);
    assert_eq!(report.reminder_warnings.len(), 1);
    assert!(!report.to_string().contains("PRIVATE_UNSUPPORTED_RING"));
    assert!(
        store
            .reminder_profiles()?
            .iter()
            .any(|p| p["id"] == "completion" && p["sound"] == "dingBright")
    );
    prefs["dingdong.selectedSound"] = json!("muted");
    fs::write(old.join("shared_preferences.json"), prefs.to_string())?;
    let report = legacy::import(&mut store, &old)?;
    assert_eq!(report.reminder_count, 1);
    assert_eq!(report.reminder_warnings.len(), 0);
    assert!(
        store
            .reminder_profiles()?
            .iter()
            .any(|p| p["id"] == "completion" && p["sound"] == "muted")
    );
    assert!(
        store
            .reminder_profiles()?
            .iter()
            .any(|p| p["id"] == "attention" && p["sound"] == "dingDeep")
    );
    let report = legacy::import(&mut store, &old)?;
    assert_eq!(report.reminder_count, 0);
    Ok(())
}

#[cfg(windows)]
#[test]
fn relocated_hash_is_checked_against_selected_copy_on_every_retry() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = tempdir()?;
    let origin = temp.path().join("origin").join("Reminder Sounds");
    let backup = temp.path().join("backup").join("Reminder Sounds");
    fs::create_dir_all(&origin)?;
    fs::create_dir_all(&backup)?;

    let bytes = pcm();
    let digest = hash(&bytes);
    let filename = format!("{digest}.wav");
    let origin_file = origin.join(&filename);
    let backup_file = backup.join(&filename);
    fs::write(&origin_file, &bytes)?;
    fs::write(&backup_file, b"wrong bytes")?;

    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    opts.share_mode(0);
    let handle = opts.open(&origin_file)?;

    let root = backup.parent().unwrap();
    let store_path = temp.path().join("native");
    fs::create_dir_all(&store_path)?;
    let mut store = Store::open(&store_path, false)?;

    let mut rules = json!({"profiles":[{"id":"portable","name":"可移植提醒","sound":"custom","customSoundPath":origin_file}],
                         "audioLibrary":[{"name":"旧目录铃声","path":origin_file,"audioSha256":digest}]});
    fixture(root, &rules)?;
    let first = legacy::import(&mut store, root)?;
    assert_eq!(first.reminder_audio_count, 0);
    assert_eq!(first.reminder_warnings.len(), 2);
    assert!(
        !store
            .reminder_profiles()?
            .iter()
            .any(|d| d["id"] == "portable")
    );
    assert!(fs::File::open(&origin_file).is_err());

    fs::write(&backup_file, &bytes)?;
    let outcome = legacy::import(&mut store, root)?;
    assert_eq!(outcome.reminder_count, 1);
    assert_eq!(outcome.reminder_audio_count, 1);
    let stored = store.reminder_profiles()?;
    assert!(stored.iter().any(|d| d["id"] == "portable"));
    let native_file = store_path.join("sounds").join(format!("{digest}.wav"));
    assert_eq!(fs::read(&native_file)?, bytes);

    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&backup_file, changed)?;
    rules["profiles"].as_array_mut().unwrap().push(
        json!({"id":"late","name":"修复后重试","sound":"custom","customSoundPath":origin_file}),
    );
    fixture(root, &rules)?;
    let outcome = legacy::import(&mut store, root)?;
    assert_eq!(outcome.reminder_warnings.len(), 2);
    assert_eq!(outcome.reminder_audio_count, 0);
    assert!(!store.reminder_profiles()?.iter().any(|d| d["id"] == "late"));
    assert_eq!(fs::read(&native_file)?, bytes);

    let relative = format!("Reminder Sounds/{filename}");
    rules["audioLibrary"][0]["path"] = json!(relative);
    rules["profiles"][1]["customSoundPath"] = json!(relative);
    fixture(root, &rules)?;
    let relative_result = legacy::import(&mut store, root)?;
    assert!(relative_result.reminder_warnings.len() >= 2);
    assert!(!store.reminder_profiles()?.iter().any(|d| d["id"] == "late"));

    drop(handle);
    assert_eq!(fs::read(&origin_file)?, bytes);

    Ok(())
}

#[test]
fn relocated_path_parser_requires_literal_managed_suffix() {
    let selected = Path::new(r"C:\selected");
    let digest = "a".repeat(64);
    let file = format!("{digest}.wav");
    for old in [
        format!(r"C:\origin\Reminder Sounds\{file}"),
        format!("/origin/Reminder Sounds/{file}"),
    ] {
        let (name, relocated) = super::audio::managed_name(&old, selected).unwrap();
        assert!(relocated);
        assert_eq!(name, file);
    }
    let relative = format!(r"Reminder Sounds\{file}");
    assert!(super::audio::managed_name(&relative, selected).unwrap().1);
    for old in [
        format!(r"\\server\share\Reminder Sounds\{file}"),
        format!(r"\\.\device\Reminder Sounds\{file}"),
        format!(r"C:\dir:stream\Reminder Sounds\{file}"),
        format!(r"C:\origin\folder\..\Reminder Sounds\{file}"),
        format!("other/Reminder Sounds/{file}"),
        format!("/origin/Other/{file}"),
        format!("/origin/reminder sounds/{file}"),
        format!("C:Reminder Sounds/{file}"),
        format!("C:/origin//Reminder Sounds/{file}"),
        format!("/origin/Reminder Sounds/{file}/"),
        format!("/origin/Reminder Sounds/{}.wav", digest.to_uppercase()),
        file.clone(),
    ] {
        assert!(super::audio::managed_name(&old, selected).is_err(), "{old}");
    }
}
#[test]
fn migrates_subscribed_public_voices_without_renaming_matching_local_audio() -> Result<()> {
    let tmp = tempdir()?;
    let old = tmp.path().join("flutter");
    let sounds = old.join("Reminder Sounds");
    fs::create_dir_all(&sounds)?;
    let wave = pcm();
    let digest = hash(&wave);
    let public = format!("voice-28-{digest}.wav");
    let local = format!("{digest}.wav");
    fs::write(sounds.join(&public), &wave)?;
    fs::write(sounds.join(&local), &wave)?;
    let legacy_path = format!("Reminder Sounds/{public}");
    fixture(
        &old,
        &json!({"audioLibrary":[{"name":"Local","path":format!("Reminder Sounds/{local}"),"audioSha256":digest},
        {"name":"Public","path":legacy_path,"audioSha256":digest,"sourceIssue":"https://github.com/JevonsCode/dingdong-voices/issues/28","sourceAuthor":"example","sourceLicense":"CC0"}],
        "profiles":[{"id":"voice-profile","name":"Community","sound":"custom","customSoundPath":legacy_path}]}),
    )?;
    let mut store = Store::open(&tmp.path().join("rust"), false)?;
    let imported = legacy::import(&mut store, &old)?;
    assert_eq!(imported.reminder_audio_count, 2);
    let entries = store.sound_catalog()?;
    assert_eq!(entries.len(), 2);
    let remote = entries.iter().find(|x| x["name"] == "Public").unwrap();
    assert_eq!(remote["sourceAuthor"], "example");
    let path = remote["path"].as_str().unwrap();
    assert_eq!(fs::read(store.managed_sound(path)?)?, wave);
    store
        .db
        .execute("UPDATE voice_subscriptions SET subscribed=0", [])?;
    assert_eq!(legacy::import(&mut store, &old)?.reminder_audio_count, 0);
    assert_eq!(store.sound_catalog()?.len(), 1);
    assert!(store.managed_sound(path)?.is_file());
    Ok(())
}
