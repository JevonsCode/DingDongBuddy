//! Flutter's code-only address rendezvous. The service sees a two-digit slot and proof frames.
#[cfg(test)]
mod tests;
use super::{Shared, Wire, bounded, srp, wire};
use crate::{
    session::{self, Socket},
    wire::Cipher,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddrV4},
    sync::Arc,
    time::{Duration, Instant},
};
use tungstenite::{Error, Message};
use url::Url;

const PURPOSE: &str = "dingdong-address-discovery-v1";
const HANDSHAKE: Duration = Duration::from_secs(10);
const MAX: usize = 4096;
#[derive(Clone)]
pub(super) struct Directory(Url);
impl Directory {
    pub(super) fn new(url: Url, loopback_only: bool) -> Result<Self> {
        let loopback = url.host_str().is_some_and(|v| {
            v == "localhost"
                || v.trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        ensure!(
            url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && (!loopback_only || loopback)
                && (matches!(url.scheme(), "https" | "wss")
                    || loopback && matches!(url.scheme(), "http" | "ws")),
            "在线查找地址需要 TLS 或本机回环"
        );
        Ok(Self(url))
    }
    fn connect(&self, code: &str, side: &str) -> Result<Socket> {
        ensure!(srp::valid_code(code), "请输入六位数字配对码");
        let mut url = self.0.clone();
        let scheme = if matches!(url.scheme(), "https" | "wss") {
            "wss"
        } else {
            "ws"
        };
        url.set_scheme(scheme)
            .map_err(|_| anyhow::anyhow!("在线查找地址无效"))?;
        let path = format!(
            "{}/v1/discovery/{}",
            url.path().trim_end_matches('/'),
            slot(code)
        );
        url.set_path(&path);
        url.set_query(Some(&format!("side={side}")));
        url.set_fragment(None);
        session::connect(&url, MAX)
    }
}
fn slot(code: &str) -> String {
    format!("invite-{}", &code[..2])
}
fn write(socket: &mut Socket, frame: &Value) -> Result<()> {
    let raw = serde_json::to_string(frame)?;
    ensure!(raw.len() <= MAX, "在线查找消息过长");
    socket.send(Message::Text(raw.into()))?;
    Ok(())
}
fn read(socket: &mut Socket) -> Result<Option<Value>> {
    match socket.read() {
        Ok(Message::Text(raw)) => {
            ensure!(raw.len() <= MAX, "在线查找消息过长");
            Ok(Some(serde_json::from_str(&raw)?))
        }
        Ok(Message::Ping(_)) => {
            socket.flush()?;
            Ok(None)
        }
        Ok(Message::Pong(_)) => Ok(None),
        Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            Ok(None)
        }
        _ => bail!("在线查找连接已结束"),
    }
}
struct Proof {
    cipher: Cipher,
    transcript: String,
}
impl Proof {
    fn new(cipher: Cipher, code: &str, salt: &str, a: &str, b: &str) -> Self {
        // Both Flutter endpoints serialize public integers as canonical lower-case hexadecimal.
        let normalize = |key: &str| key.trim_start_matches('0').to_ascii_lowercase();
        Self {
            cipher,
            transcript: format!("{}/{}/{}/{}", slot(code), salt, normalize(a), normalize(b)),
        }
    }
    fn seal(&self, kind: &str, mut fields: Value) -> Result<Value> {
        fields["purpose"] = json!(format!("{PURPOSE}/{kind}"));
        fields["transcript"] = json!(self.transcript);
        Ok(json!({"type":kind,"box":self.cipher.seal(&fields)?}))
    }
    fn open(&self, kind: &str, frame: &Value) -> Option<Value> {
        let boxed = frame["box"].as_str()?;
        let body = self.cipher.open(boxed).ok()?;
        (body["purpose"] == format!("{PURPOSE}/{kind}") && body["transcript"] == self.transcript)
            .then_some(body)
    }
}
pub(super) fn show(s: &Shared, epoch: u64, code: &str, online: bool) {
    let mut st = s.state();
    if st.epoch == epoch
        && let Some(inv) = st.invite.as_mut().filter(|v| v.code == code)
    {
        inv.visible = true;
        inv.online = online;
        drop(st);
        s.post(super::Event::Changed);
    }
}
fn current(s: &Shared, epoch: u64, code: &str) -> bool {
    let st = s.state();
    !s.stop.load(std::sync::atomic::Ordering::Acquire)
        && st.epoch == epoch
        && st.invite.as_ref().is_some_and(|v| v.code == code)
}
pub(super) fn reserve(s: Arc<Shared>, epoch: u64, mut code: String, directory: Directory) {
    for _ in 0..8 {
        if !current(&s, epoch, &code) {
            return;
        }
        match directory.connect(&code, "host") {
            Ok(mut ws) => {
                let _ = host(&s, epoch, &code, &mut ws);
                show(&s, epoch, &code, false);
                return;
            }
            Err(e)
                if e.downcast_ref::<Error>()
                    .is_some_and(|e| matches!(e,Error::Http(r) if r.status().as_u16()==409)) =>
            {
                let Ok(next) = srp::code() else { break };
                let mut st = s.state();
                if st.epoch != epoch {
                    return;
                }
                let Some(inv) = st.invite.as_mut().filter(|inv| inv.code == code) else {
                    return;
                };
                code = next;
                inv.code = code.clone();
            }
            Err(_) => break,
        }
    }
    show(&s, epoch, &code, false);
}
fn host(s: &Shared, epoch: u64, code: &str, ws: &mut Socket) -> Result<()> {
    let deadline = Instant::now() + HANDSHAKE;
    let mut ready = false;
    let mut challenge = None;
    let mut charged: Option<Instant> = None;
    let mut ping = Instant::now();
    loop {
        if !current(s, epoch, code) {
            if ready {
                let _ = write(ws, &json!({"type":"release"}));
            }
            let _ = ws.close(None);
            return Ok(());
        }
        let now = Instant::now();
        if charged.is_some_and(|at| at <= now) {
            charged = None;
            challenge = None
        }
        {
            let st = s.state();
            let Some(inv) = &st.invite else { continue };
            ensure!(
                inv.expiry > now && (inv.attempts < 5 || charged.is_some()),
                "配对码已过期"
            );
        }
        ensure!(ready || now < deadline, "在线查找超时");
        if ping.elapsed() >= Duration::from_secs(30) {
            ws.send(Message::Ping(Vec::new().into()))?;
            ping = now;
        }
        let Some(f) = read(ws)? else { continue };
        match f["type"].as_str() {
            Some("relay") if f["event"] == "ready" => {
                ready = true;
                show(s, epoch, code, true);
            }
            Some("relay") => {
                challenge = None;
                charged = None;
                if ready && f["event"] == "peer_joined" {
                    let mut st = s.state();
                    if st.epoch != epoch {
                        continue;
                    }
                    let Some(inv) = st
                        .invite
                        .as_mut()
                        .filter(|i| i.code == code && i.attempts < 5)
                    else {
                        continue;
                    };
                    inv.attempts += 1;
                    charged = Some(Instant::now() + HANDSHAKE);
                }
            }
            Some("hello") if charged.is_some() && challenge.is_none() => {
                let a = f["a"].as_str().unwrap_or("");
                match srp::server(a, &format!("{PURPOSE}:{code}")) {
                    Ok((salt, b, cipher)) => {
                        challenge = Some(Proof::new(cipher, code, &salt, a, &b));
                        write(ws, &json!({"type":"challenge","b":b,"salt":salt}))?;
                    }
                    Err(_) => charged = None,
                }
            }
            Some("proof") if charged.take().is_some() => {
                let Some(proof) = challenge.take() else {
                    continue;
                };
                if proof.open("proof", &f).is_none() {
                    continue;
                }
                let host = {
                    let mut st = s.state();
                    if st.epoch != epoch {
                        continue;
                    }
                    let Some(inv) = st.invite.as_mut().filter(|v| v.code == code) else {
                        continue;
                    };
                    inv.attempts = inv.attempts.saturating_sub(1);
                    st.local.id.clone()
                };
                let addresses: Vec<_> = s
                    .net
                    .interfaces
                    .iter()
                    .map(|i| i.address)
                    .filter(|ip| eligible(s, *ip))
                    .take(8)
                    .collect();
                write(
                    ws,
                    &proof.seal("offer", json!({"hostId":host,"addresses":addresses}))?,
                )?;
            }
            _ => {}
        }
    }
}
fn eligible(s: &Shared, ip: Ipv4Addr) -> bool {
    (ip.is_private() || s.net.is_loopback() && ip.is_loopback())
        && s.net.permitted(ip)
        && !ip.is_link_local()
}
fn running(s: &Shared, epoch: u64) -> Result<()> {
    ensure!(
        !s.stop.load(std::sync::atomic::Ordering::Acquire) && s.state().epoch == epoch,
        "配对已取消"
    );
    Ok(())
}
fn offered(s: &Shared, epoch: u64, code: &str, d: &Directory) -> Result<(String, Vec<Ipv4Addr>)> {
    let deadline = Instant::now() + HANDSHAKE;
    let mut ws = d.connect(code, "peer")?;
    let mut client = None;
    let mut proof = None;
    let mut sent_hello = false;
    while Instant::now() < deadline {
        running(s, epoch)?;
        let Some(f) = read(&mut ws)? else { continue };
        match f["type"].as_str() {
            Some("relay") if f["event"] == "host_left" => bail!("对方已退出配对"),
            Some("relay") if f["event"] == "host_joined" && !sent_hello => {
                let keys = srp::Client::new()?;
                write(&mut ws, &json!({"type":"hello","a":keys.public()}))?;
                client = Some(keys);
                sent_hello = true;
            }
            Some("challenge") if client.is_some() && proof.is_none() => {
                let salt = f["salt"]
                    .as_str()
                    .filter(|x| {
                        x.len() == 22
                            && x.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    })
                    .context("配对挑战无效")?;
                let b = f["b"].as_str().context("配对挑战无效")?;
                let keys = client.take().unwrap();
                let a = keys.public();
                let cipher = keys.finish(b, salt, &format!("{PURPOSE}:{code}"))?;
                let exchange = Proof::new(cipher, code, salt, &a, b);
                write(&mut ws, &exchange.seal("proof", json!({}))?)?;
                proof = Some(exchange);
            }
            Some("offer") if proof.is_some() => {
                let body = proof
                    .as_ref()
                    .and_then(|p| p.open("offer", &f))
                    .context("地址证明无效")?;
                let id = bounded(&body["hostId"], 160)?.to_owned();
                let mut addresses = Vec::new();
                if let Some(list) = body["addresses"].as_array() {
                    for text in list.iter().filter_map(Value::as_str) {
                        if let Ok(ip) = text.parse::<Ipv4Addr>()
                            && ip.to_string() == text
                            && eligible(s, ip)
                            && !addresses.contains(&ip)
                        {
                            addresses.push(ip);
                            if addresses.len() == 8 {
                                break;
                            }
                        }
                    }
                }
                let _ = ws.close(None);
                return Ok((id, addresses));
            }
            _ => {}
        }
    }
    bail!("在线查找超时")
}
pub(super) fn route(s: &Shared, epoch: u64, code: &str) -> Result<(Wire, String, SocketAddrV4)> {
    let directory = s
        .directory
        .as_ref()
        .context("在线查找不可用，可输入对方局域网 IP")?;
    let (id, addresses) = offered(s, epoch, code, directory)?;
    ensure!(id != s.state().local.id, "不能与本机配对");
    let deadline = Instant::now() + Duration::from_secs(20);
    for ip in addresses {
        if s.net.interfaces.iter().any(|i| i.address == ip) {
            continue;
        }
        let target = SocketAddrV4::new(ip, s.net.port);
        for source in s.net.routed_sources() {
            running(s, epoch)?;
            ensure!(Instant::now() < deadline, "未找到可用的直连路径");
            let open = || Wire::new(s.net.dial_from(source, target, false)?);
            let probe = (|| -> Result<Value> {
                let mut w = open()?;
                w.write(&json!({"type":"lookup","protocol":wire::DIRECTED}))?;
                w.read()
            })();
            if probe.is_ok_and(|v| v["protocol"] == wire::DIRECTED && v["id"] == id)
                && let Ok(w) = open()
            {
                return Ok((w, id, target));
            }
        }
    }
    bail!("未能直连在线查找到的电脑")
}
