use super::format::parse_bundle;
use crate::store::Store;
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::{io::Read, path::Path};
pub(super) const LIMIT: u64 = 25 * 1024 * 1024;
#[derive(Clone)]
pub(super) struct Entry {
    pub id: String,
    pub sender: String,
    pub received: i64,
}
fn initialized(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='library_bundle_inbox' AND type='table')",[],|r|r.get(0))?)
}
fn existing(db: &Connection, peer: &str, transfer: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT id FROM library_bundle_inbox WHERE peer=? AND transfer=?",
            params![peer, transfer],
            |r| r.get(0),
        )
        .optional()?)
}
pub(crate) fn receive(
    store: &Store,
    peer_id: &str,
    peer_name: &str,
    transfer_id: &str,
    file: &Path,
) -> Result<String> {
    ensure!(
        [peer_id, transfer_id]
            .iter()
            .all(|v| !v.trim().is_empty() && v.chars().count() <= 256),
        "资源包传输标识无效"
    );
    let db = &store.db;
    if initialized(db)?
        && let Some(id) = existing(db, peer_id, transfer_id)?
    {
        return Ok(id);
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let input = options.open(file).context("无法读取已接收的资源包")?;
    let meta = input.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(meta.file_attributes() & 0x400 == 0, "资源包必须是普通文件");
    }
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "资源包必须是 25 MiB 以内的普通文件"
    );
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "资源包超过 25 MiB");
    let prepared = parse_bundle(&bytes).map_err(|_| anyhow::anyhow!("收到的资源包格式无效"))?;
    ensure!(!prepared.is_empty(), "收到的资源包为空");
    drop(prepared);
    let sender: String = peer_name
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect();
    let sender = if sender.trim().is_empty() {
        peer_id
    } else {
        sender.trim()
    };
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS library_bundle_inbox(id TEXT PRIMARY KEY,peer TEXT NOT NULL,transfer TEXT NOT NULL,sender TEXT NOT NULL,received INTEGER NOT NULL,body BLOB,UNIQUE(peer,transfer));
    CREATE INDEX IF NOT EXISTS library_inbox_recent ON library_bundle_inbox(received DESC,id DESC) WHERE body IS NOT NULL;")?;
    tx.execute("INSERT INTO library_bundle_inbox(id,peer,transfer,sender,received,body) VALUES(lower(hex(randomblob(16))),?1,?2,?3,?4,?5) ON CONFLICT(peer,transfer) DO NOTHING",params![peer_id,transfer_id,sender,Utc::now().timestamp_millis(),bytes])?;
    let id = existing(&tx, peer_id, transfer_id)?.context("无法保存资源包收据")?;
    tx.commit()?;
    Ok(id)
}
pub(super) fn list(store: &Store) -> Result<Vec<Entry>> {
    let db = &store.db;
    if !initialized(db)? {
        return Ok(Vec::new());
    }
    let mut stmt=db.prepare("SELECT id,sender,received FROM library_bundle_inbox WHERE body IS NOT NULL ORDER BY received DESC,id DESC")?;
    Ok(stmt
        .query_map([], |r| {
            Ok(Entry {
                id: r.get(0)?,
                sender: r.get(1)?,
                received: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}
pub(crate) fn count(store: &Store) -> Result<usize> {
    if !initialized(&store.db)? {
        return Ok(0);
    }
    let value = store.db.query_row(
        "SELECT count(*) FROM library_bundle_inbox WHERE body IS NOT NULL",
        [],
        |r| r.get::<_, i64>(0),
    )?;
    Ok(usize::try_from(value)?)
}
pub(super) fn read(store: &Store, id: &str) -> Result<Vec<u8>> {
    store
        .db
        .query_row(
            "SELECT body FROM library_bundle_inbox WHERE id=? AND body IS NOT NULL",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .context("未找到收到的资源包")
}
pub(super) fn dismiss(store: &Store, id: &str) -> Result<()> {
    store
        .db
        .execute("UPDATE library_bundle_inbox SET body=NULL WHERE id=?", [id])?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use tempfile::tempdir;

    #[test]
    fn test_receive_and_list() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();

        let json = br#"{"schemaVersion":2,"service":"DingDongBuddy","items":[{"id":"1","type":"prompt","title":"test","content":"hello","group":"Prompts","createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:00Z"}]}"#;
        let file_path = dir.path().join("test.json");
        std::fs::write(&file_path, json).unwrap();

        let id = receive(&store, "peer1", "Alice", "transfer1", &file_path).unwrap();
        assert!(!id.is_empty());

        drop(store);
        let store = Store::open(dir.path(), false).unwrap();
        let entries = list(&store).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, id);
        assert_eq!(entries[0].sender, "Alice");

        let body = read(&store, &id).unwrap();
        assert_eq!(body, json.to_vec());
    }

    #[test]
    fn test_unique_peer_transfer_preserved() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();

        let json = br#"{"schemaVersion":2,"service":"DingDongBuddy","items":[{"id":"1","type":"prompt","title":"test","content":"hello","group":"Prompts","createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:00Z"}]}"#;
        let file_path = dir.path().join("test.json");
        std::fs::write(&file_path, json).unwrap();

        let id1 = receive(&store, "peer1", "Alice", "transfer1", &file_path).unwrap();
        let id2 = receive(&store, "peer2", "Bob", "transfer1", &file_path).unwrap();
        assert_ne!(id1, id2);

        let entries = list(&store).unwrap();
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn test_replay_after_dismiss_does_not_reappear() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();

        let json = br#"{"schemaVersion":2,"service":"DingDongBuddy","items":[{"id":"1","type":"prompt","title":"test","content":"hello","group":"Prompts","createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:00Z"}]}"#;
        let file_path = dir.path().join("test.json");
        std::fs::write(&file_path, json).unwrap();

        let id = receive(&store, "peer1", "Alice", "transfer1", &file_path).unwrap();
        dismiss(&store, &id).unwrap();

        let entries = list(&store).unwrap();
        assert!(entries.is_empty());
        assert!(read(&store, &id).is_err());
        std::fs::remove_file(&file_path).unwrap();
        assert_eq!(
            receive(&store, "peer1", "Alice", "transfer1", &file_path).unwrap(),
            id
        );
        assert!(list(&store).unwrap().is_empty());
    }

    #[test]
    fn test_invalid_package_untouched() {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();

        let invalid = br#"not valid json"#;
        let file_path = dir.path().join("invalid.json");
        std::fs::write(&file_path, invalid).unwrap();

        let result = receive(&store, "peer1", "Alice", "transfer1", &file_path);
        assert!(result.is_err());

        let entries = list(&store).unwrap();
        assert!(entries.is_empty());
    }
}
