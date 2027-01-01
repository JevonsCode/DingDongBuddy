//! PackageHistory::import_selected performs read-only explicit folder import.
//! check_selected returns an immutable Review.
//! apply_reviewed requires digest and base and uses exact staged bytes.
//! restore appends accepted revision and leaves external project/Agent bindings untouched.
//! SHA-256-addressed blobs and manifests keep revision history independent of attachment size.
//! DeliveryLedger::deliver_selected statuses by target and retry_failed isolated.
//! Native Windows root must explicitly exist and source links/hardlinks are forbidden.
//! Interrupted swap saves previous at reserved `.dingdong-txn-<slug>/previous` for manual recovery.
#[path = "skill_packages/snapshot.rs"]
mod snapshot;
pub use snapshot::{Snapshot, distinct_source};

#[path = "skill_packages/delivery.rs"]
mod delivery;
pub use delivery::*;

#[cfg(test)]
#[path = "skill_packages/regression.rs"]
mod regression;

#[path = "skill_packages/objects.rs"]
mod objects;
pub use objects::{BlobRef, Objects};
use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
pub struct FileChange {
    pub path: String,
    pub change: ChangeKind,
    pub category: Category,
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize)]
pub enum ChangeKind {
    Added,
    Modified,
    Removed,
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize)]
pub enum Category {
    Body,
    Script,
    Reference,
    Asset,
    Other,
}

fn category(path: &str) -> Category {
    if path == "SKILL.md" {
        Category::Body
    } else if path.starts_with("scripts/") {
        Category::Script
    } else if path.starts_with("references/") {
        Category::Reference
    } else if path.starts_with("assets/") {
        Category::Asset
    } else {
        Category::Other
    }
}

pub(crate) fn diff(old: &Snapshot, new: &Snapshot) -> Vec<FileChange> {
    let mut keys: std::collections::BTreeSet<&String> = std::collections::BTreeSet::new();
    for key in old.files().keys() {
        keys.insert(key);
    }
    for key in new.files().keys() {
        keys.insert(key);
    }

    let mut changes = Vec::new();
    for key in keys {
        let old_entry = old.files().get(key);
        let new_entry = new.files().get(key);

        let change = if old_entry.is_none() {
            ChangeKind::Added
        } else if new_entry.is_none() {
            ChangeKind::Removed
        } else if old_entry != new_entry {
            ChangeKind::Modified
        } else {
            continue;
        };

        changes.push(FileChange {
            path: key.clone(),
            change,
            category: category(key),
        });
    }

    directory_changes(old, new, &mut changes);
    changes
}

pub(crate) fn package_directories(snapshot: &Snapshot) -> std::collections::BTreeSet<String> {
    let mut dirs = snapshot.empty_directories().clone();
    for path in snapshot
        .files()
        .keys()
        .chain(snapshot.empty_directories().iter())
    {
        let mut name = path.as_str();
        while let Some((parent, _)) = name.rsplit_once('/') {
            dirs.insert(parent.to_owned());
            name = parent;
        }
    }
    dirs
}

