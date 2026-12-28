use super::*;
#[test]
fn link_and_key_are_channel_specific() {
    assert_eq!(issue_number("dingdong-dev://voice/7", true), Some(7));
    assert_eq!(issue_number("dingdong-dev://voice/7", false), None);
    assert_eq!(issue_number("dingdong://voice/07", false), None);
    assert!(sound_key(&format!("voice-2-{}", "a".repeat(64))).is_some());
}
fn sample() -> Value {
    json!({"number":19,"state":"open","title":"🕵🏻‍♀️[DOT] [Voice] Field bell","user":{"login":"field-audio"},"created_at":"2026-10-12T10:20:01Z","updated_at":"2026-10-12T10:20:01Z",
    "html_url":"https://github.com/JevonsCode/dingdong-voices/issues/19","reactions":{"+1":3},
    "body":"### Audio\n[recording](https://github.com/user-attachments/files/31/bell.WAV)\n### Description\nA short bell.\n### Source\noriginal recording\n### License\nCC0\n### Rights confirmation\n- [X] Confirmed"})
}
#[test]
fn parses_only_reviewable_public_audio_and_checks_revisions() -> Result<()> {
    let record = sample();
    let voice = Voice::from_issue(&record).unwrap();
    assert_eq!(voice.title, "Field bell");
    assert_eq!(voice.likes, 3);
    for extra in [
        "\n### Description\nRepeated",
        "\n### Audio\nhttps://other.example/bad.wav",
    ] {
        let mut bad = record.clone();
        bad["body"] = json!(format!("{}{extra}", bad["body"].as_str().unwrap()));
        assert!(Voice::from_issue(&bad).is_none());
    }
    let mut changed = record.clone();
    changed["title"] = json!("Changed while downloading");
    let calls = std::cell::Cell::new(0);
    let wav = include_bytes!("../../assets/Sounds/ding-soft.wav").to_vec();
    let err = checked_audio(
        &voice,
        |_| {
            calls.set(calls.get() + 1);
            Ok(if calls.get() == 1 {
                voice.clone()
            } else {
                Voice::from_issue(&changed).unwrap()
            })
        },
        |_| Ok(wav.clone()),
    )
    .unwrap_err();
    assert!(err.to_string().contains("更改"));
    for raw in [
        "https://example.org/audio.wav",
        "https://github.com:443/user-attachments/files/9/a.wav",
        "https://github.com/user-attachments/files/9/a.wav?q=1",
    ] {
        assert!(!attachment_url(raw));
    }
    assert!(allowed_redirect(&url::Url::parse(
        "https://objects.githubusercontent.com/github-production-repository-file-5c1aeb/12/123?signature=x"
    )?));
    assert!(!allowed_redirect(&url::Url::parse(
        "https://example.org/audio/x"
    )?));
    Ok(())
}
#[test]
fn local_import_and_subscription_of_same_wave_stay_distinct() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = crate::store::Store::open(tmp.path(), false)?;
    let wav = include_bytes!("../../assets/Sounds/ding-soft.wav");
    let file = tmp.path().join("custom.wav");
    std::fs::write(&file, wav)?;
    let old = store.import_sound(&file, "My local choice")?;
    let voice = Voice::from_issue(&sample()).unwrap();
    install(tmp.path(), &voice, wav)?;
    install(tmp.path(), &voice, wav)?;
    let sounds = store.sound_catalog()?;
    assert_eq!(sounds.len(), 2);
    let remote = sounds
        .iter()
        .find(|v| v["sourceIssue"] == voice.issue)
        .unwrap();
    assert_eq!(remote["sourceAuthor"], "field-audio");
    let path = remote["path"].as_str().unwrap();
    assert_ne!(json!(path), old["sound"]["path"]);
    store.db.execute(
        "UPDATE voice_subscriptions SET subscribed=0 WHERE issue=?",
        [voice.number],
    )?;
    assert_eq!(store.sound_catalog()?.len(), 1);
    assert_eq!(std::fs::read(store.managed_sound(path)?)?, wav);
    Ok(())
}
