use super::*;
use crate::{clipboard, platform, store::clipboard_api::DesktopCommand};
use std::path::Path;
#[derive(Clone)]
pub(crate) enum DesktopClipboard {
    System(async_channel::Sender<platform::Event>),
    #[cfg(any(test, feature = "preview"))]
    Receipt(PathBuf),
}
impl DesktopClipboard {
    pub fn for_window(store: &Store, tx: async_channel::Sender<platform::Event>) -> Self {
        #[cfg(feature = "preview")]
        if std::env::var_os("DINGDONG_QA_DEVICE_CLIPBOARD").as_deref()
            == Some(std::ffi::OsStr::new("record-loopback"))
            && store
                .setting("device.loopback")
                .and_then(|s| s.parse::<std::net::SocketAddrV4>().ok())
                .is_some_and(|a| a.ip().is_loopback())
        {
            return Self::Receipt(store.dir.join("qa-device-clipboard.jsonl"));
        }
        let _ = store;
        Self::System(tx)
    }
    pub fn file(&self, path: &Path) -> Result<()> {
        let name = path.to_str().context("接收文件路径无效")?.to_owned();
        let files = clipboard::files_bytes(std::slice::from_ref(&name))
            .context("无法向 Windows 交付文件")?;
        self.write(&name, vec![(clipboard::FILES.into(), files)])
    }
    pub fn write(&self, text: &str, formats: Vec<(String, Vec<u8>)>) -> Result<()> {
        match self {
            Self::System(tx) => {
                let (reply, result) = mpsc::sync_channel(1);
                let limit = Duration::from_secs(3);
                tx.try_send(platform::Event::ClipboardIo(DesktopCommand::Write {
                    until: Instant::now() + limit,
                    text: text.into(),
                    formats,
                    reply,
                }))
                .map_err(|_| anyhow::anyhow!("已保存到历史，系统剪贴板当前繁忙"))?;
                result
                    .recv_timeout(limit)
                    .context("已保存到历史，系统剪贴板响应超时")??;
            }
            #[cfg(any(test, feature = "preview"))]
            Self::Receipt(path) => {
                use sha2::{Digest, Sha256};
                use std::io::Write;
                let kind = if formats.iter().any(|(k, _)| k == clipboard::FILES) {
                    "file"
                } else {
                    "text"
                };
                let sha = format!("{:x}", Sha256::digest(text.as_bytes()));
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(path)?;
                writeln!(
                    file,
                    "{}",
                    json!({"kind":kind,"sha256":sha,"formats":formats.into_iter().map(|(k,_)|k).collect::<Vec<_>>()})
                )?;
            }
        }
        Ok(())
    }
}
