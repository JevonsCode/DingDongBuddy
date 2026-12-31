use super::*;
use tempfile::tempdir;

fn count(store: &Store, table: &str) -> i64 {
    store
        .db
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn discovery_requires_production_data_and_never_uses_demo_or_dev() -> Result<()> {
    let root = tempdir()?;
    let home = root.path();
    fs::create_dir(home.join("DingDong DEV"))?;
    fs::write(home.join("DingDong DEV/resource-library.json"), "[]")?;
    assert!(Source::locate("windows", Some(home), None).is_none());
    assert!(Source::discover(false).is_none());
    let folder = home.join("DingDong");
    fs::create_dir(&folder)?;
    fs::write(folder.join("resource-library.json"), "[]")?;
    assert_eq!(
        Source::locate("windows", None, Some(home)).unwrap().folder,
        folder
    );
    assert_eq!(
        Source::locate("windows", Some(home), None).unwrap().folder,
        folder
    );
    assert!(Source::locate("macos", Some(home), None).is_none());
    Ok(())
}
#[test]
fn system_preferences_without_a_data_directory_do_not_create_a_legacy_folder() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let prefs = old.path().join("Library/Preferences");
    fs::create_dir_all(&prefs)?;
    plist::to_file_binary(
        prefs.join("com.dingdongbuddy.app.plist"),
        &json!({"flutter.dingdong.language":"es"}),
    )?;
    let source = Source::locate("macos", Some(old.path()), None).unwrap();
    assert_eq!(source.run(target.path())?.presentation_count, 1);
    assert!(!source.folder.exists());
    assert_eq!(
        Store::reader(target.path())?
            .setting(crate::locale::KEY)
            .as_deref(),
        Some("es")
    );
    Ok(())
}

#[test]
fn explicit_flutter_completion_alert_survives_upgrade_and_respects_focus_edits() -> Result<()> {
    for (old_value, saved, expected) in [
        (json!(true), None, false),
        (json!(true), Some(true), true),
        (json!(true), Some(false), false),
        (json!(false), None, true),
        (json!("true"), None, true),
        (json!(null), None, true),
    ] {
        let home = tempdir()?;
        let dest = tempdir()?;
        let prefs = home.path().join("Library/Preferences");
        fs::create_dir_all(&prefs)?;
        let mut values = json!({"flutter.dingdong.selectedSound":"muted"});
        if !old_value.is_null() {
            values["flutter.dingdong.agentActivity.notifyCompletions"] = old_value.clone();
        }
        plist::to_file_binary(prefs.join("com.dingdongbuddy.app.plist"), &values)?;
        let source = Source::locate("macos", Some(home.path()), None).unwrap();
        if let Some(value) = saved {
            Store::open(dest.path(), false)?.set_attention_only(value)?;
        }
        source.run(dest.path())?;
        let store = Store::open(dest.path(), false)?;
        assert_eq!(store.attention_only()?, expected);
        if old_value == true {
            let result = store
                .notify(&json!({"source":"Codex","conversationId":"test",
                "reminderId":"completion","message":"test","deliveryId":"test"}))?
                .unwrap();
            assert_eq!(result.alert_desktop, !expected);
            assert_eq!(store.tray_snapshot()?.len(), usize::from(!expected));
        }
        store.set_attention_only(!expected)?;
        drop(store);
        source.run(dest.path())?;
        assert_eq!(Store::reader(dest.path())?.attention_only()?, !expected);
    }
    Ok(())
}

#[test]
fn data_version_detects_external_wal_commits() -> Result<()> {
    let old = tempdir()?;
    let path = old.path().join("clipboard-history.sqlite");
    let writer = Connection::open(&path)?;
    writer.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(v)")?;
    let reader = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let before = version(&reader)?;
    writer.execute("INSERT INTO t VALUES(1)", [])?;
    assert_ne!(before, version(&reader)?);
    Ok(())
}

