use super::*;
use crate::store::{IndexProgress, refresh_search};
use rusqlite::params;

fn row(tx: &Transaction<'_>, section: &str, id: &str, time: i64, pinned: bool) -> Result<()> {
    tx.execute(
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned)
        VALUES(?,?,'text',?,'fixture oldtoken','[]','test',?,?)",
        params![section, id, id, time, pinned],
    )?;
    Ok(())
}

#[test]
fn age_boundary_and_count_preserve_pins_archive_resources_and_search_integrity() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let mut store = Store::open(folder.path(), false)?;
    let tx = store.db.transaction()?;
    let cutoff = 86_400_000;
    let now = cutoff * 2;
    for i in 0..19 {
        row(&tx, "clip", &format!("r{i:02}"), cutoff + 10, false)?;
    }
    row(&tx, "clip", "boundary-a", cutoff, false)?;
    row(&tx, "clip", "boundary-b", cutoff, false)?;
    row(&tx, "clip", "old", cutoff - 1, false)?;
    row(&tx, "clip", "pin", 0, true)?;
    row(&tx, "archive", "old", 0, false)?;
    row(&tx, "library", "old", 0, false)?;
    for section in ["clip", "archive"] {
        tx.execute(
            "INSERT INTO clipboard_formats VALUES(?,'old','x-test',X'0001')",
            [section],
        )?;
        tx.execute("INSERT INTO thumbnails VALUES(?,'old',X'0102')", [section])?;
    }
    tx.execute(
        "INSERT INTO phone_devices VALUES('phone','synthetic','test','room',X'00',0)",
        [],
    )?;
    tx.execute("INSERT INTO phone_shares(phone,section,item) VALUES('phone','clip','old'),('phone','archive','old')",[])?;
    refresh_search(&tx)?;
    let rid: i64 = tx.query_row(
        "SELECT rid FROM list_cards WHERE section='clip' AND id='old'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(apply(&tx, Retention { items: 20, days: 1 }, now)?, 2);
    let ids = tx
        .prepare("SELECT id FROM items WHERE section='clip' ORDER BY id")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(ids.len(), 21);
    assert!(ids.iter().any(|v| v == "pin") && ids.iter().any(|v| v == "boundary-a"));
    assert!(!ids.iter().any(|v| v == "old" || v == "boundary-b"));
    assert_eq!(
        tx.query_row("SELECT count(*) FROM items WHERE id='old'", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    for table in ["thumbnails", "clipboard_formats", "phone_shares"] {
        assert_eq!(
            tx.query_row(&format!("SELECT section FROM {table}"), [], |r| r
                .get::<_, String>(0))?,
            "archive"
        );
    }
    for fts in ["search_short", "search_long"] {
        assert_eq!(
            tx.query_row(
                &format!("SELECT count(*) FROM {fts} WHERE rowid=?"),
                [rid],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
    }
    assert_eq!(apply(&tx, Retention { items: 20, days: 1 }, now)?, 0);
    tx.commit()?;
    Ok(())
}

#[test]
fn input_and_storage_share_retention_bounds_without_clamping_partial_numbers() {
    for (items, days) in [(20, 1), (5000, 730), (1000, 90)] {
        assert_eq!(
            Retention::checked(Some(items), Some(days)),
            Ok(Retention { items, days })
        );
    }
    for (items, days) in [(19, 1), (5001, 90), (20, 0), (20, 731)] {
        assert!(Retention::checked(Some(items), Some(days)).is_err());
        assert!((Retention { items, days }).validate().is_err());
    }
    assert!(Retention::checked(None, Some(90)).is_err());
    assert!(Retention::checked(Some(20), None).is_err());
}

#[test]
fn draft_limits_never_delete_history_and_refresh_the_count_before_confirmation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut store = Store::open(tmp.path(), false)?;
    let initial = Retention::default();
    let policy = Retention {
        items: 20,
        days: 30,
    };
    let now = chrono::Utc::now().timestamp_millis();
    let tx = store.db.transaction()?;
    for n in 0..30 {
        row(
            &tx,
            "clip",
            &format!("sample-{n}"),
            now - (if n < 8 { 45 } else { 7 }) * 86_400_000,
            false,
        )?;
    }
    row(&tx, "clip", "pin", 0, true)?;
    row(&tx, "archive", "archive", 0, false)?;
    tx.commit()?;
    let count = || {
        store
            .db
            .query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0))
    };
    for (draft, expected) in [
        (Retention { days: 1, ..initial }, 30),
        (
            Retention {
                days: 19,
                ..initial
            },
            8,
        ),
        (policy, 10),
    ] {
        assert_eq!(
            store.save_retention(initial, draft, None)?,
            Update::Review(expected)
        );
        assert_eq!(Retention::read(&store.db)?, initial);
        assert_eq!(count()?, 32);
    }
    let longer = Retention {
        days: 190,
        ..initial
    };
    assert_eq!(
        store.save_retention(initial, longer, None)?,
        Update::Saved(0)
    );
    assert!(store.save_retention(initial, policy, Some(10)).is_err());
    assert_eq!(
        store.save_retention(longer, policy, None)?,
        Update::Review(10)
    );
    store.capture("one more", "text", "test")?;
    assert_eq!(
        store.save_retention(longer, policy, Some(10))?,
        Update::Review(11)
    );
    assert_eq!(count()?, 33);
    assert_eq!(Retention::read(&store.db)?, longer);
    assert_eq!(
        store.save_retention(longer, policy, Some(11))?,
        Update::Saved(11)
    );
    assert_eq!(count()?, 22);
    assert_eq!(Retention::read(&store.db)?, policy);
    assert_eq!(
        store.db.query_row(
            "SELECT count(*) FROM items WHERE pinned=1 OR section='archive'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    Ok(())
}

#[test]
fn desktop_start_and_captures_apply_saved_policy_without_changing_cli_imports() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let store = Store::open(folder.path(), false)?;
    let policy = Retention { items: 20, days: 1 };
    assert_eq!(
        store.save_retention(Retention::default(), policy, None)?,
        Update::Saved(0)
    );
    let tx = store.db.unchecked_transaction()?;
    row(&tx, "clip", "out-of-date", 0, false)?;
    row(&tx, "clip", "pinned", 0, true)?;
    refresh_search(&tx)?;
    tx.commit()?;
    drop(store);
    let cli = Store::open(folder.path(), false)?;
    assert_eq!(
        cli.db
            .query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0))?,
        2
    );
    drop(cli);
    let desktop = Store::open_desktop(folder.path(), false, &IndexProgress::default())?;
    assert_eq!(
        desktop
            .db
            .query_row("SELECT id FROM items", [], |r| r.get::<_, String>(0))?,
        "pinned"
    );
    for i in 0..22 {
        desktop.capture(&format!("capture fixture {i}"), "text", "test")?;
    }
    assert_eq!(
        desktop.db.query_row(
            "SELECT count(*) FROM items WHERE section='clip' AND pinned=0",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        20
    );
    assert!(
        desktop
            .save_retention(Retention::default(), Retention { items: 30, days: 2 }, None)
            .is_err()
    );
    assert_eq!(Retention::read(&desktop.db)?, policy);
    Ok(())
}

#[test]
fn legacy_policy_is_bounded_and_later_local_edits_survive_reimport() -> Result<()> {
    let source = tempfile::tempdir()?;
    let dest = tempfile::tempdir()?;
    std::fs::write(
        source.path().join("shared_preferences.json"),
        serde_json::to_vec(&serde_json::json!({ITEMS:9,DAYS:900}))?,
    )?;
    let mut store = Store::open(dest.path(), false)?;
    crate::legacy::import(&mut store, source.path())?;
    let imported = Retention::read(&store.db)?;
    assert_eq!(
        imported,
        Retention {
            items: 20,
            days: 730
        }
    );
    let changed = Retention {
        items: 110,
        days: 15,
    };
    assert_eq!(
        store.save_retention(imported, changed, None)?,
        Update::Saved(0)
    );
    crate::legacy::import(&mut store, source.path())?;
    assert_eq!(Retention::read(&store.db)?, changed);
    Ok(())
}
