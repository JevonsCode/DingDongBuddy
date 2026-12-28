//! Compatible Windows transport for the Flutter computer pairing and encrypted TCP protocol.
mod discovery;
mod network;
mod rendezvous;
mod srp;
#[cfg(test)]
mod tests;
mod wire;
use anyhow::{Context, Result, ensure};
pub use network::{DIRECT_PORT, Interface, Network};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use wire::Wire;
pub use wire::Writer;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub platform: String,
}
fn bounded(value: &Value, n: usize) -> Result<&str> {
    let s = value.as_str().context("电脑信息无效")?.trim();
    ensure!(
        !s.is_empty() && s.encode_utf16().count() <= n && !s.chars().any(char::is_control),
        "电脑信息无效"
    );
    Ok(s)
}
impl Identity {
    fn from(v: &Value, local: &str) -> Result<Self> {
        let id = bounded(&v["id"], 160)?.to_owned();
        ensure!(id != local, "不能与本机配对");
        Ok(Self {
            id,
            name: bounded(&v["name"], 160)?.into(),
            platform: v["platform"]
                .as_str()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(48)
                .collect(),
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Credential {
    pub peer: Identity,
    pub room: String,
    secret: String,
    pub host: bool,
}
impl Credential {
    fn from_proof(peer: Identity, proof: &Value, host: bool) -> Result<Self> {
        let secret = bounded(&proof["secret"], 44)?.to_owned();
        crate::wire::Cipher::new(&secret)?;
        Ok(Self {
            peer,
            room: bounded(&proof["room"], 100)?.into(),
            secret,
            host,
        })
    }
}
#[derive(Clone)]
pub struct Saved {
    pub credential: Credential,
    pub address: SocketAddrV4,
    pub paused: bool,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Nearby {
    pub id: String,
    pub name: String,
    pub address: SocketAddrV4,
    pub pairing: bool,
}
pub enum Event {
    Changed,
    Paired {
        credential: Credential,
        address: SocketAddrV4,
        epoch: u64,
        saved: mpsc::SyncSender<bool>,
    },
    Connected {
        id: String,
        room: String,
        ticket: u64,
        verified_local: bool,
        writer: Box<Writer>,
    },
    Message {
        id: String,
        ticket: u64,
        body: Value,
    },
    Closed {
        id: String,
        ticket: u64,
    },
    Notice(String),
}
struct Invite {
    code: String,
    visible: bool,
    online: bool,
    expiry: Instant,
    attempts: u8,
}
struct State {
    local: Identity,
    peers: HashMap<String, Saved>,
    nearby: HashMap<String, (Nearby, Instant)>,
    invite: Option<Invite>,
    epoch: u64,
    next: u64,
    connecting: HashSet<String>,
    connected: HashMap<String, u64>,
    next_retry: HashMap<String, Instant>,
    joining: bool,
}
struct Shared {
    state: Mutex<State>,
    net: Network,
    directory: Option<rendezvous::Directory>,
    stop: AtomicBool,
    pending: AtomicUsize,
    post: Box<dyn Fn(Event) + Send + Sync>,
}
impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn post(&self, e: Event) {
        (self.post)(e)
    }
    fn commit(&self, cred: &Credential, addr: SocketAddrV4, epoch: u64) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.post(Event::Paired {
            credential: cred.clone(),
            address: addr,
            epoch,
            saved: tx,
        });
        ensure!(
            rx.recv_timeout(Duration::from_secs(6)).unwrap_or(false),
            "配对已取消或未能保存"
        );
        Ok(())
    }
}
pub struct Hub {
    shared: Arc<Shared>,
    pub address: SocketAddrV4,
}
impl Hub {
    pub fn start(
        network: Network,
        local: Identity,
        peers: Vec<Saved>,
        post: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::with_directory(network, local, peers, None, post)
    }
    pub fn with_directory(
        network: Network,
        local: Identity,
        peers: Vec<Saved>,
        directory: Option<url::Url>,
        post: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self> {
        let directory =
            directory.and_then(|url| rendezvous::Directory::new(url, network.is_loopback()).ok());
        let bind = if network.is_loopback() {
            network.interfaces[0].address
        } else {
            Ipv4Addr::UNSPECIFIED
        };
        let listener = TcpListener::bind((bind, network.port)).context("无法监听电脑直连端口")?;
        listener.set_nonblocking(true)?;
        let SocketAddr::V4(address) = listener.local_addr()? else {
            anyhow::bail!("需要 IPv4 接口")
        };
        let shared = Arc::new(Shared {
            net: network,
            directory,
            stop: AtomicBool::new(false),
            pending: AtomicUsize::new(0),
            post: Box::new(post),
            state: Mutex::new(State {
                local,
                peers: peers
                    .into_iter()
                    .map(|p| (p.credential.peer.id.clone(), p))
                    .collect(),
                nearby: HashMap::new(),
                invite: None,
                epoch: 0,
                next: 0,
                connecting: HashSet::new(),
                connected: HashMap::new(),
                next_retry: HashMap::new(),
                joining: false,
            }),
        });
        let service = shared.clone();
        thread::Builder::new()
            .name("DingDong LAN".into())
            .spawn(move || listen(service, listener, address.port()))?;
        Ok(Self { shared, address })
    }
    pub fn invite(&self) -> Result<String> {
        let code = srp::code()?;
        let directory = self.shared.directory.clone();
        let mut s = self.shared.state();
        s.epoch += 1;
        s.joining = false;
        s.invite = Some(Invite {
            code: code.clone(),
            visible: directory.is_none(),
            online: false,
            expiry: Instant::now() + Duration::from_secs(300),
            attempts: 0,
        });
        let epoch = s.epoch;
        drop(s);
        if let Some(directory) = directory {
            let shared = self.shared.clone();
            let initial = code.clone();
            if thread::Builder::new()
                .name("DingDong pairing directory".into())
                .spawn(move || rendezvous::reserve(shared, epoch, initial, directory))
                .is_err()
            {
                rendezvous::show(&self.shared, epoch, &code, false);
            }
        }
        Ok(code)
    }
    pub fn online_lookup_available(&self) -> bool {
        self.shared
            .state()
            .invite
            .as_ref()
            .is_some_and(|i| i.online && i.expiry > Instant::now() && i.attempts < 5)
    }
    pub fn code(&self) -> Option<String> {
        self.shared
            .state()
            .invite
            .as_ref()
            .filter(|i| i.visible && i.expiry > Instant::now() && i.attempts < 5)
            .map(|i| i.code.clone())
    }
    pub fn cancel(&self) {
        let mut s = self.shared.state();
        s.epoch += 1;
        s.invite = None;
        s.joining = false;
    }
    pub fn current(&self, epoch: u64) -> bool {
        !self.shared.stop.load(Ordering::Acquire) && self.shared.state().epoch == epoch
    }
    pub fn rename(&self, name: String) {
        self.shared.state().local.name = name
    }
    pub fn save(&self, peer: Saved) {
        let mut s = self.shared.state();
        let id = peer.credential.peer.id.clone();
        s.next_retry.remove(&id);
        s.peers.insert(id, peer);
    }
    pub fn remove(&self, id: &str) {
        let mut s = self.shared.state();
        s.peers.remove(id);
        s.connected.remove(id);
        s.next_retry.remove(id);
    }
    pub fn nearby(&self) -> Vec<Nearby> {
        let mut v: Vec<_> = self
            .shared
            .state()
            .nearby
            .values()
            .map(|(n, _)| n.clone())
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
    pub fn join(&self, address: &str, code: &str, known: Option<String>) -> Result<()> {
        ensure!(srp::valid_code(code), "请输入六位数字配对码");
        let target = if let Some(id) = &known {
            Some(
                self.shared
                    .state()
                    .nearby
                    .get(id)
                    .filter(|v| v.0.pairing)
                    .map(|v| v.0.address)
                    .context("对方已离开配对页面")?,
            )
        } else if address.trim().is_empty() {
            ensure!(
                self.shared.directory.is_some(),
                "在线查找不可用，可输入对方局域网 IP"
            );
            None
        } else {
            Some(self.shared.net.endpoint(address)?)
        };
        if let Some(target) = target {
            ensure!(
                !self
                    .shared
                    .net
                    .interfaces
                    .iter()
                    .any(|i| i.address == *target.ip() && target.port() == self.address.port()),
                "不能与本机配对"
            );
        }
        let (epoch, me) = {
            let mut s = self.shared.state();
            ensure!(!s.joining, "正在连接这台电脑");
            s.epoch += 1;
            s.invite = None;
            s.joining = true;
            (s.epoch, s.local.clone())
        };
        let shared = self.shared.clone();
        let code = code.to_owned();
        thread::Builder::new()
            .name("DingDong LAN pair".into())
            .spawn(move || {
                let result = (|| -> Result<()> {
                    let (mut w, id, target) = if let Some(target) = target {
                        let local = known.is_some();
                        let id = match known {
                            Some(id) => id,
                            None => {
                                let mut probe = Wire::new(shared.net.dial(target, false)?)?;
                                probe.write(&json!({"type":"lookup","protocol":wire::DIRECTED}))?;
                                let reply = probe.read()?;
                                ensure!(
                                    reply["protocol"] == wire::DIRECTED,
                                    "对方没有开放电脑配对"
                                );
                                bounded(&reply["id"], 160)?.to_owned()
                            }
                        };
                        (Wire::new(shared.net.dial(target, local)?)?, id, target)
                    } else {
                        rendezvous::route(&shared, epoch, &code)?
                    };
                    ensure!(
                        id != me.id && shared.state().epoch == epoch,
                        "不能与本机配对或操作已取消"
                    );
                    let cred = wire::pair_client(&mut w, &me, &id, &code)?;
                    ensure!(shared.state().epoch == epoch, "配对已取消");
                    shared.commit(&cred, target, epoch)
                })();
                let mut s = shared.state();
                if s.epoch == epoch {
                    s.joining = false;
                    drop(s);
                    if result.is_err() {
                        shared.post(Event::Notice(
                            "配对未成功，请检查配对码、地址或有效期".into(),
                        ));
                    }
                    shared.post(Event::Changed);
                }
            })
            .inspect_err(|_| {
                let mut state = self.shared.state();
                if state.epoch == epoch {
                    state.joining = false;
                }
            })?;
        Ok(())
    }
}
impl Drop for Hub {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.cancel();
    }
}
fn listen(shared: Arc<Shared>, listener: TcpListener, port: u16) {
    let mut discovery = discovery::Discovery::new(&shared.net).ok().flatten();
    let mut announce = Instant::now();
    while !shared.stop.load(Ordering::Acquire) {
        if let Some(udp) = &mut discovery {
            udp.receive(&shared);
        }
        if Instant::now() >= announce {
            if let Some(udp) = &discovery {
                udp.announce(&shared, port);
            }
            announce = Instant::now() + Duration::from_secs(2);
        }
        if let Ok((tcp, SocketAddr::V4(remote))) = listener.accept() {
            let local = tcp
                .local_addr()
                .ok()
                .is_some_and(|a| shared.net.interfaces.iter().any(|i| a.ip() == i.address));
            if local
                && shared.net.permitted(*remote.ip())
                && shared.pending.load(Ordering::Acquire) < 8
            {
                let s = shared.clone();
                s.pending.fetch_add(1, Ordering::AcqRel);
                if thread::Builder::new()
                    .name("DingDong LAN handshake".into())
                    .spawn(move || {
                        let result = accept(&s, tcp, remote);
                        s.pending.fetch_sub(1, Ordering::AcqRel);
                        if let Ok(Some((w, cred, nonce))) = result {
                            let _ = exchange(&s, w, &cred, nonce);
                        }
                    })
                    .is_err()
                {
                    shared.pending.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }
        let now = Instant::now();
        let mut s = shared.state();
        let expired = s.invite.as_ref().is_some_and(|i| i.expiry <= now);
        if expired {
            s.invite = None;
            s.epoch += 1;
        }
        let previous = s.nearby.len();
        s.nearby
            .retain(|_, (_, last)| now.duration_since(*last) < Duration::from_secs(10));
        let changed = expired || previous != s.nearby.len();
        let attempts: Vec<_> = s
            .peers
            .values()
            .filter(|p| {
                !p.paused
                    && !p.credential.host
                    && !s.connected.contains_key(&p.credential.peer.id)
                    && !s.connecting.contains(&p.credential.peer.id)
                    && s.next_retry
                        .get(&p.credential.peer.id)
                        .is_none_or(|t| *t <= now)
            })
            .cloned()
            .collect();
        for p in &attempts {
            s.connecting.insert(p.credential.peer.id.clone());
            s.next_retry
                .insert(p.credential.peer.id.clone(), now + Duration::from_secs(5));
        }
        drop(s);
        if changed {
            shared.post(Event::Changed)
        }
        for p in attempts {
            let s = shared.clone();
            let id = p.credential.peer.id.clone();
            if thread::Builder::new()
                .name("DingDong LAN reconnect".into())
                .spawn(move || {
                    let target = s
                        .state()
                        .nearby
                        .get(&p.credential.peer.id)
                        .map(|(n, _)| n.address);
                    if let Ok(mut w) = s
                        .net
                        .dial(target.unwrap_or(p.address), target.is_some())
                        .and_then(Wire::new)
                    {
                        let me = s.state().local.clone();
                        if let Ok(nonce) = wire::connect_peer(&mut w, &me, &p.credential) {
                            let _ = exchange(&s, w, &p.credential, nonce);
                        }
                    }
                    s.state().connecting.remove(&p.credential.peer.id);
                })
                .is_err()
            {
                shared.state().connecting.remove(&id);
            }
        }
        thread::sleep(Duration::from_millis(80));
    }
}
fn accept(
    s: &Shared,
    tcp: TcpStream,
    remote: SocketAddrV4,
) -> Result<Option<(Wire, Credential, String)>> {
    let me = s.state().local.clone();
    let mut w = Wire::new(tcp)?;
    let request = w.read()?;
    match request["type"].as_str() {
        Some("lookup") if request["protocol"] == wire::DIRECTED => {
            ensure!(
                s.state()
                    .invite
                    .as_ref()
                    .is_some_and(|i| i.expiry > Instant::now() && i.attempts < 5),
                "未开放配对"
            );
            w.write(&json!({"protocol":wire::DIRECTED,"id":me.id,"name":me.name}))?;
        }
        Some("pair") => {
            let (epoch, code) = {
                let mut st = s.state();
                let epoch = st.epoch;
                let invite = st.invite.as_mut().context("未开放配对")?;
                ensure!(
                    invite.expiry > Instant::now() && invite.attempts < 5,
                    "配对码已过期"
                );
                invite.attempts += 1;
                (epoch, invite.code.clone())
            };
            s.post(Event::Changed);
            let (cred, key) = wire::pair_host(&mut w, &me, &request, &code)?;
            {
                let mut st = s.state();
                ensure!(
                    st.epoch == epoch
                        && st
                            .invite
                            .as_ref()
                            .is_some_and(|i| i.expiry > Instant::now()),
                    "配对码已过期"
                );
                st.invite = None;
            }
            let address = SocketAddrV4::new(*remote.ip(), s.net.port);
            s.commit(&cred, address, epoch)?;
            w.prove(
                &key,
                json!({"type":"pair-host","device":me,"room":cred.room,"secret":cred.secret}),
            )?;
        }
        Some("connect") => {
            let id = bounded(&request["id"], 160)?;
            let p = {
                let st = s.state();
                let p = st.peers.get(id).context("未配对的电脑")?;
                let discovered = st
                    .nearby
                    .get(id)
                    .is_some_and(|(n, _)| n.address.ip() == remote.ip());
                ensure!(
                    p.credential.host
                        && !p.paused
                        && request["room"] == p.credential.room
                        && (p.address.ip() == remote.ip() || discovered),
                    "电脑身份或地址已变化"
                );
                p.clone()
            };
            let nonce = wire::accept_peer(&mut w, &me, &p.credential, &request)?;
            return Ok(Some((w, p.credential, nonce)));
        }
        _ => {}
    }
    Ok(None)
}
fn exchange(s: &Shared, mut w: Wire, cred: &Credential, nonce: String) -> Result<()> {
    let id = &cred.peer.id;
    let (ticket, me) = {
        let mut st = s.state();
        ensure!(
            st.peers
                .get(id)
                .is_some_and(|p| !p.paused && p.credential.room == cred.room)
                && !st.connected.contains_key(id),
            "这台电脑已断开"
        );
        st.next += 1;
        let ticket = st.next;
        st.connected.insert(id.clone(), ticket);
        (ticket, st.local.clone())
    };
    let result = (|| -> Result<()> {
        let writer = Writer::new(&w, cred, &me, nonce.clone())?;
        let key = crate::wire::Cipher::new(&cred.secret)?;
        w.0.get_ref().set_read_timeout(None)?;
        let remote = w.0.get_ref().peer_addr()?.ip();
        let verified_local = s.state().nearby.get(id).is_some_and(|(n, _)| {
            remote == *n.address.ip()
                && s.net.interfaces.iter().any(|i| i.contains(*n.address.ip()))
        });
        s.post(Event::Connected {
            id: id.clone(),
            room: cred.room.clone(),
            ticket,
            verified_local,
            writer: Box::new(writer),
        });
        for seq in 0u64.. {
            let frame = w.read()?;
            let frame = key.open(bounded(&frame["data"], crate::wire::MAX_FRAME_BYTES)?)?;
            ensure!(
                frame["nonce"] == nonce
                    && frame["sequence"] == seq
                    && frame["from"] == *id
                    && frame["message"].is_object(),
                "电脑消息认证失败"
            );
            ensure!(
                !s.stop.load(Ordering::Acquire) && s.state().connected.get(id) == Some(&ticket),
                "电脑已断开"
            );
            s.post(Event::Message {
                id: id.clone(),
                ticket,
                body: frame["message"].clone(),
            });
        }
        Ok(())
    })();
    let mut st = s.state();
    if st.connected.get(id) == Some(&ticket) {
        st.connected.remove(id);
    }
    drop(st);
    s.post(Event::Closed {
        id: id.clone(),
        ticket,
    });
    result
}
