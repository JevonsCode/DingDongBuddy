use super::{
    Server,
    config::{Client, install},
    expand_with,
};
use serde_json::json;

fn sample() -> Server {
    Server::parse(
        &json!({"mcpServers":{"sample":{"url":"https://example.test/mcp","headers":{"Authorization":"${DINGDONG_QA_TOKEN}","X-API-Key":"private-fixture"}}}}).to_string(),
        "fallback",
    )
    .unwrap()
}

#[test]
fn parses_variables_and_aliases() {
    assert_eq!(
        sample().vars().into_iter().collect::<Vec<_>>(),
        ["DINGDONG_QA_TOKEN"]
    );
    assert_eq!(
        Server::parse(r#"{"httpUrl":"https://example.test/mcp"}"#, "test")
            .unwrap()
            .url,
        "https://example.test/mcp"
    );
    assert_eq!(
        Server::parse("https://example.test/mcp", "test")
            .unwrap()
            .url,
        "https://example.test/mcp"
    );
    assert!(Server::parse(r#"{"mcpServers":{}}"#, "test").is_err());
}

#[test]
fn test_expansion() {
    assert_eq!(
        expand_with("🐈${NAME}!${no!}${open", |n| (n == "NAME")
            .then(|| "猫".into()))
        .unwrap(),
        "🐈猫!${no!}${open"
    );
}

#[test]
fn project_writes_are_nondestructive() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    for (c, rel) in [
        (Client::Codex, ".codex/config.toml"),
        (Client::Claude, ".mcp.json"),
    ] {
        let file = p.join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = if c == Client::Codex {
            "# keep\n[mcp_servers.other]\nurl = \"https://other.invalid\"\n"
        } else {
            r#"{"mcpServers":{"other":{"url":"https://other.invalid"}},"keep":42}"#
        };
        std::fs::write(&file, original).unwrap();
        install(&sample(), c, p).unwrap();
        let first = std::fs::read_to_string(&file).unwrap();
        assert!(first.contains("other.invalid"));
        install(&sample(), c, p).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), first);
        if c == Client::Codex {
            let doc = first.parse::<toml_edit::DocumentMut>().unwrap();
            assert_eq!(
                doc["mcp_servers"]["sample"]["env_http_headers"]["Authorization"].as_str(),
                Some("DINGDONG_QA_TOKEN")
            );
            assert!(first.contains("# keep"));
        } else {
            let doc: serde_json::Value = serde_json::from_str(&first).unwrap();
            assert_eq!(
                doc["mcpServers"]["sample"]["headers"]["Authorization"],
                "${DINGDONG_QA_TOKEN}"
            );
            assert_eq!(doc["keep"], 42);
        }
        let mut other = sample();
        other.url = "https://different.invalid".into();
        assert!(install(&other, c, p).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), first);
        std::fs::write(&file, "[").unwrap();
        assert!(install(&sample(), c, p).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[");
    }
}

#[test]
fn reject_relative() {
    assert!(install(&sample(), Client::Codex, std::path::Path::new(".")).is_err());
}

#[cfg(test)]
mod http_probe {
    use std::thread;
    use std::time::Duration;

    use tiny_http::{Header, Response};

    use crate::mcp::{Server, probe};

    fn json_header() -> Header {
        Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap()
    }

    fn sse_header() -> Header {
        Header::from_bytes(&b"Content-Type"[..], &b"text/event-stream"[..]).unwrap()
    }

    fn session_header() -> Header {
        Header::from_bytes(&b"mcp-session-id"[..], &b"qa"[..]).unwrap()
    }

    fn read_json(request: &mut tiny_http::Request) -> serde_json::Value {
        let mut buf = String::new();
        request.as_reader().read_to_string(&mut buf).unwrap();
        serde_json::from_str(&buf).unwrap()
    }

    #[test]
    fn probe_honest_localhost() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr().to_ip().unwrap();
        let server_thread = thread::spawn(move || {
            // stage 0: initialize
            let mut request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let body = read_json(&mut request);
            assert_eq!(body["method"].as_str().unwrap(), "initialize");
            let mut accept = String::new();
            for header in request.headers() {
                if header.field.equiv("Accept") {
                    accept = header.value.as_str().to_owned();
                }
            }
            assert!(accept.contains("application/json") && accept.contains("text/event-stream"));
            request
                .respond(
                    Response::from_string(
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "serverInfo": {"name": "echo", "version": "1"},
                                "protocolVersion": "2025-06-18",
                                "capabilities": {"tools": {}},
                            },
                        })
                        .to_string(),
                    )
                    .with_header(json_header())
                    .with_header(session_header()),
                )
                .unwrap();

            // stage 1: notifications/initialized
            let mut request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let body = read_json(&mut request);
            assert_eq!(
                body["method"].as_str().unwrap(),
                "notifications/initialized"
            );
            let mut accept = String::new();
            for header in request.headers() {
                if header.field.equiv("Accept") {
                    accept = header.value.as_str().to_owned();
                }
            }
            assert!(accept.contains("application/json") && accept.contains("text/event-stream"));
            let mut protocol = String::new();
            for header in request.headers() {
                if header.field.equiv("MCP-Session-Id") {
                    // session must be qa
                    assert_eq!(header.value.as_str().to_owned(), "qa");
                }
                if header.field.equiv("MCP-Protocol-Version") {
                    protocol = header.value.as_str().to_owned();
                }
            }
            assert_eq!(protocol, "2025-06-18");
            request
                .respond(Response::from_string("").with_status_code(202))
                .unwrap();

            // stage 2: tools/list
            let mut request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let body = read_json(&mut request);
            assert_eq!(body["method"].as_str().unwrap(), "tools/list");
            let mut accept = String::new();
            for header in request.headers() {
                if header.field.equiv("Accept") {
                    accept = header.value.as_str().to_owned();
                }
                if header.field.equiv("MCP-Protocol-Version") {
                    assert_eq!(header.value.as_str().to_owned(), "2025-06-18");
                }
                if header.field.equiv("MCP-Session-Id") {
                    assert_eq!(header.value.as_str().to_owned(), "qa");
                }
            }
            assert!(accept.contains("application/json") && accept.contains("text/event-stream"));
            request
                .respond(
                    Response::from_string(format!(
                        "data: {}\n\n",
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 2,
                            "result": {
                                "tools": [
                                    {"name": "echo", "inputSchema": {"type": "object"}}
                                ]
                            }
                        })
                    ))
                    .with_header(sse_header()),
                )
                .unwrap();
        });

        let url = format!("http://{address}/mcp");
        let config_json = serde_json::json!({
            "url": url,
            "headers": {"Authorization": "test-sentinel"}
        })
        .to_string();
        let cfg = Server::parse(&config_json, "demo").unwrap();
        let probe_result = probe::check(&cfg);
        assert_eq!(probe_result, Ok(1));

        server_thread.join().unwrap();
    }

    #[test]
    fn probe_rejects_unauthorized() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr().to_ip().unwrap();
        let server_thread = thread::spawn(move || {
            let request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let response = Response::from_string("secret_marker").with_status_code(401);
            request.respond(response).unwrap();
        });

        let url = format!("http://{address}/mcp");
        let config_json = serde_json::json!({
            "url": url,
            "headers": {"Authorization": "test-sentinel"}
        })
        .to_string();
        let cfg = Server::parse(&config_json, "demo").unwrap();
        let probe_result = probe::check(&cfg);
        match probe_result {
            Err(error) => {
                assert!(error.contains("凭据"));
                assert!(!error.contains("secret_marker"));
            }
            _ => panic!("expected error"),
        }

        server_thread.join().unwrap();
    }
}

