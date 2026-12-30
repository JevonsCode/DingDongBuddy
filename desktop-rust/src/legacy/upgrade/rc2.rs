use super::*;
use crate::store::{Filters, IndexProgress, activity_policy, retention};
use tempfile::tempdir;

const TAGS: &str = r#"["clipboard","ext:png","file","file-url","image"]"#;

fn format(store: &Store, section: &str, id: &str, kind: &str) -> Result<Option<Vec<u8>>> {
    Ok(store
        .db
        .query_row(
            "SELECT data FROM clipboard_formats WHERE section=? AND id=? AND format=?",
            (section, id, kind),
            |r| r.get(0),
        )
        .optional()?)
}
fn kind(store: &Store, section: &str, id: &str) -> Result<Option<String>> {
    Ok(store
        .db
        .query_row(
            "SELECT kind FROM items WHERE section=? AND id=?",
            (section, id),
            |r| r.get(0),
        )
        .optional()?)
}
fn old_db(root: &Path) -> Result<Connection> {
    let db = Connection::open(root.join("clipboard-history.sqlite"))?;
    db.execute_batch("CREATE TABLE ZCLIPBOARDRECORD(ZID TEXT PRIMARY KEY,ZCONTENT TEXT,ZTAGSDATA TEXT,ZUPDATEDAT REAL,ZGROUP TEXT,ZPINNED INTEGER,ZHTMLDATA BLOB,ZRTFDATA BLOB);
        CREATE TABLE ZCLIPBOARDARCHIVE AS SELECT * FROM ZCLIPBOARDRECORD WHERE 0;")?;
    Ok(db)
}
fn png(root: &Path, id: &str) -> Result<PathBuf> {
    let dir = root.join("Clipboard Images");
    fs::create_dir_all(&dir)?;
    let p = dir.join(format!("clipboard-{id}.png"));
    image::RgbaImage::new(4, 3).save(&p)?;
    Ok(p)
}
fn insert(db: &Connection, id: &str, body: &str, tags: &str) -> Result<()> {
    db.execute(
        "INSERT INTO ZCLIPBOARDRECORD VALUES(?,?,?,NULL,'',0,X'41',X'42')",
        (id, body, tags),
    )?;
    Ok(())
}
#[test]
fn new_profile_inherits_explicit_policy_before_import_and_preserves_it_on_restart() -> Result<()> {
    let old = tempdir()?;
    let folder = old.path().join("Library/Application Support/DingDong");
    fs::create_dir_all(&folder)?;
    let prefs = old.path().join("Library/Preferences");
    fs::create_dir_all(&prefs)?;
    plist::to_file_binary(
        prefs.join("com.dingdongbuddy.app.plist"),
        &json!({
            "flutter.dingdong.agentActivity.remember":false,
            "dingdong.agentActivity.maxItems":37,
            "flutter.dingdong.clipboard.maxItems":40,
            "dingdong.clipboard.maxAgeDays":190
        }),
    )?;
    fs::write(folder.join("agent-activity.json"), "must not be opened")?;
    let db = old_db(&folder)?;
    let now = chrono::Utc::now().timestamp() - 978307200;
    for i in 0..41 {
        db.execute(
            "INSERT INTO ZCLIPBOARDRECORD VALUES(?,?,NULL,?,'',0,NULL,NULL)",
            (i.to_string(), "old clip", now - 150 * 86400 - i),
        )?;
    }
    let target = tempdir()?;
    let store = Store::open_desktop(target.path(), false, &IndexProgress::default())?;
    assert!(store.created_here);
    let src = Source::locate("macos", Some(old.path()), None).unwrap();
    let r = src.run_for_profile(target.path(), store.created_here)?;
    assert!(r.old_activity_disabled);
    assert_eq!((r.history, r.archives, r.expired_history), (40, 1, 0));
    drop(store);
    for _ in 0..2 {
        let profile = Store::open_desktop(target.path(), false, &IndexProgress::default())?;
        assert!(!profile.created_here);
        let policy = activity_policy::Policy::read(&profile.db)?;
        assert!(!policy.remember);
        assert_eq!(policy.items, 37);
        let retention = retention::Retention::read(&profile.db)?;
        assert_eq!((retention.items, retention.days), (40, 190));
        assert_eq!(
            profile
                .db
                .query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0))?,
            41
        );
        assert_eq!(src.run(target.path())?.history, 0);
    }
    Ok(())
}

