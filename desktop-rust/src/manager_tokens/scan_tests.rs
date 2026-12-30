use super::{
    data,
    model::{Filters, Source, write_csv},
    reader, scan,
};
use anyhow::Result;
use chrono::NaiveDate;
use rusqlite::Connection;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use tempfile::tempdir;
const FIX: &str = include_str!("fixtures/scan-transcripts.json");
fn dirs(root: &Path) -> Vec<(Source, Vec<PathBuf>)> {
    vec![
        (
            Source::Codex,
            vec![root.join("codex"), root.join("archive")],
        ),
        (Source::Claude, vec![root.join("claude")]),
        (Source::Pi, vec![root.join("pi")]),
    ]
}
fn append(root: &Path, step: &str) -> Result<()> {
    let fixture: serde_json::Value = serde_json::from_str(FIX)?;
    for name in ["codex", "claude", "pi"] {
        let dir = root.join(name);
        fs::create_dir_all(&dir)?;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("synthetic.jsonl"))?;
        for row in fixture[step][name].as_array().unwrap() {
            serde_json::to_writer(&mut f, row)?;
            writeln!(f)?;
        }
    }
    fs::create_dir_all(root.join("archive"))?;
    if step == "append" {
        fs::copy(
            root.join("codex/synthetic.jsonl"),
            root.join("archive/synthetic-copy.jsonl"),
        )?;
    }
    Ok(())
}
fn compare(profile: &Path, expected: &str) -> Result<()> {
    let snapshot = data::read_native(profile)?;
    let mut actual = Vec::new();
    let filters = Filters {
        year: 2026,
        from: NaiveDate::from_ymd_opt(2026, 2, 1).unwrap(),
        to: NaiveDate::from_ymd_opt(2026, 2, 15).unwrap(),
        sources: [Source::Codex, Source::Claude, Source::Pi].into(),
    };
    write_csv(&snapshot, &filters, &mut actual)?;
    assert_eq!(
        String::from_utf8(actual)?,
        expected.replace("\r\n", "\n").replace('\n', "\r\n")
    );
    Ok(())
}
#[test]
fn released_flutter_scanner_matches_streamed_copies_resets_and_partial_dates() -> Result<()> {
    let root = tempdir()?;
    let profile = tempdir()?;
    let imported = tempdir()?;
    let old = tempdir()?;
    let cancel = AtomicBool::new(false);
    let dirs = dirs(root.path());
    append(root.path(), "base")?;
    scan::refresh(profile.path(), &dirs, &cancel)?;
    compare(profile.path(), include_str!("fixtures/scan-base.csv"))?;
    let saved = Connection::open(old.path().join("token-usage.sqlite"))?;
    saved.execute_batch(include_str!("fixtures/scan-base.sql"))?;
    drop(saved);
    assert_eq!(data::migrate(imported.path(), old.path())?, Some(4));
    scan::refresh(imported.path(), &dirs, &cancel)?;
    compare(imported.path(), include_str!("fixtures/scan-base.csv"))?;
    append(root.path(), "append")?;
    let expected = include_str!("fixtures/scan-append.csv");
    for p in [profile.path(), imported.path()] {
        scan::refresh(p, &dirs, &cancel)?;
        compare(p, expected)?;
        scan::refresh(p, &dirs, &cancel)?;
        compare(p, expected)?;
        data::migrate(p, old.path())?;
        compare(p, expected)?;
        let contents = fs::read(p.join("manager-token-usage.sqlite"))?;
        let data = String::from_utf8_lossy(&contents);
        for private in [
            "SYNTHETIC-SHOULD-NOT-BE-PERSISTED",
            "synthetic-claude-session",
            "synthetic-pi-session",
            "synthetic.jsonl",
            "synthetic-copy",
        ] {
            assert!(!data.contains(private));
        }
    }
    Ok(())
}
#[test]
fn split_oversize_and_valid_unterminated_rows_resume_from_committed_bytes() -> Result<()> {
    let root = tempdir()?;
    let profile = tempdir()?;
    let p = root.path().join("synthetic.jsonl");
    let first = r#"{"type":"assistant","timestamp":"2026-04-03T10:00:00Z","sessionId":"qa","requestId":"one","message":{"usage":{"input_tokens":7,"output_tokens":3}}}"#;
    let second = first.replace("\"one\"", "\"two\"");
    let mut file = fs::File::create(&p)?;
    file.write_all(&vec![b'x'; 1_048_579])?;
    file.write_all(b"\n")?;
    writeln!(file, "{first}")?;
    let offset = second.len() / 2;
    file.write_all(&second.as_bytes()[..offset])?;
    drop(file);
    let roots = [(Source::Claude, vec![root.path().into()])];
    let cancel = AtomicBool::new(false);
    scan::refresh(profile.path(), &roots, &cancel)?;
    let snapshot = data::read_native(profile.path())?;
    assert_eq!(
        (
            snapshot.days[0].totals.total,
            snapshot.coverage[0].malformed,
            snapshot.coverage[0].pending
        ),
        (10, 1, 1)
    );
    fs::OpenOptions::new()
        .append(true)
        .open(&p)?
        .write_all(&second.as_bytes()[offset..])?;
    scan::refresh(profile.path(), &roots, &cancel)?;
    let snapshot = data::read_native(profile.path())?;
    assert_eq!(
        (snapshot.days[0].totals.total, snapshot.coverage[0].pending),
        (20, 0)
    );
    fs::write(&p, format!("{first}\n"))?;
    scan::refresh(profile.path(), &roots, &cancel)?;
    assert_eq!(data::read_native(profile.path())?.days[0].totals.total, 20);
    let cancel = AtomicBool::new(true);
    assert!(scan::refresh(profile.path(), &roots, &cancel).is_err());
    let mut f = fs::File::open(&p)?;
    let stop = reader::lines(&mut f, 0, 3, &AtomicBool::new(false), |_, _| {
        panic!("partial read was accepted")
    })?;
    assert_eq!(stop, 0);
    Ok(())
}
#[test]
fn overlapping_daily_only_backup_is_never_summed_with_unidentified_events() -> Result<()> {
    let old = tempdir()?;
    let root = tempdir()?;
    let native = tempdir()?;
    let db = Connection::open(old.path().join("token-usage.sqlite"))?;
    db.execute_batch(include_str!("fixtures/scan-base.sql"))?;
    db.execute("DROP TABLE token_usage_events", [])?;
    drop(db);
    data::migrate(native.path(), old.path())?;
    append(root.path(), "base")?;
    scan::refresh(native.path(), &dirs(root.path()), &AtomicBool::new(false))?;
    let snapshot = data::read_native(native.path())?;
    assert_eq!(
        snapshot.days.iter().map(|d| d.totals.total).sum::<i64>(),
        173
    );
    assert!(snapshot.warnings.contains("unverified_legacy_overlap"));
    assert!(snapshot.days.iter().all(|d| !d.totals.exact));
    Ok(())
}

