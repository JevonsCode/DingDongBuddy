use super::{Nearby, Network, Shared, network::GROUP};
use anyhow::Result;
use serde_json::{Value, json};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    time::Instant,
};
pub(super) struct Discovery {
    listener: UdpSocket,
    senders: Vec<UdpSocket>,
}
impl Discovery {
    pub(super) fn new(net: &Network) -> Result<Option<Self>> {
        if net.is_loopback() {
            return Ok(None);
        }
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        socket.set_reuse_address(true)?;
        socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, net.port).into())?;
        let listener: UdpSocket = socket.into();
        listener.set_nonblocking(true)?;
        let mut senders = Vec::new();
        for i in &net.interfaces {
            let _ = listener.join_multicast_v4(&GROUP, &i.address);
            let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            socket.bind(&SocketAddrV4::new(i.address, 0).into())?;
            socket.set_multicast_if_v4(&i.address)?;
            socket.set_multicast_ttl_v4(1)?;
            socket.set_ttl_v4(1)?;
            socket.set_nonblocking(true)?;
            senders.push(socket.into());
        }
        Ok(Some(Self { listener, senders }))
    }
    pub(super) fn announce(&self, shared: &Shared, port: u16) {
        let s = shared.state();
        let body=json!({"protocol":"dingdong-lan-v1","id":s.local.id,"name":s.local.name,"port":port,"pairing":s.invite.as_ref().is_some_and(|i|i.expiry>Instant::now()&&i.attempts<5)}).to_string();
        for sock in &self.senders {
            let _ = sock.send_to(body.as_bytes(), (GROUP, shared.net.port));
            for peer in s.peers.values().filter(|p| {
                !p.paused
                    && shared
                        .net
                        .interfaces
                        .iter()
                        .any(|i| i.contains(*p.address.ip()))
            }) {
                let _ = sock.send_to(body.as_bytes(), (*peer.address.ip(), shared.net.port));
            }
        }
    }
    pub(super) fn receive(&self, shared: &Shared) {
        let mut buf = [0u8; 2048];
        for sock in std::iter::once(&self.listener).chain(self.senders.iter()) {
            for _ in 0..16 {
                let Ok((len, SocketAddr::V4(remote))) = sock.recv_from(&mut buf) else {
                    break;
                };
                if len == buf.len()
                    || !shared
                        .net
                        .interfaces
                        .iter()
                        .any(|i| i.contains(*remote.ip()))
                    || shared
                        .net
                        .interfaces
                        .iter()
                        .any(|i| i.address == *remote.ip())
                {
                    continue;
                }
                let Ok(v) = serde_json::from_slice::<Value>(&buf[..len]) else {
                    continue;
                };
                if v["protocol"] != "dingdong-lan-v1" {
                    continue;
                }
                let (Ok(id), Ok(name), Some(port)) = (
                    super::bounded(&v["id"], 160),
                    super::bounded(&v["name"], 160),
                    v["port"]
                        .as_u64()
                        .and_then(|n| u16::try_from(n).ok())
                        .filter(|p| *p > 0),
                ) else {
                    continue;
                };
                let mut st = shared.state();
                if id == st.local.id || (!st.nearby.contains_key(id) && st.nearby.len() >= 64) {
                    continue;
                }
                let next = Nearby {
                    id: id.into(),
                    name: name.into(),
                    address: SocketAddrV4::new(*remote.ip(), port),
                    pairing: v["pairing"] == true,
                };
                let changed = st.nearby.get(id).is_none_or(|v| v.0 != next);
                st.nearby.insert(id.into(), (next, Instant::now()));
                drop(st);
                if changed {
                    shared.post(super::Event::Changed)
                }
            }
        }
    }
}