#[test]
fn existing_profiles_and_activity_received_during_confirmation_never_inherit_destructive_policy()
-> Result<()> {
    let source = tempdir()?;
    fs::write(
        source.path().join("shared_preferences.json"),
        json!({
            "dingdong.agentActivity.remember":false,
            "dingdong.agentActivity.maxItems":1,
            "dingdong.clipboard.maxItems":20,
            "dingdong.clipboard.maxAgeDays":1
        })
        .to_string(),
    )?;
    let src = Source::selected(source.path().into());
    for (fresh, content, configured) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        let dest = tempdir()?;
        let store = Store::open(dest.path(), false)?;
        if configured {
            for (k, v) in [
                (activity_policy::REMEMBER, "true"),
                (activity_policy::ITEMS, "80"),
                (retention::ITEMS, "300"),
                (retention::DAYS, "300"),
            ] {
                store.set_setting(k, v)?;
            }
        }
        if content {
            store.db.execute(
                "INSERT INTO activity(id,source,message,stamp,seen) VALUES(1,'test','current',?,0)",
                [chrono::Utc::now().timestamp_millis()],
            )?;
            store.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip','safe','text','','keep','[]','',?)",[chrono::Utc::now().timestamp_millis()-86400000*2])?;
        }
        drop(store);
        let report = src.run_for_profile(dest.path(), fresh)?;
        assert!(report.old_activity_disabled);
        let after = Store::open_desktop(dest.path(), false, &IndexProgress::default())?;
        assert!(activity_policy::Policy::read(&after.db)?.remember);
        if configured {
            assert_eq!(after.setting(retention::DAYS).as_deref(), Some("300"));
            assert_eq!(after.setting(retention::ITEMS).as_deref(), Some("300"));
            assert_eq!(after.setting(activity_policy::ITEMS).as_deref(), Some("80"));
        } else {
            for key in [
                retention::ITEMS,
                retention::DAYS,
                activity_policy::ITEMS,
                activity_policy::REMEMBER,
            ] {
                assert!(after.setting(key).is_none());
            }
        }
        if content {
            assert_eq!(after.body(Section::Clipboard, "safe")?, "keep");
            assert_eq!(
                after
                    .db
                    .query_row("SELECT count(*) FROM activity WHERE seen=0", [], |r| r
                        .get::<_, i64>(0))?,
                1
            );
        }
    }
    Ok(())
}

