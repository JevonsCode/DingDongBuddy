//! A local resource library has one selected folder per profile. Links are
//! scoped to the folder and the relative path (plus MCP server name). Neither
//! side owns deletions on the other side. Only explicit publishing writes files.
mod persist;
mod scan;
#[cfg(test)]
mod tests;
mod view;

use crate::{bridge::library_api::document, clipboard_mode::Modules, skill_store, store::Store};
use anyhow::{Context as _, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};
pub(crate) use view::{Changed, FolderView, OpenLocal};

#[derive(Clone)]
pub(crate) struct LinkedSource {
    root: PathBuf,
    key: Key,
    id: String,
}

impl LinkedSource {
    pub(crate) fn selected_count(store: &Store, selected_json: &str) -> Result<usize> {
        let config = Config::load(store)?;
        if !config.active() {
            return Ok(0);
        }
        let count: i64 = store.db.query_row(
            "SELECT count(*) FROM json_each(?1) j JOIN library_folder_links l
             ON l.root=?2 AND l.id=j.value",
            params![selected_json, config.name()],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(count)?)
    }

    /// One indexed lookup when opening a resource. The list and its hot
    /// rendering path never inspect links or touch the source directory.
    pub(crate) fn find(store: &Store, id: &str) -> Result<Option<Self>> {
        let config = Config::load(store)?;
        if !config.active() {
            return Ok(None);
        }
        Ok(store
            .db
            .query_row(
                "SELECT path, member FROM library_folder_links WHERE root=? AND id=?",
                params![config.name(), id],
                |r| {
                    Ok(Self {
                        root: config.root.clone(),
                        key: Key {
                            path: r.get(0)?,
                            member: r.get(1)?,
                        },
                        id: id.to_owned(),
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn description(&self) -> String {
        let path = self.root.join(&self.key.path);
        if self.key.member.is_empty() {
            path.display().to_string()
        } else {
            format!("{} · {}", path.display(), self.key.member)
        }
    }

    fn resolve<'a>(&self, plan: &'a Review) -> Option<&'a Row> {
        if plan.config.root != self.root {
            return None;
        }
        plan.rows.iter().find(|r| {
            r.id == self.id && r.state != State::Invalid && r.key.identity() == self.key.identity()
        })
    }
}

const SETTING: &str = "dingdong.library.folder";
#[derive(Default, Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Config {
    root: PathBuf,
    #[serde(default)]
    auto: bool,
}

impl Config {
    fn load(store: &Store) -> Result<Self> {
        match store
            .db
            .query_row("SELECT value FROM settings WHERE key=?", [SETTING], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
        {
            Some(s) => Ok(serde_json::from_str(&s)?),
            None => Ok(Self::default()),
        }
    }

    fn active(&self) -> bool {
        !self.root.as_os_str().is_empty()
    }
    fn name(&self) -> &str {
        self.root.to_str().unwrap_or_default()
    }

    fn save(&self, store: &Store) -> Result<()> {
        if self.active() {
            ensure!(self.root.to_str().is_some(), "路径编码无效");
            scan::check_root(store, &self.root)?;
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &store.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        require_library(&tx)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS library_folder_links(
          root TEXT NOT NULL,path TEXT NOT NULL,member TEXT NOT NULL,id TEXT NOT NULL,kind TEXT NOT NULL,
          title TEXT NOT NULL,base TEXT NOT NULL,PRIMARY KEY(root,path,member), UNIQUE(root,id))")?;
        store.set_setting(SETTING, &serde_json::to_string(self)?)?;
        tx.commit()?;
        Ok(())
    }
}

#[derive(Default, Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Kind {
    #[default]
    Prompt,
    Skill,
    Tool,
}
impl Kind {
    const ALL: [Self; 3] = [Self::Prompt, Self::Skill, Self::Tool];
    fn key(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Skill => "skill",
            Self::Tool => "mcp",
        }
    }
    fn dir(self) -> &'static str {
        match self {
            Self::Prompt => "prompts",
            Self::Skill => "skills",
            Self::Tool => "tools",
        }
    }
    fn parse(key: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.key() == key)
            .context("不支持的资源类型")
    }
}

#[derive(Default, Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
struct Key {
    path: String,
    member: String,
}
impl Key {
    fn new(path: &str, member: &str) -> Self {
        Self {
            path: path.to_owned(),
            member: member.to_owned(),
        }
    }

