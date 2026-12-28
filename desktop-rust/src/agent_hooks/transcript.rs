use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub(super) fn tail(path: &Path) -> Option<(Option<String>, bool)> {
    let mut f = File::open(path).ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let start = meta.len().saturating_sub(1_048_576);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    f.take(1_048_576).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(decode(if start > 0 {
        text.split_once('\n')?.1
    } else {
        &text
    }))
}

fn text(content: &Value) -> Option<String> {
    let value = if let Some(s) = content.as_str() {
        s.to_owned()
    } else {
        content
            .as_array()?
            .iter()
            .filter(|part| matches!(part["type"].as_str(), Some("text" | "output_text")))
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    (!value.trim().is_empty()).then_some(value)
}
fn notified(name: &Value, namespace: &Value, input: &Value) -> bool {
    let Some(name) = name.as_str() else {
        return false;
    };
    if !(name.ends_with("__dingdong_notify")
        || name == "dingdong_notify"
            && (namespace.is_null()
                || namespace
                    .as_str()
                    .is_some_and(|n| n.to_ascii_lowercase().contains("dingdong"))))
    {
        return false;
    }
    let decoded;
    let args = if let Some(raw) = input.as_str() {
        decoded = serde_json::from_str(raw).unwrap_or(Value::Null);
        &decoded
    } else {
        input
    };
    if let Some(id) = args["reminderId"].as_str().filter(|s| !s.trim().is_empty()) {
        return super::attention_kind(id) == Some(true);
    }
    if super::first(args, &["notificationKind", "kind"]).is_some() {
        super::needs_attention(args)
    } else {
        super::untyped_help(args)
    }
}
fn decode(lines: &str) -> (Option<String>, bool) {
    let (mut latest, mut final_reply, mut attention) = (None, None, false);
    for line in lines.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let p = &v["payload"];
        let m = &v["message"];
        if final_reply.is_none() {
            let message = match v["type"].as_str() {
                Some("response_item") if p["type"] == "message" && p["role"] == "assistant" => {
                    Some((p, p["phase"] == "final_answer"))
                }
                Some("assistant") if m["role"] == "assistant" => Some((m, true)),
                _ => None,
            };
            if let Some((doc, final_answer)) = message
                && let Some(t) = text(&doc["content"])
            {
                if final_answer {
                    final_reply = Some(t)
                } else if latest.is_none() {
                    latest = Some(t)
                }
            }
        }
        // Never reuse an earlier turn's question when this turn has no final reply yet.
        if v["type"] == "event_msg" && p["type"] == "user_message"
            || v["type"] == "response_item" && p["type"] == "message" && p["role"] == "user"
            || v["type"] == "user" && v["isMeta"] != true && text(&m["content"]).is_some()
        {
            break;
        } else if v["type"] == "response_item" && p["type"] == "function_call" {
            attention |= notified(&p["name"], &p["namespace"], &p["arguments"])
        } else if v["type"] == "assistant"
            && let Some(c) = m["content"].as_array()
        {
            attention |= c.iter().any(|part| {
                part["type"] == "tool_use" && notified(&part["name"], &Value::Null, &part["input"])
            })
        }
        if final_reply.is_some() && attention {
            break;
        }
    }
    (final_reply.or(latest), attention)
}