#[test]
fn unwrapped_mcp_names_are_distinct_and_safe_transports_survive_without_credentials() -> Result<()>
{
    let old = tempdir()?;
    let target = tempdir()?;
    let mut rows = Vec::new();
    let url = "https://example.invalid/mcp";
    for (index, transport) in ["streamable-http", "streamableHttp", "http", "sse"]
        .iter()
        .enumerate()
    {
        rows.push(json!({"id":format!("sameid-{index}"),"title":"Same","type":"mcp","content":json!({"type":transport,"url":url}).to_string()}));
    }
    rows.push(json!({"id":"wrapped","type":"mcp","content":json!({"mcpServers":{"kept":{"type":"streamable-http","url":url}}}).to_string()}));
    for (index, body) in [
        json!({"url":url,"headers":{"X-Test":"fixture"}}),
        json!({"url":url,"env_http_headers":{"X-Test":"FIXTURE"}}),
        json!({"url":url,"bearer_token_env_var":"FIXTURE"}),
        json!({"url":url,"args":["--config","fixture"]}),
        json!({"url":"https://example.invalid/mcp?access=fixture"}),
        json!({"url":"https://example.invalid/mcp#fixture"}),
        json!({"url":url,"env":{"X":"fixture"}}),
        json!({"command":"npx","args":["-y","pkg","--config","fixture"]}),
    ]
    .into_iter()
    .enumerate()
    {
        rows.push(
            json!({"id":format!("excluded-{index}"),"type":"mcp","content":body.to_string()}),
        );
    }
    fs::write(
        old.path().join("resource-library.json"),
        serde_json::to_vec(&rows)?,
    )?;
    let source = Source::selected(old.path().into());
    let result = source.run(target.path())?;
    assert_eq!((result.resources, result.excluded_resources), (5, 8));
    let db = Store::open(target.path(), false)?;
    let mut names = std::collections::BTreeSet::new();
    for i in 0..4 {
        let body = db.body(Section::Library, &format!("sameid-{i}"))?;
        let server = crate::mcp::Server::parse(&body, "fallback").unwrap();
        assert_eq!(server.url, url);
        assert!(names.insert(server.name.clone()));
        assert_ne!(server.name, "imported");
    }
    assert_eq!(
        crate::mcp::Server::parse(&db.body(Section::Library, "wrapped")?, "fallback")
            .unwrap()
            .name,
        "kept"
    );
    assert_eq!(
        db.db
            .query_row("SELECT sum(enabled) FROM items", [], |r| r.get::<_, i64>(0))?,
        0
    );
    assert_eq!(source.run(target.path())?.resources, 0);
    Ok(())
}
#[test]
fn mixed_flutter_tags_require_proven_ownership_for_history_and_archives() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let db = old_db(old.path())?;
    let p = png(old.path(), "shot")?;
    let external = old.path().join("Finder/clipboard-shot.png");
    let raw = fs::read(&p)?;
    let path = p.to_str().unwrap();
    insert(&db, "shot", path, TAGS)?;
    insert(&db, "finder", external.to_str().unwrap(), TAGS)?;
    insert(
        &db,
        "reversed",
        external.to_str().unwrap(),
        r#"["image","file-url","file"]"#,
    )?;
    insert(&db, "multiple", &format!("{path}\n{path}"), TAGS)?;
    insert(&db, "sensitive", path, r#"["file","image","sensitive"]"#)?;
    insert(&db, "bare", "clipboard-shot.png", TAGS)?;
    insert(&db, "invalid", "Clipboard Images/bad.png", TAGS)?;
    fs::write(old.path().join("Clipboard Images/bad.png"), b"bad")?;
    db.execute("INSERT INTO ZCLIPBOARDARCHIVE SELECT 'arch',ZCONTENT,ZTAGSDATA,ZUPDATEDAT,ZGROUP,ZPINNED,NULL,NULL FROM ZCLIPBOARDRECORD WHERE ZID='shot'",[])?;
    let src = Source::selected(old.path().into());
    let first = src.run(target.path())?;
    assert_eq!(
        (first.history, first.archives, first.missing_images),
        (6, 1, 1)
    );
    fs::rename(
        old.path().join("Clipboard Images"),
        old.path().join("moved"),
    )?;
    let profile = Store::open_desktop(target.path(), false, &IndexProgress::default())?;
    for (section, id) in [("clip", "shot"), ("archive", "arch")] {
        assert_eq!(kind(&profile, section, id)?.as_deref(), Some("image"));
        assert_eq!(format(&profile, section, id, "PNG")?.as_ref(), Some(&raw));
        assert!(format(&profile, section, id, "CF_HDROP")?.is_none());
        let thumb: Vec<u8> = profile.db.query_row(
            "SELECT png FROM thumbnails WHERE section=? AND id=?",
            (section, id),
            |r| r.get(0),
        )?;
        assert_eq!(image::load_from_memory(&thumb)?.width(), 4);
    }
    for id in ["finder", "multiple", "bare", "reversed"] {
        assert_eq!(kind(&profile, "clip", id)?.as_deref(), Some("file"));
        assert!(format(&profile, "clip", id, "CF_HDROP")?.is_some());
        assert!(format(&profile, "clip", id, "PNG")?.is_none());
    }
    assert_eq!(
        kind(&profile, "clip", "sensitive")?.as_deref(),
        Some("sensitive")
    );
    assert!(kind(&profile, "clip", "invalid")?.is_none());
    Ok(())
}

