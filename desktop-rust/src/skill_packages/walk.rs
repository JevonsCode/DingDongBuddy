use super::super::objects::{BlobRef, Objects, stream};
use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[cfg(windows)]
pub(super) fn directory_listing_path(file: &File, original: &Path) -> io::Result<PathBuf> {
    let _ = file;
    Ok(original.to_owned())
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn directory_listing_path(file: &File, original: &Path) -> io::Result<PathBuf> {
    let _ = original;
    use std::os::fd::AsRawFd;
    Ok(PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd())))
}

#[cfg(not(any(windows, unix)))]
pub(super) fn directory_listing_path(_file: &File, _original: &Path) -> io::Result<PathBuf> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "directory listing path is unsupported on this platform",
    ))
}

// Only callers that need a path for staging objects use this on macOS.
// Traversal itself uses the directory descriptor, including after a rename.
#[cfg(target_os = "macos")]
pub(super) fn directory_listing_path(file: &File, original: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let original = super::platform::physical_path(original);
    let current = super::platform::open_checked(&original, true)?.metadata()?;
    let pinned = file.metadata()?;
    if (current.dev(), current.ino()) != (pinned.dev(), pinned.ino()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory changed",
        ));
    }
    Ok(original.into_owned())
}

fn open_child(
    dir: &File,
    original: &Path,
    name: &std::ffi::OsStr,
    directory: bool,
) -> io::Result<File> {
    let child = Path::new(name);
    if child.file_name() != Some(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid child name",
        ));
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let _ = original;
        super::platform::open_at_checked(dir, child, directory)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        super::platform::open_checked(
            &directory_listing_path(dir, original)?.join(name),
            directory,
        )
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn entries<'a>(
    dir: &'a File,
    _original: &Path,
) -> io::Result<impl Iterator<Item = io::Result<(String, bool)>> + 'a> {
    use rustix::fs::{AtFlags, Dir, FileType, statat};
    Ok(Dir::read_from(dir)?.filter_map(move |entry| {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return Some(Err(error.into())),
        };
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            return None;
        }
        Some((|| {
            let meta = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            let kind = FileType::from_raw_mode(meta.st_mode);
            if !matches!(kind, FileType::Directory | FileType::RegularFile) {
                return Err(io::Error::other("unsupported entry type"));
            }
            let text = name
                .to_str()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "name is not UTF-8"))?;
            Ok((text.to_owned(), kind == FileType::Directory))
        })())
    }))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn entries(
    dir: &File,
    original: &Path,
) -> io::Result<impl Iterator<Item = io::Result<(String, bool)>>> {
    Ok(
        std::fs::read_dir(directory_listing_path(dir, original)?)?.map(|entry| {
            let entry = entry?;
            let kind = entry.file_type()?;
            if !kind.is_file() && !kind.is_dir() {
                return Err(io::Error::other("unsupported entry type"));
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "name is not UTF-8"))?;
            Ok((name, kind.is_dir()))
        }),
    )
}

pub(super) fn pin_directory(path: &Path) -> io::Result<Vec<File>> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path must be absolute",
        ));
    }

    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path must not contain parent directory components",
        ));
    }

    #[cfg(windows)]
    {
        if let Some(Component::Prefix(p)) = path.components().next() {
            if !matches!(
                p.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
            ) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "path prefix must be a disk or verbatim disk",
                ));
            }
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path must start with a disk prefix",
            ));
        }
    }

    #[cfg(target_os = "macos")]
    let path = &*super::platform::physical_path(path);
    let mut handles: Vec<File> = Vec::new();
    let ancestors = path.ancestors().collect::<Vec<_>>();
    for ancestor in ancestors.into_iter().rev() {
        let handle = if let Some(previous) = handles.last() {
            let file_name = ancestor
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file_name"))?;
            let parent = ancestor
                .parent()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing parent"))?;
            open_child(previous, parent, file_name, true)?
        } else {
            super::platform::open_checked(ancestor, true)?
        };
        handles.push(handle);
    }

    Ok(handles)
}

type Captured = (
    BTreeMap<String, BlobRef>,
    std::collections::BTreeSet<String>,
);

