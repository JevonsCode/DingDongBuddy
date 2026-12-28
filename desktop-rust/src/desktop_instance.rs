#[cfg(test)]
use anyhow::Context as _;
use anyhow::{Result, bail, ensure};
use std::{
    fs::{File, OpenOptions, TryLockError},
    path::Path,
    time::{Duration, Instant},
};

/// Claim the same file used by earlier Rust releases before allocating a renderer.
pub(crate) fn try_claim(profile: &Path) -> Result<Option<File>> {
    std::fs::create_dir_all(profile)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(profile.join("agent-api.lock"))?;
    match file.try_lock() {
        Ok(()) => {
            let path = profile.join("api-port");
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            Ok(Some(file))
        }
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// A concurrent launch can arrive before the first owner has finished opening its database.
pub(crate) fn enter(profile: &Path, issue: Option<u32>, background: bool) -> Result<Option<File>> {
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        if let Some(owner) = try_claim(profile)? {
            return Ok(Some(owner));
        }
        if background && issue.is_none() {
            return Ok(None);
        }
        let action = issue.map_or_else(
            || serde_json::json!({"tab":"current"}),
            |n| serde_json::json!({"tab":"voice","issueNumber":n}),
        );
        if let Ok((status, response)) =
            crate::bridge::stdio::request(profile, "POST", "/ui/show", &action)
        {
            ensure!(status != 403, "当前模式无法打开此页面");
            if status == 200 && response["service"] == "DingDong" {
                return Ok(None);
            }
            if status == 400 && issue.is_none() {
                // Older previews accept workspace names but do not understand "current".
                for tab in ["today", "clipboard"] {
                    if let Ok((200, reply)) = crate::bridge::stdio::request(
                        profile,
                        "POST",
                        "/ui/show",
                        &serde_json::json!({"tab":tab}),
                    ) && reply["service"] == "DingDong"
                    {
                        return Ok(None);
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            bail!("同一数据目录的叮咚仍在启动，请稍后从托盘打开。");
        }
        std::thread::sleep(Duration::from_millis(140));
    }
}

#[cfg(test)]
pub(crate) fn for_service(profile: &Path) -> Result<File> {
    try_claim(profile)?.context("此数据目录已有正在运行的 Agent 服务")
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reentry_raises_the_owner_without_changing_workspace() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let (send, events) = async_channel::unbounded();
        let service = crate::bridge::transport::Service::start(profile.path(), 0, send)?;
        assert!(enter(profile.path(), None, false)?.is_none());
        assert!(matches!(
            events.try_recv()?,
            crate::platform::Event::ShowCurrent
        ));
        assert_eq!(
            std::fs::read_to_string(profile.path().join("api-port"))?,
            service.port().to_string()
        );
        Ok(())
    }

    #[test]
    fn only_the_new_owner_discards_a_stale_port() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let port = profile.path().join("api-port");
        std::fs::write(&port, "42111")?;
        let owner = try_claim(profile.path())?.unwrap();
        assert!(!port.exists());
        std::fs::write(&port, "42112")?;
        assert!(enter(profile.path(), None, true)?.is_none());
        assert_eq!(std::fs::read_to_string(&port)?, "42112");
        drop(owner);
        assert!(try_claim(profile.path())?.is_some());
        assert!(!port.exists());
        Ok(())
    }
}
