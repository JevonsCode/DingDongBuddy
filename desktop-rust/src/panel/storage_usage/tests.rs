use super::data::{Category, clear, location, measure};
use crate::store::{Store, refresh_search};
use anyhow::Result;
use rusqlite::params;
use std::{fs, path::Path};

fn count(store: &Store, sql: &str) -> Result<u64> {
    Ok(store
        .db
        .query_row(sql, [], |r| r.get::<_, i64>(0))?
        .try_into()?)
}

#[test]
fn unreadable_database_keeps_physical_totals_and_disables_unmeasured_categories() -> Result<()> {
    let profile = tempfile::tempdir()?;
    fs::write(
        profile.path().join("dingdong.sqlite3"),
        b"synthetic-invalid-database",
    )?;
    let history = profile.path().join("Agent Adapter History");
    fs::create_dir(&history)?;
    fs::write(history.join("revision.yaml"), b"saved revision")?;
    let report = measure(profile.path())?;
    assert!(report.disk >= 26);
    assert!(report.database_error.is_some());
    assert!(!report.available(Category::Images));
    assert!(report.available(Category::AdapterHistory));
    assert_eq!(report.get(Category::AdapterHistory).bytes, 14);
    Ok(())
}

#[test]
fn sizes_and_category_cleanup_preserve_archive_originals_resources_and_settings() -> Result<()> {
    let root = tempfile::tempdir()?;
    let profile = root.path().join("profile");
    let original = root.path().join("external original.txt");
    fs::write(&original, b"external source unchanged")?;
    let mut store = Store::open(&profile, false)?;
    store.set_setting("synthetic-preserved", "yes")?;
    let tx = store.db.transaction()?;
    for (section, id, kind, body) in [
        ("clip", "same", "image", "preview"),
        ("archive", "same", "image", "permanent copy"),
        ("clip", "file", "file", original.to_str().unwrap()),
        ("clip", "text", "text", "中文 text"),
        ("clip", "url", "link", "https://example.invalid"),
        ("library", "same", "prompt", "library body"),
    ] {
        tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,pinned,updated) VALUES(?,?,?,?,?,'[]','QA',1,?)",
            params![section,id,kind,id,body,chrono::Utc::now().timestamp_millis()])?;
    }
    for (section, size) in [("clip", 2048), ("archive", 3072)] {
        tx.execute(
            "INSERT INTO clipboard_formats VALUES(?,'same','PNG',zeroblob(?))",
            params![section, size],
        )?;
        tx.execute("INSERT INTO thumbnails VALUES(?,'same',X'0001')", [section])?;
    }
    refresh_search(&tx)?;
    tx.commit()?;
    let skill = profile.join("skill-objects-v2").join("blobs");
    fs::create_dir_all(&skill)?;
    fs::write(skill.join("synthetic"), [1; 1024])?;
    let unknown = profile.join("keep-other.bin");
    fs::write(&unknown, [9; 112])?;
    let stats = measure(&profile)?;
    assert_eq!(stats.get(Category::Images).count, 1);
    assert_eq!(stats.get(Category::Text).count, 2);
    assert_eq!(stats.get(Category::Files).count, 1);
    assert_eq!(stats.get(Category::Archive).count, 1);
    assert!(stats.get(Category::Images).bytes > 2048 && stats.get(Category::Archive).bytes > 3072);
    assert!(stats.get(Category::Library).bytes > 1024);
    assert_eq!(stats.get(Category::Other).bytes, 112);
    assert!(stats.disk > stats.get(Category::Archive).bytes);
    #[cfg(windows)]
    assert!(stats.rss.is_some_and(|n| n > 1_000_000));
    for protected in [
        Category::Library,
        Category::Archive,
        Category::Configuration,
        Category::Other,
    ] {
        assert!(clear(&profile, protected).is_err());
    }
    clear(&profile, Category::Images)?;
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM clipboard_formats WHERE section='clip'"
        )?,
        0
    );
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM thumbnails WHERE section='clip'"
        )?,
        0
    );
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM list_cards WHERE section='clip' AND id='same'"
        )?,
        0
    );
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM clipboard_formats WHERE section='archive' AND length(data)=3072"
        )?,
        1
    );
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM items WHERE section='clip'")?,
        3
    );
    clear(&profile, Category::Files)?;
    assert_eq!(fs::read(&original)?, b"external source unchanged");
    clear(&profile, Category::Text)?;
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM items WHERE section='clip'")?,
        0
    );
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM items WHERE section IN ('archive','library')"
        )?,
        2
    );
    assert_eq!(store.setting("synthetic-preserved").as_deref(), Some("yes"));
    assert_eq!(fs::metadata(unknown)?.len(), 112);
    assert_eq!(fs::metadata(skill.join("synthetic"))?.len(), 1024);
    assert_eq!(location(&profile)?, profile.canonicalize()?);
    Ok(())
}

