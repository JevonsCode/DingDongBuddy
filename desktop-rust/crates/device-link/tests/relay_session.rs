use anyhow::{Result, bail};
use dingdong_device_link::{
    session::{Event, Session},
    wire::{Pairing, data_frame},
};
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tungstenite::{
    Message,
    protocol::{CloseFrame, frame::coding::CloseCode},
};
use url::Url;

fn accept_client(listener: TcpListener) -> Result<std::net::TcpStream> {
    listener.set_nonblocking(true)?;
    let began = Instant::now();
    let tcp = loop {
        match listener.accept() {
            Ok((tcp, _)) => break tcp,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    && began.elapsed() < Duration::from_secs(5) =>
            {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(e.into()),
        }
    };
    tcp.set_nonblocking(false)?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(tcp)
}

#[test]
fn first_handshake_reports_disconnected_only_after_failure() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let relay = Url::parse(&format!("http://{}/relay/", listener.local_addr()?))?;
    let pair = Pairing::new("host-1", "Windows 测试", &relay)?;
    let (tx, rx) = mpsc::channel();
    let _client = Session::start(pair, move |event| {
        let _ = tx.send(event);
    })?;
    let pending = accept_client(listener)?;
    let quiet = || {
        matches!(
            rx.recv_timeout(Duration::from_millis(200)),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    };
    assert!(quiet(), "an unanswered handshake is still connecting");
    drop(pending);
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(7))?,
        Event::Disconnected
    ));
    assert!(quiet(), "duplicate disconnect");
    Ok(())
}

#[test]
fn local_relay_delivers_authenticated_phone_messages_and_stops_on_replacement() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let relay = Url::parse(&format!("http://{}/relay/", listener.local_addr()?))?;
    let pair = Pairing::new("host-1", "Windows 测试", &relay)?;
    let cipher = pair.cipher()?;
    let wanted_room = pair.room.clone();
    let host = thread::spawn(move || -> Result<()> {
        let tcp = accept_client(listener)?;
        let mut socket = tungstenite::accept_hdr(
            tcp,
            move |request: &tungstenite::handshake::server::Request, response| {
                assert_eq!(
                    request.uri().path(),
                    format!("/relay/v1/rooms/{wanted_room}")
                );
                assert_eq!(request.uri().query(), Some("side=host"));
                Ok(response)
            },
        )?;
        socket.send(Message::Text(
            json!({"type":"relay","event":"peer_joined"})
                .to_string()
                .into(),
        ))?;
        socket.send(Message::Text(
            json!({"type":"data","payload":"untrusted"})
                .to_string()
                .into(),
        ))?;
        socket.send(Message::Text(
            data_frame(
                &cipher.seal(&json!({"type":"hello","device":{"id":"only-qa","kind":"phone"}}))?,
            )?
            .into(),
        ))?;
        let frame: Value = serde_json::from_str(socket.read()?.to_text()?)?;
        let app = cipher.open(frame["payload"].as_str().unwrap())?;
        assert_eq!(app["type"], "welcome");
        socket.close(Some(CloseFrame {
            code: CloseCode::Policy,
            reason: "Replaced by a newer connection".into(),
        }))?;
        Ok(())
    });
    let (tx, rx) = mpsc::channel();
    let client = Session::start(pair, move |e| {
        let _ = tx.send(e);
    })?;
    let recv = || rx.recv_timeout(Duration::from_secs(7));
    assert!(matches!(recv()?, Event::Online));
    assert!(matches!(recv()?, Event::Presence(true)));
    match recv()? {
        Event::Received(message) => assert_eq!(message["device"]["id"], "only-qa"),
        _ => bail!("Unexpected phone event"),
    }
    client.send(7, json!({"type":"welcome"}))?;
    match recv()? {
        Event::Sent(7) => {}
        Event::Failed(_) => bail!("send failed"),
        Event::Disconnected => bail!("disconnected before confirmed send"),
        Event::Replaced => bail!("replaced before confirmed send"),
        _ => bail!("unexpected relay event before confirmed send"),
    }
    assert!(matches!(recv()?, Event::Replaced));
    assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
    host.join().expect("local relay thread")?;
    Ok(())
}
