use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Duration};

const ID: &str = "dingdong.telemetry.installationId";
const VERSION: &str = "dingdong.telemetry.lastVersion";
const BUILD: &str = "dingdong.telemetry.lastBuild";
const PENDING: &str = "dingdong.telemetry.pendingLifecycleEvent";
const ENDPOINT: &str = "https://dingdong.xn--m8txu.com/v1/telemetry/lifecycle";
// Flutter saved "enabled" by default. Only a deliberate choice in the
// installed Rust UI can authorize delivery, even after an old backup import.
const OPT_IN: &str = "dingdong.telemetry.localOptIn.v2";
const PREVIEW_CHOICE: &str = "dingdong.telemetry.previewChoice.v2";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    schema_version: u8,
    event_id: String,
    installation_id: String,
    event: String,
    current_version: String,
    current_build: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_build: Option<String>,
    platform: String,
    architecture: String,
    occurred_at: String,
}
fn get(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
            r.get(0)
        })
        .optional()?)
}
fn put(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT INTO settings VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        (key, value),
    )?;
    Ok(())
}
pub(crate) fn isolated() -> bool {
    cfg!(feature = "preview")
        || crate::releases::VERSION.contains("-dev.")
        || std::env::args_os().any(|arg| arg == "--profile")
}

fn opted_in(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT count(*) = 2 FROM settings WHERE key IN (?1, ?2) AND value = 'enabled'",
        [OPT_IN, crate::releases::CONSENT],
        |row| row.get(0),
    )?)
}

pub(crate) fn consent(db: &Connection) -> Result<bool> {
    if isolated() {
        return Ok(get(db, PREVIEW_CHOICE)?.as_deref() == Some("enabled"));
    }
    opted_in(db)
}

pub(crate) fn set_consent(db: &Connection, enabled: bool) -> Result<()> {
    save_choice(db, enabled, isolated())
}

fn save_choice(db: &Connection, enabled: bool, isolated: bool) -> Result<()> {
    let value = if enabled { "enabled" } else { "disabled" };
    if isolated {
        return put(db, PREVIEW_CHOICE, value);
    }
    let tx = rusqlite::Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    put(&tx, crate::releases::CONSENT, value)?;
    put(&tx, OPT_IN, value)?;
    // Never replay a queued event from before the user's current consent.
    tx.execute("DELETE FROM settings WHERE key=?", [PENDING])?;
    tx.commit()?;
    Ok(())
}

fn uuid(db: &Connection) -> Result<String> {
    Ok(db.query_row("SELECT lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)||'-'||substr('89ab',(random() & 3)+1,1)||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6)))",[],|r|r.get(0))?)
}
// Match the desktop lifecycle protocol used by the relay.
fn architecture(arch: &str) -> &'static str {
    match arch {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "x86",
        _ => "other",
    }
}

