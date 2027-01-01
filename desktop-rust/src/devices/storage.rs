use super::files::{CAP, Transfer};
use crate::{
    clipboard,
    store::{Section, Store},
};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use dingdong_device_link::{
    lan::{Credential, Identity, Network, Saved},
    protected,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::SocketAddrV4,
    path::{Path, PathBuf},
};

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS computer_devices(id TEXT PRIMARY KEY,credential BLOB NOT NULL,address TEXT NOT NULL,paused INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS device_details(id TEXT PRIMARY KEY,remark TEXT NOT NULL DEFAULT '',auto INTEGER NOT NULL DEFAULT 0,seen INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS device_file_jobs(peer TEXT NOT NULL,id TEXT NOT NULL,sending INTEGER NOT NULL,data TEXT NOT NULL,stamp INTEGER NOT NULL,terminal INTEGER NOT NULL,PRIMARY KEY(peer,id,sending));
      CREATE TABLE IF NOT EXISTS device_receipts(peer TEXT NOT NULL,id TEXT NOT NULL,kind TEXT NOT NULL,PRIMARY KEY(peer,id,kind));")?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS device_phone_routes(id TEXT PRIMARY KEY REFERENCES phone_devices(id) ON DELETE CASCADE,route TEXT NOT NULL);")?;
    Ok(())
}
pub(super) fn local(store: &Store) -> Result<Identity> {
    let id = match store.setting("phone.host_id") {
        Some(i) => i,
        None => {
            store.db.execute(
                "INSERT OR IGNORE INTO settings(key,value) VALUES('phone.host_id',?)",
                [store.new_id()?],
            )?;
            store.setting("phone.host_id").context("本机标识保存失败")?
        }
    };
    Ok(Identity {
        id,
        name: store
            .setting("device.localName")
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| identity_name(store)),
        platform: std::env::consts::OS.into(),
    })
}
pub(super) fn identity_name(store: &Store) -> String {
    store
        .setting("device.identityName")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(system_name)
}

#[cfg(target_os = "macos")]
fn system_name() -> String {
    let info = rustix::system::uname();
    let host = info.nodename().to_string_lossy();
    let host = host.strip_suffix(".local").unwrap_or(&host);
    validate_name(host, false).unwrap_or("Mac").to_owned()
}

#[cfg(not(target_os = "macos"))]
fn system_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Windows".into())
}
pub(super) fn network(store: &Store) -> Result<Network> {
    if let Some(value) = store.setting("device.loopback") {
        let addr: SocketAddrV4 = value.parse()?;
        Network::loopback(*addr.ip(), addr.port())
    } else {
        Network::system()
    }
}
pub(super) fn phone_interfaces(store: &Store) -> Result<Vec<std::net::IpAddr>> {
    let network = network(store)?;
    Ok(network
        .interfaces
        .into_iter()
        .map(|i| i.address.into())
        .collect())
}
pub(super) fn validate_name(name: &str, allow_blank: bool) -> Result<&str> {
    let name = name.trim();
    ensure!(
        (allow_blank || !name.is_empty())
            && name.encode_utf16().count() <= 160
            && !name
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
        "名称不能超过 160 个字符或包含换行"
    );
    Ok(name)
}
#[derive(Default, Clone)]
pub(super) struct Detail {
    pub remark: String,
    pub auto: bool,
    pub seen: i64,
}
pub(super) fn details(db: &Connection) -> Result<HashMap<String, Detail>> {
    let mut stmt = db.prepare("SELECT id,remark,auto,seen FROM device_details")?;
    Ok(stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                Detail {
                    remark: r.get(1)?,
                    auto: r.get(2)?,
                    seen: r.get(3)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<_>>()?)
}
pub(super) fn seen(db: &Connection, id: &str) -> Result<()> {
    db.execute("INSERT INTO device_details(id,seen) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET seen=excluded.seen",params![id,Utc::now().timestamp_millis()])?;
    Ok(())
}
pub(super) fn computers(db: &Connection) -> Result<HashMap<String, Saved>> {
    let mut stmt = db.prepare("SELECT id,credential,address,paused FROM computer_devices")?;
    let mut out = HashMap::new();
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, bool>(3)?,
        ))
    })? {
        let (id, protected, address, paused) = row?;
        let credential: Credential = serde_json::from_slice(&protected::unprotect(&protected)?)?;
        ensure!(credential.peer.id == id, "电脑配对身份不一致");
        out.insert(
            id,
            Saved {
                credential,
                address: address.parse()?,
                paused,
            },
        );
    }
    Ok(out)
}
pub(super) fn save_computer(
    store: &Store,
    credential: &Credential,
    address: SocketAddrV4,
) -> Result<()> {
    let bytes = protected::protect(&serde_json::to_vec(credential)?)?;
    let tx = store.db.unchecked_transaction()?;
    ensure!(
        !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM phone_devices WHERE id=?)",
            [&credential.peer.id],
            |r| r.get::<_, bool>(0)
        )?,
        "此设备标识已用于手机"
    );
    tx.execute("INSERT INTO computer_devices(id,credential,address) VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET credential=excluded.credential,address=excluded.address,paused=0",
        params![credential.peer.id,bytes,address.to_string()])?;
    seen(&tx, &credential.peer.id)?;
    tx.commit()?;
    Ok(())
}
pub(super) fn receive_file(store: &Store, view: &Transfer, path: &Path) -> Result<bool> {
    let out = path.to_str().context("接收路径无效")?.to_owned();
    let data = clipboard::files_bytes(std::slice::from_ref(&out)).context("接收路径无效")?;
    let payload = clipboard::Payload {
        body: out,
        kind: "file".into(),
        formats: vec![(clipboard::FILES.into(), data)],
    };
    let mut origin = vec![format!("device-origin:{}", view.peer)];
    if store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM computer_devices WHERE id=?)",
        [&view.peer],
        |r| r.get::<_, bool>(0),
    )? {
        origin.push("device-origin-computer".into());
    }
    Ok(store
        .capture_tagged_if(&payload, &format!("来自 {}", view.device), &origin, |db| {
            Ok(super::Modules::read(db)?.clipboard
                && db.execute(
                    "INSERT OR IGNORE INTO device_receipts VALUES(?,?,'file')",
                    params![view.peer, view.id],
                )? == 1)
        })?
        .is_some())
}
pub(super) fn receive_text(store: &Store, peer: &str, name: &str, v: &Value) -> Result<bool> {
    let dingdong_device_link::host::Incoming::Text {
        content, request, ..
    } = dingdong_device_link::host::incoming(v)?
    else {
        return Ok(false);
    };
    Ok(store
        .capture_tagged_if(
            &clipboard::Payload::text(content.into()),
            &format!("来自 {name}"),
            &[
                format!("device-origin:{peer}"),
                "device-origin-computer".into(),
            ],
            |db| match request {
                _ if !super::Modules::read(db)?.clipboard => Ok(false),
                Some(id) => Ok(db.execute(
                    "INSERT OR IGNORE INTO device_receipts VALUES(?,?,'text')",
                    params![peer, id],
                )? == 1),
                None => Ok(true),
            },
        )?
        .is_some())
}
pub(super) fn item_file(store: &Store, section: Section, id: &str) -> Result<Option<PathBuf>> {
    Ok(file_card(store, section, id)?.map(|card| card.path))
}