#[test]
fn repair_is_selective_idempotent_and_rolls_back_with_import() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let db = old_db(old.path())?;
    for id in [
        "keep", "body", "tags", "meta", "deleted", "marker", "missing",
    ] {
        let p = png(old.path(), id)?;
        insert(&db, id, p.to_str().unwrap(), TAGS)?;
    }
    db.execute(
        "UPDATE ZCLIPBOARDRECORD SET ZGROUP='work' WHERE ZID='keep'",
        [],
    )?;
    let src = Source::selected(old.path().into());
    src.run(target.path())?;
    let profile = Store::open(target.path(), false)?;
    profile.db.execute_batch(
        "DELETE FROM thumbnails;
        DELETE FROM clipboard_formats WHERE format='PNG';
        INSERT INTO clipboard_formats SELECT section,id,'CF_HDROP',X'00' FROM items;
        UPDATE items SET kind='file',title='My title',pinned=1,groups='[\"My group\"]';
        UPDATE items SET body='edited' WHERE id='body';
        UPDATE item_meta SET tags='[]' WHERE id='tags';
        UPDATE item_meta SET document='{}' WHERE id='meta';
        DELETE FROM items WHERE id='deleted';
        DELETE FROM imported WHERE id='marker';",
    )?;
    let missing = old.path().join("Clipboard Images/clipboard-missing.png");
    fs::remove_file(missing)?;
    let library = old.path().join("resource-library.json");
    fs::write(&library, "[invalid")?;
    assert!(src.run(target.path()).is_err());
    assert_eq!(kind(&profile, "clip", "keep")?.as_deref(), Some("file"));
    fs::write(library, "[]")?;
    let retry = src.run(target.path())?;
    assert_eq!((retry.repaired_images, retry.missing_images), (2, 1));
    png(old.path(), "missing")?;
    assert_eq!(src.run(target.path())?.repaired_images, 1);
    assert_eq!(src.run(target.path())?.repaired_images, 0);
    for (section, id) in [("clip", "keep"), ("archive", "ARCHIVE-keep")] {
        assert_eq!(kind(&profile, section, id)?.as_deref(), Some("image"));
        assert!(format(&profile, section, id, "PNG")?.is_some());
        assert!(format(&profile, section, id, "CF_HDROP")?.is_none());
        assert_eq!(
            format(&profile, section, id, "HTML Format")?,
            Some(vec![65])
        );
        assert_eq!(
            format(&profile, section, id, "Rich Text Format")?,
            Some(vec![66])
        );
        assert!(profile.db.query_row("SELECT title='My title' AND pinned=1 AND groups='[\"My group\"]' FROM items WHERE section=? AND id=?",(section,id),|r|r.get::<_,bool>(0))?);
    }
    for id in ["marker", "body", "tags", "meta"] {
        assert_eq!(kind(&profile, "clip", id)?.as_deref(), Some("file"));
    }
    assert!(kind(&profile, "clip", "deleted")?.is_none());
    let filters = Filters {
        text: "My title".into(),
        clip_kind: "image".into(),
        ..Default::default()
    };
    assert!(
        profile
            .page(Section::Clipboard, &filters, None, 10)?
            .rows
            .iter()
            .any(|i| i.id == "keep")
    );
    Ok(())
}

#[test]
fn relocated_bundle_requires_flutter_id_and_production_layout() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let db = old_db(old.path())?;
    png(old.path(), "right")?;
    let body = "/fixture/Library/Application Support/DingDong/Clipboard Images/clipboard-right.png";
    insert(&db, "right", body, TAGS)?;
    insert(&db, "wrong", body, TAGS)?;
    insert(
        &db,
        "unrelated",
        "/fixture/Finder/Clipboard Images/clipboard-right.png",
        TAGS,
    )?;
    Source::selected(old.path().into()).run(target.path())?;
    let profile = Store::reader(target.path())?;
    assert_eq!(kind(&profile, "clip", "right")?.as_deref(), Some("image"));
    for id in ["wrong", "unrelated"] {
        assert_eq!(kind(&profile, "clip", id)?.as_deref(), Some("file"));
    }
    Ok(())
}

#[test]
fn history_5100_keeps_existing_rows_and_searchable_overflow_after_restart() -> Result<()> {
    check_overflow(5100, true)
}

#[test]
fn history_5140_survives_first_desktop_trim_without_losing_140_rows() -> Result<()> {
    check_overflow(5140, false)
}

