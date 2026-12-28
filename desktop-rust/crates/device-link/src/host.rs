use crate::{protected, wire::Pairing};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

pub const HISTORY_LIMIT: usize = 50;
pub const MAX_TEXT: usize = 128 * 1024;

pub fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS phone_devices(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, platform TEXT NOT NULL,
            room TEXT NOT NULL UNIQUE, credential BLOB NOT NULL, paused INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS phone_shares(
            seq INTEGER PRIMARY KEY, phone TEXT NOT NULL REFERENCES phone_devices(id) ON DELETE CASCADE,
            section TEXT NOT NULL, item TEXT NOT NULL, UNIQUE(phone,section,item));
        CREATE INDEX IF NOT EXISTS phone_recent ON phone_shares(phone,seq DESC);
        CREATE TABLE IF NOT EXISTS phone_inbox(
            phone TEXT NOT NULL REFERENCES phone_devices(id) ON DELETE CASCADE,
            request TEXT NOT NULL, PRIMARY KEY(phone,request)) WITHOUT ROWID;
    ")?;
    crate::agent::schema(db)?;
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub room: String,
    pub paused: bool,
}

fn field(value: Option<&str>, max: usize) -> Option<&str> {
    value.map(str::trim).filter(|s| {
        !s.is_empty() && s.encode_utf16().count() <= max && !s.chars().any(char::is_control)
    })
}

impl Phone {
    pub fn from_hello(message: &Value, pair: &Pairing, expected: Option<&str>) -> Result<Self> {
        ensure!(message["type"] == "hello", "设备尚未握手");
        let device = &message["device"];
        // Older PWA peers omit kind. The phone relay cannot establish a trusted computer identity.
        ensure!(
            device["kind"].is_null() || device["kind"] == "phone",
            "此配对码仅用于手机"
        );
        let id = field(device["id"].as_str(), 160).context("设备标识无效")?;
        ensure!(
            expected.is_none_or(|value| value == id) && id != pair.host_id,
            "配对设备的身份已变化"
        );
        Ok(Self {
            id: id.into(),
            name: field(device["name"].as_str(), 80).unwrap_or("手机").into(),
            platform: field(device["platform"].as_str(), 48).unwrap_or("").into(),
            room: pair.room.clone(),
            paused: false,
        })
    }
}

pub fn bind(tx: &Transaction<'_>, peer: &Phone, pair: &Pairing) -> Result<()> {
    ensure!(peer.room == pair.room, "配对房间已变化");
    let credential = protected::protect(&serde_json::to_vec(pair)?)?;
    tx.execute("INSERT INTO phone_devices(id,name,platform,room,credential) VALUES(?1,?2,?3,?4,?5)
        ON CONFLICT(id) DO UPDATE SET name=excluded.name,platform=excluded.platform,room=excluded.room,
        credential=excluded.credential,paused=0",
        params![peer.id,peer.name,peer.platform,peer.room,credential])?;
    Ok(())
}

pub fn phones(db: &Connection) -> Result<Vec<Phone>> {
    let mut sql = db.prepare(
        "SELECT id,name,platform,room,paused FROM phone_devices ORDER BY name COLLATE NOCASE,id",
    )?;
    let result = sql.query_map([], |r| {
        Ok(Phone {
            id: r.get(0)?,
            name: r.get(1)?,
            platform: r.get(2)?,
            room: r.get(3)?,
            paused: r.get(4)?,
        })
    })?;
    Ok(result.collect::<rusqlite::Result<_>>()?)
}

pub fn credential(db: &Connection, phone: &Phone) -> Result<Pairing> {
    let bytes: Vec<u8> = db.query_row(
        "SELECT credential FROM phone_devices WHERE id=?1 AND room=?2",
        params![phone.id, phone.room],
        |r| r.get(0),
    )?;
    let pair: Pairing = serde_json::from_slice(&protected::unprotect(&bytes)?)?;
    ensure!(pair.room == phone.room, "配对房间不一致");
    pair.socket_url(true)?;
    pair.cipher()?;
    Ok(pair)
}

