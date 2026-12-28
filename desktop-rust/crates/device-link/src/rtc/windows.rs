use super::{Command, LIMIT, Notice};
#[cfg(test)]
mod tests;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::ErrorKind,
    net::{IpAddr, SocketAddr, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use str0m::{
    Candidate, CandidateKind, Event, IceConnectionState, Input, Output, Rtc,
    change::{SdpAnswer, SdpPendingOffer},
    channel::ChannelId,
    net::{Protocol, Receive},
};
const LABEL: &str = "dingdong-v1";
fn post(tx: &SyncSender<Notice>, notice: Notice) -> Result<()> {
    tx.try_send(notice)
        .map_err(|_| anyhow::anyhow!("设备会话已关闭或繁忙"))
}
fn private(ip: IpAddr, is_test: bool) -> bool {
    if is_test {
        return ip.is_loopback();
    }
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => v.is_unique_local() || v.is_unicast_link_local(),
    }
}
pub(super) struct Peer {
    rtc: Rtc,
    sockets: HashMap<SocketAddr, UdpSocket>,
    test: bool,
    channel: ChannelId,
    pending: Option<SdpPendingOffer>,
    hosts: HashSet<SocketAddr>,
    open: bool,
    verified: bool,
    selected: Option<(SocketAddr, SocketAddr)>,
    // Once a LAN-only envelope is queued SCTP may retransmit later. Prevent migration of this
    // association to an unverified path, including packets already buffered in DTLS/SCTP.
    strict: bool,
}
impl Peer {
    pub(super) fn open(addresses: &[IpAddr], tx: &SyncSender<Notice>) -> Result<Self> {
        let test = addresses.iter().all(IpAddr::is_loopback);
        let mut rtc = Rtc::builder()
            .set_stats_interval(Some(Duration::from_millis(500)))
            .set_sctp_max_message_size(LIMIT as u32)
            .build(Instant::now());
        let mut sockets = HashMap::new();
        for &ip in addresses.iter().filter(|ip| private(**ip, test)).take(16) {
            let Ok(socket) = UdpSocket::bind((ip, 0)) else {
                continue;
            };
            let local = socket.local_addr()?;
            socket.set_nonblocking(true)?;
            if let Ok(candidate) = Candidate::host(local, Protocol::Udp) {
                rtc.add_local_candidate(candidate);
                // No remote endpoint is known before the offer.
                while !matches!(rtc.poll_output()?, Output::Timeout(_)) {}

                sockets.insert(local, socket);
            }
        }
        ensure!(!sockets.is_empty(), "没有可用的局域网 UDP 接口");
        let mut changes = rtc.sdp_api();
        let channel = changes.add_channel(LABEL.into());
        let (offer, pending) = changes.apply().context("无法准备 WebRTC 会话")?;
        post(
            tx,
            Notice::Signal(json!({"type":"offer","sdpType":"offer","sdp":offer.to_sdp_string()})),
        )?;
        Ok(Self {
            rtc,
            sockets,
            test,
            channel,
            pending: Some(pending),
            hosts: HashSet::new(),
            open: false,
            verified: false,
            selected: None,
            strict: false,
        })
    }
    fn register(&mut self, line: &str, tx: &SyncSender<Notice>) -> Result<()> {
        if self.hosts.len() >= 64 {
            return Ok(());
        }
        if let Ok(c) = Candidate::from_sdp_string(line)
            && c.kind() == CandidateKind::Host
            && c.proto() == Protocol::Udp
            && private(c.addr().ip(), self.test)
        {
            self.hosts.insert(c.addr());
            self.rtc.add_remote_candidate(c);
            self.drain(tx)?;
        }
        Ok(())
    }
    fn signal(&mut self, v: Value, tx: &SyncSender<Notice>) -> Result<()> {
        match v["type"].as_str() {
            Some("answer") if self.pending.is_some() => {
                let raw = v["sdp"]
                    .as_str()
                    .filter(|s| s.len() <= 64 * 1024)
                    .context("SDP 过长或缺失")?;
                let mut session = String::new();
                let mut candidates = Vec::new();
                for line in raw.lines() {
                    let line = line.trim_end_matches('\r');
                    // Apply remote candidates separately so a peer cannot turn its SDP into a
                    // request to send UDP to an unrelated address or another local process.
                    if let Some(c) = line.strip_prefix("a=candidate:") {
                        if candidates.len() < 64 {
                            candidates.push(format!("candidate:{c}"));
                        }
                    } else {
                        session.push_str(line);
                        session.push_str("\r\n");
                    }
                }
                let answer = SdpAnswer::from_sdp_string(&session)?;
                let pending = self.pending.take().context("会话已更新")?;
                self.rtc.sdp_api().accept_answer(pending, answer)?;
                self.drain(tx)?;
                for candidate in candidates {
                    self.register(&candidate, tx)?;
                }
            }
            Some("candidate") => {
                if let Some(line) = v["candidate"].as_str().filter(|s| s.len() <= 2048) {
                    self.register(line, tx)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn route(&mut self, open: bool, verified: bool, tx: &SyncSender<Notice>) -> Result<()> {
        if (self.open, self.verified) != (open, verified) {
            self.open = open;
            self.verified = verified;
            post(tx, Notice::Route { open, verified })?;
        }
        Ok(())
    }
    fn event(&mut self, evt: Event, tx: &SyncSender<Notice>) -> Result<()> {
        match evt {
            Event::ChannelOpen(id, label) if id == self.channel && label == LABEL => {
                let verified = self
                    .selected
                    .is_some_and(|(a, b)| self.sockets.contains_key(&a) && self.hosts.contains(&b));
                self.route(true, verified, tx)?;
            }
            Event::ChannelData(d) if d.id == self.channel && !d.binary && d.data.len() <= LIMIT => {
                if let Ok(text) = String::from_utf8(d.data) {
                    post(tx, Notice::Envelope(text))?;
                }
            }
            Event::ChannelClose(id) if id == self.channel => bail!("局域网数据通道已关闭"),
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                bail!("局域网连接已断开")
            }
            Event::PeerStats(stats) => {
                self.selected = stats
                    .selected_candidate_pair
                    .filter(|v| v.protocol == Protocol::Udp)
                    .map(|pair| (pair.local.addr, pair.remote.addr));
                let verified = self
                    .selected
                    .is_some_and(|(a, b)| self.sockets.contains_key(&a) && self.hosts.contains(&b));
                if self.open {
                    self.route(true, verified, tx)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn drain(&mut self, tx: &SyncSender<Notice>) -> Result<Instant> {
        loop {
            match self.rtc.poll_output()? {
                Output::Event(e) => self.event(e, tx)?,
                Output::Transmit(v) => {
                    if !private(v.destination.ip(), self.test) {
                        continue;
                    }
                    if self.strict && !self.hosts.contains(&v.destination) {
                        continue;
                    }
                    if let Some(sock) = self.sockets.get(&v.source) {
                        match sock.send_to(&v.contents, v.destination) {
                            Ok(_) => {}
                            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
                Output::Timeout(deadline) => return Ok(deadline),
            }
        }
    }
    pub(super) fn run(
        &mut self,
        stop: &AtomicBool,
        rx: &Receiver<Command>,
        tx: &SyncSender<Notice>,
    ) -> Result<()> {
        let mut packet = vec![0u8; 65536];
        let addresses: Vec<_> = self.sockets.keys().copied().collect();
        let start = Instant::now();
        while !stop.load(Ordering::Acquire) && self.rtc.is_alive() {
            if !self.open && start.elapsed() > Duration::from_secs(22) {
                break;
            }
            for _ in 0..32 {
                match rx.try_recv() {
                    Ok(Command::Signal(body)) => self.signal(body, tx)?,
                    Ok(Command::Write(id, text, lan_only)) => {
                        let allowed = self.open && (!lan_only || self.verified);
                        let ok = allowed
                            && self.rtc.channel(self.channel).is_some_and(|mut c| {
                                c.write(false, text.as_bytes()).unwrap_or(false)
                            });
                        self.strict |= ok && lan_only;
                        self.drain(tx)?;
                        post(tx, Notice::Written(id, ok))?;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
            }
            let mut received = false;
            for local in &addresses {
                for _ in 0..32 {
                    match self.sockets[local].recv_from(&mut packet) {
                        Ok((n, source)) if private(source.ip(), self.test) => {
                            if let Ok(data) =
                                Receive::new(Protocol::Udp, source, *local, &packet[..n])
                            {
                                self.rtc
                                    .handle_input(Input::Receive(Instant::now(), data))?;
                                // str0m must drain each DTLS/ICE mutation before the next datagram.
                                self.drain(tx)?;
                                received = true;
                            }
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => return Err(e.into()),
                    }
                }
            }
            let deadline = self.drain(tx)?;
            let wait = deadline.saturating_duration_since(Instant::now());
            if !received && !wait.is_zero() {
                thread::sleep(wait.min(Duration::from_millis(if self.open { 12 } else { 5 })));
            }
            if Instant::now() >= deadline {
                self.rtc.handle_input(Input::Timeout(Instant::now()))?;
                self.drain(tx)?;
            }
        }
        Ok(())
    }
}
