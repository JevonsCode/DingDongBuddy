mod activity_inbox;
mod activity_lookup;
pub(crate) mod activity_policy;
pub(crate) mod attention;
mod match_context;
pub(crate) use activity_inbox::InboxOrder;
pub(crate) mod clip_edit;
pub(crate) mod clip_groups;
pub(crate) mod clip_rules;
pub(crate) mod clipboard_api;
pub(crate) mod clipboard_edit;
pub(crate) mod phone_activity;
mod phone_items;
pub(crate) mod prompts;
pub(crate) mod reminder_audio;
pub(crate) mod reminder_timing;
pub(crate) mod reminders;
pub(crate) mod resource_cards;
pub(crate) mod resources;
pub(crate) mod retention;
pub(crate) mod tray;
mod search;
pub(crate) use search::refresh as refresh_search;
pub use search::{Filters, IndexProgress, ListCursor};

#[cfg(test)]
use anyhow::bail;
use anyhow::{Context, Result};
use chrono::{Datelike, Local, TimeZone};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub section: Section,
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub groups: Vec<String>,
    pub source: String,
    pub updated: i64,
    pub pinned: bool,
    pub enabled: bool,
    pub copies: u32,
}
impl Item {
    pub fn clock(&self) -> String {
        Local
            .timestamp_millis_opt(self.updated)
            .single()
            .map(|t| {
                let now = Local::now();
                if t.date_naive() == now.date_naive() {
                    return t.format("%H:%M").to_string();
                }
                let year = t.year() != now.year();
                match crate::locale::language_code() {
                    "zh" => t
                        .format(if year {
                            "%Y年%-m月%-d日"
                        } else {
                            "%-m月%-d日"
                        })
                        .to_string(),
                    "es" => {
                        let month = [
                            "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct",
                            "nov", "dic",
                        ][t.month0() as usize];
                        if year {
                            format!("{} {month} {}", t.day(), t.year())
                        } else {
                            format!("{} {month}", t.day())
                        }
                    }
                    _ => t
                        .format(if year { "%b %-d, %Y" } else { "%b %-d" })
                        .to_string(),
                }
            })
            .unwrap_or_default()
    }
    pub fn summary(&self) -> String {
        if self.kind == "sensitive" {
            return "敏感内容已隐藏".into();
        }
        if self.kind == "mcp" {
            // The general list is visible while presenting. Arguments, URLs and environment values
            // belong in the explicitly opened configuration editor.
            return "MCP 服务配置".into();
        }
        self.body
            .split_whitespace()
            .take(50)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(110)
            .collect()
    }
}
#[cfg(test)]
mod performance;
#[cfg(test)]
mod search_tests;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Section {
    Clipboard,
    Library,
    Archive,
}
impl Section {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Clipboard => "clip",
            Self::Library => "library",
            Self::Archive => "archive",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub(crate) enum ActivityScope {
    #[default]
    All = 0,
    Requests = 1,
    Unread = 2,
}

#[derive(Clone)]
pub struct Activity {
    pub id: i64,
    pub source: String,
    pub summary: String,
    pub stamp: i64,
    pub seen: bool,
    pub topic: String,
    pub attention: bool,
    pub repeats: i64,
    pub entries: usize,
    pub unread_request: bool,
    /// Unread decision hidden behind a newer session event. The head stays
    /// unchanged for cursor pagination, history, and acknowledgements.
    pub request_preview: Option<(String, i64)>,
}
pub struct Store {
    pub(crate) created_here: bool,
    _text_index: Option<search::IndexWorker>,
    pub(crate) db: Connection,
    pub dir: PathBuf,
}
impl Store {
    pub fn open(dir: &Path, examples: bool) -> Result<Self> {
        Self::initialize(dir, examples, None)
    }
    pub fn open_desktop(dir: &Path, examples: bool, progress: &IndexProgress) -> Result<Self> {
        let mut store = Self::initialize(dir, examples, Some(progress))?;
        store._text_index = search::IndexWorker::start(&store).unwrap_or_else(|error| {
            eprintln!("后台搜索索引未启动：{error}");
            None
        });
        Ok(store)
    }
    fn initialize(dir: &Path, examples: bool, progress: Option<&IndexProgress>) -> Result<Self> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("无法创建数据目录 {}", dir.display()))?;
        let db_path = dir.join("dingdong.sqlite3");
        let had_profile = db_path.is_file();
        let mut db = Connection::open(&db_path)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        db.create_scalar_function(
            "case_fold",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |c| {
                let text = c.get_raw(0).as_str()?;
                Ok(text.to_lowercase())
            },
        )?;
        db.create_scalar_function(
            "clip_fingerprint",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |c| Ok(Sha256::digest(c.get_raw(0).as_str()?.as_bytes()).to_vec()),
        )?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
          CREATE TABLE IF NOT EXISTS items(section TEXT NOT NULL,id TEXT NOT NULL,kind TEXT NOT NULL,title TEXT NOT NULL,body TEXT NOT NULL,groups TEXT NOT NULL,source TEXT NOT NULL,updated INTEGER NOT NULL,pinned INTEGER NOT NULL DEFAULT 0,enabled INTEGER NOT NULL DEFAULT 1,copies INTEGER NOT NULL DEFAULT 1,PRIMARY KEY(section,id));
          CREATE INDEX IF NOT EXISTS item_order ON items(section,pinned DESC,updated DESC);
          CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS activity(id INTEGER PRIMARY KEY,source TEXT NOT NULL,message TEXT NOT NULL,stamp INTEGER NOT NULL,seen INTEGER NOT NULL DEFAULT 0);")?;
        db.execute_batch("
          CREATE TABLE IF NOT EXISTS item_meta(
            section TEXT NOT NULL,id TEXT NOT NULL,document TEXT NOT NULL DEFAULT '{}',
            tags TEXT NOT NULL DEFAULT '[]',sources TEXT NOT NULL DEFAULT '[]',origin TEXT,
            PRIMARY KEY(section,id),FOREIGN KEY(section,id) REFERENCES items ON DELETE CASCADE);
          CREATE INDEX IF NOT EXISTS archive_source ON item_meta(origin) WHERE section='archive';
          CREATE TABLE IF NOT EXISTS clipboard_formats(
            section TEXT NOT NULL,id TEXT NOT NULL,format TEXT NOT NULL,data BLOB NOT NULL,
            PRIMARY KEY(section,id,format),FOREIGN KEY(section,id) REFERENCES items ON DELETE CASCADE);
          CREATE TABLE IF NOT EXISTS thumbnails(section TEXT NOT NULL,id TEXT NOT NULL,png BLOB NOT NULL,PRIMARY KEY(section,id),FOREIGN KEY(section,id) REFERENCES items ON DELETE CASCADE);
          CREATE TABLE IF NOT EXISTS imported(section TEXT NOT NULL,id TEXT NOT NULL,PRIMARY KEY(section,id));")?;
        db.execute(
            "INSERT OR IGNORE INTO settings VALUES('had-existing-profile',?)",
            [had_profile.to_string()],
        )?;
        if examples {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.execute(
                "INSERT OR IGNORE INTO settings VALUES('preview1-seeded','true')",
                [],
            )? == 1
            {
                let now = Local::now().timestamp_millis();
                let examples = [
                    (
                        "clip",
                        "handoff",
                        "text",
                        "周五的设计交付",
                        "交付前再看三处细节：深色外观的文字对比、键盘焦点，以及窄窗口里的操作按钮。",
                        "[\"设计\",\"项目\"]",
                        "DingDong",
                    ),
                    (
                        "clip",
                        "guidelines",
                        "url",
                        "Apple Human Interface Guidelines",
                        "https://developer.apple.com/design/human-interface-guidelines/",
                        "[\"设计\"]",
                        "浏览器",
                    ),
                    (
                        "clip",
                        "palette",
                        "json",
                        "界面配色",
                        "{\"surface\":\"#F8F9FA\",\"accent\":\"#32678A\"}",
                        "[\"设计\"]",
                        "编辑器",
                    ),
                    (
                        "clip",
                        "release",
                        "command",
                        "本地构建命令",
                        "cargo build --release",
                        "[\"开发\"]",
                        "终端",
                    ),
                    (
                        "library",
                        "review",
                        "prompt",
                        "界面交付检查",
                        "检查界面层级、明暗两种外观、键盘操作和窗口缩放。",
                        "[\"设计\"]",
                        "本地",
                    ),
                    (
                        "library",
                        "weekly",
                        "prompt",
                        "整理本周要点",
                        "把本周进展整理成完成事项、待决定事项和下一步。",
                        "[\"项目\"]",
                        "本地",
                    ),
                    (
                        "library",
                        "words",
                        "skill",
                        "产品文案校对",
                        "---\nname: product-copy-review\ndescription: 校对产品界面文案并提供精简写法。\n---\n\n阅读用户提供的界面文案，标出歧义并给出精简写法。",
                        "[\"本地\",\"写作\"]",
                        "本地",
                    ),
                ];
                for (i, (group, id, kind, title, body, tags, source)) in examples.iter().enumerate()
                {
                    tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![group,id,kind,title,body,tags,source, now-i as i64*540000])?;
                }
            }
            tx.commit()?;
        }
        let needs_archive: bool = !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key='archive-schema-v2')",
            [],
            |r| r.get::<_, bool>(0),
        )?;
        if needs_archive {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.execute(
                "INSERT OR IGNORE INTO settings VALUES('archive-schema-v2','true')",
                [],
            )? == 1
            {
                migrate_archive_groups(&tx)?;
            }
            tx.commit()?;
        }
        dingdong_device_link::host::initialize(&db)?;
        retention::initialize(&db)?;
        if progress.is_some() {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            retention::trim(&tx, Local::now().timestamp_millis())?;
            tx.commit()?;
        }
        prompts::initialize(&db)?;
        reminders::schema(&db)?;
        attention::initialize(&db)?;
        activity_policy::initialize(&db, progress.is_some())?;
        phone_activity::initialize(&db)?;
        reminder_audio::schema(&db)?;
        resources::schema(&db)?;
        clipboard_api::initialize(&mut db)?;
        search::initialize(&mut db, progress)?;
        clipboard_api::index_order(&db)?;
        resources::backfill(&mut db)?;
        Ok(Self {
            created_here: !had_profile,
            _text_index: None,
            db,
            dir: dir.to_path_buf(),
        })
    }
    pub fn reader(dir: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            dir.join("dingdong.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        db.create_scalar_function(
            "case_fold",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |c| Ok(c.get_raw(0).as_str()?.to_lowercase()),
        )?;
        Self::register_clip_privacy(&db)?;
        Ok(Self {
            created_here: false,
            _text_index: None,
            db,
            dir: dir.to_path_buf(),
        })
    }
    pub fn setting(&self, key: &str) -> Option<String> {
        self.db
            .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute("INSERT INTO settings VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",(key,value))?;
        Ok(())
    }
    pub fn body(&self, section: Section, id: &str) -> Result<String> {
        Ok(self.db.query_row(
            "SELECT body FROM items WHERE section=?1 AND id=?2",
            params![section.key(), id],
            |r| r.get(0),
        )?)
    }
    pub fn editable_groups(&self, item: &Item) -> Result<Vec<String>> {
        if item.section == Section::Clipboard {
            let archived: Option<String> = self.db.query_row("SELECT i.groups FROM items i JOIN item_meta m USING(section,id) WHERE i.section='archive' AND m.origin=? ORDER BY i.updated DESC,i.id LIMIT 1", [&item.id], |r| r.get(0)).optional()?;
            if let Some(value) = archived {
                return Ok(serde_json::from_str(&value)?);
            }
        }
        Ok(item.groups.clone())
    }
    pub fn assign_groups(&self, item: &Item, groups: &[String]) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        self.assign_groups_in(&tx, item, groups)?;
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn assign_groups_in(
        &self,
        tx: &rusqlite::Transaction<'_>,
        item: &Item,
        groups: &[String],
    ) -> Result<()> {
        anyhow::ensure!(
            matches!(item.section, Section::Clipboard | Section::Archive),
            "请选择剪贴板条目"
        );
        let groups = clip_groups::normalize_membership(tx, groups)?;
        let encoded = serde_json::to_string(&groups)?;
        if item.section == Section::Archive {
            if groups.is_empty() {
                tx.execute(
                    "DELETE FROM items WHERE section='archive' AND id=?",
                    [&item.id],
                )?;
            } else {
                tx.execute(
                    "UPDATE items SET groups=?1 WHERE section='archive' AND id=?2",
                    params![encoded, item.id],
                )?;
            }
        } else {
            let previous: Option<String> = tx.query_row("SELECT id FROM item_meta WHERE section='archive' AND origin=? ORDER BY id LIMIT 1", [&item.id], |r| r.get(0)).optional()?;
            if let Some(id) = previous {
                if groups.is_empty() {
                    tx.execute("DELETE FROM items WHERE section='archive' AND id=?", [&id])?;
                } else {
                    tx.execute(
                        "UPDATE items SET groups=?1 WHERE section='archive' AND id=?2",
                        params![encoded, id],
                    )?;
                }
            } else if !groups.is_empty() {
                let id = self.new_id()?;
                save_archive_snapshot(tx, &item.id, &id, &encoded)?;
            }
            tx.execute(
                "UPDATE items SET groups='[]' WHERE section='clip' AND id=?",
                [&item.id],
            )?;
        }
        Ok(())
    }
    #[cfg(test)]
    pub fn put(&self, section: Section, item: &Item) -> Result<()> {
        self.put_if_body(section, item, None)
    }
    #[cfg(test)]
    pub fn put_if_body(&self, section: Section, item: &Item, expected: Option<&str>) -> Result<()> {
        if item.title.trim().is_empty() || item.id.is_empty() {
            bail!("标题不能为空")
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some(previous) = expected {
            let matches: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM items WHERE section=?1 AND id=?2 AND body=?3)",
                params![section.key(), item.id, previous],
                |r| r.get(0),
            )?;
            anyhow::ensure!(matches, "内容已被其他窗口修改，请重新打开编辑");
        }
        tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) ON CONFLICT(section,id) DO UPDATE SET kind=excluded.kind,title=excluded.title,body=excluded.body,groups=excluded.groups,source=excluded.source,updated=excluded.updated,pinned=excluded.pinned,enabled=excluded.enabled,copies=excluded.copies",params![section.key(),item.id,item.kind,item.title,item.body,serde_json::to_string(&item.groups)?,item.source,item.updated,item.pinned,item.enabled,item.copies])?;
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn new_id(&self) -> Result<String> {
        Ok(self
            .db
            .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?)
    }
    #[cfg(test)]
    pub fn capture(&self, body: &str, kind: &str, source: &str) -> Result<()> {
        let mut payload = crate::clipboard::Payload::text(body.into());
        payload.kind = kind.into();
        self.capture_payload(&payload, source)
    }
    pub fn capture_payload(&self, payload: &crate::clipboard::Payload, source: &str) -> Result<()> {
        self.capture_if(payload, source, |_| Ok(true)).map(|_| ())
    }
    pub(crate) fn capture_if(
        &self,
        payload: &crate::clipboard::Payload,
        source: &str,
        allowed: impl FnOnce(&Connection) -> Result<bool>,
    ) -> Result<Option<String>> {
        self.capture_tagged_if(payload, source, &[], allowed)
    }
    pub(crate) fn capture_tagged_if(
        &self,
        payload: &crate::clipboard::Payload,
        source: &str,
        origin_tags: &[String],
        allowed: impl FnOnce(&Connection) -> Result<bool>,
    ) -> Result<Option<String>> {
        let body = &payload.body;
        if body.trim().is_empty() {
            return Ok(None);
        }
        let files = payload.shell_file_metadata();
        let image_id = payload.picture_id();
        let thumb = payload
            .formats
            .iter()
            .find(|(k, _)| crate::clipboard::image_format(k))
            .and_then(|(k, b)| crate::clipboard::image_preview(k, b, 112).ok());
        let now = Local::now().timestamp_millis();
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if !allowed(&tx)? {
            return Ok(None);
        }
        let existing: Option<String> = if let Some(i) = &image_id {
            tx.query_row(
                "SELECT id FROM items WHERE section='clip' AND id=?",
                [i],
                |r| r.get(0),
            )
            .optional()?
        } else {
            tx.query_row(
                "SELECT c.id FROM list_cards c JOIN items i USING(section,id)
                 WHERE c.section='clip' AND c.fingerprint=?3 AND c.kind=?2 AND i.body=?1
                 ORDER BY c.time_key,c.id LIMIT 1",
                params![body, payload.kind, &Sha256::digest(body.as_bytes())[..]],
                |r| r.get(0),
            )
            .optional()?
        };
        let id = if let Some(id) = existing {
            tx.execute("UPDATE items SET updated=?1,copies=min(copies+1,4294967295) WHERE section='clip' AND id=?2",params![now,id])?;
            id
        } else {
            let id = match image_id {
                Some(i) => i,
                None => self.new_id()?,
            };
            let title = files
                .as_ref()
                .map(|(title, _)| title.to_owned())
                .unwrap_or_else(|| crate::classify::title(body));
            tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip',?1,?2,?3,?4,'[]',?5,?6)",params![id,payload.kind,title,body,source,now])?;
            id
        };
        tx.execute(
            "INSERT OR IGNORE INTO item_meta(section,id) VALUES('clip',?)",
            [&id],
        )?;
        if files.is_some() || !origin_tags.is_empty() {
            let raw: String = tx.query_row(
                "SELECT tags FROM item_meta WHERE section='clip' AND id=?",
                [&id],
                |r| r.get(0),
            )?;
            let mut saved: Vec<String> = serde_json::from_str(&raw)?;
            let file_tags = files.map(|(_, tags)| tags).unwrap_or_default();
            for tag in file_tags.iter().chain(origin_tags) {
                if !saved.iter().any(|s| s.eq_ignore_ascii_case(tag)) {
                    saved.push(tag.clone());
                }
            }
            tx.execute(
                "UPDATE item_meta SET tags=?2 WHERE section='clip' AND id=?1",
                params![id, serde_json::to_string(&saved)?],
            )?;
        }
        if !source.is_empty() {
            tx.execute("UPDATE item_meta SET sources=json_insert(sources,'$[#]',?2) WHERE section='clip' AND id=?1
                AND NOT EXISTS(SELECT 1 FROM json_each(item_meta.sources) WHERE value=?2)",params![id,source])?;
            tx.execute("UPDATE items SET source=(SELECT group_concat(value,' · ') FROM item_meta,json_each(item_meta.sources) WHERE item_meta.section='clip' AND item_meta.id=?1) WHERE section='clip' AND id=?1",[&id])?;
        }
        tx.execute(
            "DELETE FROM clipboard_formats WHERE section='clip' AND id=?",
            [&id],
        )?;
        for (format, data) in &payload.formats {
            tx.execute(
                "INSERT INTO clipboard_formats VALUES('clip',?1,?2,?3)",
                params![id, format, data],
            )?;
        }
        if let Some(png) = thumb {
            tx.execute(
                "INSERT OR REPLACE INTO thumbnails VALUES('clip',?1,?2)",
                params![id, png],
            )?;
        }
        retention::trim(&tx, now)?;
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(Some(id))
    }
    pub fn formats(&self, item: &Item) -> Result<Vec<(String, Vec<u8>)>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT format,data FROM clipboard_formats WHERE section=?1 AND id=?2",
        )?;
        Ok(stmt
            .query_map(params![item.section.key(), item.id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    #[cfg(test)]
    pub fn thumbnail(&self, item: &Item) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query_row(
                "SELECT png FROM thumbnails WHERE section=?1 AND id=?2",
                params![item.section.key(), item.id],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn picture(&self, item: &Item) -> Result<Option<Vec<u8>>> {
        let pic=self.db.query_row("SELECT format,data FROM clipboard_formats WHERE section=?1 AND id=?2 AND format IN ('PNG','CF_DIB','CF_DIBV5') LIMIT 1", params![item.section.key(),item.id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))).optional()?;
        pic.map(|(fmt, bytes)| crate::clipboard::image_preview(&fmt, &bytes, 1280))
            .transpose()
    }
    pub fn count(&self, section: Section) -> Result<i64> {
        Ok(self.db.query_row(
            "SELECT COUNT(*) FROM items WHERE section=?",
            [section.key()],
            |r| r.get(0),
        )?)
    }
    pub fn remove(&self, section: Section, id: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM items WHERE section=?1 AND id=?2",
            params![section.key(), id],
        )?;
        Ok(())
    }
    /// Validate a projected row again if a menu stayed open through a
    /// background edit, pin change, or privacy reclassification.
    pub(crate) fn matches_card(&self, item: &Item) -> Result<bool> {
        Ok(self.db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM items WHERE section=?1 AND id=?2 AND kind=?3 AND updated=?4 AND pinned=?5 AND enabled=?6)"
        )?.query_row(params![item.section.key(),item.id,item.kind,item.updated,item.pinned,item.enabled],|r|r.get(0))?)
    }
    pub fn flip(&self, section: Section, id: &str) -> Result<()> {
        let sql = match section {
            Section::Library => "UPDATE items SET enabled=NOT enabled WHERE section=?1 AND id=?2",
            Section::Clipboard | Section::Archive => {
                "UPDATE items SET pinned=NOT pinned WHERE section=?1 AND id=?2"
            }
        };
        self.db.execute(sql, params![section.key(), id])?;
        Ok(())
    }
    pub(crate) fn notification_seen(&self, id: i64) -> Result<()> {
        activity_policy::mark_seen(
            &self.db,
            id,
            activity_policy::Policy::read(&self.db)?.group,
            activity_policy::Receipt::ReadEntry(id),
        )?;
        Ok(())
    }

    pub(crate) fn seen(&self, id: i64) -> Result<activity_policy::HistoryEntry> {
        self.open_activity_card(id, None)
    }

    pub fn activity_detail(&self, id: i64) -> Result<String> {
        Ok(self
            .db
            .query_row("SELECT CASE WHEN coalesce(r.detail,'')='' THEN a.message ELSE a.message || char(10) || char(10) || r.detail END FROM activity a LEFT JOIN reminder_events r USING(id) WHERE a.id=?", [id], |r| r.get(0))?)
    }
    pub fn recent_count(&self) -> Result<i64> {
        Ok(self.db.query_row(
            "SELECT (SELECT COUNT(*) FROM activity_completion_times WHERE stamp>=?1)+(SELECT coalesce(sum(total),0) FROM activity_legacy_counts WHERE stamp>=?1)",
            [Local::now().timestamp_millis() - activity_policy::Policy::read(&self.db)?.hours * 3_600_000],
            |r| r.get(0),
        )?)
    }
    /// Count sessions using exactly the same identity rules as the paged view.
    /// A client without a verified conversation always has its own row.
    pub(crate) fn inbox_counts(&self) -> Result<(u32, u32)> {
        let grouped = activity_policy::Policy::read(&self.db)?.group;
        Ok(self
            .db
            .prepare_cached(
                "SELECT count(*), coalesce(sum(request),0) FROM (
                SELECT max(coalesce(r.kind='attention',0)) AS request
                FROM activity a
                LEFT JOIN activity_session_events s ON s.id=a.id AND ?1
                LEFT JOIN reminder_events r ON r.id=a.id
                WHERE a.seen=0
                GROUP BY s.client, s.conversation, CASE WHEN s.id IS NULL THEN a.id END
            )",
            )?
            .query_row([grouped], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }
}

