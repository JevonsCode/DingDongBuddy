use super::{
    config::{Config, Protocol},
    provider,
};
use crate::store::Store;
use anyhow::Result;
use serde_json::{Value, json};
use std::{thread, time::Duration};

#[test]
fn configured_protocol_falls_back_only_after_a_missing_route() -> Result<()> {
    let host =
        tiny_http::Server::http("127.0.0.1:0").map_err(|_| anyhow::anyhow!("test server"))?;
    let cfg = Config {
        provider_endpoint: format!("http://{}/v1", host.server_addr()),
        model: "fixture".into(),
        ..Default::default()
    };
    let worker = thread::spawn(move || -> Result<()> {
        let first = host.recv_timeout(Duration::from_secs(5))?.unwrap();
        assert_eq!(first.url(), "/v1/chat/completions");
        first.respond(tiny_http::Response::empty(404))?;
        let mut next = host.recv_timeout(Duration::from_secs(5))?.unwrap();
        assert_eq!(next.url(), "/v1/messages");
        let body: Value = serde_json::from_reader(next.as_reader())?;
        assert_eq!(body["messages"][0]["content"], "Reply with OK.");
        assert!(
            next.headers()
                .iter()
                .any(|h| h.field.equiv("anthropic-version"))
        );
        next.respond(tiny_http::Response::from_string(json!({"content":[{"type":"text","text":"OK"}],"usage":{"input_tokens":5,"output_tokens":1}}).to_string()))?;
        Ok(())
    });
    let reply = provider::test(&cfg, None)?;
    assert!(reply.anthropic);
    assert_eq!(reply.content, "OK");
    worker.join().unwrap()?;
    Ok(())
}

#[test]
#[cfg(windows)]
fn encrypted_credentials_are_never_in_settings_json_and_clear_with_changed_endpoint() -> Result<()>
{
    let folder = tempfile::tempdir()?;
    let s = Store::open(folder.path(), false)?;
    let start = Config::default();
    let config = Config {
        provider_endpoint: "https://one.example.invalid/v1".into(),
        model: "demo".into(),
        protocol: Protocol::OpenAi,
        ..Default::default()
    };
    let key = "synthetic-example-key";
    config.save(&s, &start, Some(key), false)?;
    assert_eq!(Config::key(&s)?.as_deref(), Some(key));
    assert!(!s.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE instr(value,?)>0)",
        [key],
        |r| r.get::<_, bool>(0)
    )?);
    let mut next = config.clone();
    next.provider_endpoint = "https://two.example.invalid/v1".into();
    next.save(&s, &config, None, false)?;
    assert!(Config::key(&s)?.is_none());
    assert!(config.save(&s, &start, Some(key), false).is_err());
    assert!(Config::key(&s)?.is_none());
    Ok(())
}
