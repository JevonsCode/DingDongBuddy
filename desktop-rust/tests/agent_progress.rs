use serde_json::{Value, json};
use std::{
    fs,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tiny_http::{Response, Server};

#[test]
fn hook_closes_captured_output_before_the_transcript_can_advance() -> anyhow::Result<()> {
    let profile = tempfile::tempdir()?;
    let transcript = profile.path().join("synthetic.jsonl");
    let server = Server::http("127.0.0.1:0").unwrap();
    fs::write(
        profile.path().join("api-port"),
        server.server_addr().to_ip().unwrap().port().to_string(),
    )?;
    fs::write(&transcript, b"")?;
    let mut hook = Command::new(env!("CARGO_BIN_EXE_dingdong"))
        .args(["--agent-progress", "--source", "Codex", "--profile"])
        .arg(profile.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    serde_json::to_writer(
        hook.stdin.take().unwrap(),
        &json!({
            "hook_event_name":"UserPromptSubmit", "session_id":"test-thread",
            "turn_id":"test-turn", "prompt":"synthetic answer", "transcript_path":transcript,
        }),
    )?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(hook.wait_with_output());
    });
    let limit = Duration::from_secs(4);
    let receive = || -> anyhow::Result<Value> {
        let mut req = server.recv_timeout(limit)?.expect("missing progress POST");
        assert_eq!(req.url(), "/agent/conversation/progress");
        let doc = serde_json::from_reader(req.as_reader())?;
        req.respond(Response::from_string("{}"))?;
        Ok(doc)
    };
    let mut submitted = receive()?;
    assert_eq!(submitted["phase"], "submitted");
    assert_eq!(submitted.as_object().unwrap().len(), 5);
    // Real clients cannot append the user message until the hook has exited
    // and both captured output pipes reach EOF. Release the worker even if
    // the assertion fails, so a regression won't leave it polling for 42s.
    let output = rx.recv_timeout(limit);
    fs::write(
        &transcript,
        b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"synthetic answer\"}}\n",
    )?;
    let output = output.expect("observer inherited a hook output pipe")?;
    assert!(output.status.success());
    assert_eq!(output.stdout, b"{}");
    assert!(output.stderr.is_empty());
    submitted["phase"] = json!("continued");
    assert_eq!(receive()?, submitted);
    Ok(())
}
