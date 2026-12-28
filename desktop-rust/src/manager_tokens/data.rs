use super::model::{Coverage, Day, Snapshot, Source, Totals};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDate};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const NATIVE: &str = "manager-token-usage.sqlite";
const LEGACY: &str = "token-usage.sqlite";
pub(super) const SCHEMA:&str="
CREATE TABLE IF NOT EXISTS measured_days(day TEXT NOT NULL,source TEXT NOT NULL,purpose TEXT NOT NULL,document TEXT NOT NULL,stamp INTEGER NOT NULL,PRIMARY KEY(day,source,purpose)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS measured_coverage(source TEXT PRIMARY KEY,document TEXT NOT NULL,stamp INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS native_internal_days(day TEXT NOT NULL,purpose TEXT NOT NULL,document TEXT NOT NULL,PRIMARY KEY(day,purpose)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS measured_state(id INTEGER PRIMARY KEY CHECK(id=1),refreshed TEXT,warnings TEXT NOT NULL,stamp INTEGER NOT NULL);";

pub(super) fn linked(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}
pub(super) fn clean_directory(root: &Path) -> Result<()> {
    ensure!(root.is_absolute(), "请选择应用数据文件夹");
    for parent in root.ancestors() {
        let meta = fs::symlink_metadata(parent).context("无法读取所选目录")?;
        ensure!(meta.is_dir() && !linked(&meta), "不支持链接或重解析目录");
    }
    Ok(())
}
fn signature(path: &Path) -> Result<Option<(u64, SystemTime)>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(meta.is_file() && !linked(&meta), "不支持重解析点或特殊文件");
            Ok(Some((meta.len(), meta.modified()?)))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => bail!("无法读取用量索引"),
    }
}
fn readonly(path: &Path, immutable: bool) -> Result<Connection> {
    let mut uri = url::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("文件地址无效"))?;
    uri.set_query(Some(if immutable {
        "mode=ro&immutable=1"
    } else {
        "mode=ro"
    }));
    let db = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_secs(1))?;
    db.pragma_update(None, "trusted_schema", false)?;
    db.pragma_update(None, "query_only", true)?;
    Ok(db)
}
fn copy_regular(mut source: &fs::File, to: &Path) -> Result<()> {
    let meta = source.metadata()?;
    ensure!(meta.is_file() && !linked(&meta), "旧版索引文件已移动");
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    ensure!(
        io::copy(&mut source, &mut out)? == meta.len(),
        "旧版索引正在更新，请重试"
    );
    Ok(())
}
struct LegacyDb {
    db: Connection,
    _stage: Option<tempfile::TempDir>,
    _main_guard: fs::File,
    main: PathBuf,
    wal: PathBuf,
    main_before: (u64, SystemTime),
    wal_before: Option<(u64, SystemTime)>,
}
impl LegacyDb {
    fn verify(&self) -> Result<()> {
        ensure!(
            self._stage.is_some()
                || (signature(&self.main)? == Some(self.main_before)
                    && signature(&self.wal)? == self.wal_before),
            "旧版索引正在更新，请重试"
        );
        Ok(())
    }
}
fn legacy_snapshot(profile: &Path, folder: &Path) -> Result<Option<LegacyDb>> {
    clean_directory(folder)?;
    let main = folder.join(LEGACY);
    let wal = folder.join("token-usage.sqlite-wal");
    let Some(main_before) = signature(&main)? else {
        return Ok(None);
    };
    let wal_before = signature(&wal)?;
    let root = fs::canonicalize(folder)?;
    let guard = super::opened_file::open_in(&main, &root, wal_before.is_none())?;
    let (db, stage) = if wal_before.is_some_and(|(len, _)| len > 0) {
        let temp = tempfile::tempdir_in(profile).context("无法创建私有计量临时目录")?;
        let copy = temp.path().join(LEGACY);
        copy_regular(&guard, &copy)?;
        copy_regular(
            &super::opened_file::open_in(&wal, &root, false)?,
            &temp.path().join("token-usage.sqlite-wal"),
        )?;
        ensure!(
            signature(&main)? == Some(main_before) && signature(&wal)? == wal_before,
            "旧版索引正在更新，请重试"
        );
        (readonly(&copy, false)?, Some(temp))
    } else {
        (readonly(&main, true)?, None)
    };
    db.execute_batch("BEGIN")?;
    Ok(Some(LegacyDb {
        db,
        _stage: stage,
        _main_guard: guard,
        main,
        wal,
        main_before,
        wal_before,
    }))
}
pub(super) fn real_table(db: &Connection, table: &str) -> Result<bool> {
    let entry: Option<(String, String)> = db
        .query_row(
            "SELECT type,sql FROM sqlite_schema WHERE name=?",
            [table],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((kind, sql)) = entry else {
        return Ok(false);
    };
    ensure!(
        kind == "table"
            && sql
                .trim_start()
                .to_ascii_uppercase()
                .starts_with("CREATE TABLE"),
        "旧版计量表不是普通数据表"
    );
    Ok(true)
}
pub(super) fn has_column(db: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
        params![table, column],
        |r| r.get(0),
    )?)
}
pub(super) fn date(raw: &str) -> Result<NaiveDate> {
    let d = NaiveDate::parse_from_str(raw, "%Y-%m-%d").context("计量索引日期无效")?;
    ensure!(
        raw.len() == 10 && d.format("%Y-%m-%d").to_string() == raw,
        "计量索引日期无效"
    );
    Ok(d)
}
pub(super) fn nonnegative(row: &rusqlite::Row<'_>, n: usize) -> Result<i64> {
    let value: i64 = row.get(n)?;
    ensure!(value >= 0, "计量索引包含负数");
    Ok(value)
}
pub(super) fn maybe_count(row: &rusqlite::Row<'_>, n: usize) -> Result<Option<i64>> {
    let value: Option<i64> = row.get(n)?;
    ensure!(value.is_none_or(|v| v >= 0), "计量索引包含负数");
    Ok(value)
}
fn days(db: &Connection, snapshot: &mut Snapshot) -> Result<()> {
    let attr = if has_column(db, "token_usage_days", "attribution_gaps")? {
        "attribution_gaps"
    } else {
        "0"
    };
    let sql = format!(
        "SELECT day,source,total,CASE WHEN unknown_input=0 THEN input END,CASE WHEN unknown_output=0 THEN output END,CASE WHEN unknown_cached=0 THEN cached END,CASE WHEN unknown_write=0 THEN cache_write END,CASE WHEN unknown_reasoning=0 THEN reasoning END,inexact,events,partial,{attr} FROM token_usage_days WHERE source IN ('codex','claude-code','pi') ORDER BY day,source"
    );
    let mut query = db.prepare(&sql)?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let source = Source::parse(row.get_ref(1)?.as_str()?).context("计量来源无效")?;
        let partial = nonnegative(row, 10)?;
        let attribution = nonnegative(row, 11)? == 0;
        if !attribution {
            snapshot.warnings.insert("daily_attribution_gap".into());
        }
        snapshot.days.push(Day {
            day: date(row.get_ref(0)?.as_str()?)?,
            source,
            purpose: None,
            totals: Totals {
                total: nonnegative(row, 2)?,
                input: maybe_count(row, 3)?,
                output: maybe_count(row, 4)?,
                cached: maybe_count(row, 5)?,
                write: maybe_count(row, 6)?,
                reasoning: maybe_count(row, 7)?,
                exact: nonnegative(row, 8)? == 0,
                attribution,
                reported_breakdown: partial == 0,
            },
            events: nonnegative(row, 9)?,
            partial,
        });
    }
    Ok(())
}
fn internal(db: &Connection, snapshot: &mut Snapshot) -> Result<()> {
    let mut q=db.prepare("SELECT day,purpose,COUNT(*),SUM(total),CASE WHEN count(input)=count(*) THEN sum(input) END,CASE WHEN count(output)=count(*) THEN sum(output) END,CASE WHEN count(cached)=count(*) THEN sum(cached) END,CASE WHEN count(cache_write)=count(*) THEN sum(cache_write) END,CASE WHEN count(reasoning)=count(*) THEN sum(reasoning) END,min(exact),min(complete),sum(1-complete) FROM ai_companion_usage WHERE purpose IN ('analysis','resourceSelection','connectionTest') GROUP BY day,purpose ORDER BY day,purpose")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        snapshot.days.push(Day {
            day: date(row.get_ref(0)?.as_str()?)?,
            source: Source::DingDong,
            purpose: Some(row.get(1)?),
            totals: Totals {
                total: nonnegative(row, 3)?,
                input: maybe_count(row, 4)?,
                output: maybe_count(row, 5)?,
                cached: maybe_count(row, 6)?,
                write: maybe_count(row, 7)?,
                reasoning: maybe_count(row, 8)?,
                exact: row.get::<_, i64>(9)? == 1,
                attribution: true,
                reported_breakdown: row.get::<_, i64>(10)? == 1,
            },
            events: nonnegative(row, 2)?,
            partial: nonnegative(row, 11)?,
        });
    }
    snapshot.coverage.push(Coverage {
        source: Source::DingDong,
        availability: "available".into(),
        files: 0,
        malformed: 0,
        undated: 0,
        pending: 0,
    });
    Ok(())
}
fn from_legacy(db: &Connection) -> Result<Snapshot> {
    let has_days = real_table(db, "token_usage_days")?;
    let has_internal = real_table(db, "ai_companion_usage")?;
    ensure!(has_days || has_internal, "所选文件没有旧版 Token 计量表");
    let mut result = Snapshot::empty();
    if has_days {
        days(db, &mut result)?;
    }
    if has_internal {
        internal(db, &mut result)?;
    }
    if real_table(db, "token_usage_coverage")? {
        let mut q=db.prepare("SELECT source,availability,files_scanned,malformed_rows,undated_rows,pending_files FROM token_usage_coverage WHERE source IN ('codex','claude-code','pi') ORDER BY source")?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            let source = Source::parse(row.get_ref(0)?.as_str()?).context("来源无效")?;
            let availability: String = row.get(1)?;
            ensure!(
                matches!(
                    availability.as_str(),
                    "available" | "missing" | "unreadable"
                ),
                "覆盖状态无效"
            );
            result.coverage.push(Coverage {
                source,
                availability,
                files: nonnegative(row, 2)?,
                malformed: nonnegative(row, 3)?,
                undated: nonnegative(row, 4)?,
                pending: nonnegative(row, 5)?,
            });
        }
    }
    if real_table(db, "token_usage_meta")? {
        let at: Option<String> = db
            .query_row(
                "SELECT value FROM token_usage_meta WHERE key='refreshed_at'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(at) = at {
            DateTime::parse_from_rfc3339(&at).context("索引刷新时间无效")?;
            result.refreshed = Some(at);
        }
    }
    if real_table(db, "token_usage_events")? {
        for (column, where_clause, warn) in [
            (
                "raw_exact",
                "cumulative=1 AND raw_exact=0",
                "incomplete_cumulative_totals",
            ),
            (
                "ambiguous_epoch",
                "ambiguous_epoch=1",
                "ambiguous_counter_epoch",
            ),
        ] {
            if has_column(db, "token_usage_events", column)?
                && db.query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM token_usage_events WHERE {where_clause})"
                    ),
                    [],
                    |r| r.get::<_, bool>(0),
                )?
            {
                result.warnings.insert(warn.to_string());
            }
        }
    }
    Ok(result)
}
fn native_path(dir: &Path) -> PathBuf {
    dir.join(NATIVE)
}
pub(super) fn read_native(dir: &Path) -> Result<Snapshot> {
    let path = native_path(dir);
    if signature(&path)?.is_none() {
        return Ok(Snapshot::empty());
    }
    let db = readonly(&path, false)?;
    db.execute_batch("BEGIN")?;
    let mut result = Snapshot::empty();
    if !real_table(&db, "measured_days")? {
        return Ok(result);
    }
    let mut q = db.prepare("SELECT document FROM measured_days ORDER BY day,source,purpose")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        result
            .days
            .push(serde_json::from_str(row.get_ref(0)?.as_str()?)?);
    }
    let mut cov = db.prepare("SELECT document FROM measured_coverage ORDER BY source")?;
    let mut rows = cov.query([])?;
    while let Some(row) = rows.next()? {
        result
            .coverage
            .push(serde_json::from_str(row.get_ref(0)?.as_str()?)?);
    }
    if let Some((at, warn)) = db
        .query_row(
            "SELECT refreshed,warnings FROM measured_state WHERE id=1",
            [],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
    {
        result.refreshed = at;
        result.warnings = serde_json::from_str(&warn)?;
    }
    super::projection::include(&db, &mut result)?;
    super::internal::include(&db, &mut result)?;
    Ok(result)
}
pub(super) fn writer(profile: &Path) -> Result<Connection> {
    clean_directory(profile)?;
    let path = native_path(profile);
    signature(&path)?;
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.pragma_update(None, "trusted_schema", false)?;
    Ok(db)
}
pub(crate) fn migrate(profile: &Path, folder: &Path) -> Result<Option<usize>> {
    let Some(legacy) = legacy_snapshot(profile, folder)? else {
        return Ok(None);
    };
    let snapshot = from_legacy(&legacy.db)?;
    let mut native = writer(profile)?;
    let tx = native.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    let stamp = snapshot
        .refreshed
        .as_deref()
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .map(|v| v.timestamp_micros())
        .unwrap_or(0);
    let mut changed = 0;
    for day in &snapshot.days {
        changed+=tx.execute("INSERT INTO measured_days(day,source,purpose,document,stamp) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(day,source,purpose) DO UPDATE SET document=excluded.document,stamp=excluded.stamp WHERE measured_days.stamp<=excluded.stamp AND measured_days.document<>excluded.document",
            params![day.day.to_string(),day.source.key(),day.purpose.as_deref().unwrap_or(""),serde_json::to_string(day)?,stamp])?;
        tx.execute("UPDATE measured_days SET stamp=?4 WHERE day=?1 AND source=?2 AND purpose=?3 AND stamp<?4",params![day.day.to_string(),day.source.key(),day.purpose.as_deref().unwrap_or(""),stamp])?;
    }
    for coverage in &snapshot.coverage {
        tx.execute("INSERT INTO measured_coverage VALUES(?1,?2,?3) ON CONFLICT(source) DO UPDATE SET document=excluded.document,stamp=excluded.stamp WHERE measured_coverage.stamp<=excluded.stamp",params![coverage.source.key(),serde_json::to_string(coverage)?,stamp])?;
    }
    tx.execute("INSERT INTO measured_state(id,refreshed,warnings,stamp) VALUES(1,?1,?2,?3) ON CONFLICT(id) DO UPDATE SET refreshed=excluded.refreshed,warnings=excluded.warnings,stamp=excluded.stamp WHERE measured_state.stamp<=excluded.stamp",
        params![snapshot.refreshed,serde_json::to_string(&snapshot.warnings)?,stamp])?;
    super::projection::import(&legacy.db, &tx, &snapshot, stamp)?;
    legacy.verify()?;
    tx.commit()?;
    Ok(Some(changed))
}
