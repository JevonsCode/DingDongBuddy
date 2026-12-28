//! Only a verified shell image on an ordinary, resident local volume may
//! produce a preview. Reject UNC, device names and cloud/remote placeholders
//! before opening any content. Leave unsupported references as file icons.
use anyhow::{Result, ensure};
use std::{
    fs::File,
    path::{Path, PathBuf},
};

pub(super) fn first_file(drop: &[u8]) -> Result<PathBuf> {
    ensure!(
        drop.len() >= 22 && drop[16..20] == [1, 0, 0, 0],
        "文件格式无效"
    );
    let offset = u32::from_le_bytes(drop[..4].try_into()?) as usize;
    ensure!(
        offset >= 20 && offset < drop.len() && offset.is_multiple_of(2),
        "文件索引无效"
    );
    let mut units = Vec::new();
    for &chunk in drop[offset..].as_chunks::<2>().0 {
        let unit = u16::from_le_bytes(chunk);
        if unit == 0 {
            let s = String::from_utf16(&units)?;
            ensure!(crate::clipboard::shell_image(&s), "文件类型无效");
            return Ok(PathBuf::from(s));
        }
        units.push(unit);
    }
    anyhow::bail!("缺少文件结束符")
}

#[cfg(windows)]
fn path_parts(path: &Path) -> Result<(u8, Vec<&std::ffi::OsStr>)> {
    use std::path::{Component, Prefix};
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        anyhow::bail!("缺少盘符")
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        anyhow::bail!("非本机路径")
    };
    ensure!(parts.next() == Some(Component::RootDir), "需要绝对路径");
    let mut names = Vec::new();
    for part in parts {
        let Component::Normal(name) = part else {
            anyhow::bail!("非法路径")
        };
        let text = name.to_string_lossy();
        ensure!(
            !text.contains([':', '/', '\\']) && !text.ends_with(['.', ' ']),
            "非法文件名"
        );
        let base = text
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        ensure!(
            !matches!(
                base.as_str(),
                "NUL" | "PRN" | "AUX" | "CON" | "CONIN$" | "CONOUT$"
            ) && !((base.starts_with("COM") || base.starts_with("LPT"))
                && base.len() == 4
                && base.as_bytes()[3].is_ascii_digit()),
            "非法设备名"
        );
        names.push(name);
    }
    ensure!(!names.is_empty(), "无文件名");
    Ok((drive, names))
}

#[cfg(windows)]
pub(super) fn open(path: &Path) -> Result<(File, u64)> {
    use std::{
        fs::OpenOptions,
        os::windows::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    };
    use windows_sys::Win32::{Storage::FileSystem::*, System::WindowsProgramming::DRIVE_FIXED};
    const UNSAFE_ATTRIBUTES: u32 = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_UNPINNED
        | FILE_ATTRIBUTE_DEVICE;
    let (drive, names) = path_parts(path)?;
    let root = [u16::from(drive), 58, 92, 0];
    ensure!(
        unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED,
        "非固定磁盘"
    );
    let mut absolute: Vec<u16> = r"\\?\".encode_utf16().collect();
    absolute.extend_from_slice(&root[..2]);
    for name in names {
        absolute.push(92);
        absolute.extend(name.encode_wide());
        absolute.push(0);
        let flags = unsafe { GetFileAttributesW(absolute.as_ptr()) };
        ensure!(
            flags != INVALID_FILE_ATTRIBUTES && flags & UNSAFE_ATTRIBUTES == 0,
            "此文件不可预览"
        );
        absolute.pop();
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.file_attributes() & UNSAFE_ATTRIBUTES == 0,
        "此文件不可预览"
    );
    Ok((file, meta.len()))
}

#[cfg(not(windows))]
pub(super) fn open(_: &Path) -> Result<(File, u64)> {
    anyhow::bail!("仅为 Windows 本地文件生成缩略图")
}