struct FileCard {
    path: PathBuf,
    source: String,
    kind: String,
    title: String,
    updated: i64,
}

fn file_card(store: &Store, section: Section, id: &str) -> Result<Option<FileCard>> {
    ensure!(
        matches!(section, Section::Clipboard | Section::Archive),
        "仅支持剪贴板条目"
    );
    // Resolve the path and public metadata from one validated snapshot.
    let sql = format!(
        "SELECT i.body,c.source,c.kind,c.title,c.updated
         FROM list_cards c JOIN items i USING(section,id)
         WHERE c.section=? AND c.id=? AND c.kind IN ('image','file') AND {} AND {}",
        Store::CLIP_PROJECTION_READY,
        Store::CURRENT_CLIP_CARD
    );
    let row = store
        .db
        .prepare_cached(&sql)?
        .query_row(params![section.key(), id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })
        .optional()?;
    let Some((body, source, kind, title, updated)) = row else {
        return Ok(None);
    };
    for value in body.lines().map(str::trim).filter(|v| !v.is_empty()) {
        let path = if value.starts_with("file:") {
            url::Url::parse(value)
                .ok()
                .and_then(|u| u.to_file_path().ok())
        } else {
            Some(PathBuf::from(value))
        };
        if let Some(path) = path
            && path.is_absolute()
            && path.is_file()
        {
            return Ok(Some(FileCard {
                path,
                source,
                kind,
                title,
                updated,
            }));
        }
    }
    anyhow::bail!("原文件已移动或不可用")
}
pub(super) fn phone_item(store: &Store, section: Section, id: &str, version: u8) -> Result<Value> {
    let Some(FileCard {
        path,
        source: name,
        kind,
        title,
        updated: time,
    }) = file_card(store, section, id)?
    else {
        return store.phone_item(section, id);
    };
    let size = path.metadata()?.len();
    let stamp = chrono::DateTime::<Utc>::from_timestamp_millis(time)
        .unwrap_or_default()
        .to_rfc3339();
    Ok(
        json!({"id":id,"title":title,"kind":kind,"sources":[name],"createdAt":stamp,"updatedAt":stamp,"sensitive":false,"fileName":path.file_name().unwrap_or_default().to_string_lossy(),"fileSize":size,"downloadable":version>=2||size<=CAP}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_cannot_be_resolved_through_stale_public_cards() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let path = dir.path().join("safe.txt");
        std::fs::write(&path, "fixture")?;
        store.capture(path.to_str().unwrap(), "file", "fixture")?;
        let section = Section::Clipboard;
        let id = &store.list(section, "", "", 1)?[0].id;
        assert_eq!(item_file(&store, section, id)?, Some(path));
        assert_eq!(phone_item(&store, section, id, 2)?["fileName"], "safe.txt");
        store.db.execute("INSERT INTO item_meta(section,id,tags) VALUES ('clip',?,'[\" Sensitive \"]') ON CONFLICT(section,id) DO UPDATE SET tags=excluded.tags",[id])?;
        for clear in [false, true] {
            if clear {
                store
                    .db
                    .execute("DELETE FROM list_pending WHERE id=?", [id])?;
            }
            assert!(item_file(&store, section, id)?.is_none());
            assert!(phone_item(&store, section, id, 2).is_err());
        }
        Ok(())
    }
}
