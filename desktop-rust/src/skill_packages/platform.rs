use std::fs::File;
use std::io;
use std::path::Path;

#[cfg(windows)]
pub(super) fn open_checked(path: &Path, directory: bool) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x02000000;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;

    let metadata = file.metadata()?;
    let attributes = metadata.file_attributes();
    if attributes & 0x400 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is a reparse point",
        ));
    }
    let is_directory = attributes & 0x10 != 0;
    if is_directory != directory {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wrong file type",
        ));
    }

    if !directory {
        let links = get_hard_link_count(&file)?;
        if links != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "hard link count != 1",
            ));
        }
    }

    Ok(file)
}

#[cfg(windows)]
fn get_hard_link_count(file: &File) -> io::Result<u32> {
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileStandardInfo {
        allocation_size: i64,
        end_of_file: i64,
        number_of_links: u32,
        delete_pending: u8,
        directory: u8,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            handle: *mut std::ffi::c_void,
            info_class: u32,
            info: *mut FileStandardInfo,
            size: u32,
        ) -> i32;
    }

    let handle = file.as_raw_handle();
    let mut info = FileStandardInfo {
        allocation_size: 0,
        end_of_file: 0,
        number_of_links: 0,
        delete_pending: 0,
        directory: 0,
    };
    let buffer_size = std::mem::size_of::<FileStandardInfo>() as u32;

    unsafe {
        if GetFileInformationByHandleEx(handle, 1, &mut info, buffer_size) == 0 {
            return Err(io::Error::last_os_error());
        }
    }

    Ok(info.number_of_links)
}

// The two system aliases are used by macOS temporary directories. Never
// canonicalize the remainder: each user-controlled component must be checked.
#[cfg(target_os = "macos")]
pub(super) fn physical_path(path: &Path) -> std::borrow::Cow<'_, Path> {
    use std::borrow::Cow;
    for (alias, physical) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
        if let Ok(rest) = path.strip_prefix(alias)
            && let Ok(link) = std::fs::read_link(alias)
            && (link == Path::new(physical) || link == Path::new(&physical[1..]))
        {
            return Cow::Owned(Path::new(physical).join(rest));
        }
    }
    Cow::Borrowed(path)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn open_checked(path: &Path, directory: bool) -> io::Result<File> {
    #[cfg(target_os = "macos")]
    let path = &*physical_path(path);
    open_at_checked(rustix::fs::CWD, path, directory)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn open_at_checked(
    parent: impl std::os::fd::AsFd,
    path: &Path,
    directory: bool,
) -> io::Result<File> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, openat, statat};

    let before = statat(&parent, path, AtFlags::SYMLINK_NOFOLLOW)?;
    let expected = if directory {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    if FileType::from_raw_mode(before.st_mode) != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wrong file type",
        ));
    }
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK;
    #[cfg(target_os = "linux")]
    let flags = flags | OFlags::NOFOLLOW;
    #[cfg(target_os = "macos")]
    let flags = flags | OFlags::NOFOLLOW_ANY;
    let file = openat(&parent, path, flags, Mode::empty())?;
    let after = fstat(&file)?;
    if after.st_dev != before.st_dev || after.st_ino != before.st_ino {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "inode changed"));
    }
    if FileType::from_raw_mode(after.st_mode) != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wrong file type",
        ));
    }
    if !directory && after.st_nlink != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unexpected link count",
        ));
    }
    Ok(file.into())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(super) fn open_checked(_path: &Path, _directory: bool) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "unsupported platform",
    ))
}