#[cfg(windows)]
#[test]
fn stdio_on_explicit_python_fixture() {
    if !std::process::Command::new("py")
        .args(["-3", "--version"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fixture.py");
    std::fs::write(
        &script,
        r#"import sys, json

expected = ["initialize", "notifications/initialized", "tools/list"]
stages = []

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    stages.append(msg.get("method", ""))

    if msg.get("method") == "initialize":
        print(json.dumps({
            "jsonrpc": "2.0",
            "id": msg.get("id"),
            "result": {
                "serverInfo": {"name": "fixture", "version": "1"},
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}},
            },
        }), flush=True)
    elif msg.get("method") == "notifications/initialized":
        pass
    elif msg.get("method") == "tools/list":
        print(json.dumps({
            "jsonrpc": "2.0",
            "id": msg.get("id"),
            "result": {"tools": []},
        }), flush=True)

assert stages == expected, stages
"#,
    )
    .unwrap();

    let config = serde_json::json!({
        "command": "py",
        "args": ["-3", "-u", script.to_str().unwrap()],
    });
    let s = super::Server::parse(&config.to_string(), "test").unwrap();
    assert_eq!(super::probe::check(&s).unwrap(), 0);
}

#[test]
fn invalid_remote_payloads_stay_redacted() {
    let secret = "PRIVATE_QA_PROTOCOL";
    let invalid =
        serde_json::json!({"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":secret}});
    let err = super::wire::handshake(|_, _, _| Ok(Some(invalid.clone()))).unwrap_err();
    assert!(!err.contains(secret));
    let wrong = br#"{"jsonrpc":"2.0","id":99,"result":{}}"#;
    assert!(super::wire::decode(&wrong[..], "application/json", 1).is_err());
    assert!(super::wire::decode(&b"data: {"[..], "text/event-stream", 1).is_err());
}

#[test]
fn fails_closed_for_missing_credential() {
    let var = format!("DINGDONG_SYNTHETIC_MISSING_{}", std::process::id());
    let conf = serde_json::json!({"url": "http://127.0.0.1/mcp", "bearer_token_env_var": &var});
    let server = super::Server::parse(&conf.to_string(), "test").unwrap();
    let err = super::probe::check(&server).unwrap_err();
    assert!(err.contains(&var));
}
