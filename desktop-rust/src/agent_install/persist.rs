use super::{Change, Plan};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
fn check(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "配置路径必须为绝对路径");
    for part in path.ancestors() {
        crate::mcp::config::reject_link(part).map_err(anyhow::Error::msg)?;
    }
    Ok(())
}
pub(super) fn read(path: &Path) -> Result<Option<String>> {
    read_limited(path, 8 * 1024 * 1024)
}
pub(super) fn read_limited(path: &Path, cap: u64) -> Result<Option<String>> {
    check(path)?;
    crate::mcp::config::read_bounded(path, cap)
        .map_err(anyhow::Error::msg)?
        .map(|b| String::from_utf8(b).context("配置不是 UTF-8"))
        .transpose()
}
fn write(path: &Path, expected: Option<&str>, next: Option<&str>) -> Result<()> {
    check(path)?;
    ensure!(
        read(path)?.as_deref() == expected,
        "配置已从外部更改，请重新预览"
    );
    let Some(text) = next else {
        if expected.is_some() {
            fs::remove_file(path)?;
        }
        return Ok(());
    };
    let parent = path.parent().context("缺少配置目录")?;
    fs::create_dir_all(parent)?;
    check(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    if expected.is_some() {
        temp.as_file()
            .set_permissions(fs::metadata(path)?.permissions())?;
    }
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    ensure!(
        read(path)?.as_deref() == expected,
        "配置在保存时被修改，请重新预览"
    );
    if expected.is_some() {
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    Ok(())
}
fn locks(changes: &[&Change]) -> Result<Vec<fs::File>> {
    changes
        .iter()
        .map(|c| {
            let hash = Sha256::digest(c.path.as_os_str().as_encoded_bytes());
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(std::env::temp_dir().join(format!("dingdong-mcp-{hash:x}.lock")))?;
            file.lock()?;
            Ok(file)
        })
        .collect()
}
fn backup(profile: &Path, changes: &[&Change]) -> Result<PathBuf> {
    let root = profile.join("agent-install-backups");
    check(&root)?;
    fs::create_dir_all(&root)?;
    check(&root)?;
    let _guard = crate::skill_packages::pin_selected_directory(&root)?;
    let backup = tempfile::Builder::new()
        .prefix("connect-")
        .tempdir_in(&root)?;
    let mut manifest = Vec::new();
    for (i, change) in changes.iter().enumerate() {
        let saved = if let Some(before) = &change.before {
            let name = format!("config-{i}");
            let mut file = fs::File::create_new(backup.path().join(&name))?;
            file.write_all(before.as_bytes())?;
            file.sync_all()?;
            Some(name)
        } else {
            None
        };
        manifest.push(serde_json::json!({"path":change.path,"before":saved}));
    }
    let mut manifest_file = fs::File::create_new(backup.path().join("manifest.json"))?;
    serde_json::to_writer_pretty(&mut manifest_file, &manifest)?;
    manifest_file.sync_all()?;
    Ok(backup.keep())
}
pub(super) fn apply(plan: &Plan, profile: &Path, preview_only: bool) -> Result<Option<PathBuf>> {
    apply_checked(plan, profile, preview_only, || Ok(()))
}

pub(super) fn apply_checked(
    plan: &Plan,
    profile: &Path,
    preview_only: bool,
    validate: impl Fn() -> Result<()>,
) -> Result<Option<PathBuf>> {
    ensure!(!preview_only, "DEV 只支持预览");
    ensure!(plan.problems.is_empty(), "请先解决接入冲突");
    let changes: Vec<_> = plan.changed().collect();
    if changes.is_empty() {
        return Ok(None);
    }
    let _locks = locks(&changes)?;
    validate()?;
    for c in &changes {
        ensure!(read(&c.path)? == c.before, "配置已从外部更改，请重新预览");
    }
    let backup = backup(profile, &changes)?;
    for (i, c) in changes.iter().enumerate() {
        if let Err(error) =
            validate().and_then(|_| write(&c.path, c.before.as_deref(), c.after.as_deref()))
        {
            let mut failed = false;
            for done in changes[..i].iter().rev() {
                if write(&done.path, done.after.as_deref(), done.before.as_deref()).is_err() {
                    failed = true
                }
            }
            if failed {
                anyhow::bail!("还原时发现并发修改，备份保存在 {}", backup.display())
            }
            return Err(error);
        }
    }
    Ok(Some(backup))
}
