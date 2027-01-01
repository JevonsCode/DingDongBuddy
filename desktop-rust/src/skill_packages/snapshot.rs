#[path = "flutter.rs"]
pub(super) mod flutter;
#[path = "platform.rs"]
mod platform;
#[path = "walk.rs"]
mod walk;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Manifest {
    pub(super) files: BTreeMap<String, super::objects::BlobRef>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(super) empty_dirs: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    manifest: Manifest,
    objects: Option<super::objects::Objects>,
}
impl Snapshot {
    #[cfg(test)]
    pub fn read_selected(root: &Path) -> io::Result<Self> {
        let store = super::objects::Objects::temporary()?;
        Self::read_into(&store, root)
    }

    pub fn read_into(store: &super::objects::Objects, root: &Path) -> io::Result<Self> {
        distinct_source(root, store.directory())?;
        let (files, empty_dirs) = walk::read_files(root, Some(store))?;
        let manifest = Manifest { files, empty_dirs };
        let snapshot = Self {
            manifest,
            objects: Some(store.clone()),
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    /// Import only the explicit in-memory files. The bundled Skill never needs
    /// a temporary source directory or network access.
    pub(super) fn from_bytes(store: &super::Objects, files: &[(&str, &[u8])]) -> io::Result<Self> {
        let mut entries = BTreeMap::new();
        for &(path, bytes) in files {
            let entry = store.capture(&mut io::Cursor::new(bytes), 32 << 20)?;
            store.copy_verified(&entry, &mut io::sink())?;
            if entries.insert(path.to_owned(), entry).is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "duplicate package path",
                ));
            }
        }
        let snapshot = Self {
            manifest: Manifest {
                files: entries,
                empty_dirs: BTreeSet::new(),
            },
            objects: Some(store.clone()),
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub(crate) fn inspect_selected(root: &Path) -> io::Result<Self> {
        let (files, empty_dirs) = walk::read_files(root, None)?;
        let manifest = Manifest { files, empty_dirs };
        let snapshot = Self {
            manifest,
            objects: None,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub(super) fn fingerprint_selected(root: &Path) -> io::Result<String> {
        Ok(Self::inspect_selected(root)?.digest())
    }
    pub fn files(&self) -> &BTreeMap<String, super::objects::BlobRef> {
        &self.manifest.files
    }

    pub fn empty_directories(&self) -> &std::collections::BTreeSet<String> {
        &self.manifest.empty_dirs
    }

    pub fn objects(&self) -> io::Result<&super::objects::Objects> {
        self.objects.as_ref().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "snapshot has no object store")
        })
    }

