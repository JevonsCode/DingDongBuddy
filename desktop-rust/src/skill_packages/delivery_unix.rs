//! Commit only within the explicitly selected root. Open Unix directory descriptors
//! pin inodes, not their names; every mutation therefore uses a single component
//! relative to a held descriptor. Never fall back to a replacing rename.
use super::{Snapshot, existing_digest, pin_directory};
use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, fstat, mkdirat, openat, renameat_with,
    statat, unlinkat,
};
use rustix::io::Errno;
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

fn directory(parent: &File, name: &str) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
    Ok(openat(parent, name, flags, Mode::empty())?.into())
}

fn conflict(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, message.to_owned())
}

fn verify(parent: &File, name: &str, expected: &File) -> io::Result<()> {
    let found = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    let expected = fstat(expected)?;
    if (found.st_dev, found.st_ino) != (expected.st_dev, expected.st_ino) {
        return Err(conflict("directory replaced during installation"));
    }
    Ok(())
}

// The existing fingerprint reader walks a freshly pinned path. Bind both
// ends of that read to the same directory held by this transaction.
fn digest(parent: &File, path: &Path, name: &str) -> io::Result<Option<String>> {
    let pinned = pin_directory(path)?;
    let current = fstat(
        pinned
            .last()
            .ok_or_else(|| io::Error::other("missing root"))?,
    )?;
    let held = fstat(parent)?;
    if (current.st_dev, current.st_ino) != (held.st_dev, held.st_ino) {
        return Err(conflict("selected directory changed"));
    }
    match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => return Ok(None),
        Ok(meta) if FileType::from_raw_mode(meta.st_mode) != FileType::Directory => {
            return Err(conflict("destination is not a physical directory"));
        }
        Err(err) => return Err(err.into()),
        _ => (),
    }
    let dir = directory(parent, name)?;
    let value =
        existing_digest(&path.join(name))?.ok_or_else(|| conflict("directory disappeared"))?;
    verify(parent, name, &dir)?;
    Ok(Some(value))
}

fn stage(s: &Snapshot, base: &File) -> io::Result<()> {
    for (relative, is_file) in s
        .files()
        .keys()
        .map(|p| (p, true))
        .chain(s.empty_directories().iter().map(|p| (p, false)))
    {
        // Snapshot::validate already checked every path before the transaction.
        let mut parent = base.try_clone()?;
        let mut parts = relative.split('/').peekable();
        while let Some(name) = parts.next() {
            if is_file && parts.peek().is_none() {
                let flags = OFlags::WRONLY
                    | OFlags::CREATE
                    | OFlags::EXCL
                    | OFlags::NOFOLLOW
                    | OFlags::CLOEXEC;
                let mut file = File::from(openat(&parent, name, flags, Mode::RUSR | Mode::WUSR)?);
                s.write_new_file(relative, &mut file)?;
                break;
            }
            match mkdirat(&parent, name, Mode::RWXU) {
                Ok(()) | Err(Errno::EXIST) => (),
                Err(error) => return Err(error.into()),
            }
            parent = directory(&parent, name)?;
        }
    }
    Ok(())
}

fn move_new(from: &File, name: &str, to: &File, target: &str) -> io::Result<()> {
    renameat_with(from, name, to, target, RenameFlags::NOREPLACE)?;
    Ok(())
}

// Operate only on the transaction's known private subtrees. Do not follow
// links or remove the reserved name if it now refers to another transaction.
fn remove_tree(parent: &File, name: &str, dir: &File, depth: usize) -> io::Result<()> {
    if depth > 65 {
        return Err(io::Error::other("unexpected directory depth"));
    }
    verify(parent, name, dir)?;
    // Directory offsets can become stale when unlinking during readdir.
    // Freeze the names and identities before mutating this directory.
    let mut children = Vec::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let child = entry
            .file_name()
            .to_str()
            .map_err(|_| io::Error::other("invalid filename"))?;
        if matches!(child, "." | "..") {
            continue;
        }
        let meta = statat(dir, child, AtFlags::SYMLINK_NOFOLLOW)?;
        if children.len() >= 8192 {
            return Err(conflict("unexpected entries in transaction"));
        }
        children.push((child.to_owned(), meta.st_dev, meta.st_ino));
    }
    for (name, dev, ino) in children {
        let child = name.as_str();
        let meta = statat(dir, child, AtFlags::SYMLINK_NOFOLLOW)?;
        if (meta.st_dev, meta.st_ino) != (dev, ino) {
            return Err(conflict("transaction entry replaced"));
        }
        match FileType::from_raw_mode(meta.st_mode) {
            FileType::Directory => {
                let nested = directory(dir, child)?;
                let opened = fstat(&nested)?;
                if (opened.st_dev, opened.st_ino) != (dev, ino) {
                    return Err(conflict("transaction directory replaced"));
                }
                remove_tree(dir, child, &nested, depth + 1)?
            }
            FileType::RegularFile => unlinkat(dir, child, AtFlags::empty())?,
            _ => return Err(conflict("unexpected entry in transaction")),
        }
    }
    verify(parent, name, dir)?;
    unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    Ok(())
}