#[test]
fn changed_windows_paths_and_duplicate_file_names_do_not_import_foreign_content() -> Result<()> {
    let root = tempdir()?;
    let profile = tempdir()?;
    let other = tempdir()?;
    let real = other.path().join("foreign.jsonl");
    fs::write(
        &real,
        r#"{"type":"assistant","timestamp":"2026-04-03T10:00:00Z","message":{"usage":{"total_tokens":999}}}"#,
    )?;
    fs::hard_link(&real, root.path().join("linked.jsonl"))?;
    let roots = [(Source::Claude, vec![root.path().into()])];
    scan::refresh(profile.path(), &roots, &AtomicBool::new(false))?;
    let got = data::read_native(profile.path())?;
    assert!(got.days.is_empty());
    assert_eq!(got.coverage[0].availability, "unreadable");
    let outside = other.path().join("outside.sqlite");
    let db = Connection::open(&outside)?;
    db.execute_batch(include_str!("fixtures/scan-base.sql"))?;
    drop(db);
    fs::hard_link(outside, root.path().join("token-usage.sqlite"))?;
    assert!(data::migrate(profile.path(), root.path()).is_err());
    assert!(data::read_native(profile.path())?.days.is_empty());
    Ok(())
}
#[test]
fn refresh_waits_for_a_slow_concurrent_writer() -> Result<()> {
    let profile = tempdir()?;
    let mut owner = data::writer(profile.path())?;
    let lock = owner.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    std::thread::scope(|scope| -> Result<()> {
        let other = scope.spawn(|| scan::refresh(profile.path(), &[], &AtomicBool::new(false)));
        // Hold the write reservation beyond the normal two-second writer timeout.
        std::thread::sleep(std::time::Duration::from_millis(2500));
        lock.commit()?;
        other.join().unwrap()
    })?;
    assert_eq!(
        owner.query_row("SELECT count(*) FROM scan_state", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn two_process_connections_and_incremental_refresh_do_not_replay_completed_rows() -> Result<()> {
    let root = tempdir()?;
    let profile = tempdir()?;
    let f = root.path().join("test.jsonl");
    let mut writer = std::io::BufWriter::new(fs::File::create(&f)?);
    for n in 0..1500 {
        writeln!(
            writer,
            r#"{{"sessionId":"synthetic-scaling","requestId":"request-{n}","type":"assistant","timestamp":"2026-03-03T10:00:00Z","message":{{"usage":{{"input_tokens":3,"output_tokens":1}}}}}}"#
        )?;
    }
    writer.flush()?;
    drop(writer);
    let roots = [(Source::Claude, vec![root.path().into()])];
    let started = std::time::Instant::now();
    std::thread::scope(|s| -> Result<()> {
        let tasks = (0..2)
            .map(|_| s.spawn(|| scan::refresh(profile.path(), &roots, &AtomicBool::new(false))))
            .collect::<Vec<_>>();
        for t in tasks {
            t.join().unwrap()?;
        }
        Ok(())
    })?;
    let initial = started.elapsed();
    let db = Connection::open(profile.path().join("manager-token-usage.sqlite"))?;
    let count: i64 = db.query_row("SELECT count(*) FROM scan_events", [], |r| r.get(0))?;
    assert_eq!(count, 1500);
    assert_eq!(
        data::read_native(profile.path())?.days[0].totals.total,
        6000
    );
    db.execute_batch("CREATE TRIGGER forbid_replay BEFORE UPDATE ON scan_files BEGIN SELECT RAISE(ABORT,'unexpected replay'); END;")?;
    let next = std::time::Instant::now();
    scan::refresh(profile.path(), &roots, &AtomicBool::new(false))?;
    println!(
        "1500 synthetic responses, concurrent first scan {} ms, unchanged scan {} ms, numeric observations {count}",
        initial.as_millis(),
        next.elapsed().as_millis()
    );
    Ok(())
}

#[test]
fn malformed_future_dates_and_missing_fields_cannot_poison_a_numeric_checkpoint() {
    use super::parser::{Parser, hash};
    let session = hash(b"claude-code:session:s:agent:");
    let mut p = Parser {
        session: String::new(),
        previous: None,
        malformed: 0,
        undated: 0,
    };
    let line=br#"{"type":"assistant","sessionId":"s","timestamp":1770278400,"message":{"usage":{"input_tokens":"5","output_tokens":2}}}"#;
    let e = p.parse(Source::Claude, line).unwrap();
    let expected = hash(
        format!("claude-code:{session}:1770278400000000:assistant:7:null:2:null:null:null:false")
            .as_bytes(),
    );
    assert_eq!((e.id, e.totals.exact), (expected, false));
    let line=br#"{"type":"assistant","timestamp":8000000000000000000,"message":{"usage":{"input_tokens":11}}}"#;
    assert!(p.parse(Source::Claude, line).is_none());
    assert_eq!(p.undated, 1);
}
