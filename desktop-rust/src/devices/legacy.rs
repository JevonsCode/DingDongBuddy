use super::storage;
use crate::legacy::Imported;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use dingdong_device_link::{
    agent::Preferences,
    host, lan, protected,
    wire::{Cipher, Pairing},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::{
    io::Read,
    net::{Ipv4Addr, SocketAddrV4},
    path::Path,
};

pub(crate) const FILE: &str = "device-links.json";
const LIMIT: u64 = 4 * 1024 * 1024;

pub(super) fn phone_preference(db: &Connection, id: &str) -> Result<super::Preference> {
    let route = db
        .query_row(
            "SELECT route FROM device_phone_routes WHERE id=?",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(route
        .as_deref()
        .map(super::Preference::from_key)
        .unwrap_or_default())
}
/// The Flutter identity is part of the mutual connection proof. Keep it with its paired credentials.
pub(crate) fn read(tx: &Transaction<'_>, folder: &Path, report: &mut Imported) -> Result<()> {
    if !folder.join(FILE).is_file() {
        return Ok(());
    }
    tx.execute_batch("SAVEPOINT legacy_devices")?;
    let result = restore(tx, folder);
    match result {
        Ok((count, identity, skipped)) => {
            tx.execute_batch("RELEASE legacy_devices")?;
            report.device_links = count;
            report.device_identity = identity;
            if skipped > 0 {
                report.device_warning = Some(format!(
                    "有 {skipped} 台旧设备与当前配对冲突，已保留现有配对。"
                ));
            }
        }
        Err(error) => {
            tx.execute_batch("ROLLBACK TO legacy_devices; RELEASE legacy_devices")?;
            report.device_warning = Some(format!("旧版设备配对未导入。{error}"));
        }
    }
    Ok(())
}
fn text<'a>(value: &'a Value, key: &str, max: usize) -> Result<&'a str> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && s.encode_utf16().count() <= max && !s.chars().any(char::is_control)
        })
        .context("设备名称或标识无效")
}
fn restore(tx: &Transaction<'_>, folder: &Path) -> Result<(usize, bool, usize)> {
    let file = crate::skill_packages::open_selected_child(folder, FILE)
        .context("无法读取所选目录中的设备文件")?;
    ensure!(file.metadata()?.len() <= LIMIT, "设备文件超过大小限制");
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "设备文件超过大小限制");
    let document: Value = serde_json::from_slice(&data).context("设备文件格式无效")?;
    ensure!(document["version"] == 1, "设备文件版本不受支持");
    let peers = document["devices"]
        .as_array()
        .filter(|d| d.len() <= 4096)
        .context("配对设备列表无效")?;
    let local = &document["localDevice"];
    let local_id = text(local, "id", 160)?;
    let identity_name = text(local, "name", 160)?;
    let name = document["computerName"]
        .as_str()
        .and_then(|s| storage::validate_name(s, true).ok())
        .filter(|s| !s.is_empty())
        .unwrap_or(identity_name);
    host::initialize(tx)?;
    storage::init(tx)?;
    let old: Option<String> = tx
        .query_row(
            "SELECT value FROM settings WHERE key='phone.host_id'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let occupied:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM computer_devices UNION ALL SELECT 1 FROM phone_devices UNION ALL SELECT 1 FROM imported WHERE section='device-identity')",[],|r|r.get(0))?;
    ensure!(
        !occupied || old.as_deref() == Some(local_id),
        "本机已有其他配对身份，已保留现有设备"
    );
    let identity = tx.execute(
        "INSERT OR IGNORE INTO imported(section,id) VALUES('device-identity',?)",
        [local_id],
    )? == 1;
    if identity {
        tx.execute("INSERT INTO settings VALUES('phone.host_id',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[local_id])?;
        tx.execute(
            "INSERT OR IGNORE INTO settings VALUES('device.identityName',?)",
            [identity_name],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO settings VALUES('device.localName',?)",
            [name],
        )?;
    }
    let mut count = 0;
    let mut skipped = 0;
    for peer in peers {
        let id = text(peer, "id", 160)?;
        ensure!(id != local_id, "旧设备标识与本机相同");
        if tx.execute(
            "INSERT OR IGNORE INTO imported(section,id) VALUES('device-peer',?)",
            [id],
        )? == 0
        {
            continue;
        }
        let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM phone_devices WHERE id=?1 OR room=?2 UNION ALL SELECT 1 FROM computer_devices WHERE id=?1)",params![id,peer["room"].as_str()],|r|r.get(0))?;
        if exists {
            skipped += 1;
            continue;
        }
        save_peer(tx, local_id, identity_name, peer)?;
        count += 1;
    }
    Ok((count, identity, skipped))
}
fn save_peer(tx: &Transaction<'_>, local_id: &str, identity_name: &str, p: &Value) -> Result<()> {
    let id = text(p, "id", 160)?;
    let name = text(p, "name", 160)?;
    let room = text(p, "room", 100)?;
    let key = text(p, "secret", 44)?;
    Cipher::new(key).context("设备配对凭据无效")?;
    let platform = p["platform"]
        .as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(48)
        .collect::<String>();
    let paused = p["manuallyDisconnected"] == true;
    let automatic = p["autoSendClipboard"] == true;
    let remark = p["remark"]
        .as_str()
        .and_then(|s| storage::validate_name(s, true).ok())
        .unwrap_or("");
    let seen = p["lastSeenAt"]
        .as_str()
        .or(p["pairedAt"].as_str())
        .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
        .map_or(0, |v| v.timestamp_millis());
    if p["kind"] == "computer" {
        let credential = json!({"peer":{"id":id,"name":name,"platform":platform},"room":room,"secret":key,"host":p["connectionSide"]!="peer"});
        let bytes = protected::protect(&serde_json::to_vec(&credential)?)?;
        let ip = p["lanAddress"]
            .as_str()
            .and_then(|v| v.parse::<Ipv4Addr>().ok())
            .filter(|ip| ip.is_private() || ip.is_link_local())
            .unwrap_or(Ipv4Addr::UNSPECIFIED);
        tx.execute(
            "INSERT INTO computer_devices(id,credential,address,paused) VALUES(?,?,?,?)",
            params![
                id,
                bytes,
                SocketAddrV4::new(ip, lan::DIRECT_PORT).to_string(),
                paused
            ],
        )?;
    } else {
        let relay = p["relayUrl"]
            .as_str()
            .unwrap_or("https://dingdong.xn--m8txu.com");
        let pair=Pairing::parse_input(&URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({"v":1,"hostId":local_id,"hostName":identity_name,"relay":relay,"room":room,"secret":key}))?)).context("手机配对凭据或中继地址无效")?;
        let phone = host::Phone {
            id: id.into(),
            name: name.into(),
            platform,
            room: room.into(),
            paused,
        };
        host::bind(tx, &phone, &pair)?;
        host::pause(tx, id, paused)?;
        let route = match p["transportPreference"].as_str() {
            Some("localNetwork") => "localNetwork",
            Some("serviceRelay") => "serviceRelay",
            _ => "automatic",
        };
        tx.execute(
            "INSERT INTO device_phone_routes(id,route) VALUES(?,?)",
            params![id, route],
        )?;
        let kinds = p["agentNotificationKinds"].as_array();
        let enabled = p["receiveAgentNotifications"].as_bool().unwrap_or(true);
        Preferences {
            sharing: enabled,
            notifications: enabled,
            vibrate: p["vibrationEnabled"] != false,
            completion: kinds.is_none_or(|vals| vals.iter().take(8).any(|v| v == "completion")),
            attention: kinds.is_none_or(|vals| vals.iter().take(8).any(|v| v == "attention")),
        }
        .save(tx, id)?;
        if let Some(shared) = p["sharedClipboardItemIds"].as_array() {
            let mut ids = Vec::new();
            for s in shared
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !ids.contains(&s) {
                    ids.push(s)
                }
                if ids.len() == host::HISTORY_LIMIT {
                    break;
                }
            }
            for item in ids.into_iter().rev() {
                if let Some(section)=tx.query_row("SELECT section FROM items WHERE id=? AND section IN ('clip','archive') ORDER BY section='clip' DESC LIMIT 1",[item],|r|r.get::<_,String>(0)).optional()? {
                    host::remember_share(tx,id,&section,item)?;
                }
            }
        }
    }
    tx.execute(
        "INSERT INTO device_details(id,remark,auto,seen) VALUES(?,?,?,?)",
        params![id, remark, automatic, seen],
    )?;
    Ok(())
}