// An existing destination may contain user edits, including when our own
// publication succeeded but reading the result failed. Only fill a vacant name.
// Cleanup of an unpublished staging directory must not depend on restoration.
fn recover(
    dest: &File,
    slug: &str,
    tx: &File,
    path: &Path,
    staged: Option<&File>,
    error: &io::Error,
) -> io::Result<()> {
    let restore = match statat(dest, slug, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => move_new(tx, "previous", dest, slug),
        Err(err) => Err(err.into()),
        Ok(_) if staged.is_none() => Err(conflict(
            "published destination retained without replacement",
        )),
        Ok(_) => Err(conflict(
            "intervening destination retained without replacement",
        )),
    };
    let cleanup = staged.map_or(Ok(()), |new| remove_tree(tx, "new", new, 0));
    if let Err(restore) = restore {
        let note = cleanup
            .err()
            .map(|e| format!("; stage cleanup failed: {e}"))
            .unwrap_or_default();
        return Err(io::Error::new(
            error.kind(),
            format!(
                "{error}; {restore}; retained backup: {}{note}",
                path.join("previous").display()
            ),
        ));
    }
    cleanup
}

pub(super) fn install(
    s: &Snapshot,
    root: &Path,
    slug: &str,
    last: Option<&str>,
    managed_only: bool,
) -> io::Result<PathBuf> {
    let pins = pin_directory(root)?;
    let dest = pins
        .last()
        .ok_or_else(|| io::Error::other("missing root"))?;
    let name = format!(".dingdong-txn-{slug}");
    let path = root.join(&name);
    match mkdirat(dest, name.as_str(), Mode::RWXU) {
        Ok(()) => (),
        Err(Errno::EXIST) => {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "transaction directory already exists; recovery path",
            ));
        }
        Err(err) => return Err(err.into()),
    }
    let tx = directory(dest, &name)?;
    let mut backed_up = false;
    let mut staged = None;
    let requested = s.digest();
    let result = (|| -> io::Result<()> {
        let existing = digest(dest, root, slug)?;
        if let Some(old) = existing.as_deref() {
            if last != Some(old) && (managed_only || old != requested) {
                return Err(conflict("destination ownership or digest differs"));
            }
            if old == requested {
                return Ok(());
            }
        }
        mkdirat(&tx, "new", Mode::RWXU)?;
        let new = staged.insert(directory(&tx, "new")?);
        stage(s, new)?;
        if digest(&tx, &path, "new")?.as_ref() != Some(&requested) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "staged snapshot mismatch",
            ));
        }
        if digest(dest, root, slug)? != existing {
            return Err(conflict("destination changed during staging"));
        }
        verify(dest, &name, &tx)?;
        if existing.is_some() {
            move_new(dest, slug, &tx, "previous")?;
            backed_up = true;
            if digest(&tx, &path, "previous")? != existing {
                return Err(conflict("previous snapshot changed"));
            }
        }
        verify(&tx, "new", new)?;
        move_new(&tx, "new", dest, slug)?;
        staged = None;
        match digest(dest, root, slug) {
            Ok(Some(observed)) if observed == requested => Ok(()),
            Ok(Some(_)) => Err(conflict("published snapshot changed")),
            Ok(None) => Err(conflict("published snapshot disappeared")),
            Err(e) => Err(io::Error::new(
                e.kind(),
                format!("could not verify published snapshot: {e}"),
            )),
        }
    })();
    if backed_up {
        if let Err(error) = &result {
            recover(dest, slug, &tx, &path, staged.take().as_ref(), error)?;
        } else {
            let old = directory(&tx, "previous")?;
            if digest(&tx, &path, "previous")?.as_deref() != last {
                return Err(conflict("retained changed previous snapshot"));
            }
            remove_tree(&tx, "previous", &old, 0)?;
        }
    }
    if let Some(new) = staged {
        remove_tree(&tx, "new", &new, 0)?;
    }
    verify(dest, &name, &tx)?;
    unlinkat(dest, name.as_str(), AtFlags::REMOVEDIR)?;
    result.map(|()| root.join(slug))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn native_publish_update_and_conflict() -> io::Result<()> {
        let source = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        let root = target.path();
        fs::write(source.path().join("SKILL.md"), "v1")?;
        fs::create_dir_all(source.path().join("assets/empty"))?;
        fs::write(source.path().join("assets/data"), [1, 2, 3])?;
        let first = Snapshot::read_selected(source.path())?;
        let dest = super::super::install_owned(&first, root, "demo", None)?;
        assert!(dest.join("assets/empty").is_dir());
        assert_eq!(fs::read(dest.join("assets/data"))?, [1, 2, 3]);
        assert!(super::super::install_owned(&first, root, "demo", None).is_err());
        fs::write(source.path().join("SKILL.md"), "v2")?;
        let next = Snapshot::read_selected(source.path())?;
        super::super::install_owned(&next, root, "demo", Some(&first.digest()))?;
        assert_eq!(fs::read(dest.join("SKILL.md"))?, b"v2");
        fs::write(dest.join("SKILL.md"), "external")?;
        assert!(super::super::install_owned(&first, root, "demo", Some(&next.digest())).is_err());
        assert_eq!(fs::read(dest.join("SKILL.md"))?, b"external");
        assert!(!root.join(".dingdong-txn-demo").exists());
        Ok(())
    }

    #[test]
    fn reserved_transactions_and_symbolic_targets_remain_untouched() -> io::Result<()> {
        let source = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        let root = target.path();
        fs::write(source.path().join("SKILL.md"), "v1")?;
        let snapshot = Snapshot::read_selected(source.path())?;
        symlink(source.path(), root.join("demo"))?;
        assert!(super::super::install(&snapshot, root, "demo", None).is_err());
        assert!(root.join("demo").is_symlink());
        let tx = root.join(".dingdong-txn-demo");
        fs::create_dir(&tx)?;
        fs::write(tx.join("previous"), "prior")?;
        assert_eq!(
            super::super::install(&snapshot, root, "demo", None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(fs::read(tx.join("previous"))?, b"prior");
        Ok(())
    }

    #[test]
    fn rollback_does_not_replace_an_intervening_directory() -> io::Result<()> {
        let target = tempfile::tempdir()?;
        let root = target.path();
        let held = File::open(root)?;
        fs::create_dir(root.join("backup"))?;
        fs::write(root.join("backup/SKILL.md"), "old")?;
        fs::create_dir(root.join("demo"))?;
        assert!(move_new(&held, "backup", &held, "demo").is_err());
        assert_eq!(fs::read(root.join("backup/SKILL.md"))?, b"old");
        fs::remove_dir(root.join("demo"))?;
        move_new(&held, "backup", &held, "demo")?;
        assert_eq!(fs::read(root.join("demo/SKILL.md"))?, b"old");
        Ok(())
    }

    #[test]
    fn failed_restore_cleans_only_unpublished_stage() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let tx_path = root.path().join("txn");
        fs::create_dir_all(tx_path.join("previous"))?;
        fs::write(tx_path.join("previous/keep"), "old")?;
        fs::create_dir_all(tx_path.join("new/sub"))?;
        fs::create_dir_all(root.path().join("demo"))?;
        fs::write(root.path().join("demo/keep"), "external")?;
        let tx = File::open(&tx_path)?;
        let parent = File::open(root.path())?;
        let new = directory(&tx, "new")?;
        for i in 0..320 {
            fs::write(tx_path.join(format!("new/sub/file-{i}")), b"")?;
        }
        let error = io::Error::other("staged verification failed");
        let failure = recover(&parent, "demo", &tx, &tx_path, Some(&new), &error).unwrap_err();
        assert!(failure.to_string().contains("intervening destination"));
        assert!(!tx_path.join("new").exists());
        let failed_read = recover(&parent, "demo", &tx, &tx_path, None, &error).unwrap_err();
        assert!(
            failed_read
                .to_string()
                .contains("published destination retained")
        );
        assert_eq!(fs::read(root.path().join("demo/keep"))?, b"external");
        assert_eq!(fs::read(tx_path.join("previous/keep"))?, b"old");
        Ok(())
    }
    #[test]
    fn replaced_stage_survives_rollback_cleanup() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let tx_path = root.path().join("txn");
        fs::create_dir_all(tx_path.join("previous"))?;
        fs::create_dir_all(tx_path.join("new"))?;
        let tx = File::open(&tx_path)?;
        let parent = File::open(root.path())?;
        let new = directory(&tx, "new")?;
        fs::rename(tx_path.join("new"), tx_path.join("renamed"))?;
        fs::create_dir(tx_path.join("new"))?;
        fs::write(tx_path.join("new/keep"), "unrelated")?;
        let error = io::Error::other("staged verification failed");
        assert!(recover(&parent, "demo", &tx, &tx_path, Some(&new), &error).is_err());
        assert_eq!(fs::read(tx_path.join("new/keep"))?, b"unrelated");
        assert!(root.path().join("demo").is_dir());
        Ok(())
    }
}