    pub fn copy_file(&self, name: &str, dest: &mut impl std::io::Write) -> io::Result<()> {
        let entry = self.files().get(name).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("file not found: {}", name))
        })?;
        self.objects()?.copy_verified(entry, dest)
    }

    /// Only for a private, newly created regular file. Never chmod a blob
    /// or reopen an existing path to grant permissions.
    pub(crate) fn write_new_file(&self, name: &str, file: &mut std::fs::File) -> io::Result<()> {
        self.copy_file(name, file)?;
        #[cfg(unix)]
        if self.files()[name].executable {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let meta = file.metadata()?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Err(io::Error::other("unexpected link in Skill staging area"));
            }
            file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    pub fn body(&self) -> io::Result<String> {
        let mut buf = Vec::new();
        self.copy_file("SKILL.md", &mut buf)?;
        String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub(super) fn persist_manifest(&self) -> io::Result<()> {
        self.objects()?
            .put_manifest(&self.digest(), &serde_json::to_vec(&self.manifest)?)
    }

    pub(crate) fn load_manifest(store: &super::objects::Objects, digest: &str) -> io::Result<Self> {
        let data = store.get_manifest(digest)?;
        let manifest: Manifest = serde_json::from_slice(&data)?;
        let snapshot = Self {
            manifest,
            objects: Some(store.clone()),
        };
        snapshot.validate()?;
        if snapshot.digest() != digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "manifest digest mismatch",
            ));
        }
        Ok(snapshot)
    }
}
impl Snapshot {
    pub fn digest(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(b"dingdong-skill-manifest-v2");

        for (path, entry) in &self.manifest.files {
            hasher.update((path.len() as u64).to_be_bytes());
            hasher.update(path.as_bytes());
            hasher.update(entry.bytes.to_be_bytes());
            hasher.update(entry.hash.as_bytes());
        }

        for dir in &self.manifest.empty_dirs {
            hasher.update(u64::MAX.to_be_bytes());
            hasher.update((dir.len() as u64).to_be_bytes());
            hasher.update(dir.as_bytes());
        }

        // Keep v2 hashes byte-identical for old manifests with no modes.
        for (path, entry) in &self.manifest.files {
            if entry.executable {
                hasher.update((u64::MAX - 1).to_be_bytes());
                hasher.update((path.len() as u64).to_be_bytes());
                hasher.update(path.as_bytes());
            }
        }
        format!("{:x}", hasher.finalize())
    }
    pub(super) fn validate(&self) -> io::Result<()> {
        if !self.files().contains_key("SKILL.md") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "manifest must contain SKILL.md",
            ));
        }

        if self.files().len() > 4096 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "too many files in manifest",
            ));
        }

        let mut total: u64 = 0;
        for (name, entry) in &self.manifest.files {
            if entry.bytes > 32 * 1024 * 1024 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("file too large: {}", name),
                ));
            }
            total += entry.bytes;
            if total > 128 * 1024 * 1024 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "total size exceeds 128MiB",
                ));
            }

            if !super::objects::valid_hash(&entry.hash) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid object digest",
                ));
            }
            check_relative(name)?;
        }
        // Track every path prefix in lowercase form, recording the original
        // spelling and whether the prefix denotes a file or a directory segment.
        let mut prefixes: BTreeMap<String, (String, bool)> = BTreeMap::new();
        if self.empty_directories().len() > 4096 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many directories",
            ));
        }
        for dir in self.empty_directories() {
            check_relative(dir)?;
            if self.files().contains_key(dir) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "file / directory collision",
                ));
            }
        }
        for name in self.files().keys().chain(self.empty_directories().iter()) {
            let mut prefix = String::new();
            for component in name.split('/') {
                if prefix.is_empty() {
                    prefix.push_str(component);
                } else {
                    prefix.push('/');
                    prefix.push_str(component);
                }
                let lower = prefix.to_lowercase();
                let is_file = prefix.as_str() == name.as_str();
                if let Some((spelling, previous_file)) = prefixes.get(&lower) {
                    if spelling != &prefix || *previous_file != is_file {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "conflicting package paths",
                        ));
                    }
                } else {
                    prefixes.insert(lower, (prefix.clone(), is_file));
                }
            }
        }

        if prefixes.len().saturating_sub(self.files().len()) > 4096 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many directories",
            ));
        }
        Ok(())
    }
}

pub(super) fn pinned_child_path(
    parent: &Path,
    name: &std::ffi::OsStr,
) -> io::Result<(Vec<std::fs::File>, std::path::PathBuf)> {
    let handles = pin_directory(parent)?;
    let handle = handles
        .last()
        .ok_or_else(|| io::Error::other("empty directory guard"))?;
    let child = walk::directory_listing_path(handle, parent)?.join(name);
    Ok((handles, child))
}

#[cfg(windows)]
pub(super) fn writable_child_path(
    parent: &Path,
    name: &std::ffi::OsStr,
) -> io::Result<(Vec<std::fs::File>, std::path::PathBuf)> {
    use std::fs;

    let strict = pin_directory(parent)?;

    let marker = parent.join(".anchor");
    match fs::symlink_metadata(&marker) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&marker) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        },
        Err(e) => return Err(e),
    }

    let marker_file = platform::open_checked(&marker, true)?;

    let mut handles = permit_child_writes(strict, parent)?;
    handles.push(marker_file);

    Ok((handles, parent.join(name)))
}

