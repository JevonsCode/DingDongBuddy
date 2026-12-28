#[cfg(windows)]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::super::snapshot::check_relative;
#[cfg(any(windows, target_os = "macos", all(test, target_os = "linux")))]
use super::super::snapshot::pin_directory;
use super::Snapshot;

#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
#[path = "delivery_unix.rs"]
mod native;

pub(super) fn install(
    s: &Snapshot,
    root: &Path,
    slug: &str,
    last: Option<&str>,
) -> io::Result<PathBuf> {
    install_with_ownership(s, root, slug, last, false)
}
pub(crate) fn install_owned(
    s: &Snapshot,
    root: &Path,
    slug: &str,
    last: Option<&str>,
) -> io::Result<PathBuf> {
    install_with_ownership(s, root, slug, last, true)
}
fn install_with_ownership(
    s: &Snapshot,
    root: &Path,
    slug: &str,
    last: Option<&str>,
    managed_only: bool,
) -> io::Result<PathBuf> {
    s.validate()?;
    check_relative(slug)?;
    if slug.contains('/') || slug.starts_with('.') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid slug"));
    }

    #[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
    {
        native::install(s, root, slug, last, managed_only)
    }
    #[cfg(windows)]
    {
        install_windows(s, root, slug, last, managed_only)
    }
    #[cfg(not(any(windows, target_os = "macos", all(test, target_os = "linux"))))]
    {
        let _ = (root, last, managed_only);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native installation requires Windows or macOS",
        ))
    }
}

#[cfg(windows)]
fn install_windows(
    s: &Snapshot,
    root: &Path,
    slug: &str,
    last: Option<&str>,
    managed_only: bool,
) -> io::Result<PathBuf> {
    let _root_handles = pin_directory(root).map_err(|e| at("pin selected target", root, e))?;
    let dest = root.join(slug);
    let op = root.join(format!(".dingdong-txn-{slug}"));

    // Reserve transaction directory exclusively; never reuse a pre-existing one.
    if let Err(e) = fs::create_dir(&op).map_err(|e| at("reserve transaction", &op, e)) {
        if e.kind() == io::ErrorKind::AlreadyExists {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "transaction directory already exists; recovery path",
            ));
        }
        return Err(e);
    }

    let r = guarded_publish(s, _root_handles, &op, &dest, last, managed_only);
    let backup = op.join("previous");
    if r.is_ok()
        || matches!(fs::symlink_metadata(&backup), Err(ref e) if e.kind() == io::ErrorKind::NotFound)
    {
        let _ = fs::remove_dir_all(&op);
    } else if let Err(e) = r {
        return Err(io::Error::new(
            e.kind(),
            format!("{}; retained backup: {}", e, backup.display()),
        ));
    }
    r
}

#[cfg(windows)]
fn run(
    s: &Snapshot,
    op: &Path,
    dest: &Path,
    last: Option<&str>,
    managed_only: bool,
) -> io::Result<PathBuf> {
    let existing = existing_digest(dest)?;
    let requested = s.digest();

    if let Some(d) = &existing {
        if managed_only && last != Some(d.as_str()) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Destination ownership differs",
            ));
        }
        if d == &requested {
            return Ok(dest.to_path_buf());
        }
        if last.is_none_or(|l| l != d) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination conflict: digest mismatch",
            ));
        }
    }

    // Stage full package under op/new.
    let new = op.join("new");
    fs::create_dir(&new).map_err(|e| at("create stage", &new, e))?;
    for rel in s.files().keys() {
        write_fresh(&new, rel, s).map_err(|e| at("write package file", &new.join(rel), e))?;
    }
    for dir in s.empty_directories() {
        create_empty(&new, dir)?;
    }
    let measured =
        Snapshot::fingerprint_selected(&new).map_err(|e| at("verify staged directory", &new, e))?;
    if measured != requested {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "readback validation failed",
        ));
    }
    // Recheck destination state before swap.
    let recheck = existing_digest(dest)?;
    if recheck != existing {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination changed during staging",
        ));
    }

    let previous = op.join("previous");
    if existing.is_some() {
        fs::rename(dest, &previous).map_err(|e| at("back up previous", dest, e))?;
        match existing_digest(&previous) {
            Ok(digest) if digest == existing => (),
            Err(e) => {
                restore(&previous, dest)?;
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "conflict verifying previous: {} ({})",
                        previous.display(),
                        e
                    ),
                ));
            }
            _ => {
                restore(&previous, dest)?;
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "conflict: previous digest mismatch at {}",
                        previous.display()
                    ),
                ));
            }
        }
    }

    // Swap staged package into destination.
    if let Err(e) = fs::rename(&new, dest) {
        if existing.is_some()
            && let Err(re) = restore(&previous, dest)
        {
            return Err(io::Error::new(
                e.kind(),
                format!("install failed; backup retained at {previous:?}: {re}"),
            ));
        }
        return Err(at("publish staged directory", dest, e));
    }

    match existing_digest(dest) {
        Ok(Some(ref observed)) if observed == &requested => Ok(dest.to_owned()),
        _ => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("conflict at {}", dest.display()),
        )),
    }
}

