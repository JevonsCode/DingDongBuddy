use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

const DATABASE: &str = "dingdong.sqlite3";
const ADAPTER_HISTORY: &str = "Agent Adapter History";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Category {
    Images,
    Text,
    Files,
    Archive,
    Library,
    Configuration,
    Activity,
    AdapterHistory,
    Other,
}

impl Category {
    pub(super) const ALL: [Self; 9] = [
        Self::Images,
        Self::Text,
        Self::Files,
        Self::Archive,
        Self::Library,
        Self::Configuration,
        Self::Activity,
        Self::AdapterHistory,
        Self::Other,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Images => "剪贴板图片",
            Self::Text => "剪贴板文本",
            Self::Files => "剪贴板文件",
            Self::Archive => "永久归档",
            Self::Library => "资源库",
            Self::Configuration => "配置",
            Self::Activity => "Agent 动态",
            Self::AdapterHistory => "适配器历史",
            Self::Other => "其他文件",
        }
    }
    pub(super) fn visible(self, modules: crate::clipboard_mode::Modules) -> bool {
        match self {
            Self::Images | Self::Text | Self::Files | Self::Archive => modules.clipboard,
            Self::Library => modules.library,
            Self::Activity => modules.notifications,
            Self::AdapterHistory => modules.notifications || modules.library,
            Self::Configuration | Self::Other => true,
        }
    }
    pub(super) fn clearable(self) -> bool {
        matches!(
            self,
            Self::Images | Self::Text | Self::Files | Self::Activity | Self::AdapterHistory
        )
    }
    pub(super) fn clipboard(self) -> bool {
        matches!(self, Self::Images | Self::Files | Self::Text)
    }
    pub(super) fn boundary(self) -> &'static str {
        match self {
            Self::Images => {
                "将删除本库中的图片历史和附带的图片数据，包括此类置顶记录。永久归档及其图片会保留。"
            }
            Self::Text => "将删除文本、链接、代码和富文本历史，包括此类置顶记录。永久归档会保留。",
            Self::Files => "将删除文件引用历史，包括此类置顶记录。原始文件和永久归档会保留。",
            Self::Activity => "将删除动态、对应提醒回执和完成次数。提醒规则会保留。",
            Self::AdapterHistory => "将删除本资料目录保存的适配器修订文件。当前适配器配置会保留。",
            _ => "",
        }
    }

    fn item(section: &str, kind: &str) -> Option<Self> {
        match (section, kind) {
            ("clip", "image") => Some(Self::Images),
            ("clip", "file") => Some(Self::Files),
            ("clip", _) => Some(Self::Text),
            ("archive", _) => Some(Self::Archive),
            ("library", _) => Some(Self::Library),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Amount {
    pub(super) bytes: u64,
    pub(super) count: u64,
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) disk: u64,
    pub(super) rss: Option<u64>,
    pub(super) database_error: Option<String>,
    categories: [Amount; Category::ALL.len()],
}

impl Snapshot {
    pub(super) fn get(&self, category: Category) -> Amount {
        self.categories[category as usize]
    }
    pub(super) fn available(&self, category: Category) -> bool {
        self.database_error.is_none()
            || matches!(category, Category::AdapterHistory | Category::Other)
    }
    fn add(&mut self, category: Category, count: u64, bytes: u64) {
        let value = &mut self.categories[category as usize];
        value.count += count;
        value.bytes += bytes;
    }
}

#[cfg(windows)]
fn resident_bytes() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of_val(&counters) as u32;
    counters.cb = size;
    (unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) } != 0)
        .then_some(counters.WorkingSetSize as u64)
}

#[cfg(target_os = "linux")]
fn resident_bytes() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|s| s.strip_prefix("VmRSS:"))?;
    line.split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn resident_bytes() -> Option<u64> {
    None
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

fn file_category(name: &str) -> Option<Category> {
    match name {
        // The shared DB, WAL and indexes are already included in the physical total.
        "dingdong.sqlite3"
        | "dingdong.sqlite3-wal"
        | "dingdong.sqlite3-shm"
        | "dingdong.sqlite3-journal" => None,
        ADAPTER_HISTORY => Some(Category::AdapterHistory),
        "skill-objects-v2" | "Skill Packages" | "resource-library.json" | "trigger-groups.json" => {
            Some(Category::Library)
        }
        "Agent Adapters"
        | "api-port"
        | "agent-api.lock"
        | "agent-launchers.json"
        | "clipboard-category-rules.json"
        | "clipboard-group-order.json" => Some(Category::Configuration),
        _ => Some(Category::Other),
    }
}

fn measure_directory(dir: &Path, usage: &mut Snapshot) -> Result<()> {
    let mut pending = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = file_category(&entry.file_name().to_string_lossy());
        pending.push((entry.path(), kind));
    }
    while let Some((path, category)) = pending.pop() {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if link(&meta) {
            continue;
        }
        if meta.is_dir() {
            let entries = match fs::read_dir(&path) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            for entry in entries {
                pending.push((entry?.path(), category));
            }
        } else if meta.is_file() {
            usage.disk += meta.len();
            if let Some(category) = category {
                let count = u64::from(matches!(
                    category,
                    Category::AdapterHistory | Category::Other
                ));
                usage.add(category, count, meta.len());
            }
        }
    }
    Ok(())
}