fn check_overflow(total: usize, existing: bool) -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let db = old_db(old.path())?;
    let now = chrono::Utc::now().timestamp() - 978307200;
    let path = png(old.path(), "shot")?;
    let bytes = fs::read(&path)?;
    insert(&db, "shot", path.to_str().unwrap(), TAGS)?;
    db.execute("UPDATE ZCLIPBOARDRECORD SET ZUPDATEDAT=?", [now - 8000])?;
    db.execute("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<?)
        INSERT INTO ZCLIPBOARDRECORD SELECT CAST(x AS TEXT),'from-source-'||x,'[]',?-x,CASE x WHEN 5098 THEN '[\"clipboard\",\"group-a\"]' ELSE '' END,0,NULL,NULL FROM n",[(total-1) as i64,now])?;
    let profile = Store::open(target.path(), false)?;
    if existing {
        profile.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip','existing','text','','keep','[]','',?)",[(now+978307200-9000)*1000])?;
    }
    drop(profile);
    let src = Source::selected(old.path().into());
    let first = src.run(target.path())?;
    assert_eq!(
        (first.history, first.archives, first.overflow_archived),
        (
            5000 - usize::from(existing),
            total - 5000 + usize::from(existing),
            total - 5000 + usize::from(existing)
        )
    );
    fs::rename(
        old.path().join("Clipboard Images"),
        old.path().join("moved"),
    )?;
    let retry = src.run(target.path())?;
    assert_eq!(
        (retry.history, retry.archives, retry.repaired_images),
        (0, 0, 0)
    );
    for _ in 0..2 {
        let profile = Store::open_desktop(target.path(), false, &IndexProgress::default())?;
        if existing {
            assert_eq!(profile.body(Section::Clipboard, "existing")?, "keep");
        }
        assert_eq!(
            profile
                .db
                .query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0))?,
            (total + usize::from(existing)) as i64
        );
        assert_eq!(
            format(&profile, "archive", "ARCHIVE-shot", "PNG")?,
            Some(bytes.clone())
        );
        assert_eq!(
            profile
                .db
                .query_row("SELECT count(*) FROM items WHERE section='clip'", [], |r| r
                    .get::<_, i64>(0))?,
            5000
        );
        assert_eq!(
            profile.db.query_row(
                "SELECT updated FROM items WHERE section='archive' AND id='ARCHIVE-shot'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            (now + 978307200 - 8000) * 1000
        );
        let filters = Filters {
            text: "from-source-5098".into(),
            ..Default::default()
        };
        let page = profile.page(Section::Archive, &filters, None, 10)?;
        assert_eq!(page.rows.len(), 1);
        assert_eq!(
            profile.db.query_row(
                "SELECT groups FROM items WHERE section='archive' AND id='ARCHIVE-5098'",
                [],
                |r| r.get::<_, String>(0)
            )?,
            r#"["clipboard","group-a"]"#
        );
    }
    Ok(())
}

#[test]
fn source_opt_out_skips_activity_and_capacity_or_age_deferrals_can_retry() -> Result<()> {
    let old = tempdir()?;
    let target = tempdir()?;
    let db = old_db(old.path())?;
    let profile = Store::open(target.path(), false)?;
    profile.set_setting(retention::DAYS, "1")?;
    let now = chrono::Utc::now().timestamp() - 978307200;
    db.execute(
        "INSERT INTO ZCLIPBOARDRECORD VALUES('old','restore','[]',?,'',0,NULL,NULL)",
        [now - 172800],
    )?;
    let prefs = old.path().join("shared_preferences.json");
    fs::write(
        &prefs,
        r#"{"flutter.dingdong.agentActivity.remember":false}"#,
    )?;
    let feed = old.path().join("agent-activity.json");
    fs::write(&feed, "must not parse this")?;
    let src = Source::selected(old.path().into());
    let result = src.run(target.path())?;
    assert!(result.old_activity_disabled);
    assert_eq!(result.expired_history, 1);
    fs::write(&prefs, "{}")?;
    profile.set_setting(activity_policy::REMEMBER, "false")?;
    assert_eq!(src.run(target.path())?.activities, 0);
    let stamp = chrono::Utc::now().to_rfc3339();
    fs::write(feed,json!({"version":2,"activities":[{"id":"a","completedAt":stamp,"source":"Fixture","message":"test","unseen":true},{"id":"b","completedAt":stamp,"source":"Fixture","message":"test 2"}]}).to_string())?;
    profile.set_setting(activity_policy::REMEMBER, "true")?;
    profile.set_setting(activity_policy::ITEMS, "1")?;
    let limited = src.run(target.path())?;
    assert_eq!((limited.activities, limited.deferred_activity), (1, 1));
    assert_eq!(
        profile.db.query_row(
            "SELECT count(*) FROM imported WHERE id IN ('b','old')",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    profile.set_setting(activity_policy::ITEMS, "2")?;
    profile.set_setting(retention::DAYS, "5")?;
    let retry = src.run(target.path())?;
    assert_eq!((retry.activities, retry.history), (1, 1));
    assert_eq!(
        profile
            .db
            .query_row("SELECT count(*) FROM activity WHERE seen=0", [], |r| r
                .get::<_, i64>(0))?,
        1
    );
    Ok(())
}