fn directory_changes(base: &Snapshot, candidate: &Snapshot, changes: &mut Vec<FileChange>) {
    let base_dirs = package_directories(base);
    let candidate_dirs = package_directories(candidate);
    for dir in candidate_dirs.difference(&base_dirs) {
        let path = format!("{dir}/");
        changes.push(FileChange {
            path: path.clone(),
            change: ChangeKind::Added,
            category: category(&path),
        });
    }
    for dir in base_dirs.difference(&candidate_dirs) {
        let path = format!("{dir}/");
        changes.push(FileChange {
            path: path.clone(),
            change: ChangeKind::Removed,
            category: category(&path),
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
}

#[derive(Clone, Debug)]
pub struct Review {
    base: String,
    staged: Snapshot,
    staged_digest: String,
    changes: Vec<FileChange>,
}

impl Review {
    pub fn base_digest(&self) -> &str {
        &self.base
    }

    pub fn digest(&self) -> &str {
        &self.staged_digest
    }

    pub fn changes(&self) -> &[FileChange] {
        &self.changes
    }

    pub fn staged_snapshot(&self) -> &Snapshot {
        &self.staged
    }
}

#[derive(Clone, Debug)]
pub struct PackageHistory {
    current: Snapshot,
    events: Vec<String>,
    flutter: Vec<snapshot::flutter::Origin>,
}

#[derive(serde::Deserialize)]
struct HistoryHeader {
    format: u8,
    events: Vec<String>,
    #[serde(default)]
    flutter: Vec<snapshot::flutter::Origin>,
}

impl PackageHistory {
    #[cfg(test)]
    pub fn import_selected(root: &Path) -> io::Result<Self> {
        let objects = Objects::temporary()?;
        Self::import_into(&objects, root)
    }

    pub fn import_into(objects: &Objects, root: &Path) -> io::Result<Self> {
        Self::initial(Snapshot::read_into(objects, root)?)
    }

    pub(crate) fn bundled(objects: &Objects, files: &[(&str, &[u8])]) -> io::Result<Self> {
        Self::initial(Snapshot::from_bytes(objects, files)?)
    }

    fn initial(snapshot: Snapshot) -> io::Result<Self> {
        snapshot.persist_manifest()?;
        let digest = snapshot.digest();
        Ok(Self {
            current: snapshot,
            events: vec![digest],
            flutter: Vec::new(),
        })
    }

    pub fn current(&self) -> &Snapshot {
        &self.current
    }

    pub fn current_digest(&self) -> &str {
        self.events.last().map(|e| e.as_str()).unwrap_or("")
    }

    pub fn revision_digests(&self) -> &[String] {
        &self.events
    }

    pub(crate) fn revision(&self, index: usize) -> io::Result<Snapshot> {
        let digest = self
            .events
            .get(index)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unknown Skill revision"))?;
        Snapshot::load_manifest(self.current.objects()?, digest)
    }

    pub fn check_selected(&self, path: &Path) -> io::Result<Review> {
        let staged = Snapshot::read_into(self.current.objects()?, path)?;
        let changes = diff(&self.current, &staged);
        let staged_digest = staged.digest();
        Ok(Review {
            base: self.current_digest().to_string(),
            staged,
            staged_digest,
            changes,
        })
    }

    pub fn apply_reviewed(&mut self, r: &Review, confirmed: &str) -> io::Result<bool> {
        if r.base != self.current_digest() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "stale base"));
        }
        if confirmed != r.staged_digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "confirmed mismatch",
            ));
        }
        if r.staged.objects()?.directory() != self.current.objects()?.directory() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory mismatch",
            ));
        }
        if r.changes.is_empty() {
            return Ok(false);
        }
        r.staged.persist_manifest()?;
        self.current = r.staged.clone();
        self.events.push(r.staged_digest.clone());
        Ok(true)
    }

    pub fn restore(&mut self, digest: &str) -> io::Result<bool> {
        if !self.events.contains(&digest.to_string()) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "unknown digest"));
        }
        if digest == self.current_digest() {
            return Ok(false);
        }
        let historical = Snapshot::load_manifest(self.current.objects()?, digest)?;
        // A valid manifest alone cannot guarantee that all attachments still
        // exist. Verify the entire target before changing the active revision.
        for path in historical.files().keys() {
            historical.copy_file(path, &mut io::sink())?;
        }
        self.current = historical;
        self.events.push(digest.to_string());
        Ok(true)
    }

    pub fn to_header(&self) -> io::Result<String> {
        #[derive(serde::Serialize)]
        struct Header<'a> {
            format: u32,
            events: &'a [String],
            #[serde(skip_serializing_if = "Vec::is_empty")]
            flutter: &'a Vec<snapshot::flutter::Origin>,
        }
        let header = Header {
            format: 2,
            events: &self.events,
            flutter: &self.flutter,
        };
        serde_json::to_string(&header).map_err(io::Error::other)
    }

    pub fn from_header(objects: &Objects, input: &str) -> io::Result<Self> {
        let header: HistoryHeader = serde_json::from_str(input)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if header.format != 2
            || header.events.is_empty()
            || header.flutter.len() > header.events.len()
            || !header.events.iter().all(|event| objects::valid_hash(event))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid skill package revision header",
            ));
        }
        let last = header.events.last().unwrap();
        let current = Snapshot::load_manifest(objects, last)?;
        Ok(Self {
            current,
            events: header.events,
            flutter: header.flutter,
        })
    }
}

use std::io;
use std::path::Path;

/// Validates a single safe child directory name, consumed by standalone UI and native install.
pub fn valid_slug(slug: &str) -> std::io::Result<()> {
    snapshot::check_relative(slug)?;
    if slug.contains('/') || slug.starts_with('.') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "名称无效：不能包含 / 或以 . 开头",
        ));
    }
    Ok(())
}

pub fn valid_relative(path: &str) -> io::Result<()> {
    snapshot::check_relative(path)
}

pub(crate) fn open_selected_child(selected: &Path, name: &str) -> std::io::Result<std::fs::File> {
    valid_slug(name)?;
    open_selected_file(selected, name)
}

/// Open one file found in a selected directory, including a hidden YAML override.
pub(crate) fn open_selected_file(selected: &Path, name: &str) -> std::io::Result<std::fs::File> {
    valid_relative(name)?;
    if name.contains('/') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "需要文件名",
        ));
    }
    let (_pins, path) = snapshot::pinned_child_path(selected, std::ffi::OsStr::new(name))?;
    snapshot::open_object(&path)
}

pub(crate) fn pin_selected_directory(root: &Path) -> io::Result<Vec<std::fs::File>> {
    snapshot::pin_directory(root)
}

/// User-selected projects must never acquire a managed package marker.
pub(crate) fn pin_config_directory(root: &Path) -> io::Result<Vec<std::fs::File>> {
    let guards = pin_selected_directory(root)?;
    #[cfg(windows)]
    let guards = snapshot::permit_child_writes(guards, root)?;
    Ok(guards)
}

pub(crate) fn writable_owned_child(
    dir: &Path,
    name: &str,
) -> io::Result<(Vec<std::fs::File>, std::path::PathBuf)> {
    valid_slug(name)?;
    snapshot::writable_child_path(dir, std::ffi::OsStr::new(name))
}
