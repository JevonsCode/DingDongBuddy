use crate::clipboard_mode::Modules;
use crate::store::{Section, Store};
use anyhow::{Context, Result, ensure};
use dingdong_device_link::agent::Preferences;
use dingdong_device_link::lan::{self, Hub, Identity, Nearby, Network, Saved};
use dingdong_device_link::{
    host::{self, Incoming, Phone},
    session::{Event, Preference, Session},
    wire::Pairing,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use url::Url;
mod computers;
mod desktop;
pub(crate) use desktop::DesktopClipboard;
pub(crate) mod files;
pub(crate) mod legacy;
mod storage;

pub(crate) fn allows_peer(modules: Modules, computer: bool) -> bool {
    modules.clipboard
        || if computer {
            modules.library
        } else {
            modules.notifications
        }
}

struct ComputerConnection {
    bundles: bool,
    ticket: u64,
    writer: lan::Writer,
    version: u8,
    verified: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Card {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub connected: bool,
    pub paused: bool,
    pub agent_sharing: bool,
    pub computer: bool,
    pub direct: bool,
    pub bundles: bool,
    pub remark: String,
    pub address: String,
    pub seen: i64,
    pub auto: bool,
}
#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub peers: Vec<Card>,
    pub pairing: Option<String>,
    pub notice: String,
    pub history_revision: u64,
    pub activity_revision: u64,
    pub bundle_revision: u64,
    pub local_name: String,
    pub addresses: Vec<String>,
    pub lan_code: Option<String>,
    pub lan_lookup_online: bool,
    pub nearby: Vec<Nearby>,
    pub transfers: Vec<files::Transfer>,
    pub paired: Option<(u64, String)>,
}
pub(crate) enum Command {
    Pair,
    Cancel,
    Pause(String, bool),
    Forget(String),
    AgentSharing(String, bool),
    ClipboardModeChanged,
    Imported,
    AgentState,
    AgentEvent(i64),
    ComputerPair,
    ComputerCancel,
    ComputerJoin {
        address: String,
        code: String,
        nearby: Option<String>,
    },
    RenameLocal(String),
    Remark(String, String),
    Address(String, String),
    Auto(String, bool),
    NewClipboard(String),
    SendFile(String, PathBuf),
    SendBundle(String, PathBuf),
    TransferControl(String, String, String),
    ClearTransfers,
    Share {
        phone: String,
        section: Section,
        item: String,
    },
}
enum Message {
    Command(Command),
    Relay(String, u64, Event),
    Computer(lan::Event),
}

#[derive(Default)]
struct WorkerControl {
    stopped: AtomicBool,
    reload_modules: AtomicBool,
}

pub(crate) struct Controller {
    tx: mpsc::SyncSender<Message>,
    state: Arc<Mutex<Snapshot>>,
    control: Arc<WorkerControl>,
}
impl Controller {
    pub fn start(
        dir: PathBuf,
        desktop: DesktopClipboard,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        let (tx, rx) = mpsc::sync_channel(64);
        let state = Arc::new(Mutex::new(Snapshot::default()));
        let control = Arc::new(WorkerControl::default());
        let (updates, signals) = async_channel::bounded(1);
        let (current, worker, events) = (state.clone(), control.clone(), tx.clone());
        std::thread::Builder::new()
            .name("DingDong 设备连接".into())
            .spawn(move || {
                if let Err(e) = run(dir, desktop, events, rx, &current, &updates, &worker) {
                    current.lock().unwrap_or_else(|e| e.into_inner()).notice = e.to_string();
                    let _ = updates.try_send(());
                }
            })?;
        Ok((Self { tx, state, control }, signals))
    }
    pub fn send(&self, command: Command) -> Result<()> {
        match self.tx.try_send(Message::Command(command)) {
            Ok(()) => Ok(()),
            // A saturated transfer queue must not drop a privacy setting.
            // The worker reads the most recent committed selection on wake.
            Err(mpsc::TrySendError::Full(Message::Command(Command::ClipboardModeChanged))) => {
                self.control.reload_modules.store(true, Ordering::Release);
                Ok(())
            }
            Err(_) => anyhow::bail!("设备连接忙，请稍后再试"),
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests;
impl Drop for Controller {
    fn drop(&mut self) {
        self.control.stopped.store(true, Ordering::Release);
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum ItemDelivery {
    Manual,
    Automatic,
    History,
}
enum Outbound {
    Frame(Value),
    AgentState,
    AgentEvent(i64),
    Item {
        section: Section,
        id: String,
        delivery: ItemDelivery,
    },
}
impl Outbound {
    // Phone links carry clipboard files only. Resource bundles use the
    // separate, authenticated computer route and never enter this queue.
    fn allowed(&self, modules: Modules) -> bool {
        match self {
            Self::Item { .. } => modules.clipboard,
            Self::AgentEvent(_) => modules.notifications,
            Self::Frame(v) => match v["type"].as_str() {
                Some(kind) if kind.starts_with("clipboard.") || kind.starts_with("file.") => {
                    modules.clipboard
                }
                Some("transfer.offer" | "transfer.chunk" | "transfer.finish") => modules.clipboard,
                _ => true,
            },
            // A final withdrawal clears active alerts on an already paired phone.
            Self::AgentState => true,
        }
    }
}
// Preserve other agent/control frame ordering. An urgent question or a
// withdrawal must not wait behind a burst of clipboard history payloads.
fn queue_activity(pending: &mut VecDeque<Outbound>, event: Option<i64>) {
    let full = pending.len() >= 64;
    let state = event.is_none() || full;
    if state && pending.iter().any(|m| matches!(m, Outbound::AgentState)) {
        return;
    }
    // A single coalesced full snapshot may occupy the reserved 65th slot.
    let item = if state {
        Outbound::AgentState
    } else {
        event.map_or(Outbound::AgentState, Outbound::AgentEvent)
    };
    let index = pending
        .iter()
        .rposition(|m| !matches!(m, Outbound::Item { .. }))
        .map_or(0, |i| i + 1);
    pending.insert(index, item);
}
struct Link {
    pair: Pairing,
    phone: Option<Phone>,
    generation: u64,
    session: Session,
    authenticated: bool,
    preference: Preference,
    direct: bool,
    verified: bool,
    pending: VecDeque<Outbound>,
    in_flight: Option<(u64, Outbound)>,
    next_send: u64,
    file_version: u8,
}
impl Link {
    fn connected(&self) -> bool {
        self.authenticated && (self.preference != Preference::LocalNetwork || self.direct)
    }
    fn capabilities(&self) -> Value {
        json!({"type":"file.capabilities","version":2,"lan":self.verified,"lanOnly":self.verified})
    }
}
struct Runtime {
    desktop: DesktopClipboard,
    store: Store,
    events: mpsc::SyncSender<Message>,
    links: HashMap<String, Link>,
    phones: Vec<Phone>,
    preferences: HashMap<String, Preferences>,
    pending: Option<(String, String, Instant)>,
    generation: u64,
    notice: String,
    revision: u64,
    activity_revision: u64,
    local: Identity,
    network: Option<Network>,
    hub: Option<Hub>,
    computers: HashMap<String, Saved>,
    online: HashMap<String, ComputerConnection>,
    details: HashMap<String, storage::Detail>,
    files: files::Files,
    file_queue: VecDeque<files::Frame>,
    paired: Option<(u64, String)>,
}
impl Runtime {
    fn begin(&mut self, pair: Pairing, phone: Option<Phone>) -> Result<()> {
        let modules = Modules::read(&self.store.db)?;
        ensure!(allows_peer(modules, false), "手机同步已关闭");
        let room = pair.room.clone();
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let (events, key) = (self.events.clone(), room.clone());
        let preference = phone
            .as_ref()
            .map(|p| legacy::phone_preference(&self.store.db, &p.id))
            .transpose()?
            .unwrap_or_default();
        let hosts = if preference == Preference::ServiceRelay {
            Vec::new()
        } else {
            storage::phone_interfaces(&self.store).unwrap_or_default()
        };
        let session = Session::with_routes(pair.clone(), preference, hosts, move |event| {
            let _ = events.send(Message::Relay(key.clone(), generation, event));
        })?;
        self.links.insert(
            room,
            Link {
                pair,
                phone,
                generation,
                session,
                authenticated: false,
                preference,
                direct: false,
                verified: false,
                pending: VecDeque::new(),
                in_flight: None,
                next_send: 0,
                file_version: 1,
            },
        );
        Ok(())
    }
    fn queue_phone_history(&self, link: &mut Link, id: &str) -> Result<()> {
        let modules = Modules::read(&self.store.db)?;
        if modules.clipboard {
            link.pending.push_back(Outbound::Frame(
                json!({"type":"clipboard.snapshot","items":[]}),
            ));
        }
        if self.preferences.get(id).is_some_and(|prefs| prefs.sharing) {
            link.pending.push_back(Outbound::AgentState);
        }
        if !modules.clipboard {
            return Ok(());
        }
        for (section, id) in host::snapshot_ids(&self.store.db, id)? {
            let section = match section.as_str() {
                "clip" => Section::Clipboard,
                "archive" => Section::Archive,
                _ => continue,
            };
            link.pending.push_back(Outbound::Item {
                section,
                id,
                delivery: ItemDelivery::History,
            });
        }
        Ok(())
    }
    fn reconnect(&mut self, id: &str) -> Result<()> {
        let peer = self
            .phones
            .iter()
            .find(|p| p.id == id)
            .context("设备已移除")?
            .clone();
        self.begin(host::credential(&self.store.db, &peer)?, Some(peer))
    }
    fn resume_devices(&mut self, modules: Modules) -> Result<()> {
        let mut failure = None;
        if allows_peer(modules, false) {
            let ids: Vec<_> = self
                .phones
                .iter()
                .filter(|p| !p.paused && !self.links.contains_key(&p.room))
                .map(|p| p.id.clone())
                .collect();
            for id in ids {
                if let Err(e) = self.reconnect(&id) {
                    failure = Some(e);
                }
            }
        }
        if allows_peer(modules, true) && self.computers.values().any(|p| !p.paused) {
            self.open_hub()?;
        }
        failure.map_or(Ok(()), Err)
    }
    fn cancel(&mut self) {
        if let Some((room, _, _)) = self.pending.take() {
            self.links.remove(&room);
        }
    }
    fn command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Imported => return self.restore_imported_devices(),
            Command::Pair => {
                self.cancel();
                let host_id = match self.store.setting("phone.host_id") {
                    Some(id) => id,
                    None => {
                        let candidate = self.store.new_id()?;
                        self.store.db.execute(
                            "INSERT OR IGNORE INTO settings(key,value) VALUES('phone.host_id',?)",
                            [candidate],
                        )?;
                        self.store
                            .setting("phone.host_id")
                            .context("无法保存此电脑的设备标识")?
                    }
                };
                let hostname = storage::identity_name(&self.store);
                let endpoint = |key: &str, default: &str| {
                    Url::parse(&self.store.setting(key).unwrap_or_else(|| default.into()))
                };
                let relay = endpoint("phone.relay", "https://dingdong.xn--m8txu.com")?;
                let base = endpoint("phone.companion", "https://dingdong.xn--m8txu.com/app/")?;
                let pair = Pairing::new(&host_id, &hostname, &relay)?;
                let link = pair.qr_url(&base)?;
                let room = pair.room.clone();
                self.begin(pair, None)?;
                self.pending = Some((room, link.into(), Instant::now() + Duration::from_secs(300)));
                self.notice.clear();
            }
            Command::Cancel => {
                self.cancel();
                self.notice.clear();
            }
            Command::Pause(id, paused) => {
                if self.computers.contains_key(&id) {
                    return self.pause_computer(&id, paused);
                }
                self.file_queue.retain(|f| f.peer != id);
                self.files.disconnect(&self.store, &id, false)?;
                host::pause(&self.store.db, &id, paused)?;
                self.phones = host::phones(&self.store.db)?;
                if paused {
                    self.links
                        .retain(|_, c| c.phone.as_ref().is_none_or(|p| p.id != id));
                } else {
                    self.reconnect(&id)?;
                }
            }
            Command::Forget(id) => {
                self.file_queue.retain(|f| f.peer != id);
                self.files.disconnect(&self.store, &id, true)?;
                if self.computers.contains_key(&id) {
                    return self.forget_computer(&id);
                }
                let tx = self.store.db.transaction()?;
                host::forget(&tx, &id)?;
                tx.execute("DELETE FROM device_details WHERE id=?", [&id])?;
                tx.execute("DELETE FROM device_receipts WHERE peer=?", [&id])?;
                crate::store::phone_activity::purge_unshared_runs(&tx)?;
                tx.commit()?;
                self.preferences.remove(&id);
                self.details.remove(&id);
                self.links
                    .retain(|_, c| c.phone.as_ref().is_none_or(|p| p.id != id));
                self.phones = host::phones(&self.store.db)?;
                self.notice = "已解除配对".into();
            }
            Command::AgentSharing(id, on) => {
                if crate::clipboard_mode::enabled(&self.store) {
                    return Ok(());
                }
                let mut prefs = self.preferences.get(&id).copied().context("设备已移除")?;
                prefs.sharing = on;
                let tx = self.store.db.transaction()?;
                prefs.save(&tx, &id)?;
                if !on {
                    crate::store::phone_activity::purge_unshared_runs(&tx)?;
                }
                tx.commit()?;
                self.preferences.insert(id.clone(), prefs);
                if let Some(link) = self
                    .links
                    .values_mut()
                    .find(|c| c.connected() && c.phone.as_ref().is_some_and(|p| p.id == id))
                {
                    link.pending
                        .retain(|m| !matches!(m, Outbound::AgentState | Outbound::AgentEvent(_)));
                    if link.pending.len() < 63 {
                        link.pending
                            .push_back(Outbound::Frame(prefs.update_message()));
                        if on {
                            link.pending.push_back(Outbound::AgentState);
                        }
                        advance(&self.store, link)?;
                    }
                }
            }
            Command::ClipboardModeChanged => {
                self.notice.clear();
                let modules = Modules::read(&self.store.db)?;
                self.files
                    .pause_disabled(&self.store, modules, &mut self.file_queue)?;
                if !modules.clipboard {
                    if !modules.notifications {
                        self.cancel();
                        self.links.clear();
                    }
                    if !modules.library {
                        self.online.clear();
                        self.hub.take();
                    }
                }
                let reconnect = self.resume_devices(modules);
                for link in self.links.values_mut().filter(|l| l.authenticated) {
                    let Some(peer) = &link.phone else {
                        continue;
                    };
                    let prefs = Preferences::read(&self.store.db, &peer.id)?;
                    link.pending.retain(|m| {
                        m.allowed(modules)
                            && !matches!(m, Outbound::AgentState | Outbound::AgentEvent(_))
                            && !matches!(m,Outbound::Frame(v) if v["type"]=="settings.update")
                    });
                    link.pending
                        .push_back(Outbound::Frame(prefs.update_message()));
                    if prefs.sharing {
                        link.pending.push_back(Outbound::AgentState);
                    }
                    advance(&self.store, link)?;
                }
                reconnect?;
            }
            Command::AgentState => self.broadcast_activity(None)?,
            Command::AgentEvent(id) => self.broadcast_activity(Some(id))?,
            Command::ComputerPair => {
                self.open_hub()?;
                self.hub.as_ref().unwrap().invite()?;
                self.notice.clear();
            }
            Command::ComputerCancel => {
                if let Some(hub) = &self.hub {
                    hub.cancel();
                }
                self.notice.clear();
            }
            Command::ComputerJoin {
                address,
                code,
                nearby,
            } => {
                self.open_hub()?;
                self.hub.as_ref().unwrap().join(&address, &code, nearby)?;
                self.notice = "正在验证电脑配对码…".into();
            }
            Command::RenameLocal(name) => {
                let name = storage::validate_name(&name, true)?;
                self.store.set_setting("device.localName", name)?;
                self.local = storage::local(&self.store)?;
                if let Some(hub) = &self.hub {
                    hub.rename(self.local.name.clone());
                }
            }
            Command::Remark(id, name) => {
                ensure!(self.computers.contains_key(&id), "电脑已移除");
                let value = storage::validate_name(&name, true)?;
                self.store.db.execute("INSERT INTO device_details(id,remark) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET remark=excluded.remark",rusqlite::params![id,value])?;
                self.details = storage::details(&self.store.db)?;
            }
            Command::Address(id, address) => self.address_computer(&id, &address)?,
            Command::Auto(id, on) => {
                ensure!(Modules::read(&self.store.db)?.clipboard, "剪贴板已关闭");
                ensure!(
                    self.computers.contains_key(&id) || self.phones.iter().any(|p| p.id == id),
                    "设备已移除"
                );
                self.store.db.execute("INSERT INTO device_details(id,auto) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET auto=excluded.auto",rusqlite::params![id,on])?;
                self.details = storage::details(&self.store.db)?;
            }
            Command::NewClipboard(id) => self.auto_clipboard(&id)?,
            Command::SendFile(id, file) => self.start_file(&id, file, None, None)?,
            Command::SendBundle(id, file) => {
                ensure!(
                    Modules::read(&self.store.db)?.library
                        && self
                            .online
                            .get(&id)
                            .is_some_and(|l| l.bundles && l.version == 2),
                    "该电脑尚未就绪，无法接收资源包"
                );
                ensure!(file.metadata()?.len() <= files::CAP, "资源包超过 25 MiB");
                self.start_file(&id, file, Some(files::BUNDLE.into()), Some(2))?;
            }
            Command::TransferControl(p, id, action) => {
                let frames = self.files.control(&self.store, &p, &id, &action, false)?;
                self.file_queue.extend(frames);
            }
            Command::ClearTransfers => self.files.clear_history(&self.store)?,
            Command::Share {
                phone,
                section,
                item,
            } => {
                ensure!(Modules::read(&self.store.db)?.clipboard, "剪贴板已关闭");
                if self.computers.contains_key(&phone) {
                    return self.computer_item(&phone, section, &item, true);
                }
                let link = self
                    .links
                    .values_mut()
                    .find(|c| c.connected() && c.phone.as_ref().is_some_and(|p| p.id == phone))
                    .context("设备当前离线")?;
                ensure!(link.pending.len() < 64, "设备连接繁忙");
                storage::phone_item(&self.store, section, &item, link.file_version)?;
                link.pending.push_back(Outbound::Item {
                    section,
                    id: item,
                    delivery: ItemDelivery::Manual,
                });
                self.notice = "正在发送…".into();
                advance(&self.store, link)?;
            }
        }
        Ok(())
    }
    fn broadcast_activity(&mut self, event: Option<i64>) -> Result<()> {
        if crate::clipboard_mode::enabled(&self.store) {
            return Ok(());
        }
        let mut first_error = None;
        for link in self.links.values_mut().filter(|link| link.connected()) {
            let Some(peer) = link.phone.as_ref() else {
                continue;
            };
            if !self.preferences.get(&peer.id).is_some_and(|p| p.sharing) {
                continue;
            }
            queue_activity(&mut link.pending, event);
            if let Err(err) = advance(&self.store, link) {
                first_error.get_or_insert(err);
            }
        }
        first_error.map_or(Ok(()), Err)
    }
    fn relay(&mut self, room: &str, generation: u64, event: Event) -> Result<()> {
        let Some(mut link) = self.links.remove(room) else {
            return Ok(());
        };
        if link.generation != generation {
            self.links.insert(room.into(), link);
            return Ok(());
        }
        let drop_link = matches!(event, Event::Replaced);
        let result = self.update_link(&mut link, event);
        if !drop_link {
            self.links.insert(room.into(), link);
        } else if self.pending.as_ref().is_some_and(|(r, _, _)| r == room) {
            self.pending = None;
        }
        result
    }
    fn update_link(&mut self, link: &mut Link, event: Event) -> Result<()> {
        let verified = matches!(&event, Event::DirectReceived { verified: true, .. });
        match event {
            Event::Online | Event::Presence(true) => {}
            Event::Direct { open, verified } => {
                let was_connected = link.connected();
                let was_verified = link.verified;
                link.direct = open;
                link.verified = open && verified;
                if let Some(peer) = link.phone.as_ref().filter(|_| link.authenticated) {
                    let id = peer.id.clone();
                    if link.connected()
                        && link.file_version == 2
                        && (was_verified != link.verified || !was_connected)
                    {
                        link.pending.push_back(Outbound::Frame(link.capabilities()));
                        if link.verified {
                            self.file_queue.extend(self.files.retry(&self.store, &id)?);
                        }
                    }
                    if link.connected() && !was_connected {
                        self.queue_phone_history(link, &id)?;
                    }
                    if !link.connected() || (was_verified && !link.verified) {
                        self.files.disconnect(&self.store, &id, false)?;
                    }
                    advance(&self.store, link)?;
                }
            }
            Event::Disconnected | Event::Presence(false) | Event::Replaced => {
                if let Some(p) = &link.phone {
                    self.file_queue.retain(|f| f.peer != p.id);
                    self.files.disconnect(&self.store, &p.id, false)?;
                }
                if link.in_flight.as_ref().is_some_and(|(_, m)| {
                    matches!(
                        m,
                        Outbound::Item {
                            delivery: ItemDelivery::Manual,
                            ..
                        }
                    )
                }) || link.pending.iter().any(|m| {
                    matches!(
                        m,
                        Outbound::Item {
                            delivery: ItemDelivery::Manual,
                            ..
                        }
                    )
                }) {
                    self.notice = "连接已断开，请重试发送".into();
                }
                link.authenticated = false;
                link.direct = false;
                link.verified = false;
                link.in_flight = None;
                link.pending.clear();
            }
            Event::Sent(token) => {
                if !link.in_flight.as_ref().is_some_and(|(n, _)| *n == token) {
                    return Ok(());
                }
                let completed = link.in_flight.take();
                if let Some((_, Outbound::Frame(body))) = &completed
                    && let Some(p) = &link.phone
                {
                    self.file_queue
                        .extend(self.files.written(&self.store, &p.id, body)?);
                }
                if let Some((
                    _,
                    Outbound::Item {
                        section,
                        id,
                        delivery,
                    },
                )) = completed
                    && delivery != ItemDelivery::History
                {
                    let phone = link.phone.as_ref().context("设备尚未配对")?;
                    let tx = self.store.db.transaction()?;
                    host::remember_share(&tx, &phone.id, section.key(), &id)?;
                    tx.commit()?;
                    if delivery == ItemDelivery::Manual {
                        self.notice = format!("已发送至 {}", phone.name);
                    }
                }
                advance(&self.store, link)?;
            }
            Event::Failed(token) => {
                if !link.in_flight.as_ref().is_some_and(|(n, _)| *n == token) {
                    return Ok(());
                }
                if let Some((
                    _,
                    Outbound::Item {
                        delivery: ItemDelivery::Manual,
                        ..
                    },
                )) = link.in_flight.take()
                {
                    self.notice = "发送失败，请重试".into();
                }
                advance(&self.store, link)?;
            }
            Event::Received(body) | Event::DirectReceived { body, .. }
                if body["type"] == "hello" =>
            {
                let peer = Phone::from_hello(
                    &body,
                    &link.pair,
                    link.phone.as_ref().map(|p| p.id.as_str()),
                )?;
                ensure!(
                    !self.computers.contains_key(&peer.id),
                    "此设备标识已用于电脑"
                );
                if link.authenticated {
                    return Ok(());
                }
                let mut prefs = Preferences::read(&self.store.db, &peer.id)?;
                if !crate::clipboard_mode::read(&self.store.db)? {
                    prefs.update_remote(&body)?;
                }
                if link.phone.is_none() {
                    ensure!(
                        self.pending
                            .as_ref()
                            .is_some_and(|(room, _, expiry)| room == &link.pair.room
                                && *expiry > Instant::now()),
                        "配对码已过期"
                    );
                    let tx = self.store.db.transaction()?;
                    host::bind(&tx, &peer, &link.pair)?;
                    prefs.save(&tx, &peer.id)?;
                    tx.commit()?;
                    self.links
                        .retain(|_, c| c.phone.as_ref().is_none_or(|p| p.id != peer.id));
                    self.phones = host::phones(&self.store.db)?;
                    self.pending = None;
                    self.paired = Some((
                        self.paired.as_ref().map_or(1, |(n, _)| n.wrapping_add(1)),
                        peer.id.clone(),
                    ));
                } else {
                    prefs.save(&self.store.db, &peer.id)?;
                }
                self.preferences.insert(peer.id.clone(), prefs);
                storage::seen(&self.store.db, &peer.id)?;
                self.details = storage::details(&self.store.db)?;
                link.file_version = if body["fileTransferVersion"] == 2 {
                    2
                } else {
                    1
                };
                link.authenticated = true;
                link.phone = Some(peer.clone());
                self.notice = format!("{} 已连接", peer.name);
                let mut welcome = prefs.welcome(
                    &link.pair,
                    if prefs.sharing {
                        self.store.phone_delivery()?
                    } else {
                        Value::Null
                    },
                );
                welcome["fileTransferVersion"] = json!(2);
                welcome["permissions"]["transportPreference"] = json!(link.preference.key());
                welcome["host"]["name"] = json!(self.local.name);
                welcome["permissions"]["autoSendClipboard"] =
                    json!(self.details.get(&peer.id).is_some_and(|d| d.auto));
                link.pending.push_back(Outbound::Frame(welcome));
                if link.file_version == 2 && link.connected() {
                    link.pending.push_back(Outbound::Frame(link.capabilities()));
                    self.file_queue
                        .extend(self.files.retry(&self.store, &peer.id)?);
                }
                if link.connected() {
                    self.queue_phone_history(link, &peer.id)?;
                }
                advance(&self.store, link)?;
            }
            Event::Received(body) | Event::DirectReceived { body, .. } if link.authenticated => {
                let peer = link.phone.as_ref().context("尚未完成配对")?;
                let kind = body["type"].as_str().unwrap_or("");
                if kind == "transfer.probe" && link.file_version == 2 {
                    link.pending.push_back(Outbound::Frame(link.capabilities()));
                    return advance(&self.store, link);
                }
                if !Modules::read(&self.store.db)?.clipboard
                    && !matches!(kind, "settings.update" | "agent.seen")
                {
                    return Ok(());
                }
                if matches!(kind, "file.request" | "file.request.v2") {
                    let item = body["itemId"].as_str().context("无效的文件请求")?;
                    if let Some((section, _)) = host::snapshot_ids(&self.store.db, &peer.id)?
                        .into_iter()
                        .find(|(_, id)| id == item)
                    {
                        let section = if section == "archive" {
                            Section::Archive
                        } else {
                            Section::Clipboard
                        };
                        if let Some(path) = storage::item_file(&self.store, section, item)? {
                            let frame = self.files.start(
                                &self.store,
                                files::Route {
                                    peer: &peer.id,
                                    device: &peer.name,
                                    version: if kind == "file.request.v2" {
                                        link.file_version
                                    } else {
                                        1
                                    },
                                    lan: link.verified,
                                },
                                path,
                                Some(item.into()),
                            )?;
                            self.file_queue.push_back(frame);
                        }
                    }
                    return Ok(());
                }
                if kind.starts_with("file.") || kind.starts_with("transfer.") {
                    if !kind.starts_with("transfer.") || link.file_version == 2 {
                        let n = self.files.received;
                        self.file_queue.extend(self.files.handle(
                            &self.store,
                            &peer.id,
                            &peer.name,
                            verified,
                            &body,
                        )?);
                        if n != self.files.received {
                            self.revision = self.revision.wrapping_add(1);
                        }
                    }
                    return Ok(());
                }
                if body["type"] == "settings.update" {
                    if crate::clipboard_mode::enabled(&self.store) {
                        return Ok(());
                    }
                    let prefs = dingdong_device_link::agent::paired(&self.store.db, peer, &body)?;
                    self.preferences.insert(peer.id.clone(), prefs);
                    return Ok(());
                }
                if body["type"] == "agent.seen" {
                    if crate::clipboard_mode::enabled(&self.store) {
                        return Ok(());
                    }
                    if self.preferences.get(&peer.id).is_some_and(|p| p.sharing)
                        && self.store.phone_receipt(&body)? > 0
                    {
                        self.activity_revision = self.activity_revision.wrapping_add(1);
                        self.broadcast_activity(None)?;
                        queue_activity(&mut link.pending, None);
                        advance(&self.store, link)?;
                    }
                    return Ok(());
                }
                match host::incoming(&body)? {
                    Incoming::Text {
                        request,
                        content,
                        title,
                    } => {
                        if self
                            .store
                            .receive_phone_text(peer, request, content, title)?
                        {
                            self.revision = self.revision.wrapping_add(1);
                            self.notice = crate::locale::message(
                                "已收到来自 {name} 的文本",
                                &[("name", &peer.name)],
                            );
                            // Older clients only intend to add a history entry. Only a
                            // deduplicated, explicit send may replace the system clipboard.
                            if body["manual"] == true
                                && request.is_some()
                                && Modules::read(&self.store.db)?.clipboard
                                && !content.contains('\0')
                                && crate::classify::classify(content) != "sensitive"
                            {
                                self.desktop.write(content, vec![])?;
                            }
                        }
                    }
                    Incoming::TooLarge(reply) if link.pending.len() < 64 => {
                        link.pending.push_back(Outbound::Frame(reply));
                        advance(&self.store, link)?;
                    }
                    _ => {}
                }
            }
            Event::Received(_) | Event::DirectReceived { .. } => {}
        }
        Ok(())
    }
    fn snapshot(&self) -> Snapshot {
        let mut peers: Vec<_> = self
            .phones
            .iter()
            .map(|phone| Card {
                id: phone.id.clone(),
                name: phone.name.clone(),
                platform: phone.platform.clone(),
                paused: phone.paused,
                computer: false,
                direct: self.links.get(&phone.room).is_some_and(|link| link.direct),
                bundles: false,
                remark: String::new(),
                address: String::new(),
                seen: self.details.get(&phone.id).map_or(0, |d| d.seen),
                auto: self.details.get(&phone.id).is_some_and(|d| d.auto),
                agent_sharing: self.preferences.get(&phone.id).is_some_and(|p| p.sharing),
                connected: self.links.get(&phone.room).is_some_and(Link::connected),
            })
            .collect();
        for (id, p) in &self.computers {
            let d = self.details.get(id).cloned().unwrap_or_default();
            let a = self.format_address(p.address);
            peers.push(Card {
                id: id.clone(),
                name: p.credential.peer.name.clone(),
                platform: p.credential.peer.platform.clone(),
                connected: self.online.contains_key(id),
                paused: p.paused,
                agent_sharing: false,
                computer: true,
                direct: true,
                bundles: self
                    .online
                    .get(id)
                    .is_some_and(|l| l.bundles && l.version == 2),
                remark: d.remark,
                address: a,
                seen: d.seen,
                auto: d.auto,
            });
        }
        peers.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| b.seen.cmp(&a.seen))
                .then_with(|| a.name.cmp(&b.name))
        });
        Snapshot {
            peers,
            pairing: self.pending.as_ref().map(|(_, url, _)| url.clone()),
            notice: self.notice.clone(),
            history_revision: self.revision,
            activity_revision: self.activity_revision,
            bundle_revision: self.files.bundles_received,
            local_name: self.local.name.clone(),
            addresses: self
                .network
                .as_ref()
                .map(|n| {
                    n.interfaces
                        .iter()
                        .map(|i| {
                            if i.address.is_loopback() {
                                self.hub
                                    .as_ref()
                                    .map(|h| h.address.to_string())
                                    .unwrap_or_else(|| format!("{}:{}", i.address, n.port))
                            } else {
                                i.address.to_string()
                            }
                        })
                        .collect()
                })
                .unwrap_or_default(),
            lan_code: self.hub.as_ref().and_then(Hub::code),
            lan_lookup_online: self.hub.as_ref().is_some_and(Hub::online_lookup_available),
            nearby: self.hub.as_ref().map(Hub::nearby).unwrap_or_default(),
            transfers: self.files.views(),
            paired: self.paired.clone(),
        }
    }
}
fn advance(store: &Store, link: &mut Link) -> Result<()> {
    if !link.authenticated || link.in_flight.is_some() {
        return Ok(());
    }
    while let Some(item) = link.pending.pop_front() {
        let modules = Modules::read(&store.db)?;
        if !item.allowed(modules) {
            continue;
        }
        let frame = match &item {
            Outbound::Frame(value) => {
                let mut value = value.clone();
                if !modules.clipboard && value["type"] == "welcome" {
                    value["permissions"]["autoSendClipboard"] = json!(false);
                }
                if matches!(value["type"].as_str(), Some("welcome" | "settings.update"))
                    && !modules.notifications
                {
                    value["agentDelivery"] = crate::clipboard_mode::silent_delivery();
                    if value["type"] == "welcome" {
                        value["permissions"]["receiveAgentNotifications"] = json!(false);
                    } else {
                        value["agentNotificationsEnabled"] = json!(false);
                    }
                }
                value
            }
            Outbound::AgentState | Outbound::AgentEvent(_) => {
                let peer = link.phone.as_ref().context("设备尚未握手")?;
                let prefs = Preferences::read(&store.db, &peer.id)?;
                if !prefs.sharing {
                    continue;
                }
                if !modules.notifications && Modules::explicit(&store.db)? {
                    // The legacy clipboard-only mode retains completed history.
                    // Explicitly disabling notifications must not read or export it.
                    json!({"type":"agent.state","running":[],"completed":[],
                        "resolvedActivityIds":[],"suspendedActivityIds":[],
                        "generatedAt":chrono::Utc::now(),"agentDelivery":crate::clipboard_mode::silent_delivery()})
                } else {
                    match &item {
                        Outbound::AgentEvent(id) => store.phone_activity_event(*id, prefs)?,
                        _ => store.phone_activity_snapshot()?,
                    }
                }
            }
            Outbound::Item {
                section,
                id,
                delivery,
            } => match storage::phone_item(store, *section, id, link.file_version) {
                Ok(record) => {
                    if *delivery == ItemDelivery::Automatic && record["sensitive"] == true {
                        continue;
                    }
                    let mut v = json!({"type":"clipboard.upsert","manual":*delivery==ItemDelivery::Manual,"item":record});
                    if *delivery == ItemDelivery::History {
                        v["snapshot"] = json!(true);
                    }
                    v
                }
                Err(_) if *delivery != ItemDelivery::Manual => continue,
                Err(error) => return Err(error),
            },
        };
        link.next_send = link.next_send.wrapping_add(1);
        link.session.send(link.next_send, frame)?;
        link.in_flight = Some((link.next_send, item));
        break;
    }
    Ok(())
}

fn run(
    dir: PathBuf,
    desktop: DesktopClipboard,
    events: mpsc::SyncSender<Message>,
    rx: mpsc::Receiver<Message>,
    current: &Mutex<Snapshot>,
    updates: &async_channel::Sender<()>,
    control: &WorkerControl,
) -> Result<()> {
    let store = Store::open(&dir, false)?;
    host::initialize(&store.db)?;
    storage::init(&store.db)?;
    let local = storage::local(&store)?;
    let details = storage::details(&store.db)?;
    let computers = storage::computers(&store.db)?;
    let network = storage::network(&store).ok();
    let files = files::Files::load(&store)?;
    let phones = host::phones(&store.db)?;
    let preferences = phones
        .iter()
        .map(|p| Ok((p.id.clone(), Preferences::read(&store.db, &p.id)?)))
        .collect::<Result<HashMap<_, _>>>()?;
    let mut rt = Runtime {
        desktop,
        store,
        events,
        phones,
        preferences,
        links: HashMap::new(),
        pending: None,
        generation: 0,
        notice: String::new(),
        revision: 0,
        activity_revision: 0,
        local,
        network,
        hub: None,
        details,
        computers,
        online: HashMap::new(),
        files,
        file_queue: VecDeque::new(),
        paired: None,
    };
    let modules = Modules::read(&rt.store.db)?;
    rt.files
        .pause_disabled(&rt.store, modules, &mut rt.file_queue)?;
    if let Err(e) = rt.resume_devices(modules) {
        rt.notice = e.to_string();
    }
    loop {
        {
            let next = rt.snapshot();
            let mut state = current.lock().unwrap_or_else(|e| e.into_inner());
            if *state != next {
                *state = next;
                let _ = updates.try_send(());
            }
        }
        let message = loop {
            if control.stopped.load(Ordering::Acquire) {
                return Ok(());
            }
            if control.reload_modules.swap(false, Ordering::AcqRel) {
                break Some(Message::Command(Command::ClipboardModeChanged));
            }
            if rt
                .pending
                .as_ref()
                .is_some_and(|(_, _, expires)| *expires <= Instant::now())
            {
                rt.cancel();
                rt.notice = "配对码已过期".into();
                break None;
            }
            if rt.files.tick(&rt.store)? {
                break None;
            }
            if !rt.file_queue.is_empty() {
                if let Ok(msg) = rx.try_recv() {
                    break Some(msg);
                }
                break None;
            }
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(msg) => break Some(msg),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        };
        let result = match message {
            Some(Message::Command(cmd)) => rt.command(cmd),
            Some(Message::Relay(room, generation, event)) => rt.relay(&room, generation, event),
            Some(Message::Computer(event)) => rt.computer_event(event),
            None => match rt.file_queue.pop_front() {
                Some(frame) => rt.send_file_frame(frame),
                None => continue,
            },
        };
        if let Err(e) = result {
            rt.notice = e.to_string();
        }
    }
}
