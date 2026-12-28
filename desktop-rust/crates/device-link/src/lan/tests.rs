use super::*;
#[test]
fn two_loopback_hubs_join_with_the_same_win32_polling_listeners_used_by_the_app() -> Result<()> {
    let local = |id: &str| Identity {
        id: id.into(),
        name: id.into(),
        platform: "windows".into(),
    };
    let (st, sr) = mpsc::channel();
    let (ct, cr) = mpsc::channel();
    let host = Hub::start(
        Network::loopback(Ipv4Addr::LOCALHOST, 0)?,
        local("host"),
        vec![],
        move |e| {
            let _ = st.send(e);
        },
    )?;
    let peer = Hub::start(
        Network::loopback(Ipv4Addr::LOCALHOST, 0)?,
        local("peer"),
        vec![],
        move |e| {
            let _ = ct.send(e);
        },
    )?;
    let code = host.invite()?;
    peer.join(&host.address.to_string(), &code, None)?;
    let until = Instant::now() + Duration::from_secs(6);
    let mut connected = vec![];
    while connected.len() < 2 && Instant::now() < until {
        for (hub, rx) in [(&host, &sr), (&peer, &cr)] {
            for e in rx.try_iter() {
                match e {
                    Event::Paired {
                        credential,
                        address,
                        epoch,
                        saved,
                    } => {
                        ensure!(hub.current(epoch), "pairing cancelled");
                        hub.save(Saved {
                            credential,
                            address,
                            paused: false,
                        });
                        saved.send(true)?;
                    }
                    Event::Connected { writer, .. } => connected.push(writer),
                    Event::Notice(message) => anyhow::bail!(message),
                    _ => {}
                }
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    ensure!(
        connected.len() == 2 && host.code().is_none(),
        "two authenticated endpoints did not connect"
    );
    Ok(())
}
#[test]
fn original_password_challenge_cipher_and_connection_proof_interoperate() -> Result<()> {
    let a = Identity {
        id: "a".into(),
        name: "Left".into(),
        platform: "windows".into(),
    };
    let b = Identity {
        id: "b".into(),
        name: "Right".into(),
        platform: "windows".into(),
    };
    let socket = TcpListener::bind(("127.0.0.1", 0))?;
    let address = socket.local_addr()?;
    let host = thread::spawn(move || -> Result<()> {
        let accepted = socket.accept()?.0;
        accepted.set_nonblocking(true)?;
        let mut w = Wire::new(accepted)?;
        let req = w.read()?;
        let (cred, key) = wire::pair_host(&mut w, &a, &req, "140624").context("host SRP")?;
        w.prove(
            &key,
            json!({"type":"pair-host","device":a,"room":cred.room,"secret":cred.secret}),
        )?;
        drop(w);
        let mut w = Wire::new(socket.accept()?.0)?;
        let req = w.read()?;
        let nonce =
            wire::accept_peer(&mut w, &a, &cred, &req).context("host persistent key proof")?;
        let mut writer = Writer::new(&w, &cred, &a, nonce)?;
        writer.send(&json!({"type":"synthetic"}))?;
        Ok(())
    });
    let mut w = Wire::new(TcpStream::connect(address)?)?;
    let cred = wire::pair_client(&mut w, &b, "a", "140624").context("joining SRP")?;
    drop(w);
    let mut w = Wire::new(TcpStream::connect(address)?)?;
    let nonce = wire::connect_peer(&mut w, &b, &cred).context("joining persistent key proof")?;
    let raw = w.read()?;
    let key = crate::wire::Cipher::new(&cred.secret)?;
    let frame = key.open(raw["data"].as_str().unwrap())?;
    ensure!(
        frame["nonce"] == nonce
            && frame["from"] == "a"
            && frame["sequence"] == 0
            && frame["message"]["type"] == "synthetic",
        "frame mismatch"
    );
    host.join().unwrap()
}