pub(super) fn read_files(root: &Path, storage: Option<&Objects>) -> io::Result<Captured> {
    if root.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "root has no file name",
        ));
    }
    let holds = pin_directory(root)?;
    let root_file = holds
        .last()
        .ok_or_else(|| io::Error::other("no root file"))?;
    let body_handle = open_child(root_file, root, "SKILL.md".as_ref(), false)?;
    let mut body = String::new();
    body_handle
        .take(32 * 1024 * 1024 + 1)
        .read_to_string(&mut body)?;
    if body.len() > 32 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "SKILL.md too large",
        ));
    }
    drop(body);

    let mut capture = Capture::default();
    capture.walk(root_file, root, "", storage)?;
    Ok((capture.files, capture.empty_dirs))
}

#[derive(Default)]
struct Capture {
    empty_dirs: std::collections::BTreeSet<String>,
    files: BTreeMap<String, BlobRef>,
    dirs: usize,
    bytes: usize,
}

impl Capture {
    fn walk(
        &mut self,
        dir: &File,
        original: &Path,
        prefix: &str,
        storage: Option<&Objects>,
    ) -> io::Result<()> {
        let mut had_entries = false;
        for entry in entries(dir, original)? {
            had_entries = true;
            let (name, is_dir) = entry?;
            let key = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            super::check_relative(&key)?;
            if is_dir {
                if self.dirs >= 4096 {
                    return Err(io::Error::other("too many directories"));
                }
                self.dirs += 1;
                let child = open_child(dir, original, name.as_ref(), true)?;
                let actual = original.join(&name);
                self.walk(&child, &actual, &key, storage)?;
            } else {
                if self.files.len() >= 4096 {
                    return Err(io::Error::other("too many files"));
                }
                let mut handle = open_child(dir, original, name.as_ref(), false)?;
                let remaining = (128 * 1024 * 1024_u64).saturating_sub(self.bytes as u64);
                let limit = remaining.min(32 * 1024 * 1024);
                let entry = match storage {
                    Some(s) => s.capture(&mut handle, limit)?,
                    None => stream(&mut handle, &mut io::sink(), limit)?,
                };
                #[cfg(unix)]
                let entry = {
                    use std::os::unix::fs::PermissionsExt;
                    BlobRef {
                        executable: handle.metadata()?.permissions().mode() & 0o111 != 0,
                        ..entry
                    }
                };
                self.bytes += entry.bytes as usize;
                self.files.insert(key, entry);
            }
        }
        if !had_entries && !prefix.is_empty() {
            self.empty_dirs.insert(prefix.to_string());
        }
        Ok(())
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn directory_handle_keeps_the_selected_tree_after_a_rename() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("selected");
        fs::create_dir(&root)?;
        fs::write(root.join("SKILL.md"), b"original")?;
        let held = pin_directory(&root)?;
        let dir = held.last().unwrap();
        fs::rename(&root, temp.path().join("moved"))?;
        fs::create_dir(&root)?;
        fs::write(root.join("replaced"), b"other")?;
        let names = entries(dir, &root)?.collect::<io::Result<Vec<_>>>()?;
        assert_eq!(names, vec![("SKILL.md".into(), false)]);
        let mut body = String::new();
        open_child(dir, &root, "SKILL.md".as_ref(), false)?.read_to_string(&mut body)?;
        assert_eq!(body, "original");
        assert!(open_child(dir, &root, "../replaced".as_ref(), false).is_err());
        #[cfg(target_os = "macos")]
        assert!(directory_listing_path(dir, &root).is_err());
        Ok(())
    }

    #[test]
    fn skill_walk_rejects_linked_directories_and_files() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("skill");
        fs::create_dir(&root)?;
        fs::write(root.join("SKILL.md"), b"body")?;
        assert!(read_files(&root, None).is_ok());
        let alias = temp.path().join("alias");
        symlink(&root, &alias)?;
        assert!(pin_directory(&alias).is_err());
        let link = root.join("linked.md");
        symlink(root.join("SKILL.md"), &link)?;
        assert!(read_files(&root, None).is_err());
        fs::remove_file(&link)?;
        fs::hard_link(root.join("SKILL.md"), &link)?;
        assert!(read_files(&root, None).is_err());
        Ok(())
    }
}
