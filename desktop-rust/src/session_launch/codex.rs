use super::native::executable;
use anyhow::Context;
use serde_json::Value;
pub(super) fn openable_thread(id: &str, r: &Value) -> bool {
    let Some(v) = r.get("thread").filter(|v| v.is_object()) else {
        return false;
    };
    if v["id"].as_str() != Some(id) {
        return false;
    }
    for key in ["parentThreadId", "agentRole", "agentNickname"] {
        if v[key].as_str().is_some_and(|s| !s.trim().is_empty()) {
            return false;
        }
    }
    if v["ephemeral"].as_bool() == Some(true) {
        return false;
    }
    for key in ["threadSource", "source"] {
        if let Some(s) = v[key].as_str() {
            if s.trim().to_lowercase().starts_with("subagent") {
                return false;
            }
        } else if v[key].is_object() {
            for k in ["subAgent", "subagent"] {
                if v[key].get(k).is_some() {
                    return false;
                }
            }
        }
    }
    true
}

pub(super) fn protocol_check(
    input: impl std::io::Read,
    output: impl std::io::Write,
    id: &str,
) -> anyhow::Result<bool> {
    let mut rpc = super::codex_rpc::Connection::start(input, output, serde_json::json!({}))?;
    let reply = rpc.request(
        "thread/read",
        serde_json::json!({"threadId":id,"includeTurns":false}),
    )?;
    Ok(openable_thread(id, &reply))
}

pub(super) fn codex_openable(id: &str) -> anyhow::Result<bool> {
    let program = executable("codex").context("未发现 Codex，无法确认会话")?;
    let id = id.to_owned();
    super::codex_rpc::run(
        &program,
        None,
        std::time::Duration::from_secs(4),
        move |input, output| protocol_check(input, output, &id),
    )
}