pub fn pause(db: &Connection, id: &str, paused: bool) -> Result<()> {
    ensure!(
        db.execute(
            "UPDATE phone_devices SET paused=?2 WHERE id=?1",
            params![id, paused]
        )? == 1,
        "设备已移除"
    );
    Ok(())
}
pub fn forget(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM phone_devices WHERE id=?", [id])?;
    Ok(())
}

pub fn remember_share(tx: &Transaction<'_>, phone: &str, section: &str, item: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM phone_shares WHERE phone=? AND section=? AND item=?",
        params![phone, section, item],
    )?;
    tx.execute(
        "INSERT INTO phone_shares(phone,section,item) VALUES(?,?,?)",
        params![phone, section, item],
    )?;
    tx.execute(
        "DELETE FROM phone_shares WHERE phone=?1 AND seq < (
        SELECT seq FROM phone_shares WHERE phone=?1 ORDER BY seq DESC LIMIT 1 OFFSET ?2)",
        params![phone, HISTORY_LIMIT as i64 - 1],
    )?;
    Ok(())
}

pub fn snapshot_ids(db: &Connection, phone: &str) -> Result<Vec<(String, String)>> {
    let mut sql = db.prepare(
        "SELECT section,item FROM phone_shares WHERE phone=?1 ORDER BY seq DESC LIMIT ?2",
    )?;
    let keys = sql.query_map(params![phone, HISTORY_LIMIT as i64], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    let mut keys = keys.collect::<rusqlite::Result<Vec<_>>>()?;
    keys.reverse();
    Ok(keys)
}

pub enum Incoming<'a> {
    Ignored,
    TooLarge(Value),
    Text {
        request: Option<&'a str>,
        content: &'a str,
        title: Option<&'a str>,
    },
}

pub fn incoming(message: &Value) -> Result<Incoming<'_>> {
    if message["type"] != "clipboard.create" {
        return Ok(Incoming::Ignored);
    }
    let Some(content) = message["content"].as_str() else {
        return Ok(Incoming::Ignored);
    };
    let request = match message.get("requestId") {
        None | Some(Value::Null) => None,
        Some(value) => Some(field(value.as_str(), 160).context("发送请求标识无效")?),
    };
    if content.len() > MAX_TEXT {
        let mut reply = json!({"type":"request.rejected","requestType":"clipboard.create","code":"text_too_large","maximumBytes":MAX_TEXT});
        if let Some(request) = request {
            reply["requestId"] = json!(request);
        }
        return Ok(Incoming::TooLarge(reply));
    }
    if content.trim().is_empty() {
        return Ok(Incoming::Ignored);
    }
    Ok(Incoming::Text {
        request,
        content,
        title: field(message["title"].as_str(), 256),
    })
}

/// Reserve before writing the received record in the same application transaction.
pub fn accept_once(tx: &Transaction<'_>, phone: &Phone, request: Option<&str>) -> Result<bool> {
    let active: Option<bool> = tx
        .query_row(
            "SELECT paused FROM phone_devices WHERE id=?1 AND room=?2",
            params![phone.id, phone.room],
            |r| r.get(0),
        )
        .optional()?;
    ensure!(active == Some(false), "设备已断开");
    Ok(match request {
        Some(id) => {
            tx.execute(
                "INSERT OR IGNORE INTO phone_inbox(phone,request) VALUES(?,?)",
                params![phone.id, id],
            )? == 1
        }
        None => true,
    })
}
pub fn welcome(pair: &Pairing) -> Value {
    json!({"type":"welcome","host":{"id":pair.host_id,"name":pair.host_name,"platform":std::env::consts::OS,"kind":"computer"},
        "permissions":{"autoSendClipboard":false,"transportPreference":"serviceRelay","receiveAgentNotifications":false,"agentNotificationKinds":[]}})
}
