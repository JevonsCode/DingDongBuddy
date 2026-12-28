use super::endpoints::entry_proof;
use crate::skill_packages::{open_selected_file, pin_selected_directory};
use anyhow::{Context, Result, ensure};
use jsonc_parser::{
    ParseOptions,
    cst::{CstObject, CstRootNode},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const CONFIG_LIMIT: u64 = 8 * 1024 * 1024;
pub(super) fn text(path: &Path, cap: u64) -> Result<String> {
    let parent = path.parent().context("缺少配置目录")?;
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .context("配置文件名无效")?;
    let file = open_selected_file(parent, name)?;
    let mut data = String::new();
    file.take(cap + 1).read_to_string(&mut data)?;
    ensure!(data.len() as u64 <= cap, "配置过大");
    Ok(data)
}
pub(super) fn json(path: &Path) -> Option<Value> {
    let raw = text(path, CONFIG_LIMIT).ok()?;
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()
}
fn document(raw: &str) -> Result<CstRootNode> {
    let root = CstRootNode::parse(raw.trim_start_matches('\u{feff}'), &ParseOptions::default())
        .map_err(|_| anyhow::anyhow!("Agent MCP 配置格式无效"))?;
    let mut pending = vec![root.value().context("Agent MCP 配置为空")?];
    while let Some(node) = pending.pop() {
        if let Some(object) = node.as_object() {
            let mut keys = BTreeSet::new();
            for prop in object.properties() {
                ensure!(
                    keys.insert(prop.decoded_name().context("配置键名无效")?),
                    "配置含重复键名"
                );
                pending.push(prop.value().context("配置缺少值")?);
            }
        } else if let Some(array) = node.as_array() {
            pending.extend(array.elements());
        }
    }
    Ok(root)
}
fn servers(root: &CstRootNode, table: &str) -> Result<Option<CstObject>> {
    let object = root.object_value().context("Agent MCP 配置必须是对象")?;
    object
        .get(table)
        .map(|p| p.object_value().context("服务器配置必须是对象"))
        .transpose()
}
fn value(raw: &str) -> Result<Value> {
    jsonc_parser::parse_to_serde_value(raw, &ParseOptions::default())
        .map_err(|_| anyhow::anyhow!("服务器配置无效"))
}
pub(super) fn entries(path: &Path, table: &str) -> Result<BTreeMap<String, Value>> {
    let raw = text(path, CONFIG_LIMIT)?;
    let mut entries = BTreeMap::new();
    if raw.trim().is_empty() {
        return Ok(entries);
    }
    let root = document(&raw)?;
    if let Some(servers) = servers(&root, table)? {
        for prop in servers.properties() {
            let key = prop.decoded_name().context("配置键名无效")?;
            let data = value(&prop.value().context("服务器配置缺少值")?.to_string())?;
            entries.insert(key, data);
        }
    }
    Ok(entries)
}

pub(in crate::resource_manager::issues) fn remove_entry(
    profile: &Path,
    path: &Path,
    table: &str,
    key: &str,
    proof: &[u8; 32],
    backup: bool,
) -> Result<Option<PathBuf>> {
    let parent = path.parent().context("缺少配置目录")?;
    let _guards = writable_parent(parent)?;
    let hash = Sha256::digest(path.as_os_str().as_encoded_bytes());
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(std::env::temp_dir().join(format!("dingdong-mcp-{hash:x}.lock")))?;
    lock.lock()?;
    let raw = text(path, CONFIG_LIMIT)?;
    let root = document(&raw)?;
    let servers = servers(&root, table)?.context("配置已变化，请重新检查")?;
    let prop = servers.get(key).context("重复项已移除，请重新检查")?;
    let previous = value(&prop.value().context("重复项没有值")?.to_string())?;
    ensure!(&entry_proof(&previous) == proof, "重复项已变化，请重新检查");
    prop.remove();
    let after = root.to_string();
    let after = if raw.starts_with('\u{feff}') {
        format!("\u{feff}{after}")
    } else {
        after
    };
    // Write and flush both the recovery copy and the replacement before touching the selected file.
    let saved = backup
        .then(|| backup_config(profile, path, table, key, raw.as_bytes()))
        .transpose()?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    temp.as_file()
        .set_permissions(fs::metadata(path)?.permissions())?;
    temp.write_all(after.as_bytes())?;
    temp.as_file().sync_all()?;
    let staged = temp.into_temp_path();
    ensure!(
        text(path, CONFIG_LIMIT)? == raw,
        "配置在保存时已变化，请重新检查"
    );
    replace(path, &staged).context("无法替换选定的 Agent 配置")?;
    Ok(saved.map(|dir| dir.keep()))
}
fn backup_config(
    profile: &Path,
    path: &Path,
    table: &str,
    key: &str,
    raw: &[u8],
) -> Result<tempfile::TempDir> {
    let _profile = pin_selected_directory(profile)?;
    let root = profile.join("issue-backups");
    match fs::create_dir(&root) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        result => result?,
    }
    let _root = pin_selected_directory(&root)?;
    let saved = tempfile::Builder::new()
        .prefix("duplicate-")
        .tempdir_in(root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(saved.path(), fs::Permissions::from_mode(0o700))?;
    }
    let instructions = format!(
        "原配置文件：{}\n服务器表：{table}\n已移除的键：{}\n从 agent-config.json 复制该键的完整值到原配置即可恢复。此本机备份可能包含凭据。\n",
        path.display(),
        serde_json::to_string(key)?
    );
    for (name, bytes) in [
        ("agent-config.json", raw),
        ("restore.txt", instructions.as_bytes()),
    ] {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(saved.path().join(name))?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    Ok(saved)
}
#[cfg(windows)]
fn writable_parent(path: &Path) -> Result<Vec<File>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let mut pins = pin_selected_directory(path)?;
    let handle = OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .custom_flags(0x00200000 | 0x02000000)
        .open(path)?;
    let md = handle.metadata()?;
    ensure!(
        md.is_dir() && md.file_attributes() & 0x400 == 0,
        "配置目录已变化"
    );
    pins.pop();
    pins.push(handle);
    Ok(pins)
}
#[cfg(not(windows))]
fn writable_parent(path: &Path) -> Result<Vec<File>> {
    Ok(pin_selected_directory(path)?)
}
#[cfg(windows)]
fn replace(path: &Path, staged: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ReplaceFileW(
            existing: *const u16,
            new: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let existing = wide(path);
    let new = wide(staged);
    // ReplaceFile retains the original Windows DACL and attributes, including for an existing private client configuration.
    let ok = unsafe {
        ReplaceFileW(
            existing.as_ptr(),
            new.as_ptr(),
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
#[cfg(not(windows))]
fn replace(path: &Path, staged: &Path) -> std::io::Result<()> {
    fs::rename(staged, path)
}