#[test]
fn clearing_activity_includes_counts_and_receipts_but_preserves_reminder_configuration()
-> Result<()> {
    let profile = tempfile::tempdir()?;
    let store = Store::open(profile.path(), false)?;
    store.db.execute_batch(
        "INSERT INTO activity(id,source,message,stamp,seen) VALUES(91,'QA','sample',1,0);
        INSERT INTO activity_context(id,document) VALUES(91,'{}');
        INSERT INTO activity_completion_times VALUES(9);
        INSERT INTO activity_legacy_counts VALUES(8,3);
        INSERT INTO activity_delivery_keys VALUES('synthetic-event',7);",
    )?;
    let rules = count(&store, "SELECT count(*) FROM reminder_profiles")?;
    assert!(rules > 0);
    assert_eq!(measure(profile.path())?.get(Category::Activity).count, 1);
    clear(profile.path(), Category::Activity)?;
    for sql in [
        "SELECT count(*) FROM activity",
        "SELECT count(*) FROM activity_context",
        "SELECT count(*) FROM activity_completion_times",
        "SELECT count(*) FROM activity_delivery_keys",
        "SELECT count(*) FROM activity_legacy_counts",
    ] {
        assert_eq!(count(&store, sql)?, 0);
    }
    assert_eq!(
        count(&store, "SELECT count(*) FROM reminder_profiles")?,
        rules
    );
    Ok(())
}

#[cfg(windows)]
fn directory_link(source: &Path, target: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let result = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(target)
        .arg(source)
        .creation_flags(0x08000000)
        .output()?;
    anyhow::ensure!(result.status.success(), "temporary junction setup failed");
    Ok(())
}
#[cfg(unix)]
fn directory_link(source: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(source, target)?;
    Ok(())
}

#[cfg(any(windows, unix))]
#[test]
fn adapter_cleanup_preserves_current_configuration_and_outside_junctions() -> Result<()> {
    let root = tempfile::tempdir()?;
    let profile = root.path().join("profile");
    let _store = Store::open(&profile, false)?;
    let outside = root.path().join("outside");
    let history = profile.join("Agent Adapter History");
    let active = profile.join("Agent Adapters");
    for dir in [&outside, &active, &history.join("nested")] {
        fs::create_dir_all(dir)?;
    }
    fs::write(outside.join("sentinel.yaml"), vec![0; 4096])?;
    fs::write(active.join("current.yaml"), "current")?;
    fs::write(history.join("nested/revision.yaml"), "revision")?;
    directory_link(&outside, &history.join("external"))?;
    let snapshot = measure(&profile)?;
    assert_eq!(snapshot.get(Category::AdapterHistory).bytes, 8);
    clear(&profile, Category::AdapterHistory)?;
    assert!(history.is_dir() && !history.join("nested/revision.yaml").exists());
    assert_eq!(fs::read(active.join("current.yaml"))?, b"current");
    assert_eq!(fs::metadata(outside.join("sentinel.yaml"))?.len(), 4096);
    assert_eq!(measure(&profile)?.get(Category::AdapterHistory).bytes, 0);
    #[cfg(windows)]
    fs::remove_dir(history.join("external"))?;
    #[cfg(unix)]
    fs::remove_file(history.join("external"))?;
    fs::remove_dir(&history)?;
    directory_link(&outside, &history)?;
    assert!(clear(&profile, Category::AdapterHistory).is_err());
    assert_eq!(fs::metadata(outside.join("sentinel.yaml"))?.len(), 4096);
    #[cfg(windows)]
    fs::remove_dir(history)?;
    #[cfg(unix)]
    fs::remove_file(history)?;
    Ok(())
}
