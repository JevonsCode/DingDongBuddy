use super::{
    calendar, data,
    model::{Filters, Snapshot, Source, Totals, write_csv},
    view::Period::*,
};
use anyhow::Result;
use chrono::NaiveDate;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::tempdir;
const FIXTURE: &str = include_str!("fixtures/flutter-token-usage.sql");
const CSV: &str = include_str!("fixtures/flutter-token-usage.csv");

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}
fn legacy(parent: &Path) -> Result<(PathBuf, PathBuf)> {
    let old = parent.join("old");
    let profile = parent.join("native");
    fs::create_dir_all(&old)?;
    fs::create_dir(&profile)?;
    let db = Connection::open(old.join("token-usage.sqlite"))?;
    db.execute_batch(FIXTURE)?;
    drop(db);
    Ok((old, profile))
}
fn files(dir: &Path) -> Result<BTreeMap<String, ([u8; 32], SystemTime)>> {
    let mut result = BTreeMap::new();
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let meta = e.metadata()?;
        if meta.is_file() {
            result.insert(
                e.file_name().to_string_lossy().to_string(),
                (Sha256::digest(fs::read(e.path())?).into(), meta.modified()?),
            );
        }
    }
    Ok(result)
}
fn area() -> Filters {
    Filters {
        year: 2026,
        from: date(2025, 12, 30),
        to: date(2026, 1, 2),
        sources: Source::ALL.into(),
    }
}
#[test]
fn released_flutters_numeric_tables_and_csv_round_trip_byte_for_byte() -> Result<()> {
    let root = tempdir()?;
    let (old, profile) = legacy(root.path())?;
    let before = files(&old)?;
    assert!(data::read_native(&profile)?.days.is_empty());
    assert_eq!(data::migrate(&profile, &old)?, Some(3));
    let observed = data::read_native(&profile)?;
    assert_eq!(observed.days.len(), 3);
    assert_eq!(observed.coverage.len(), 4);
    let mut result = Vec::new();
    assert_eq!(write_csv(&observed, &area(), &mut result)?, 3);
    assert_eq!(
        result,
        CSV.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes()
    );
    assert_eq!(data::migrate(&profile, &old)?, Some(0));
    assert_eq!(files(&old)?, before);
    let protected =
        String::from_utf8_lossy(&fs::read(profile.join("manager-token-usage.sqlite"))?).to_string();
    for text in [
        "synthetic-internal-1",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "sqlite_master of another app",
        "C:/private",
    ] {
        assert!(!protected.contains(text));
    }
    Ok(())
}
#[test]
fn filters_use_inclusive_dates_and_source_without_treating_missing_fields_as_zero() -> Result<()> {
    let root = tempdir()?;
    let (old, profile) = legacy(root.path())?;
    data::migrate(&profile, &old)?;
    let snap = data::read_native(&profile)?;
    let mut filter = area();
    filter.from = date(2026, 1, 1);
    filter.to = filter.from;
    filter.sources = [Source::Claude].into();
    let mut text = Vec::new();
    assert_eq!(write_csv(&snap, &filter, &mut text)?, 1);
    let text = String::from_utf8(text)?;
    assert!(text.contains("claude-code,17,12,,,,,,lower_bound"));
    assert!(!text.contains("2025-12-31"));
    assert!(!text.contains("dingdong,150"));
    let counts = calendar::counts(snap.days.iter().filter(|r| filter.accepts(r)));
    assert_eq!(counts.len(), 1);
    let day = &counts[&filter.from];
    assert_eq!(day.total, 17);
    assert_eq!(day.input, Some(12));
    assert_eq!(day.output, None);
    assert!(!day.complete());
    assert_eq!(day.non_cached(), None);
    filter.sources = [Source::DingDong].into();
    let mut text = Vec::new();
    assert_eq!(write_csv(&snap, &filter, &mut text)?, 1);
    assert!(String::from_utf8(text)?.contains("connectionTest"));
    let mut warned = snap.clone();
    warned.warnings.insert("daily_attribution_gap".into());
    let mut inner = Vec::new();
    write_csv(&warned, &filter, &mut inner)?;
    assert!(!String::from_utf8(inner)?.contains("daily_attribution_gap"));
    Ok(())
}
#[test]
fn noninteractive_read_preserves_uncheckpointed_legacy_wal_and_uses_new_rows() -> Result<()> {
    let root = tempdir()?;
    let (old, profile) = legacy(root.path())?;
    let live = Connection::open(old.join("token-usage.sqlite"))?;
    live.execute_batch("PRAGMA journal_mode=WAL;PRAGMA wal_autocheckpoint=0; INSERT INTO ai_companion_usage SELECT 'new-private-id',occurred_at,day,'resourceSelection',total,input,output,cached,cache_write,reasoning,exact,complete FROM ai_companion_usage LIMIT 1;")?;
    let before = files(&old)?;
    assert!(fs::metadata(old.join("token-usage.sqlite-wal"))?.len() > 0);
    assert_eq!(data::migrate(&profile, &old)?, Some(4));
    assert_eq!(data::migrate(&profile, &old)?, Some(0));
    assert_eq!(files(&old)?, before);
    assert_eq!(data::read_native(&profile)?.days.len(), 4);
    drop(live);
    Ok(())
}
#[test]
fn an_older_backup_does_not_roll_back_a_more_recent_verified_day() -> Result<()> {
    let root = tempdir()?;
    let (old, profile) = legacy(root.path())?;
    assert_eq!(data::migrate(&profile, &old)?, Some(3));
    let db = Connection::open(old.join("token-usage.sqlite"))?;
    db.execute(
        "UPDATE token_usage_meta SET value='2026-02-01T00:00:00Z' WHERE key='refreshed_at'",
        [],
    )?;
    assert_eq!(data::migrate(&profile, &old)?, Some(0));
    db.execute_batch("UPDATE token_usage_meta SET value='2026-01-15T00:00:00Z' WHERE key='refreshed_at'; UPDATE token_usage_days SET total=2 WHERE source='codex';")?;
    assert_eq!(data::migrate(&profile, &old)?, Some(0));
    let stored = data::read_native(&profile)?;
    assert_eq!(
        stored
            .days
            .iter()
            .find(|v| v.source == Source::Codex)
            .unwrap()
            .totals
            .total,
        150
    );
    Ok(())
}
#[test]
fn damaged_or_forged_cache_does_not_replace_existing_measurements() -> Result<()> {
    let root = tempdir()?;
    let (old, profile) = legacy(root.path())?;
    data::migrate(&profile, &old)?;
    let stamp = files(&profile)?;
    let input = Connection::open(old.join("token-usage.sqlite"))?;
    input.execute(
        "UPDATE token_usage_days SET total=-1 WHERE source='codex'",
        [],
    )?;
    assert!(data::migrate(&profile, &old).is_err());
    assert_eq!(files(&profile)?, stamp);
    input.execute_batch(
        "DROP TABLE token_usage_days;CREATE VIEW token_usage_days AS SELECT 'private' AS day;",
    )?;
    assert!(data::migrate(&profile, &old).is_err());
    assert_eq!(files(&profile)?, stamp);
    let empty = root.path().join("empty");
    fs::create_dir(&empty)?;
    assert_eq!(data::migrate(&profile, &empty)?, None);
    assert!(data::migrate(&profile, &old.join("token-usage.sqlite")).is_err());
    Ok(())
}
#[test]
fn presets_cross_calendar_boundaries_and_csv_never_exports_untrusted_diagnostics() -> Result<()> {
    let today = date(2026, 1, 1);
    assert_eq!(ThreeDays.range(today), Some((date(2025, 12, 30), today)));
    assert_eq!(
        LastMonth.range(today),
        Some((date(2025, 12, 1), date(2025, 12, 31)))
    );
    assert_eq!(Week.range(today), Some((date(2025, 12, 29), today)));
    assert_eq!(Year.range(today), Some((today, today)));
    assert_eq!(Quarter.range(today), Some((date(2025, 11, 1), today)));
    assert_eq!(
        Yesterday.range(today),
        Some((date(2025, 12, 31), date(2025, 12, 31)))
    );
    let mut snap = Snapshot::empty();
    snap.warnings = BTreeSet::from(["arbitrary-secret-warning".to_owned()]);
    let file = Vec::new();
    assert_eq!(write_csv(&snap, &area(), file)?, 0);
    let mut known = Totals::zero();
    known.input = Some(8);
    known.output = Some(2);
    known.total = 10;
    known.reasoning = Some(1);
    known.cached = Some(3);
    assert!(known.complete());
    assert_eq!(known.non_cached(), Some(7));
    known.cached = Some(20);
    assert!(!known.complete());
    Ok(())
}