#[test]
fn upgrade_defers_expired_and_archives_overflow_clips_without_displacing_existing_history()
-> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let profile = Store::open(target.path(), false)?;
    profile.set_setting(crate::store::retention::ITEMS, "20")?;
    let db = Connection::open(old.path().join("clipboard-history.sqlite"))?;
    db.execute_batch(
        "CREATE TABLE ZCLIPBOARDRECORD(ZID TEXT,ZCONTENT TEXT,ZUPDATEDAT INTEGER,ZRTFDATA BLOB);
        INSERT INTO ZCLIPBOARDRECORD VALUES('old','legacy',1,X'4142');",
    )?;
    let now = chrono::Utc::now().timestamp();
    for i in 0..20 {
        db.execute(
            "INSERT INTO ZCLIPBOARDRECORD VALUES(?,?,?,NULL)",
            (i.to_string(), "test", now - 978307200),
        )?;
    }
    profile.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip','existing','text','','keep','[]','',?)",[(now-3600)*1000])?;
    let source = Source::selected(old.path().to_owned());
    let imported = source.run(target.path())?;
    assert_eq!(
        (
            imported.history,
            imported.archives,
            imported.expired_history
        ),
        (19, 1, 1)
    );
    assert_eq!(profile.body(Section::Clipboard, "existing")?, "keep");
    assert_eq!(
        profile
            .db
            .query_row("SELECT count(*) FROM imported WHERE id='old'", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    assert_eq!(count(&profile, "clipboard_formats"), 0);
    let retry = source.run(target.path())?;
    assert_eq!((retry.history, retry.archives), (0, 0));
    Ok(())
}

#[test]
fn launchers_are_inert_and_argument_values_are_not_imported() {
    let mut row = json!({"type":"mcp","content":json!({"command":"npx","args":["-y","@example/server"]}).to_string()});
    assert!(prepare_resource(&mut row));
    assert_eq!(row["enabled"], false);
    row["content"] = json!(json!({"command":"npx","args":["--config","private"]}).to_string());
    assert!(!prepare_resource(&mut row));
}

#[test]
fn official_mac_profile_supplements_an_earlier_directory_import() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let folder = old.path().join("Library/Application Support/DingDong");
    let preferences = old.path().join("Library/Preferences");
    fs::create_dir_all(&folder)?;
    fs::create_dir_all(&preferences)?;
    fs::write(
        folder.join("resource-library.json"),
        r#"[{"id":"p","type":"prompt","content":"sample"}]"#,
    )?;
    let plist = preferences.join("com.dingdongbuddy.app.plist");
    plist::to_file_binary(
        plist,
        &json!({"dingdong.language":"es","dingdong.panel.themeMode":"dark","flutter.dingdong.panel.defaultTab":"clipboard"}),
    )?;
    let manual = Source::selected(folder);
    assert_eq!(manual.run(target.path())?.resources, 1);
    let store = Store::open(target.path(), false)?;
    assert!(store.setting("theme").is_none());
    assert!(store.setting(CHOICE).is_none());
    store.set_setting(CHOICE, "later")?;
    drop(store);
    let from_mac = Source::locate("macos", Some(old.path()), None).unwrap();
    let report = from_mac.run(target.path())?;
    assert_eq!(
        (report.resources, report.skipped, report.presentation_count),
        (0, 1, 3)
    );
    let store = Store::open(target.path(), false)?;
    assert_eq!(store.setting("theme").as_deref(), Some("dark"));
    assert_eq!(store.setting("default_tab").as_deref(), Some("2"));
    assert_eq!(store.setting(crate::locale::KEY).as_deref(), Some("es"));
    assert_eq!(store.setting(CHOICE).as_deref(), Some("imported"));
    assert_eq!(from_mac.run(target.path())?.presentation_count, 0);
    Ok(())
}

