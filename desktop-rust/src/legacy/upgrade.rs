//! User-confirmed 1.x upgrade. Discovery inspects file names only.
use super::*;
use std::{fs, path::PathBuf, time::SystemTime};

mod preview;

pub(crate) const CHOICE: &str = "legacy.upgrade.v1";
const FILES: &[&str] = &[
    "clipboard-history.sqlite",
    "resource-library.json",
    crate::resource_transfer::HISTORY_FILE,
    "agent-activity.json",
    "trigger-groups.json",
    "shared_preferences.json",
    "clipboard-group-order.json",
    "clipboard-category-rules.json",
];

#[derive(Clone)]
pub(crate) struct Source {
    pub(crate) folder: PathBuf,
    native: Option<PathBuf>,
}

impl Source {
    pub(crate) fn selected(folder: PathBuf) -> Self {
        Self {
            folder,
            native: None,
        }
    }

    pub(crate) fn discover(allowed: bool) -> Option<Self> {
        if !allowed {
            return None;
        }
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        let roaming = std::env::var_os("APPDATA");
        Self::locate(
            std::env::consts::OS,
            home.as_deref().map(Path::new),
            roaming.as_deref().map(Path::new),
        )
    }

    fn locate(os: &str, home: Option<&Path>, roaming: Option<&Path>) -> Option<Self> {
        let (folder, native) = match os {
            "windows" => {
                let root = roaming.or(home)?;
                (
                    root.join("DingDong"),
                    root.join("Jevons/DingDong/shared_preferences.json"),
                )
            }
            "macos" => {
                let library = home?.join("Library");
                (
                    library.join("Application Support/DingDong"),
                    library.join("Preferences/com.dingdongbuddy.app.plist"),
                )
            }
            _ => return None,
        };
        if !folder.is_absolute()
            || (folder.exists()
                && (!folder.is_dir() || fs::symlink_metadata(&folder).ok()?.is_symlink()))
        {
            return None;
        }
        (FILES.iter().any(|name| folder.join(name).is_file()) || native.is_file()).then_some(Self {
            folder,
            native: Some(native),
        })
    }

    #[cfg(test)]
    pub(crate) fn run(&self, destination: &Path) -> Result<Imported> {
        self.run_for_profile(destination, false)
    }

    pub(crate) fn run_for_profile(
        &self,
        destination: &Path,
        first_launch: bool,
    ) -> Result<Imported> {
        let mut store = Store::open(destination, false)?;
        // An installation may only have system preferences. Never create a
        // legacy directory or use the parent as an implicit source.
        if !self.folder.try_exists()? && self.preferences().is_some_and(Path::is_file) {
            let empty = tempfile::tempdir()?;
            return super::import_with_options(&mut store, empty.path(), Some(self), first_launch);
        }
        super::import_with_options(&mut store, &self.folder, Some(self), first_launch)
    }

    pub(super) fn preferences(&self) -> Option<&Path> {
        self.native.as_deref()
    }

    // Reject an incomplete cross-file generation. SQLite itself is read through
    // a single read transaction, including committed rows still in its WAL.
    pub(super) fn generation(&self) -> Result<Vec<Option<(u64, SystemTime)>>> {
        FILES
            .iter()
            .chain(
                [
                    "clipboard-history.sqlite-wal",
                    "clipboard-history.sqlite-journal",
                ]
                .iter(),
            )
            .map(|name| self.folder.join(name))
            .chain(self.native.iter().cloned())
            .map(|path| match fs::symlink_metadata(&path) {
                Ok(meta) => {
                    ensure!(meta.is_file() && !meta.is_symlink(), "旧版资料文件无效");
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        ensure!(meta.file_attributes() & 0x400 == 0, "不支持重解析文件");
                    }
                    Ok(Some((meta.len(), meta.modified()?)))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            })
            .collect()
    }
}

pub(super) fn version(db: &Connection) -> Result<i64> {
    Ok(db.pragma_query_value(None, "data_version", |row| row.get(0))?)
}

// Existing history has priority. Move only incoming overflow to an archive,
// retaining rich formats and images, so startup trimming cannot evict current data.
pub(super) fn protect_history(tx: &Transaction<'_>, report: &mut Imported) -> Result<()> {
    let policy = crate::store::retention::Retention::read(tx)?;

    let used:i64=tx.query_row("SELECT count(*) FROM items WHERE section='clip' AND pinned=0 AND id NOT IN (SELECT id FROM incoming_clips)",[],|r|r.get(0))?;
    tx.execute_batch("CREATE TEMP TABLE overflow(id TEXT PRIMARY KEY)")?;
    tx.execute(
        "INSERT INTO overflow SELECT id FROM (
        SELECT i.id,i.updated,row_number() OVER(ORDER BY i.updated DESC,i.id) AS pos
        FROM incoming_clips n JOIN items i USING(id) WHERE i.section='clip' AND i.pinned=0
    ) WHERE pos>?",
        [policy.items - used],
    )?;
    let mut query =
        tx.prepare("SELECT id,archived,groups_json FROM overflow JOIN incoming_clips USING(id)")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let archive = format!("ARCHIVE-{id}");
        let groups: String = row.get(2)?;
        if row.get::<_, bool>(1)? {
            // This group snapshot was created in this transaction, before we knew
            // it would become the only remaining copy of the clipboard entry.
            tx.execute(
                "UPDATE items SET groups=? WHERE section='archive' AND id=?",
                (&groups, &archive),
            )?;
        } else if claim(tx, Section::Archive, &archive)? {
            crate::store::save_archive_snapshot(tx, &id, &archive, &groups)?;
            report.archives += 1;
        } else {
            // An unrelated or deleted archive must neither be replaced nor resurrected.
            let alternate = format!("UPGRADE-{id}");
            ensure!(claim(tx, Section::Archive, &alternate)?, "归档标识冲突");
            crate::store::save_archive_snapshot(tx, &id, &alternate, &groups)?;
            report.archives += 1;
        }
        tx.execute("DELETE FROM items WHERE section='clip' AND id=?", [id])?;
        report.history -= 1;
        report.overflow_archived += 1;
    }
    Ok(())
}