fn next(db: &mut Connection, version: &str, build: &str) -> Result<Option<Event>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !opted_in(&tx)? {
        tx.execute("DELETE FROM settings WHERE key=?", [PENDING])?;
        tx.commit()?;
        return Ok(None);
    }
    if let Some(raw) = get(&tx, PENDING)?
        && let Ok(event) = serde_json::from_str::<Event>(&raw)
    {
        return Ok(Some(event));
    }
    let previous_version = get(&tx, VERSION)?;
    let previous_build = get(&tx, BUILD)?;
    if previous_version.as_deref() == Some(version)
        && previous_build.as_deref().is_none_or(|v| v == build)
    {
        return Ok(None);
    }
    let installation_id = match get(&tx, ID)? {
        Some(id) => id,
        None => {
            let id = uuid(&tx)?;
            put(&tx, ID, &id)?;
            id
        }
    };
    let existing = get(&tx, "had-existing-profile")?.as_deref() == Some("true")
        || get(&tx, crate::legacy::upgrade::CHOICE)?.as_deref() == Some("imported");
    let event = Event {
        schema_version: 1,
        event_id: uuid(&tx)?,
        installation_id,
        event: if existing || previous_version.is_some() || previous_build.is_some() {
            "upgrade"
        } else {
            "install"
        }
        .into(),
        current_version: version.into(),
        current_build: build.into(),
        previous_version,
        previous_build,
        platform: std::env::consts::OS.into(),
        architecture: architecture(std::env::consts::ARCH).into(),
        occurred_at: chrono::Utc::now().to_rfc3339(),
    };
    put(&tx, PENDING, &serde_json::to_string(&event)?)?;
    tx.commit()?;
    Ok(Some(event))
}
fn deliver(
    db: &mut Connection,
    version: &str,
    build: &str,
    mut send: impl FnMut(&Event) -> Result<()>,
) -> Result<()> {
    while let Some(event) = next(db, version, build)? {
        // Revocation clears the queue. A rapid off/on can restore the
        // opt-in while invalidating the event prepared by this worker.
        if !opted_in(db)? || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key=? AND json_extract(value,'$.eventId')=?)",
            (PENDING, &event.event_id),
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        send(&event)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "DELETE FROM settings WHERE key=? AND json_valid(value) AND json_extract(value,'$.eventId')=?",
            (PENDING, &event.event_id),
        )? == 1 {
            put(&tx, VERSION, &event.current_version)?;
            put(&tx, BUILD, &event.current_build)?;
        }
        tx.commit()?;
    }
    Ok(())
}
pub(crate) fn sync(dir: &Path) -> Result<()> {
    if isolated() {
        return Ok(());
    }
    static SYNC: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SYNC
        .lock()
        .map_err(|_| anyhow::anyhow!("匿名更新统计暂不可用"))?;
    let mut db = Connection::open(dir.join("dingdong.sqlite3"))?;
    db.busy_timeout(Duration::from_secs(3))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(0)
        .build()
        .into();
    deliver(
        &mut db,
        crate::releases::VERSION,
        crate::releases::VERSION,
        |event| {
            let res = agent
                .post(ENDPOINT)
                .header("Accept", "application/json")
                .send_json(event)?;
            ensure!(res.status().is_success(), "匿名统计暂不可用");
            Ok(())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrated_profile_is_an_upgrade_with_a_supported_architecture() -> Result<()> {
        for (target, expected) in [
            ("x86_64", "x64"),
            ("aarch64", "arm64"),
            ("x86", "x86"),
            ("unknown", "other"),
        ] {
            assert_eq!(architecture(target), expected);
        }
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
        put(&db, "had-existing-profile", "false")?;
        put(&db, crate::legacy::upgrade::CHOICE, "imported")?;
        save_choice(&db, true, false)?;
        let event = next(&mut db, "2", "2")?.unwrap();
        assert_eq!(event.event, "upgrade");
        assert_eq!(event.architecture, architecture(std::env::consts::ARCH));
        Ok(())
    }

    #[test]
    fn inherited_default_or_preview_choice_never_authorizes_reporting() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
        for old in [None, Some("enabled"), Some("disabled"), Some("unknown")] {
            if let Some(value) = old {
                put(&db, crate::releases::CONSENT, value)?;
            }
            put(&db, PENDING, "old event")?;
            save_choice(&db, true, true)?;
            assert!(!opted_in(&db)?);
            deliver(&mut db, "2", "2", |_| panic!("no explicit consent"))?;
            for key in [OPT_IN, PENDING, ID, VERSION, BUILD] {
                assert_eq!(get(&db, key)?, None, "{key}");
            }
        }
        Ok(())
    }

    #[test]
    fn opting_out_clears_pending_and_reenabling_cannot_replay_it() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
        put(&db, "had-existing-profile", "true")?;
        save_choice(&db, true, false)?;
        assert!(opted_in(&db)?);
        let old = next(&mut db, "2", "2")?.unwrap();
        assert_eq!(old.event, "upgrade");
        save_choice(&db, false, false)?;
        assert!(get(&db, PENDING)?.is_none());
        // A legacy setting alone cannot undo a local opt-out.
        put(&db, crate::releases::CONSENT, "enabled")?;
        assert!(!opted_in(&db)?);
        save_choice(&db, true, false)?;
        let new = next(&mut db, "3", "3")?.unwrap();
        assert_eq!(new.current_version, "3");
        assert_ne!(old.event_id, new.event_id);
        put(&db, crate::releases::CONSENT, "disabled")?;
        deliver(&mut db, "3", "3", |_| panic!("legacy opt-out"))?;
        assert!(get(&db, PENDING)?.is_none());
        Ok(())
    }

    #[test]
    fn failed_delivery_retries_same_event_disable_clears_pending_and_upgrades_once() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
        save_choice(&db, true, false)?;
        let mut first = String::new();
        assert!(
            deliver(&mut db, "1", "1", |ev| {
                first = ev.event_id.clone();
                anyhow::bail!("fixture offline")
            })
            .is_err()
        );
        deliver(&mut db, "1", "1", |ev| {
            assert_eq!(ev.event_id, first);
            assert_eq!(ev.event, "install");
            Ok(())
        })?;
        deliver(&mut db, "1", "1", |_| panic!("duplicate"))?;
        save_choice(&db, false, false)?;
        deliver(&mut db, "2", "2", |_| panic!("after opt out"))?;
        save_choice(&db, true, false)?;
        deliver(&mut db, "2", "2", |ev| {
            assert_eq!(ev.event, "upgrade");
            assert_eq!(ev.previous_version.as_deref(), Some("1"));
            Ok(())
        })?;
        Ok(())
    }
}