#[test]
fn wal_backup_and_incremental_upgrade_preserve_target_changes_and_deletions() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let input = old.path().join("DingDong");
    fs::create_dir(&input)?;
    let legacy = Connection::open(input.join("clipboard-history.sqlite"))?;
    legacy.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
       CREATE TABLE ZCLIPBOARDRECORD(ZID TEXT,ZCONTENT TEXT,ZGROUP TEXT,ZHTMLDATA BLOB);
       INSERT INTO ZCLIPBOARDRECORD VALUES('a','first','Work',X'4142');",
    )?;
    let profile = Store::open(target.path(), false)?;
    profile.set_setting("theme", "light")?;
    let prefs = old.path().join("Jevons/DingDong");
    fs::create_dir_all(&prefs)?;
    fs::write(
        prefs.join("shared_preferences.json"),
        r#"{"flutter.dingdong.panel.themeMode":"dark","flutter.dingdong.language":"es"}"#,
    )?;
    fs::write(
        input.join("device-links.json"),
        "invalid pairing is deliberately ignored",
    )?;
    fs::write(
        input.join("agent-activity.json"),
        r#"{"version":2,"activities":[{"id":"a","completedAt":"2026-05-13T10:00:03Z","source":"Fixture","message":"sample"}]}"#,
    )?;
    fs::write(
        input.join("trigger-groups.json"),
        r#"[{"id":"g","name":"Group","rules":[]}]"#,
    )?;
    fs::write(
        input.join("resource-library.json"),
        r#"[{"type":"prompt","id":"p","content":"original"},{"type":"mcp","id":"m","content":"{\"url\":\"https://example.org/mcp\"}"},{"type":"mcp","id":"auth","content":"{\"url\":\"https://example.org/mcp?token=sample\"}"}]"#,
    )?;
    let source = Source::locate("windows", None, Some(old.path())).unwrap();
    let first = source.run(target.path())?;
    assert_eq!(
        (
            first.history,
            first.archives,
            first.resources,
            first.activities,
            first.excluded_resources
        ),
        (1, 1, 2, 1, 1)
    );
    let backup = fs::read_dir(target.path().join("Migration Backups"))?
        .next()
        .unwrap()?
        .path();
    let copy = Store::reader(&backup)?;
    assert_eq!(copy.setting("theme").as_deref(), Some("light"));
    assert_eq!(count(&copy, "items"), 0);
    assert_eq!(profile.setting("theme").as_deref(), Some("light"));
    assert_eq!(profile.setting(crate::locale::KEY).as_deref(), Some("es"));
    assert_eq!(count(&profile, "clipboard_formats"), 2);
    assert_eq!(
        profile.db.query_row(
            "SELECT SUM(enabled) FROM items WHERE section='library'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    profile.db.execute("DELETE FROM items WHERE id='a'", [])?;
    profile
        .db
        .execute("DELETE FROM trigger_groups WHERE id='g'", [])?;
    profile
        .db
        .execute("UPDATE items SET body='edited' WHERE id='p'", [])?;
    legacy.execute(
        "INSERT INTO ZCLIPBOARDRECORD VALUES('b','new',NULL,NULL)",
        [],
    )?;
    let next = source.run(target.path())?;
    assert_eq!((next.history, next.resources, next.activities), (1, 0, 0));
    assert_eq!(count(&profile, "trigger_groups"), 0);
    assert_eq!(profile.body(Section::Library, "p")?, "edited");
    assert!(profile.body(Section::Clipboard, "a").is_err());
    assert_eq!(profile.body(Section::Clipboard, "b")?, "new");
    Ok(())
}

#[test]
fn bad_input_or_a_blocked_backup_cannot_partially_change_the_destination() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let profile = Store::open(target.path(), false)?;
    let source = Source::selected(old.path().to_owned());
    let library = old.path().join("resource-library.json");
    fs::write(
        &library,
        r#"[{"id":"1","type":"prompt","content":"first"},oops]"#,
    )?;
    assert!(source.run(target.path()).is_err());
    assert_eq!(count(&profile, "items"), 0);
    assert_eq!(count(&profile, "imported"), 0);
    let blocked = tempdir()?;
    fs::write(blocked.path().join("Migration Backups"), "blocked")?;
    fs::write(library, r#"[{"id":"1","type":"prompt","content":"first"}]"#)?;
    assert!(source.run(blocked.path()).is_err());
    assert_eq!(count(&Store::reader(blocked.path())?, "items"), 0);
    Ok(())
}

#[test]
fn missing_image_can_be_retried_without_replacing_other_records() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let db = Connection::open(old.path().join("clipboard-history.sqlite"))?;
    db.execute_batch("CREATE TABLE ZCLIPBOARDRECORD(ZID TEXT,ZCONTENT TEXT,ZTAGSDATA TEXT);
        INSERT INTO ZCLIPBOARDRECORD VALUES('image','photo.png','[\"image\"]'),('txt','hello',NULL);")?;
    let src = Source::selected(old.path().to_owned());
    let first = src.run(target.path())?;
    assert_eq!((first.history, first.missing_images), (1, 1));
    let images = old.path().join("Clipboard Images");
    fs::create_dir(&images)?;
    image::RgbaImage::new(3, 2).save(images.join("photo.png"))?;
    let again = src.run(target.path())?;
    assert_eq!(
        (again.history, again.skipped, again.missing_images),
        (1, 1, 0)
    );
    assert_eq!(
        count(&Store::reader(target.path())?, "clipboard_formats"),
        1
    );
    Ok(())
}
