use crate::wire::{Cipher, MAX_FRAME_BYTES, Pairing, replaced};
use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::{
    io::ErrorKind,
    net::{IpAddr, TcpStream, ToSocketAddrs},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig, stream::MaybeTlsStream};
mod routes;
pub use routes::Preference;
use routes::Routes;
pub(crate) type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

pub enum Event {
    Online,
    Presence(bool),
    Direct { open: bool, verified: bool },
    Received(Value),
    DirectReceived { body: Value, verified: bool },
    Sent(u64),
    Failed(u64),
    Disconnected,
    Replaced,
}
pub struct Session {
    stop: Arc<AtomicBool>,
    tx: mpsc::SyncSender<(u64, Value)>,
}
impl Session {
    pub fn start(pair: Pairing, post: impl Fn(Event) + Send + 'static) -> Result<Self> {
        Self::with_routes(pair, Preference::ServiceRelay, Vec::new(), post)
    }
    pub fn with_routes(
        pair: Pairing,
        preference: Preference,
        hosts: Vec<IpAddr>,
        post: impl Fn(Event) + Send + 'static,
    ) -> Result<Self> {
        let endpoint = pair.socket_url(true)?;
        let cipher = pair.cipher()?;
        let stop = Arc::new(AtomicBool::new(false));
        let active = stop.clone();
        let (tx, rx) = mpsc::sync_channel(16);
        thread::Builder::new()
            .name("DingDong phone relay".into())
            .spawn(move || {
                let mut routes = Routes::new(preference, &hosts);
                let mut retry_delay = Duration::from_secs(1);
                let mut next = Instant::now();
                let mut connecting = None;
                let mut offline = false;
                let mut starting = true;
                while !active.load(Ordering::Acquire) {
                    if connecting.is_none() && Instant::now() >= next {
                        let (send, receive) = mpsc::sync_channel(1);
                        let url = endpoint.clone();
                        match thread::Builder::new()
                            .name("DingDong signalling connect".into())
                            .spawn(move || {
                                let _ = send.send(connect(&url, MAX_FRAME_BYTES));
                            }) {
                            Ok(_) => connecting = Some(receive),
                            Err(_) => next = Instant::now() + retry_delay,
                        }
                    }
                    if let Some(attempt) = &connecting {
                        match attempt.try_recv() {
                            Ok(Ok(mut socket)) => {
                                connecting = None;
                                retry_delay = Duration::from_secs(1);
                                offline = false;
                                post(Event::Online);
                                if exchange(&mut socket, &cipher, &active, &rx, &post, &mut routes)
                                {
                                    post(Event::Replaced);
                                    return;
                                }
                                next = Instant::now() + retry_delay;
                            }
                            Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                                connecting = None;
                                next = Instant::now() + retry_delay;
                                retry_delay = (retry_delay * 2).min(Duration::from_secs(30));
                            }
                            Err(TryRecvError::Empty) => {}
                        }
                    }
                    if active.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = routes.notices(None, &cipher, &post);
                    // An unfinished first handshake doesn't mean we lost a connection.
                    // Once started, a dropped direct route still matters during retries.
                    if connecting.is_none() {
                        starting = false;
                    }
                    if !starting && !routes.connected() && !offline {
                        offline = true;
                        post(Event::Disconnected);
                    }
                    // A live DTLS/SCTP channel keeps working during a signalling outage.
                    let tick = Duration::from_millis(if routes.connected() { 12 } else { 50 });
                    match rx.recv_timeout(tick) {
                        Ok((id, body)) => {
                            let _ = routes.send(None, &cipher, id, body, &post);
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            })?;
        Ok(Self { stop, tx })
    }
    pub fn send(&self, id: u64, body: Value) -> Result<()> {
        self.tx
            .try_send((id, body))
            .map_err(|_| anyhow!("设备连接繁忙或已断开"))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub(crate) fn connect(url: &url::Url, maximum: usize) -> Result<Socket> {
    let host = url
        .host_str()
        .context("中继地址无效")?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().context("中继端口无效")?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let tcp = (host, port)
        .to_socket_addrs()?
        .take(6)
        .find_map(|address| {
            let left = deadline.checked_duration_since(Instant::now())?;
            TcpStream::connect_timeout(&address, left.min(Duration::from_secs(3))).ok()
        })
        .context("中继连接失败")?;
    tcp.set_read_timeout(Some(Duration::from_secs(6)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(6)))?;
    tcp.set_nodelay(true)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(maximum))
        .max_frame_size(Some(maximum))
        .read_buffer_size(16 * 1024)
        .write_buffer_size(0);
    let (socket, _) = tungstenite::client_tls_with_config(url.as_str(), tcp, Some(config), None)
        .context("中继握手失败")?;
    read_timeout(&socket, Duration::from_millis(250))?;
    Ok(socket)
}
fn read_timeout(socket: &Socket, time: Duration) -> Result<()> {
    let tcp = match socket.get_ref() {
        MaybeTlsStream::Plain(tcp) => tcp,
        MaybeTlsStream::Rustls(tls) => &tls.sock,
        _ => return Err(anyhow!("不支持此中继传输")),
    };
    tcp.set_read_timeout(Some(time))?;
    Ok(())
}

fn exchange(
    s: &mut Socket,
    cipher: &Cipher,
    stop: &AtomicBool,
    rx: &mpsc::Receiver<(u64, Value)>,
    post: &impl Fn(Event),
    routes: &mut Routes<'_>,
) -> bool {
    let mut last_ping = Instant::now();
    let mut last_read = Instant::now();
    let mut fast = false;
    while !stop.load(Ordering::Acquire) {
        if routes.notices(Some(s), cipher, post).is_err() {
            return false;
        }
        let mut wrote = false;
        // Bound each turn so pending peer input and control frames are serviced even with many sends.
        for _ in 0..16 {
            match rx.try_recv() {
                Ok((id, body)) => {
                    wrote = true;
                    if routes.send(Some(s), cipher, id, body, post).is_err() {
                        return false;
                    }
                }
                Err(TryRecvError::Disconnected) => return false,
                Err(TryRecvError::Empty) => break,
            }
        }
        // The controller issues its next payload after Sent. Give that reply
        // one short read turn instead of sleeping 250 ms per history entry.
        // Return to the idle timeout immediately when the burst ends.
        let short_read = wrote || routes.negotiating();
        if fast != short_read {
            fast = short_read;
            if read_timeout(s, Duration::from_millis(if fast { 16 } else { 250 })).is_err() {
                return false;
            }
        }
        if last_ping.elapsed() >= Duration::from_secs(20) {
            if s.send(Message::Ping(Default::default())).is_err() {
                return false;
            }
            last_ping = Instant::now();
        }
        if last_read.elapsed() > Duration::from_secs(65) {
            return false;
        }
        let frame = match s.read() {
            Ok(frame) => {
                last_read = Instant::now();
                frame
            }
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue;
            }
            Err(_) => return false,
        };
        match frame {
            Message::Text(raw) => {
                let _ = routes.receive(cipher, raw.as_str(), post);
            }
            Message::Close(Some(frame)) => {
                return replaced(u16::from(frame.code), frame.reason.as_str());
            }
            Message::Close(None) => return false,
            Message::Ping(_) if s.flush().is_err() => return false,
            _ => {}
        }
    }
    let _ = s.close(None);
    false
}
