use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Duration};

const ID: &str = "dingdong.telemetry.installationId";
const VERSION: &str = "dingdong.telemetry.lastVersion";
const BUILD: &str = "dingdong.telemetry.lastBuild";
const PENDING: &str = "dingdong.telemetry.pendingLifecycleEvent";
const ENDPOINT: &str = "https://dingdong.xn--m8txu.com/v1/telemetry/lifecycle";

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
fn uuid(db: &Connection) -> Result<String> {
    Ok(db.query_row("SELECT lower(hex(randomblob(4))||'-'||hex(randomblob(2))||'-4'||substr(hex(randomblob(2)),2)||'-'||substr('89ab',(random() & 3)+1,1)||substr(hex(randomblob(2)),2)||'-'||hex(randomblob(6)))",[],|r|r.get(0))?)
}
fn next(db: &mut Connection, version: &str, build: &str) -> Result<Option<Event>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if get(&tx, crate::releases::CONSENT)?.as_deref() == Some("disabled") {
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
    let existing = get(&tx, "had-existing-profile")?.as_deref() == Some("true");
    let event = Event {
        schema_version: 1,
        event_id: uuid(&tx)?,
        installation_id,
        event: if existing || previous_version.is_some() {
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
        architecture: std::env::consts::ARCH.into(),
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
        if get(db, crate::releases::CONSENT)?.as_deref() == Some("disabled") {
            continue;
        }
        send(&event)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        put(&tx, VERSION, &event.current_version)?;
        put(&tx, BUILD, &event.current_build)?;
        tx.execute("DELETE FROM settings WHERE key=? AND json_valid(value) AND json_extract(value,'$.eventId')=?",(PENDING,&event.event_id))?;
        tx.commit()?;
    }
    Ok(())
}
pub(crate) fn sync(dir: &Path) -> Result<()> {
    if cfg!(feature = "preview")
        || crate::releases::VERSION.contains("-dev.")
        || std::env::args_os().any(|arg| arg == "--profile")
    {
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
    fn failed_delivery_retries_same_event_disable_clears_pending_and_upgrades_once() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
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
        put(&db, crate::releases::CONSENT, "disabled")?;
        deliver(&mut db, "2", "2", |_| panic!("after opt out"))?;
        put(&db, crate::releases::CONSENT, "enabled")?;
        deliver(&mut db, "2", "2", |ev| {
            assert_eq!(ev.event, "upgrade");
            assert_eq!(ev.previous_version.as_deref(), Some("1"));
            Ok(())
        })?;
        Ok(())
    }
}
