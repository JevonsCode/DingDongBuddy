use super::{
    data, ledger,
    model::{Coverage, Source},
    parser::{self, Event, Parser},
    reader,
};
use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    offset: u64,
    head: String,
    tail: String,
    session: String,
    prior: Option<String>,
    malformed: i64,
    undated: i64,
}
fn matches(file: &mut File, size: u64, old: &Checkpoint) -> Result<bool> {
    Ok(old.offset <= size
        && reader::range_hash(file, 0, old.offset.min(4096))? == old.head
        && reader::range_hash(file, old.offset.saturating_sub(256), old.offset)? == old.tail)
}
#[derive(Debug)]
struct CheckpointAdvanced;
impl std::fmt::Display for CheckpointAdvanced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("计量文件已由其他窗口刷新")
    }
}
impl std::error::Error for CheckpointAdvanced {}
struct FileBatch<'a> {
    db: &'a mut Connection,
    source: Source,
    cancel: &'a AtomicBool,
    key: Vec<u8>,
    expected: Option<String>,
    fingerprint: File,
    parser: Parser,
    rows: usize,
    events: Vec<Event>,
    offset: u64,
}
impl FileBatch<'_> {
    fn commit(&mut self) -> Result<()> {
        if self.rows == 0 || self.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let end = self.offset;
        let next = Checkpoint {
            offset: end,
            head: reader::range_hash(&mut self.fingerprint, 0, end.min(4096))?,
            tail: reader::range_hash(&mut self.fingerprint, end.saturating_sub(256), end)?,
            session: self.parser.session.clone(),
            prior: self.parser.previous.clone(),
            malformed: self.parser.malformed,
            undated: self.parser.undated,
        };
        let doc = serde_json::to_string(&next)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored: Option<String> = tx
            .query_row(
                "SELECT checkpoint FROM scan_files WHERE h=?1",
                [&self.key],
                |r| r.get(0),
            )
            .optional()?;
        if stored != self.expected {
            return Err(CheckpointAdvanced.into());
        }
        let mut batch = ledger::Batch::new(&tx);
        for event in &self.events {
            batch.observe(event, None, false)?;
        }
        batch.finish()?;
        tx.execute("INSERT INTO scan_files(h,checkpoint) VALUES(?1,?2) ON CONFLICT(h) DO UPDATE SET checkpoint=excluded.checkpoint",params![self.key,doc])?;
        tx.execute("INSERT OR IGNORE INTO scan_state(id) VALUES(1)", [])?;
        if self.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        tx.commit()?;
        self.expected = Some(doc);
        self.rows = 0;
        self.events.clear();
        Ok(())
    }
    fn row(&mut self, end: u64, line: Option<&[u8]>) -> Result<()> {
        if let Some(line) = line {
            if !line.iter().all(u8::is_ascii_whitespace)
                && let Some(e) = self.parser.parse(self.source, line)
            {
                self.events.push(e);
            }
        } else {
            self.parser.malformed += 1
        }
        self.rows += 1;
        self.offset = end;
        if self.rows >= 128 {
            self.commit()?
        }
        Ok(())
    }
}
fn file_key(file: &Path) -> Result<Vec<u8>> {
    let as_text = file.to_string_lossy();
    #[cfg(windows)]
    let key = parser::hash(as_text.to_lowercase().as_bytes());
    #[cfg(not(windows))]
    let key = parser::hash(as_text.as_bytes());
    parser::binary(&key).context("计量文件标识无效")
}
fn scan_once(
    db: &mut Connection,
    source: Source,
    file: &Path,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<(i64, i64, bool)> {
    let mut stream = super::opened_file::open_in(file, root, false)?;
    let mut fp = stream.try_clone()?;
    let size = stream.metadata()?.len();
    let key = file_key(file)?;
    let expected: Option<String> = db
        .query_row(
            "SELECT checkpoint FROM scan_files WHERE h=?1",
            [&key],
            |r| r.get(0),
        )
        .optional()?;
    let saved: Option<Checkpoint> = expected.as_deref().map(serde_json::from_str).transpose()?;
    let old = match saved {
        Some(s) if matches(&mut fp, size, &s)? => Some(s),
        _ => None,
    };
    let fallback = || {
        parser::hash(
            format!(
                "{}:file:{}",
                source.key(),
                file.file_stem().unwrap_or_default().to_string_lossy()
            )
            .as_bytes(),
        )
    };
    let (start, session, previous, malformed, undated) = old.map_or_else(
        || (0, fallback(), None, 0, 0),
        |v| (v.offset, v.session, v.prior, v.malformed, v.undated),
    );
    let mut batch = FileBatch {
        db,
        cancel,
        source,
        key,
        expected,
        fingerprint: fp,
        parser: Parser {
            session,
            previous,
            malformed,
            undated,
        },
        rows: 0,
        events: Vec::new(),
        offset: start,
    };
    reader::lines(&mut stream, start, size, cancel, |end, row| {
        batch.row(end, row)
    })?;
    batch.commit()?;
    Ok((
        batch.parser.malformed,
        batch.parser.undated,
        batch.offset < size,
    ))
}
fn scan_file(
    db: &mut Connection,
    source: Source,
    file: &Path,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<(i64, i64, bool)> {
    for _ in 0..4 {
        match scan_once(db, source, file, root, cancel) {
            Err(e)
                if e.downcast_ref::<CheckpointAdvanced>().is_some()
                    && !cancel.load(Ordering::Relaxed) =>
            {
                continue;
            }
            outcome => return outcome,
        }
    }
    // Another process continues advancing this long file. Preserve its latest committed diagnostics.
    let key = file_key(file)?;
    let doc: String = db.query_row("SELECT checkpoint FROM scan_files WHERE h=?1", [key], |r| {
        r.get(0)
    })?;
    let point: Checkpoint = serde_json::from_str(&doc)?;
    Ok((
        point.malformed,
        point.undated,
        point.offset < fs::metadata(file)?.len(),
    ))
}
fn walk(
    db: &mut Connection,
    source: Source,
    root: &Path,
    cancel: &AtomicBool,
    c: &mut Coverage,
) -> Result<()> {
    match fs::symlink_metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {
            c.availability = "unreadable".into();
            return Ok(());
        }
        Ok(m) if data::linked(&m) || !m.is_dir() => {
            c.availability = "unreadable".into();
            return Ok(());
        }
        Ok(_) => (),
    }
    if data::clean_directory(root).is_err() {
        c.availability = "unreadable".into();
        return Ok(());
    }
    if c.availability == "missing" {
        c.availability = "available".into()
    }
    let canonical_root = fs::canonicalize(root)?;
    let Ok(entries) = fs::read_dir(root) else {
        c.availability = "unreadable".into();
        return Ok(());
    };
    let mut stack = vec![entries];
    while !stack.is_empty() && !cancel.load(Ordering::Relaxed) {
        let entry = match stack.last_mut().unwrap().next() {
            None => {
                stack.pop();
                continue;
            }
            Some(Err(_)) => {
                c.availability = "unreadable".into();
                continue;
            }
            Some(Ok(e)) => e,
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            c.availability = "unreadable".into();
            continue;
        };
        if data::linked(&meta) {
            continue;
        }
        if meta.is_dir() {
            if stack.len() >= 128 {
                c.availability = "unreadable".into();
                continue;
            }
            match fs::read_dir(&path) {
                Ok(dir) => stack.push(dir),
                Err(_) => c.availability = "unreadable".into(),
            }
        } else if meta.is_file()
            && path
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|v| v.eq_ignore_ascii_case("jsonl"))
        {
            match scan_file(db, source, &path, &canonical_root, cancel) {
                Ok((bad, undated, pending)) => {
                    c.files += 1;
                    c.malformed += bad;
                    c.undated += undated;
                    c.pending += i64::from(pending);
                }
                Err(e) if e.downcast_ref::<io::Error>().is_some() => {
                    c.availability = "unreadable".into()
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}
pub(super) fn refresh(
    profile: &Path,
    roots: &[(Source, Vec<PathBuf>)],
    cancel: &AtomicBool,
) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(anyhow!("已取消刷新"));
    }
    let mut db = data::writer(profile)?;
    // Two background scanners can overlap on slow disks. Wait for the other
    // writer without extending the timeout for interactive or migration work.
    db.busy_timeout(std::time::Duration::from_secs(15))?;
    {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(data::SCHEMA)?;
        tx.execute_batch(ledger::SCHEMA)?;
        tx.commit()?;
    }
    let mut cov = vec![];
    for (source, dirs) in roots {
        let mut item = Coverage {
            source: *source,
            availability: "missing".into(),
            files: 0,
            undated: 0,
            malformed: 0,
            pending: 0,
        };
        for dir in dirs {
            walk(&mut db, *source, dir, cancel, &mut item)?;
        }
        cov.push(item);
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("已取消刷新"));
        }
    }
    db.execute("INSERT INTO scan_state(id,refreshed,coverage) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET refreshed=excluded.refreshed,coverage=excluded.coverage",params![chrono::Utc::now().to_rfc3339(),serde_json::to_string(&cov)?])?;
    Ok(())
}
pub(super) fn roots_for(
    profile: &Path,
    explicit: bool,
    vars: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<(Source, Vec<PathBuf>)> {
    let value = |name: &str| vars(name).filter(|s| !s.is_empty()).map(PathBuf::from);
    let selected = [
        ("CODEX_HOME", ".codex", Source::Codex),
        ("CLAUDE_CONFIG_DIR", ".claude", Source::Claude),
        ("PI_CODING_AGENT_DIR", ".pi/agent", Source::Pi),
    ];
    // An explicitly selected application profile cannot borrow the account's Agent history.
    let home = (!explicit)
        .then(|| value("USERPROFILE").or_else(|| value("HOME")))
        .flatten();
    let mut result = Vec::new();
    for (key, fallback, source) in selected {
        let path = value(key).or_else(|| Some(home.as_ref()?.join(fallback)));
        let valid = path.as_ref().is_some_and(|p| {
            if !p.is_absolute() {
                return false;
            }
            if !explicit {
                return true;
            }
            profile.is_absolute()
                && p.strip_prefix(profile).is_ok_and(|rel| {
                    !rel.as_os_str().is_empty()
                        && rel
                            .components()
                            .all(|c| matches!(c, std::path::Component::Normal(_)))
                })
        });
        let Some(root) = path.filter(|_| valid) else {
            continue;
        };
        let paths = match source {
            Source::Codex => vec![root.join("sessions"), root.join("archived_sessions")],
            Source::Claude => vec![root.join("projects")],
            Source::Pi => vec![root.join("sessions")],
            Source::DingDong => unreachable!(),
        };
        result.push((source, paths));
    }
    result
}
