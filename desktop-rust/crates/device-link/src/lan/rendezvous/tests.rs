use super::*;
use crate::lan::{Hub, Identity, Network};
use std::{net::TcpListener, thread};
#[test]
fn directory_requires_tls_remote_and_keeps_test_sessions_on_loopback() {
    for value in [
        "http://example.test",
        "wss://name:password@example.test/",
        "file:///hosts",
    ] {
        assert!(Directory::new(value.parse().unwrap(), false).is_err());
    }
    assert!(Directory::new("wss://example.test/path".parse().unwrap(), false).is_ok());
    assert!(Directory::new("wss://example.test".parse().unwrap(), true).is_err());
    assert!(Directory::new("http://127.0.0.1:9/".parse().unwrap(), true).is_ok());
}
#[test]
fn unreachable_directory_preserves_local_code_and_cancellation() -> Result<()> {
    let off = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?;
    let hub = Hub::with_directory(
        Network::loopback(Ipv4Addr::LOCALHOST, 0)?,
        Identity {
            id: "test".into(),
            name: "test".into(),
            platform: "windows".into(),
        },
        vec![],
        Some(format!("http://{off}").parse()?),
        |_| {},
    )?;
    hub.invite()?;
    let start = Instant::now();
    while hub.code().is_none() && start.elapsed() < Duration::from_secs(8) {
        thread::sleep(Duration::from_millis(35));
    }
    assert!(hub.code().is_some_and(|s| srp::valid_code(&s)));
    assert!(!hub.online_lookup_available());
    hub.cancel();
    assert!(hub.code().is_none());
    Ok(())
}
#[test]
fn discovery_only_accepts_the_same_purpose_code_and_public_transcript() -> Result<()> {
    let code = "013579";
    let password = format!("{PURPOSE}:{code}");
    let client = srp::Client::new()?;
    let a = client.public();
    let (salt, b, server) = srp::server(&a, &password)?;
    let peer = Proof::new(client.finish(&b, &salt, &password)?, code, &salt, &a, &b);
    let server = Proof::new(server, code, &salt, &a, &b);
    let proof = peer.seal("proof", json!({}))?;
    assert!(server.open("proof", &proof).is_some());
    assert!(server.open("offer", &proof).is_none());
    let mut altered = server;
    altered.transcript.push('0');
    assert!(altered.open("proof", &proof).is_none());
    Ok(())
}