#[test]
fn live_provider_receipts_preserve_original_protocol_semantics_and_privacy() -> Result<()> {
    use super::internal::{parsed, record_on};
    use serde_json::json;
    let root = tempdir()?;
    let (old, profile) = legacy(root.path())?;
    let complete = json!({"prompt_tokens":100,"completion_tokens":50,"total_tokens":150,
        "prompt_tokens_details":{"cached_tokens":30},"completion_tokens_details":{"reasoning_tokens":5},
        "irrelevant":"synthetic-secret-DO-NOT-SAVE"});
    let parsed_openai = parsed(false, &complete).unwrap();
    assert_eq!(
        (
            parsed_openai.total,
            parsed_openai.input,
            parsed_openai.cached,
            parsed_openai.write,
            parsed_openai.reasoning,
            parsed_openai.non_cached()
        ),
        (150, Some(100), Some(30), Some(0), Some(5), Some(120))
    );
    let anthropic = parsed(true,&json!({"input_tokens":9,"output_tokens":4,"cache_read_input_tokens":3,"cache_creation_input_tokens":2})).unwrap();
    assert_eq!(
        (
            anthropic.total,
            anthropic.input,
            anthropic.reasoning,
            anthropic.non_cached()
        ),
        (18, Some(14), None, Some(15))
    );
    let partial = parsed(
        true,
        &json!({"input_tokens":9,"output_tokens":4,"cache_creation_input_tokens":"100"}),
    )
    .unwrap();
    assert_eq!(
        (partial.total, partial.input, partial.exact),
        (13, None, false)
    );
    assert!(parsed(false,&json!({"prompt_tokens":-1,"total_tokens":9_007_199_254_740_992_i64,"completion_tokens":3.5})).is_none());
    assert!(parsed(false, &json!({"total_tokens":0})).is_some());
    assert!(super::record_internal(&profile, "analysis", false, &complete).is_err());
    super::record_internal(&profile, "connectionTest", false, &serde_json::Value::Null)?;
    assert!(data::read_native(&profile)?.days.is_empty());
    record_on(
        &profile,
        date(2026, 1, 1),
        "connectionTest",
        parsed_openai.clone(),
    )?;
    data::migrate(&profile, &old)?;
    record_on(&profile, date(2026, 1, 1), "connectionTest", partial)?;
    assert_eq!(data::migrate(&profile, &old)?, Some(0));
    let snapshot = data::read_native(&profile)?;
    let row = snapshot
        .days
        .iter()
        .find(|d| d.source == Source::DingDong)
        .unwrap();
    assert_eq!(
        (
            row.totals.total,
            row.events,
            row.partial,
            row.totals.exact,
            row.totals.input
        ),
        (313, 3, 1, false, None)
    );
    super::record_internal(&profile, "resourceSelection", false, &complete)?;
    let protected = fs::read(profile.join("manager-token-usage.sqlite"))?;
    assert!(!String::from_utf8_lossy(&protected).contains("synthetic-secret-DO-NOT-SAVE"));
    Ok(())
}
#[test]
fn separate_concurrent_internal_calls_count_once_per_provider_response() -> Result<()> {
    let tmp = tempdir()?;
    std::thread::scope(|scope| -> Result<()> {
        let mut jobs = vec![];
        for _ in 0..8 {
            let dir = tmp.path();
            jobs.push(scope.spawn(move || {
                super::record_internal(
                    dir,
                    "connectionTest",
                    false,
                    &serde_json::json!({"total_tokens":7}),
                )
            }));
        }
        for worker in jobs {
            worker.join().unwrap()?;
        }
        Ok(())
    })?;
    let snapshot = data::read_native(tmp.path())?;
    assert_eq!(
        (snapshot.days[0].totals.total, snapshot.days[0].events),
        (56, 8)
    );
    assert_eq!(snapshot.coverage[0].source, Source::DingDong);
    Ok(())
}