// Called only while the destination's IMMEDIATE transaction still owns the
// writer slot. A second connection reads the last committed state, including WAL.
pub(crate) fn backup(profile: &Path) -> Result<()> {
    let root = profile.join("Migration Backups");
    fs::create_dir_all(&root)?;
    let _guard = crate::skill_packages::pin_selected_directory(&root)?;
    let prefix = chrono::Local::now().format("%Y%m%d-%H%M%S-").to_string();
    let mut builder = tempfile::Builder::new();
    builder.prefix(&prefix);
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let dir = builder.tempdir_in(&root)?;
    let output = dir.path().join("dingdong.sqlite3");
    let source = Store::reader(profile)?;
    source.db.backup(
        rusqlite::MAIN_DB,
        &output,
        None::<fn(rusqlite::backup::Progress)>,
    )?;
    let copy = Store::reader(dir.path())?;
    let health: String = copy
        .db
        .query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    ensure!(health == "ok", "备份校验失败");
    drop(copy);
    File::options().write(true).open(&output)?.sync_all()?;
    let _ = dir.keep();
    Ok(())
}

pub(super) fn prepare_resource(row: &mut Value) -> bool {
    // An account on this computer must opt back into agent delivery. Only
    // portable fields may cross the upgrade boundary.
    let Some(obj) = row.as_object_mut() else {
        return false;
    };
    obj.retain(|k, _| {
        matches!(
            k.as_str(),
            "id" | "type"
                | "title"
                | "content"
                | "description"
                | "group"
                | "tags"
                | "pinned"
                | "source"
                | "createdAt"
                | "updatedAt"
                | "scope"
                | "strictProjectSkill"
                | "skillProjectPaths"
                | "targetAgents"
                | "triggerGroupIds"
                | "skillPackageDigest"
                | "packagePath"
        )
    });
    obj.insert("enabled".into(), Value::Bool(false));
    if row["type"] != "mcp" {
        return true;
    }
    let Some(body) = row["content"].as_str() else {
        return false;
    };
    // A wrapper supplies its own name. For a bare entry use the resource's
    // stable namespace and disambiguate IDs with the same six-character prefix.
    use sha2::{Digest, Sha256};
    let id = row["id"].as_str().unwrap_or_default();
    let title = row["title"]
        .as_str()
        .filter(|title| title.chars().any(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("mcp");
    let name = crate::store::resources::server_name(title, id);
    let suffix = format!("{:x}", Sha256::digest(id.as_bytes()));
    let fallback = format!("{name}-{}", &suffix[..10]);
    let Ok(server) = crate::mcp::Server::parse(body, &fallback) else {
        return false;
    };
    if !server.headers.is_empty()
        || !server.env_headers.is_empty()
        || server.bearer.is_some()
        || !server.env.is_empty()
        || !server.vars().is_empty()
    {
        return false;
    }
    // Do not persist raw headers, environment values, opaque argument lists
    // or arbitrary extension fields from a serialized server definition.
    let config = match server.transport {
        crate::mcp::Transport::Stdio => {
            // Only recognize package launchers. Do not copy arbitrary CLI values.
            let args = server.args.as_slice();
            if !args.is_empty() {
                let package = match args {
                    [p] => p,
                    [flag, p] if matches!(flag.as_str(), "-y" | "--yes") => p,
                    _ => return false,
                };
                if !matches!(server.command.as_str(), "npx" | "npx.cmd" | "uvx")
                    || package.starts_with('-')
                    || package.contains("..")
                    || package.is_empty()
                    || !package
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"@/_.-".contains(&b))
                {
                    return false;
                }
            }
            json!({"command":server.command,"args":args})
        }
        _ => {
            let Ok(url) = url::Url::parse(&server.url) else {
                return false;
            };
            if url.query().is_some()
                || url.fragment().is_some()
                || url.password().is_some()
                || !url.username().is_empty()
                || !server.args.is_empty()
                || !matches!(url.scheme(), "http" | "https")
            {
                return false;
            }
            let transport = if server.transport == crate::mcp::Transport::LegacySse {
                "sse"
            } else {
                "http"
            };
            json!({"type":transport,"url":server.url})
        }
    };
    row["content"] = Value::String(json!({"mcpServers":{(server.name):config}}).to_string());
    true
}

#[cfg(test)]
mod rc2;
#[cfg(test)]
mod tests;