    // Match Windows paths independently of the spelling returned by read_dir.
    // Keep the real file name for display and I/O, and never fold MCP names.
    fn identity(&self) -> Self {
        if cfg!(windows) {
            Self::new(&self.path.to_lowercase(), &self.member)
        } else {
            self.clone()
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum State {
    Conflict,
    Invalid,
    Changed,
    #[default]
    New,
    LocalEdit,
    Missing,
    Removed,
    Same,
    Library,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReviewedTarget {
    title: String,
    scope: Value,
    activation: Value,
    trigger_groups: Value,
    template: bool,
    pinned: bool,
}

impl ReviewedTarget {
    fn from_document(doc: &Value) -> Self {
        Self {
            title: doc["title"].as_str().unwrap_or_default().to_owned(),
            scope: doc["scope"].clone(),
            activation: doc["activation"].clone(),
            trigger_groups: doc["triggerGroupIds"].clone(),
            template: doc["promptTemplateEnabled"].as_bool().unwrap_or_default(),
            pinned: doc["pinned"].as_bool().unwrap_or_default(),
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq, Clone)]
struct Row {
    key: Key,
    title: String,
    local_title: Option<String>,
    kind: Kind,
    id: String,
    disk: Option<String>,
    local: Option<String>,
    base: Option<String>,
    files: usize,
    enabled: bool,
    // Only an opened preview needs this. Background scans do not read scope documents.
    reviewed: Option<Box<ReviewedTarget>>,
    state: State,
    detail: String,
}

impl Row {
    fn problem(path: &str, kind: Kind, reason: &str) -> Self {
        Self {
            key: Key::new(path, ""),
            title: path.into(),
            kind,
            state: State::Invalid,
            detail: reason.into(),
            ..Default::default()
        }
    }
    fn incoming(&self) -> bool {
        matches!(self.state, State::New | State::Changed)
    }
    fn automatic(&self) -> bool {
        self.incoming() && !self.enabled
    }
    fn label(&self) -> &'static str {
        match self.state {
            State::Conflict => "两边已修改",
            State::Changed => "文件已更新",
            State::New => "待导入",
            State::LocalEdit => "本地已修改",
            State::Same => "已同步",
            State::Missing => "文件已移走",
            State::Removed => "本地已移除",
            State::Invalid => "需要检查",
            State::Library => "仅在本地",
        }
    }
}

fn local_digest(db: &Connection, kind: Kind, id: &str, body: &str) -> Result<String> {
    if kind == Kind::Skill
        && let Some(d) = db
            .query_row(
                "SELECT digest FROM managed_skill_heads WHERE id=?",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
    {
        return Ok(d);
    }
    Ok(scan::digest(kind, body))
}

#[derive(Default)]
struct Review {
    config: Config,
    rows: Vec<Row>,
    library: Vec<Row>,
}

fn compare(base: &str, disk: &str, local: &str) -> State {
    if disk == local {
        State::Same
    } else if disk == base {
        State::LocalEdit
    } else if local == base {
        State::Changed
    } else {
        State::Conflict
    }
}
fn require_library(db: &Connection) -> Result<()> {
    ensure!(Modules::read(db)?.library, "内容管理已关闭");
    Ok(())
}

fn review(store: &Store, config: Config) -> Result<Review> {
    require_library(&store.db)?;
    if !config.active() {
        return Ok(Review::default());
    }
    scan::check_root(store, &config.root)?;
    let mut files = scan::Scan::default().run(&config.root)?;
    let mut links = BTreeMap::new();
    let mut linked = BTreeSet::new();
    let mut stmt = store
        .db
        .prepare("SELECT path,member,id,kind,title,base FROM library_folder_links WHERE root=?")?;
    let mut cursor = stmt.query([config.name()])?;
    while let Some(r) = cursor.next()? {
        let key = Key {
            path: r.get(0)?,
            member: r.get(1)?,
        };
        let id: String = r.get(2)?;
        linked.insert(id.clone());
        let previous = links.insert(
            key.identity(),
            (
                key,
                id,
                Kind::parse(r.get_ref(3)?.as_str()?)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ),
        );
        ensure!(
            previous.is_none(),
            "同一路径存在多个关联，请检查文件名大小写"
        );
    }
    let mut locals = BTreeMap::new();
    let mut library = Vec::new();
    let mut stmt=store.db.prepare("SELECT id,kind,title,body,enabled FROM items WHERE section='library' AND kind IN ('skill','prompt','mcp') ORDER BY updated DESC,id")?;
    let mut cursor = stmt.query([])?;
    while let Some(r) = cursor.next()? {
        let id: String = r.get(0)?;
        let kind = Kind::parse(r.get_ref(1)?.as_str()?)?;
        let local = Some(local_digest(&store.db, kind, &id, r.get_ref(3)?.as_str()?)?);
        let row = Row {
            id: id.clone(),
            kind,
            title: r.get(2)?,
            enabled: r.get(4)?,
            local,
            state: State::Library,
            ..Default::default()
        };
        if linked.contains(&id) {
            locals.insert(id, row);
        } else {
            library.push(row);
        }
    }
    let mut seen = BTreeSet::new();
    for row in &mut files {
        let identity = row.key.identity();
        ensure!(
            seen.insert(identity.clone()),
            "文件名仅大小写不同，请检查资源目录"
        );
        if row.state == State::Invalid {
            links.retain(|k, _| k.path != identity.path);
            continue;
        }
        if let Some((_, id, kind, _, base)) = links.remove(&identity) {
            row.id = id.clone();
            if let Some(local) = locals.get(&id) {
                if row.kind != kind || local.kind != kind {
                    row.state = State::Invalid;
                    row.detail = "资源类型已改变".into();
                    continue;
                }
                row.local = local.local.clone();
                if row.title != local.title {
                    row.local_title = Some(local.title.clone());
                }
                row.enabled = local.enabled;
                row.state = compare(
                    &base,
                    row.disk.as_deref().unwrap_or_default(),
                    row.local.as_deref().unwrap_or_default(),
                );
            } else {
                row.state = State::Removed;
            }
            row.base = Some(base);
        }
    }
    for (key, id, kind, title, _) in links.into_values() {
        if let Some(local) = locals.get(&id) {
            files.push(Row {
                key,
                id,
                title,
                kind,
                state: State::Missing,
                local_title: Some(local.title.clone()),
                enabled: local.enabled,
                local: local.local.clone(),
                ..Default::default()
            });
        }
    }
    // Two independent edits can converge without a pull or a publish. Record
    // that agreement, or a later local undo could look like an incoming edit.
    let mut converged = files
        .iter_mut()
        .filter(|row| row.state == State::Same && row.disk != row.base)
        .peekable();
    if converged.peek().is_some() && Modules::read(&store.db)?.library {
        let writer = Store::open(&store.dir, false)?;
        for row in converged {
            persist::accept_common_version(&writer, &config, row)?;
            row.base.clone_from(&row.disk);
        }
    }
    files.sort_by(|a, b| (a.state, &a.key).cmp(&(b.state, &b.key)));
    Ok(Review {
        config,
        rows: files,
        library,
    })
}

// Only opted-in, inactive resources can change unattended. Read-only scans and
// package staging run outside the GPUI event loop. Recheck each write in its transaction.
pub(crate) fn watch(
    dir: PathBuf,
    mode: crate::clipboard_mode::Mode,
    sender: async_channel::Sender<crate::platform::Event>,
    cx: &mut gpui::AsyncApp,
) -> gpui::Task<()> {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(30))
                .await;
            if !mode.modules().library {
                continue;
            }
            let folder = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move { automatic(&folder) })
                .await;
            if matches!(result, Ok(true))
                && sender
                    .try_send(crate::platform::Event::ContentChanged)
                    .is_err()
            {
                break;
            }
        }
    })
}

fn automatic(dir: &Path) -> Result<bool> {
    let reader = Store::reader(dir)?;
    if !Modules::read(&reader.db)?.library {
        return Ok(false);
    }
    let config = Config::load(&reader)?;
    if !config.auto || !config.active() {
        return Ok(false);
    }
    let plan = review(&reader, config)?;
    let rows: Vec<_> = plan.rows.iter().filter(|r| r.automatic()).collect();
    if rows.is_empty() {
        return Ok(false);
    }
    let store = Store::open(dir, false)?;
    if !Modules::read(&store.db)?.library {
        return Ok(false);
    }
    let mut changed = false;
    for row in rows {
        changed |= persist::pull(&store, &plan.config, row, false).is_ok();
    }
    Ok(changed)
}