#[cfg(any(windows, target_os = "macos", all(test, target_os = "linux")))]
fn existing_digest(p: &Path) -> io::Result<Option<String>> {
    match std::fs::symlink_metadata(p) {
        Ok(_) => {
            let digest = match Snapshot::fingerprint_selected(p) {
                Ok(digest) => digest,
                Err(e) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!(
                            "existing snapshot unreadable at {} (foreign or contains links): {}",
                            p.display(),
                            e
                        ),
                    ));
                }
            };
            Ok(Some(digest))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
fn restore(from: &Path, to: &Path) -> io::Result<()> {
    match fs::symlink_metadata(to) {
        Err(ref e) if e.kind() == io::ErrorKind::NotFound => fs::rename(from, to),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!(
                "cannot restore {} to {} (backup left at {})",
                from.display(),
                to.display(),
                from.display()
            ),
        )),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "cannot restore {} to {} (backup left at {})",
                from.display(),
                to.display(),
                from.display()
            ),
        )),
    }
}

#[cfg(windows)]
fn write_fresh(root: &Path, relative: &str, s: &Snapshot) -> io::Result<()> {
    check_relative(relative)?;
    let mut path = root.to_path_buf();
    let mut held = pin_directory(root)?;
    let mut parts = relative.split('/').peekable();
    while let Some(component) = parts.next() {
        path.push(component);
        if parts.peek().is_none() {
            let mut f = fs::File::create_new(&path)?;
            return s.copy_file(relative, &mut f);
        } else {
            match fs::create_dir(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
            held.extend(pin_directory(&path)?);
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidInput, "empty path"))
}

#[cfg(windows)]
fn at(action: &str, p: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{action} {}: {e}", p.display()))
}

#[cfg(windows)]
fn guarded_publish(
    s: &Snapshot,
    root_strict: Vec<fs::File>,
    op: &Path,
    dest: &Path,
    last: Option<&str>,
    managed_only: bool,
) -> io::Result<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::fs::OpenOptionsExt;

    // Strictly check and pin op (deny write/delete).
    let strict = pin_directory(op)?;

    // Create the marker file with read+write, deny write/delete,
    // keeping the handle bound until the run completes.
    let marker = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(1)
        .open(op.join("owner.guard"))?;

    // Collect stable directory pins for all op.ancestors().
    // share_mode(1|2) = deny delete, allow write (for child rename).
    let mut pins: Vec<fs::File> = Vec::new();
    for ancestor in op.ancestors() {
        let dir = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000 | 0x02000000)
            .share_mode(1 | 2)
            .open(ancestor)?;

        let meta = dir.metadata()?;
        if !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a directory",
            ));
        }
        let attrs = meta.file_attributes();
        if attrs & 0x400 != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "reparse point"));
        }
        pins.push(dir);
    }

    // Drop strict handles; only pins + marker survive.
    drop(strict);
    drop(root_strict);

    // Invoke existing run while pins and marker are alive.
    let result = run(s, op, dest, last, managed_only)?;

    // Ensure result captured before dropping marker and pins.
    drop(marker);
    drop(pins);

    Ok(result)
}

/// Creates an empty directory at `relative` under `root` without following symlinks.
#[cfg(windows)]
fn create_empty(root: &Path, relative: &str) -> io::Result<()> {
    check_relative(relative)?;
    let mut p = root.to_owned();
    let mut holds = pin_directory(root)?;
    for component in relative.split('/') {
        p.push(component);
        match fs::create_dir(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        holds.extend(pin_directory(&p)?);
    }
    Ok(())
}
