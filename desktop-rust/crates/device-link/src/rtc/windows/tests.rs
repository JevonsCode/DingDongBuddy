use super::*;
use crate::rtc::Direct;
use std::net::Ipv4Addr;
use str0m::change::SdpOffer;

// Multiple DTLS records arrive while SCTP acknowledges one application fragment.
// Feeding the next UDP packet before poll_output reaches Timeout used to close the channel.
#[test]
fn four_large_ordered_messages_survive_back_to_back_sctp_acknowledgements() -> Result<()> {
    let host = Direct::start(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)])?;
    let Notice::Signal(signal) = host.notices.recv_timeout(Duration::from_secs(8))? else {
        bail!("missing offer")
    };
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    socket.set_nonblocking(true)?;
    let address = socket.local_addr()?;
    let mut phone = Rtc::new(Instant::now());
    phone.add_local_candidate(Candidate::host(address, Protocol::Udp)?);
    while !matches!(phone.poll_output()?, Output::Timeout(_)) {}
    let offer = SdpOffer::from_sdp_string(signal["sdp"].as_str().context("SDP")?)?;
    let answer = phone.sdp_api().accept_offer(offer)?;
    ensure!(host.signal(json!({"type":"answer","sdp":answer.to_sdp_string()})));
    let mut next_send = 0;
    let mut acked = 0;
    let mut sent = 0;
    let mut open = false;
    let mut buffer = vec![0u8; 65536];
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        let timeout = loop {
            match phone.poll_output()? {
                Output::Event(Event::ChannelData(d)) => {
                    ensure!(
                        !d.binary
                            && d.data.len() == 45_000
                            && d.data.iter().all(|b| *b == b'a' + acked)
                    );
                    let mut channel = phone.channel(d.id).context("phone channel")?;
                    ensure!(channel.write(false, &[b'0' + acked])?);
                    acked += 1;
                }
                Output::Event(_) => {}
                Output::Transmit(v) => {
                    socket.send_to(&v.contents, v.destination)?;
                }
                Output::Timeout(t) => break t,
            }
        };
        while let Ok(n) = host.notices.try_recv() {
            match n {
                Notice::Route {
                    open: true,
                    verified: true,
                } => open = true,
                Notice::Envelope(value) => {
                    ensure!(value == sent.to_string());
                    sent += 1;
                }
                Notice::Written(_, false) => bail!("channel rejected a file fragment"),
                _ => {}
            }
        }
        if sent == 4 && acked == 4 {
            return Ok(());
        }
        if open && next_send == sent && next_send < 4 {
            let payload = char::from(b'a' + next_send).to_string().repeat(45_000);
            ensure!(host.write(u64::from(next_send), payload, true));
            next_send += 1;
        }
        match socket.recv_from(&mut buffer) {
            Ok((n, peer)) => {
                let data = Receive::new(Protocol::Udp, peer, address, &buffer[..n])?;
                phone.handle_input(Input::Receive(Instant::now(), data))?;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if Instant::now() >= timeout {
                    phone.handle_input(Input::Timeout(Instant::now()))?;
                } else {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    bail!("only {sent} acknowledgements from {acked} delivered messages")
}
