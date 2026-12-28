use anyhow::{Result, ensure};
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::time::Duration;

pub const DIRECT_PORT: u16 = 45893;
pub(super) const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 68, 68);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Interface {
    pub address: Ipv4Addr,
    pub prefix: u8,
}
impl Interface {
    pub(super) fn contains(self, remote: Ipv4Addr) -> bool {
        self.prefix > 0
            && self.prefix <= 32
            && (u32::from(self.address) ^ u32::from(remote)) >> (32 - self.prefix) == 0
    }
}
#[derive(Clone)]
pub struct Network {
    pub interfaces: Vec<Interface>,
    pub port: u16,
    loopback: bool,
}
impl Network {
    pub fn system() -> Result<Self> {
        Ok(Self {
            interfaces: interfaces()?,
            port: DIRECT_PORT,
            loopback: false,
        })
    }
    /// Use only an explicitly configured loopback listener and do not open multicast sockets.
    pub fn loopback(address: Ipv4Addr, port: u16) -> Result<Self> {
        ensure!(address.is_loopback(), "测试监听仅限回环地址");
        Ok(Self {
            interfaces: vec![Interface { address, prefix: 8 }],
            port,
            loopback: true,
        })
    }
    pub fn permitted(&self, remote: Ipv4Addr) -> bool {
        if self.loopback {
            remote.is_loopback()
        } else {
            remote.is_private() || remote.is_link_local()
        }
    }
    pub fn endpoint(&self, input: &str) -> Result<SocketAddrV4> {
        let value = input.trim();
        let addr = if self.loopback {
            value.parse::<SocketAddrV4>().or_else(|_| {
                value
                    .parse::<Ipv4Addr>()
                    .map(|ip| SocketAddrV4::new(ip, self.port))
            })?
        } else {
            SocketAddrV4::new(value.parse::<Ipv4Addr>()?, self.port)
        };
        ensure!(
            self.permitted(*addr.ip()) && addr.port() != 0,
            "请填写对方电脑的局域网 IPv4 地址"
        );
        Ok(addr)
    }
    pub(super) fn dial(&self, target: SocketAddrV4, local: bool) -> Result<TcpStream> {
        ensure!(self.permitted(*target.ip()), "地址不属于局域网");
        if !local
            && !self.loopback
            && let Ok(socket) = self.dial_from(Ipv4Addr::UNSPECIFIED, target, false)
        {
            return Ok(socket);
        }
        for iface in self
            .interfaces
            .iter()
            .filter(|i| !local || i.contains(*target.ip()))
        {
            if let Ok(socket) = self.dial_from(iface.address, target, local) {
                return Ok(socket);
            }
        }
        anyhow::bail!("未能通过本机网络接口连接这台电脑")
    }
    pub(super) fn dial_from(
        &self,
        source: Ipv4Addr,
        target: SocketAddrV4,
        local: bool,
    ) -> Result<TcpStream> {
        ensure!(self.permitted(*target.ip()), "地址不属于局域网");
        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        if local {
            socket.set_ttl_v4(1)?
        }
        socket.bind(&SocketAddrV4::new(source, 0).into())?;
        socket.connect_timeout(&target.into(), Duration::from_secs(3))?;
        Ok(socket.into())
    }
    pub(super) fn routed_sources(&self) -> impl Iterator<Item = Ipv4Addr> + '_ {
        (!self.loopback)
            .then_some(Ipv4Addr::UNSPECIFIED)
            .into_iter()
            .chain(self.interfaces.iter().map(|iface| iface.address))
    }
    pub(super) fn is_loopback(&self) -> bool {
        self.loopback
    }
}
#[cfg(windows)]
fn interfaces() -> Result<Vec<Interface>> {
    use windows_sys::Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA},
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
        Networking::WinSock::{AF_INET, SOCKADDR_IN},
    };
    let mut n = 16_384u32;
    let flags = GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    loop {
        ensure!(n <= 4 * 1024 * 1024, "网络接口列表过大");
        // The Windows API writes aligned structures and pointers into caller-owned storage.
        let mut storage = vec![0u64; (n as usize).div_ceil(8)];
        let first = storage.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let result =
            unsafe { GetAdaptersAddresses(AF_INET.into(), flags, std::ptr::null(), first, &mut n) };
        if result == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if result == ERROR_NO_DATA {
            return Ok(Vec::new());
        }
        if result != 0 {
            return Err(std::io::Error::from_raw_os_error(result as i32).into());
        }
        let mut out = Vec::new();
        let mut current = first;
        while let Some(a) = unsafe { current.as_ref() } {
            current = a.Next;
            let mut row = MIB_IF_ROW2 {
                InterfaceLuid: a.Luid,
                ..Default::default()
            };
            if a.OperStatus != IfOperStatusUp
                || unsafe { GetIfEntry2(&mut row) } != 0
                || row.InterfaceAndOperStatusFlags._bitfield & 1 == 0
            {
                continue;
            }
            let mut unicast = a.FirstUnicastAddress;
            while let Some(u) = unsafe { unicast.as_ref() } {
                unicast = u.Next;
                if u.Address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32 {
                    continue;
                }
                let Some(ip) = (unsafe { u.Address.lpSockaddr.cast::<SOCKADDR_IN>().as_ref() })
                else {
                    continue;
                };
                if ip.sin_family != AF_INET || !(1..=32).contains(&u.OnLinkPrefixLength) {
                    continue;
                }
                let address = Ipv4Addr::from(unsafe { ip.sin_addr.S_un.S_addr }.to_ne_bytes());
                if address.is_private() || address.is_link_local() {
                    let iface = Interface {
                        address,
                        prefix: u.OnLinkPrefixLength,
                    };
                    if !out.contains(&iface) {
                        out.push(iface);
                    }
                }
            }
        }
        return Ok(out);
    }
}
#[cfg(any(test, target_os = "macos"))]
fn mac_interface(name: &str, up: bool, address: Ipv4Addr, mask: Ipv4Addr) -> Option<Interface> {
    // Physical Wi-Fi / Ethernet ports on macOS are enN. Exclude tunnels,
    // peer-to-peer interfaces (awdl, llw), bridges and virtual adapters.
    let index = name.strip_prefix("en")?;
    let mask = u32::from(mask);
    let prefix = mask.leading_ones() as u8;
    if !up
        || index.is_empty()
        || !index.bytes().all(|c| c.is_ascii_digit())
        || prefix == 0
        || mask.count_ones() != u32::from(prefix)
        || !(address.is_private() || address.is_link_local())
    {
        return None;
    }
    Some(Interface { address, prefix })
}
#[cfg(target_os = "macos")]
fn interfaces() -> Result<Vec<Interface>> {
    let mut out = Vec::new();
    for port in if_addrs::get_if_addrs()? {
        if let if_addrs::IfAddr::V4(ip) = &port.addr
            && let Some(iface) = mac_interface(&port.name, port.is_oper_up(), ip.ip, ip.netmask)
            && !out.contains(&iface)
        {
            out.push(iface);
        }
    }
    Ok(out)
}
#[test]
fn mac_interface_selects_lan_ports() {
    let ip = Ipv4Addr::new(192, 168, 0, 2);
    let mask = Ipv4Addr::new(255, 255, 255, 0);
    let iface = mac_interface("en10", true, ip, mask).unwrap();
    assert!(iface.contains(Ipv4Addr::new(192, 168, 0, 3)));
    assert!(!iface.contains(Ipv4Addr::new(192, 168, 1, 3)));
    for name in ["awdl0", "utun2", "lo0", "bridge0", "en", "en1x"] {
        assert!(mac_interface(name, true, ip, mask).is_none());
    }
    assert!(mac_interface("en0", false, ip, mask).is_none());
    assert!(mac_interface("en0", true, Ipv4Addr::LOCALHOST, mask).is_none());
    assert!(mac_interface("en0", true, ip, Ipv4Addr::new(255, 0, 255, 0)).is_none());
}
#[cfg(not(any(windows, target_os = "macos")))]
fn interfaces() -> Result<Vec<Interface>> {
    Ok(Vec::new())
}