fn migrate_archive_groups(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    let mut page = tx.prepare_cached(
        "SELECT id,groups,lower(hex(randomblob(16))) FROM items
         WHERE section='clip' AND id>=? AND json_array_length(groups)>0 ORDER BY id LIMIT 192",
    )?;
    let mut clear =
        tx.prepare_cached("UPDATE items SET groups='[]' WHERE section='clip' AND id=?")?;
    let mut cursor = String::new();
    loop {
        let rows = page
            .query_map([&cursor], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.is_empty() {
            return Ok(());
        }
        for (id, groups, archive_id) in rows {
            save_archive_snapshot(tx, &id, &archive_id, &groups)?;
            clear.execute([&id])?;
            cursor = id;
        }
    }
}

pub(crate) fn save_archive_snapshot(
    db: &rusqlite::Transaction<'_>,
    origin: &str,
    archive: &str,
    groups_json: &str,
) -> Result<()> {
    let changed=db.prepare_cached("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies)
        SELECT 'archive',?1,kind,title,body,?2,source,updated,pinned,enabled,copies FROM items WHERE section='clip' AND id=?3")?.execute(params![archive,groups_json,origin])?;
    anyhow::ensure!(changed == 1, "原记录已不存在");
    db.prepare_cached("INSERT INTO item_meta(section,id,document,tags,sources,origin) SELECT 'archive',?1,coalesce(m.document,'{}'),coalesce(m.tags,'[]'),coalesce(m.sources,'[]'),i.id FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section='clip' AND i.id=?2")?.execute(params![archive,origin])?;
    db.prepare_cached("INSERT INTO clipboard_formats SELECT 'archive',?1,format,data FROM clipboard_formats WHERE section='clip' AND id=?2")?.execute(params![archive,origin])?;
    db.prepare_cached("INSERT INTO thumbnails SELECT 'archive',?1,png FROM thumbnails WHERE section='clip' AND id=?2")?.execute(params![archive,origin])?;
    Ok(())
}
pub fn tags(input: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    input
        .split([',', '，'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grouped_history_migrates_across_page_boundaries_only_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path(), false)?;
        let tx = store.db.transaction()?;
        tx.execute("DELETE FROM settings WHERE key='archive-schema-v2'", [])?;
        let group = r#"["设计"]"#;
        for i in 0..433 {
            let id = if i == 0 {
                String::new()
            } else {
                format!("id-{i:04}")
            };
            tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip',?1,'text',?1,?1,?2,'fixture',?3)",
                params![id, if i % 17 == 16 { "[]" } else { group }, i])?;
        }
        tx.execute(
            "INSERT INTO clipboard_formats VALUES('clip','id-0204','text/html',X'00FE')",
            [],
        )?;
        tx.commit()?;
        drop(store);
        for _ in 0..2 {
            let store = Store::open(dir.path(), false)?;
            let counts = store.db.query_row("SELECT (SELECT count(*) FROM items WHERE section='clip' AND groups='[]'),
                count(*),count(DISTINCT m.origin) FROM items i JOIN item_meta m USING(section,id) WHERE i.section='archive' AND i.groups=?1",
                [group], |r|Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?,r.get::<_, i64>(2)?)))?;
            assert_eq!(counts, (433, 408, 408));
            assert!(store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM item_meta WHERE section='archive' AND origin='')",
                [],
                |r| r.get::<_, bool>(0)
            )?);
            assert!(store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM clipboard_formats f JOIN item_meta m USING(section,id)
                WHERE f.section='archive' AND m.origin='id-0204' AND f.data=X'00FE')",
                [],
                |r| r.get::<_, bool>(0)
            )?);
        }
        Ok(())
    }

    #[test]
    fn history_loads_previews_and_fetches_lossless_content_on_demand() {
        let dir = std::env::temp_dir().join(format!(
            "dingdong-store-{}-{}",
            std::process::id(),
            Local::now().timestamp_nanos_opt().unwrap()
        ));
        {
            let s = Store::open(&dir, false).unwrap();
            let long = "含有组合文字的剪贴板。".repeat(24000);
            s.capture(&long, "text", "测试").unwrap();
            s.capture(&long, "text", "测试").unwrap();
            let rows = s.list(Section::Clipboard, "剪贴板", "", 100).unwrap();
            assert_eq!(rows.len(), 1);
            let i = &rows[0];
            assert_eq!(i.copies, 2);
            assert_eq!(i.body.chars().count(), 180);
            assert_eq!(s.body(Section::Clipboard, &i.id).unwrap(), long);
            s.flip(Section::Clipboard, &i.id).unwrap();
            assert_eq!(
                s.list(Section::Clipboard, "", ":pinned", 1).unwrap().len(),
                1
            );
        }
        {
            let s = Store::open(&dir, true).unwrap();
            assert_eq!(s.list(Section::Clipboard, "", "", 100).unwrap().len(), 5);
            let i = s
                .list(Section::Library, "", "prompt", 10)
                .unwrap()
                .remove(0);
            s.remove(Section::Library, &i.id).unwrap();
        }
        {
            let s = Store::open(&dir, true).unwrap();
            assert_eq!(s.list(Section::Library, "", "", 10).unwrap().len(), 2);
        }
        for file in std::fs::read_dir(&dir).unwrap() {
            std::fs::remove_file(file.unwrap().path()).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
