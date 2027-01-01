use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlobRef {
    pub hash: String,
    pub bytes: u64,
    // A property of this manifest entry, never of the shared content blob.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
}

#[derive(Debug)]
struct Location {
    root: PathBuf,
    temporary: bool,
    #[cfg(test)]
    read_bytes: AtomicU64,
}

impl Drop for Location {
    fn drop(&mut self) {
        if self.temporary
            && self.root.parent() == Some(std::env::temp_dir().as_path())
            && self
                .root
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| {
                    s.starts_with(&format!("dingdong-skill-objects-{}-", std::process::id()))
                })
        {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Objects(Arc<Location>);

impl Objects {
    pub fn profile(profile: &Path) -> io::Result<Self> {
        let root = profile.join("skill-objects-v2");
        retry_sharing(|| ensure_store_root(&root, false))
            .map_err(|e| io::Error::new(e.kind(), format!("prepare object store: {e}")))?;
        Ok(Self(Arc::new(Location {
            root,
            temporary: false,
            #[cfg(test)]
            read_bytes: AtomicU64::new(0),
        })))
    }

    pub fn open_profile(profile: &Path) -> io::Result<Self> {
        let root = profile.join("skill-objects-v2");
        retry_sharing(|| ensure_store_root(&root, true))?;
        Ok(Self(Arc::new(Location {
            root,
            temporary: false,
            #[cfg(test)]
            read_bytes: AtomicU64::new(0),
        })))
    }

    #[cfg(test)]
    pub(super) fn temporary() -> io::Result<Self> {
        let base = std::env::temp_dir();
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let root;
        loop {
            let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let candidate = base.join(format!(
                "dingdong-skill-objects-{}-{}",
                std::process::id(),
                seq
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    root = candidate;
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        retry_sharing(|| ensure_store_root(&root, false))
            .map_err(|e| io::Error::new(e.kind(), format!("prepare object store: {e}")))?;
        Ok(Self(Arc::new(Location {
            root,
            temporary: true,
            #[cfg(test)]
            read_bytes: AtomicU64::new(0),
        })))
    }

    pub fn directory(&self) -> &Path {
        &self.0.root
    }

    #[cfg(test)]
    pub fn payload_bytes_read(&self) -> u64 {
        self.0.read_bytes.load(Ordering::Relaxed)
    }

    fn object_path(
        &self,
        category: &str,
        hash: &str,
        writable: bool,
    ) -> io::Result<(Vec<File>, PathBuf)> {
        if category != "blobs" && category != "manifests" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid category",
            ));
        }
        if !valid_hash(hash) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid hash"));
        }
        let parent = self.0.root.join(category);
        retry_sharing(|| {
            if writable {
                super::snapshot::writable_child_path(&parent, std::ffi::OsStr::new(hash))
            } else {
                super::snapshot::pinned_child_path(&parent, std::ffi::OsStr::new(hash))
            }
        })
    }

    pub(super) fn stage(&self) -> io::Result<StagedFile> {
        let staging = self.0.root.join("staging");
        static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);
        loop {
            let seq = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
            let name = format!("staged-{}-{}", std::process::id(), seq);
            let (pins, path) = retry_sharing(|| {
                super::snapshot::writable_child_path(&staging, std::ffi::OsStr::new(&name))
            })?;
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(StagedFile {
                        path,
                        cleanup: true,
                        _pins: pins,
                        file: Some(file),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn publish(&self, mut stage: StagedFile, category: &str, hash: &str) -> io::Result<()> {
        drop(stage.file.take());
        let (_pins, dest) = self.object_path(category, hash, true)?;
        match publish_new_file(&stage.path, &dest) {
            Ok(()) => {
                stage.cleanup = !cfg!(windows);
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let md = fs::symlink_metadata(&dest)?;
                if md.is_file() && !is_reparse(&md) {
                    Ok(())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("destination {:?} is not a regular file", dest),
                    ))
                }
            }
            Err(e) => Err(io::Error::new(e.kind(), format!("link object: {e}"))),
        }
    }
}

pub(super) struct StagedFile {
    cleanup: bool,
    _pins: Vec<File>,
    path: PathBuf,
    file: Option<File>,
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        drop(self.file.take());
        if self.cleanup {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn ensure_store_root(root: &Path, read_only: bool) -> io::Result<()> {
    for p in [
        root.to_path_buf(),
        root.join("blobs"),
        root.join("manifests"),
        root.join("staging"),
    ] {
        let (_pins, p) = super::snapshot::pinned_child_path(
            p.parent()
                .ok_or_else(|| io::Error::other("missing object directory parent"))?,
            p.file_name()
                .ok_or_else(|| io::Error::other("missing object directory name"))?,
        )?;
        let md = match fs::symlink_metadata(&p) {
            Ok(metadata) => metadata,
            Err(e) if !read_only && e.kind() == io::ErrorKind::NotFound => {
                match fs::create_dir(&p) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
                fs::symlink_metadata(&p)?
            }
            Err(e) => return Err(e),
        };
        if !md.is_dir() || is_reparse(&md) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("path {:?} is not a regular directory", p),
            ));
        }
    }
    Ok(())
}

pub(super) fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_reparse(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        md.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        md.file_type().is_symlink()
    }
}