pub(super) fn measure(dir: &Path) -> Result<Snapshot> {
    let mut usage = Snapshot {
        rss: resident_bytes(),
        ..Default::default()
    };
    measure_directory(dir, &mut usage)?;
    let mut database = Snapshot::default();
    match measure_database(dir, &mut database) {
        Ok(()) => {
            for category in Category::ALL {
                let amount = database.get(category);
                usage.add(category, amount.count, amount.bytes);
            }
        }
        Err(err) => usage.database_error = Some(format!("暂时无法读取数据库分类：{err}")),
    }
    Ok(usage)
}

fn measure_database(dir: &Path, usage: &mut Snapshot) -> Result<()> {
    let db = Connection::open_with_flags(
        dir.join(DATABASE),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_secs(3))?;
    let tx = db.unchecked_transaction()?;
    // Stream the classification and byte counts only. GROUP BY would put the
    // source text and thumbnail blobs in a temporary sorter before summing.
    let mut items = tx.prepare(
        "SELECT i.section,i.kind,
           octet_length(i.id)+octet_length(i.kind)+octet_length(i.title)+
           octet_length(i.body)+octet_length(i.groups)+octet_length(i.source)+
           COALESCE(octet_length(m.document),0)+COALESCE(octet_length(m.tags),0)+
           COALESCE(octet_length(m.sources),0)+COALESCE(octet_length(m.origin),0)+
           COALESCE(octet_length(t.png),0)+COALESCE((SELECT SUM(octet_length(f.data)+octet_length(f.format))
                FROM clipboard_formats f WHERE f.section=i.section AND f.id=i.id),0)
         FROM items i LEFT JOIN item_meta m USING(section,id) LEFT JOIN thumbnails t USING(section,id)",
    )?;
    let mut rows = items.query([])?;
    while let Some(row) = rows.next()? {
        let section = row.get_ref(0)?.as_str()?;
        let kind = row.get_ref(1)?.as_str()?;
        if let Some(category) = Category::item(section, kind) {
            usage.add(category, 1, row.get::<_, i64>(2)?.try_into()?);
        }
    }
    drop(rows);
    drop(items);
    let (count, bytes): (i64, i64) = tx.query_row(
        "SELECT COUNT(*),COALESCE(SUM(octet_length(a.source)+octet_length(a.message)+
        COALESCE(octet_length(c.document),0)+COALESCE(octet_length(r.detail),0)),0)
        FROM activity a LEFT JOIN activity_context c ON c.id=a.id LEFT JOIN reminder_events r ON r.id=a.id",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    usage.add(Category::Activity, count.try_into()?, bytes.try_into()?);
    let bytes: i64 = tx.query_row(
        "SELECT COALESCE(SUM(octet_length(key)+octet_length(value)),0) FROM settings",
        [],
        |row| row.get(0),
    )?;
    usage.add(Category::Configuration, 0, bytes.try_into()?);
    tx.commit()?;
    Ok(())
}

pub(super) fn location(dir: &Path) -> Result<PathBuf> {
    let path = dir.canonicalize()?;
    let database = fs::symlink_metadata(path.join(DATABASE))?;
    ensure!(
        path.is_dir() && database.is_file() && !link(&database),
        "当前资料目录无效"
    );
    Ok(path)
}

fn clear_adapter_files(folder: &Path) -> Result<()> {
    // Pin every parent during traversal. Removal never follows an external directory or file link.
    let _pins = crate::skill_packages::pin_selected_directory(folder)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if link(&meta) {
            continue;
        }
        if meta.is_dir() {
            clear_adapter_files(&path)?;
            match fs::remove_dir(path) {
                Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {}
                other => other?,
            }
        } else if meta.is_file() {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

pub(super) fn clear(dir: &Path, category: Category) -> Result<()> {
    ensure!(category.clearable(), "此类数据受保护");
    let dir = location(dir)?;
    if category == Category::AdapterHistory {
        let _root = crate::skill_packages::pin_selected_directory(&dir)?;
        let db = Connection::open_with_flags(
            dir.join(DATABASE),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        ensure!(
            category.visible(crate::clipboard_mode::Modules::read(&db)?),
            "Module disabled"
        );
        let target = dir.join(ADAPTER_HISTORY);
        match fs::symlink_metadata(&target) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => {
                let meta = other?;
                ensure!(meta.is_dir() && !link(&meta), "适配器历史目录不是本地目录");
            }
        }
        return clear_adapter_files(&target);
    }
    let mut db = Connection::open_with_flags(
        dir.join(DATABASE),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.pragma_update(None, "foreign_keys", true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure!(
        category.visible(crate::clipboard_mode::Modules::read(&tx)?),
        "Module disabled"
    );
    match category {
        Category::Images | Category::Files => {
            tx.execute(
                "DELETE FROM items WHERE section='clip' AND kind=?",
                [if category == Category::Images {
                    "image"
                } else {
                    "file"
                }],
            )?;
        }
        Category::Text => {
            tx.execute(
                "DELETE FROM items WHERE section='clip' AND kind NOT IN ('image','file')",
                [],
            )?;
        }
        Category::Activity => {
            tx.execute_batch("DELETE FROM activity; DELETE FROM activity_completion_times; DELETE FROM activity_delivery_keys; DELETE FROM activity_legacy_counts;")?;
        }
        _ => unreachable!(),
    }
    tx.commit().context("未能提交清理结果")
}