/// Keep the directory non-removable while allowing atomic file replacement.
/// Acquire the new handle before dropping the stricter leaf guard.
#[cfg(windows)]
pub(super) fn permit_child_writes(
    mut handles: Vec<std::fs::File>,
    parent: &Path,
) -> io::Result<Vec<std::fs::File>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let parent_file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .custom_flags(0x00200000 | 0x02000000)
        .open(parent)?;

    let metadata = parent_file.metadata()?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "handle metadata is not a directory",
        ));
    }
    let attrs = metadata.file_attributes();
    if attrs & 0x400 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "reparse point detected",
        ));
    }

    handles.pop();
    handles.push(parent_file);
    Ok(handles)
}

#[cfg(not(windows))]
pub(super) fn writable_child_path(
    parent: &Path,
    name: &std::ffi::OsStr,
) -> io::Result<(Vec<std::fs::File>, std::path::PathBuf)> {
    pinned_child_path(parent, name)
}

pub fn distinct_source(source: &Path, object_root: &Path) -> io::Result<()> {
    let src = source.canonicalize()?;
    let objects = match std::fs::canonicalize(object_root) {
        Ok(p) => p,
        Err(e) if e.kind() == io::ErrorKind::NotFound => object_root
            .parent()
            .ok_or_else(|| io::Error::other("invalid object root"))?
            .canonicalize()?
            .join(
                object_root
                    .file_name()
                    .ok_or_else(|| io::Error::other("invalid object root"))?,
            ),
        Err(e) => return Err(e),
    };
    if src.starts_with(&objects) || objects.starts_with(&src) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source overlaps package object store",
        ));
    }
    Ok(())
}

pub(super) fn open_object(path: &Path) -> io::Result<std::fs::File> {
    platform::open_checked(path, false)
}
pub(super) fn pin_directory(path: &Path) -> io::Result<Vec<std::fs::File>> {
    walk::pin_directory(path)
}

