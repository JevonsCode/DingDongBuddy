use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};
#[test]
fn standard_mcp_client_can_negotiate_list_tools_and_receive_a_local_connection_error() {
    let profile = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_dingdong"))
        .args(["--mcp", "--profile"])
        .arg(profile.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for line in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"dingdong_bridge","arguments":{"source":"test"}}}),
    ] {
        writeln!(input, "{line}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let rows: Vec<Value> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["result"]["protocolVersion"], "2025-06-18");
    let tools = rows[1]["result"]["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|v| v["name"] == "dingdong_read_skill_file")
    );
    assert!(
        tools
            .iter()
            .any(|v| v["name"] == "dingdong_set_reminder_sounds")
    );
    assert_eq!(rows[2]["result"]["isError"], true);
    assert!(!profile.path().join("dingdong.sqlite3").exists());
}