impl Objects {
    pub(super) fn capture(
        &self,
        reader: &mut (impl Read + std::io::Seek),
        max: u64,
    ) -> io::Result<BlobRef> {
        let expected = stream(reader, &mut io::sink(), max)?;
        let (_pins, path) = self.object_path("blobs", &expected.hash, false)?;

        match fs::symlink_metadata(&path) {
            Ok(md) if md.is_file() && !is_reparse(&md) && md.len() == expected.bytes => {
                let checked = retry_sharing(|| super::snapshot::open_object(&path))?;
                if checked.metadata()?.len() != expected.bytes {
                    return Err(io::Error::other("object length mismatch"));
                }
                return Ok(expected);
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "existing object {:?} is not a regular file or size mismatch",
                        path
                    ),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        drop(_pins);
        reader.seek(std::io::SeekFrom::Start(0))?;
        let mut stage = self
            .stage()
            .map_err(|e| io::Error::new(e.kind(), format!("stage object: {e}")))?;
        let writer = stage
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("stage file handle unavailable"))?;
        let actual = stream(reader, writer, max)?;
        if actual != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source content changed during capture",
            ));
        }
        self.publish(stage, "blobs", &expected.hash)
            .map_err(|e| io::Error::new(e.kind(), format!("publish blob: {e}")))?;
        Ok(expected)
    }

    pub(super) fn copy_verified(&self, entry: &BlobRef, writer: &mut impl Write) -> io::Result<()> {
        let (_pins, path) = self.object_path("blobs", &entry.hash, false)?;
        let file = retry_sharing(|| super::snapshot::open_object(&path))?;
        drop(_pins);
        let mut reader = file;
        let actual = stream(&mut reader, writer, entry.bytes)?;
        if actual.bytes != entry.bytes || actual.hash != entry.hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "hash verification failed",
            ));
        }
        #[cfg(test)]
        self.0.read_bytes.fetch_add(actual.bytes, Ordering::Relaxed);
        Ok(())
    }

    pub(super) fn put_manifest(&self, digest: &str, json: &[u8]) -> io::Result<()> {
        if json.len() > 48 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "manifest too large",
            ));
        }
        let mut stage = self
            .stage()
            .map_err(|e| io::Error::new(e.kind(), format!("stage object: {e}")))?;
        let writer = stage.file.as_mut().expect("new stage owns its file");
        writer.write_all(json)?;
        self.publish(stage, "manifests", digest)
            .map_err(|e| io::Error::new(e.kind(), format!("publish manifest: {e}")))?;
        Ok(())
    }

    pub(super) fn get_manifest(&self, digest: &str) -> io::Result<Vec<u8>> {
        let (_pins, path) = self.object_path("manifests", digest, false)?;
        let file = retry_sharing(|| super::snapshot::open_object(&path))?;
        drop(_pins);
        let reader = file;
        let mut buf = Vec::new();
        reader.take(48 * 1024 * 1024 + 1).read_to_end(&mut buf)?;
        if buf.len() > 48 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "manifest too large",
            ));
        }
        Ok(buf)
    }
}

pub(super) fn stream(
    reader: &mut impl Read,
    writer: &mut impl Write,
    max: u64,
) -> io::Result<BlobRef> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut hasher = Sha256::new();
    let mut cumulative = 0u64;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        cumulative += n as u64;
        if cumulative > max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "exceeded max bytes",
            ));
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
    }

    Ok(BlobRef {
        hash: format!("{:x}", hasher.finalize()),
        bytes: cumulative,
        executable: false,
    })
}

#[cfg(windows)]
fn publish_new_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let from_wide: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to_wide: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new_name: *const u16, flags: u32) -> i32;
    }

    // Both nul-terminated UTF-16 paths stay alive across the native call.
    retry_sharing(|| {
        let result = unsafe { MoveFileExW(from_wide.as_ptr(), to_wide.as_ptr(), 0) };
        if result != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    })
}

#[cfg(not(windows))]
fn publish_new_file(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::hard_link(from, to)
}

fn retry_sharing<T>(mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    #[cfg(windows)]
    {
        for attempt in 0..=10u64 {
            match work() {
                Err(e) if e.raw_os_error() == Some(32) && attempt < 10 => {
                    std::thread::sleep(std::time::Duration::from_millis(1u64 << attempt.min(4)));
                }
                result => return result,
            }
        }
        unreachable!()
    }

    #[cfg(not(windows))]
    {
        work()
    }
}
