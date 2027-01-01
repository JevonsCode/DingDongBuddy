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
    !background(v)
}

fn background(v: &Value) -> bool {
    if v["isSubagent"] == true {
        return true;
    }
    for key in ["parentThreadId", "agentRole", "agentNickname"] {
        if v[key].as_str().is_some_and(|s| !s.trim().is_empty()) {
            return true;
        }
    }
    if v["ephemeral"].as_bool() == Some(true) {
        return true;
    }
    for key in ["threadSource", "source"] {
        if let Some(s) = v[key].as_str() {
            if s.trim().to_lowercase().starts_with("subagent") {
                return true;
            }
        } else if v[key].is_object() {
            for k in ["subAgent", "subagent"] {
                if v[key]
                    .get(k)
                    .is_some_and(|value| !value.is_null() && value != false)
                {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ThreadFlags {
    pub(crate) background: bool,
    pub(crate) voice: bool,
}

impl ThreadFlags {
    pub(crate) fn from_target(v: &Value) -> Self {
        Self {
            background: background(v),
            voice: v["isRealtimeVoice"] == true,
        }
    }
}
fn inspect(
    input: impl std::io::Read,
    output: impl std::io::Write,
    id: &str,
) -> anyhow::Result<ThreadFlags> {
    let mut rpc = super::codex_rpc::Connection::start(input, output, serde_json::json!({}))?;
    let Some(reply) = rpc.inspect_thread(id)? else {
        return Ok(ThreadFlags {
            background: true,
            voice: false,
        });
    };
    let thread = reply.get("thread").unwrap_or(&reply);
    anyhow::ensure!(thread["id"].as_str() == Some(id), "会话标识不符");
    let voice = thread["preview"].as_str().is_some_and(|text| {
        const PREFIX: &str = "<realtime_delegation>";
        text.trim_start()
            .get(..PREFIX.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(PREFIX))
    });
    Ok(ThreadFlags {
        voice,
        background: background(thread),
    })
}

// Share only the two flags between bridge calls and hooks. Never retain
// previews or hold the cache lock across a native client call.
pub(crate) fn notification_flags(id: &str) -> ThreadFlags {
    use std::{
        collections::VecDeque,
        sync::Mutex,
        time::{Duration, Instant},
    };
    static RECENT: Mutex<VecDeque<(String, Instant, ThreadFlags)>> = Mutex::new(VecDeque::new());
    if cfg!(test) || !super::uuid(id) {
        return ThreadFlags::default();
    }
    if let Ok(mut entries) = RECENT.lock() {
        entries.retain(|(_, at, _)| at.elapsed() < Duration::from_secs(30));
        if let Some((_, _, flags)) = entries.iter().find(|(key, _, _)| key == id) {
            return *flags;
        }
    }
    let Some(program) = executable("codex") else {
        return ThreadFlags::default();
    };
    let key = id.to_owned();
    let Ok(flags) = super::codex_rpc::run(
        &program,
        None,
        Duration::from_millis(1500),
        move |input, output| inspect(input, output, &key),
    ) else {
        return ThreadFlags::default();
    };
    if let Ok(mut entries) = RECENT.lock() {
        entries.retain(|(cached, _, _)| cached != id);
        if entries.len() >= 64 {
            entries.pop_front();
        }
        entries.push_back((id.into(), Instant::now(), flags));
    }
    flags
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
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn check(answer: Value) -> anyhow::Result<ThreadFlags> {
        let bytes = format!("{}\n{}\n", json!({"id":1,"result":{}}), answer);
        let mut sent = Vec::new();
        let flags = inspect(bytes.as_bytes(), &mut sent, "qa");
        let sent = String::from_utf8(sent)?;
        let line: Value = serde_json::from_str(sent.lines().last().unwrap())?;
        assert_eq!(line["method"], "thread/read");
        assert_eq!(
            line["params"],
            json!({"threadId":"qa","includeTurns":false})
        );
        flags
    }
    #[test]
    fn source_filter_only_accepts_exact_thread_and_positive_metadata() -> anyhow::Result<()> {
        for thread in [
            json!({"agentRole":"test"}),
            json!({"agentNickname":"QA"}),
            json!({"source":{"subAgent":{"threadSpawn":{}}}}),
            json!({"threadSource":"subagentOther"}),
            json!({"ephemeral":true}),
            json!({"parentThreadId":"parent"}),
        ] {
            let mut thread = thread;
            thread["id"] = json!("qa");
            assert!(check(json!({"id":2,"result":{"thread":thread}}))?.background);
        }
        for absent in [json!(null), json!(false)] {
            assert!(
                !check(
                    json!({"id":2,"result":{"thread":{"id":"qa","source":{"subAgent":absent}}}})
                )?
                .background
            );
        }
        let voice = check(
            json!({"id":2,"result":{"thread":{"id":"qa","preview":" \n<REALTIME_DELEGATION> example"}}}),
        )?;
        assert!(voice.voice && !voice.background);
        assert_eq!(
            check(json!({"id":2,"result":{"id":"qa","preview":"plain <realtime_delegation>"}}))?,
            ThreadFlags::default()
        );
        assert!(
            check(json!({"id":2,"result":{"thread":{"id":"other","ephemeral":true}}})).is_err()
        );
        assert!(check(json!({"id":2,"result":{}})).is_err());
        assert!(check(json!({"id":2,"error":{"message":"thread not loaded: qa"}}))?.background);
        for msg in ["thread not loaded: wrong", "unknown", "read failed"] {
            assert!(check(json!({"id":2,"error":{"message":msg}})).is_err());
        }
        Ok(())
    }
}