pub(super) fn check_relative(name: &str) -> io::Result<()> {
    if name.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "path is empty"));
    }
    if name.starts_with('/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is absolute",
        ));
    }

    let components: Vec<&str> = name.split('/').collect();
    if components.len() > 64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "too many components",
        ));
    }

    for component in &components {
        if component.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty component",
            ));
        }
        if *component == "." || *component == ".." {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "dot component"));
        }
        for ch in component.chars() {
            if ch == '\\'
                || ch == ':'
                || ch == '<'
                || ch == '>'
                || ch == '"'
                || ch == '|'
                || ch == '?'
                || ch == '*'
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "disallowed character",
                ));
            }
            if ch.is_control() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "control character",
                ));
            }
        }
        if component.ends_with('.') || component.ends_with(' ') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "trailing dot or space",
            ));
        }

        // Reserved device basenames before the first dot.
        let basename = component.split('.').next().unwrap_or(component);
        let upper = basename.to_uppercase();
        let reserved = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"];
        if reserved.contains(&upper.as_str()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reserved device basename",
            ));
        }
        if let Some(suffix) = upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            && matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reserved device name",
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::objects::BlobRef;
    use super::*;
    use sha2::{Digest, Sha256};

    fn snapshot(files: BTreeMap<String, Vec<u8>>) -> Snapshot {
        let mut blobs = BTreeMap::new();
        for (path, bytes) in files {
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            let hash = format!("{:x}", hasher.finalize());
            blobs.insert(
                path,
                BlobRef {
                    hash,
                    bytes: bytes.len() as u64,
                    executable: false,
                },
            );
        }
        let manifest = Manifest {
            files: blobs,
            empty_dirs: Default::default(),
        };
        Snapshot {
            manifest,
            objects: None,
        }
    }
    #[test]
    fn mode_changes_manifest_not_object_and_legacy_bytes_round_trip() {
        let mut snap = snapshot(BTreeMap::from([(
            "SKILL.md".to_owned(),
            b"sample".to_vec(),
        )]));
        let bytes = serde_json::to_string(&snap.manifest).unwrap();
        assert!(!bytes.contains("executable"));
        let prior = snap.digest();
        snap.manifest = serde_json::from_str(&bytes).unwrap();
        assert_eq!(snap.digest(), prior);
        snap.manifest.files.get_mut("SKILL.md").unwrap().executable = true;
        assert_ne!(snap.digest(), prior);
        assert!(
            serde_json::to_string(&snap.manifest)
                .unwrap()
                .contains("executable")
        );
    }

    #[test]
    fn missing_skill_md() {
        let mut files = BTreeMap::new();
        files.insert("other.txt".to_string(), b"hello".to_vec());
        let snap = snapshot(files);
        assert!(snap.validate().is_err());
    }

    #[test]
    fn invalid_utf8_skill_md() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("SKILL.md"), [0xff, 0x00]).unwrap();
        assert!(Snapshot::read_selected(d.path()).is_err());
    }

    #[test]
    fn reserved_device_basename() {
        let mut files = BTreeMap::new();
        files.insert("SKILL.md".to_string(), b"ok".to_vec());
        files.insert("CON.txt".to_string(), b"data".to_vec());
        let snap = snapshot(files);
        assert!(snap.validate().is_err());
    }

    #[test]
    fn reserved_device_lpt9() {
        let mut files = BTreeMap::new();
        files.insert("SKILL.md".to_string(), b"ok".to_vec());
        files.insert("LPT9.log".to_string(), b"data".to_vec());
        let snap = snapshot(files);
        assert!(snap.validate().is_err());
    }

    #[test]
    fn dotdot_component() {
        let mut files = BTreeMap::new();
        files.insert("SKILL.md".to_string(), b"ok".to_vec());
        files.insert("a/../b".to_string(), b"data".to_vec());
        let snap = snapshot(files);
        assert!(snap.validate().is_err());
    }

    #[test]
    fn case_alias_collision() {
        let mut files = BTreeMap::new();
        files.insert("SKILL.md".to_string(), b"ok".to_vec());
        files.insert("A/x".to_string(), b"data".to_vec());
        files.insert("a/y".to_string(), b"data".to_vec());
        let snap = snapshot(files);
        assert!(snap.validate().is_err());
    }

    #[test]
    fn file_directory_collision() {
        let mut files = BTreeMap::new();
        files.insert("SKILL.md".to_string(), b"ok".to_vec());
        files.insert("f".to_string(), b"data".to_vec());
        files.insert("f/sub".to_string(), b"data".to_vec());
        let snap = snapshot(files);
        assert!(snap.validate().is_err());
    }

    #[test]
    fn stable_ordered_digest_and_changed_nested_content() {
        let mut files = BTreeMap::new();
        files.insert("SKILL.md".to_string(), b"ok".to_vec());
        files.insert("a/b".to_string(), b"hello".to_vec());
        files.insert("a/c".to_string(), b"world".to_vec());
        let snap = snapshot(files);
        assert!(snap.validate().is_ok());
        let d1 = snap.digest();
        assert_eq!(d1.len(), 64);
        assert!(d1.chars().all(|c| c.is_ascii_hexdigit()));

        let mut files2 = BTreeMap::new();
        files2.insert("SKILL.md".to_string(), b"ok".to_vec());
        files2.insert("a/b".to_string(), b"hello".to_vec());
        files2.insert("a/c".to_string(), b"changed".to_vec());
        let snap2 = snapshot(files2);
        assert!(snap2.validate().is_ok());
        assert_ne!(snap.digest(), snap2.digest());
    }
}
