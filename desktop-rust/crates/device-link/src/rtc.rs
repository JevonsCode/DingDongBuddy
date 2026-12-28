//! The host offers one ordered, DTLS/SCTP data channel. Only encrypted DingDong envelopes cross it.
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    net::IpAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};

const LIMIT: usize = 256 * 1024;
pub enum Notice {
    Signal(Value),
    Route { open: bool, verified: bool },
    Envelope(String),
    Written(u64, bool),
}
enum Command {
    Signal(Value),
    Write(u64, String, bool),
}
pub struct Direct {
    stop: Arc<AtomicBool>,
    tx: SyncSender<Command>,
    pub notices: Receiver<Notice>,
}
impl Direct {
    pub fn start(addresses: Vec<IpAddr>) -> Result<Self> {
        ensure!(!addresses.is_empty(), "没有可用的局域网接口");
        let stop = Arc::new(AtomicBool::new(false));
        let active = stop.clone();
        let (tx, rx) = mpsc::sync_channel(64);
        let (events, notices) = mpsc::sync_channel(96);
        thread::Builder::new()
            .name("DingDong WebRTC".into())
            .spawn(move || {
                #[cfg(any(windows, target_os = "macos"))]
                let _ = windows::Peer::open(&addresses, &events)
                    .and_then(|mut p| p.run(&active, &rx, &events));
                #[cfg(not(any(windows, target_os = "macos")))]
                drop((addresses, events, active, rx));
            })?;
        Ok(Self { stop, tx, notices })
    }
    pub fn signal(&self, body: Value) -> bool {
        self.tx.try_send(Command::Signal(body)).is_ok()
    }
    pub fn write(&self, id: u64, envelope: String, lan_only: bool) -> bool {
        envelope.len() <= LIMIT
            && self
                .tx
                .try_send(Command::Write(id, envelope, lan_only))
                .is_ok()
    }
}
impl Drop for Direct {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
#[cfg(any(windows, target_os = "macos"))]
mod windows;
