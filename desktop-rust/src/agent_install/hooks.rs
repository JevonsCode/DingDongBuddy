use super::edits::{hook_command, json_edit};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use toml_edit::{DocumentMut, Item};

fn ours(handler: &Value, exe: &str) -> bool {
    let Some(s) = handler["command"].as_str() else {
        return false;
    };
    let lower = s.trim_start().to_lowercase();
    let first = if let Some(rest) = lower.strip_prefix('"') {
        rest.split('"').next()
    } else if let Some(rest) = lower.strip_prefix('\'') {
        rest.split('\'').next()
    } else {
        lower.split_whitespace().next()
    };
    first.is_some_and(|first| {
        let path = first.replace('\\', "/");
        (path == exe.to_lowercase().replace('\\', "/")
            || matches!(
                path.rsplit('/').next(),
                Some("dingdong_mcp" | "dingdong_mcp.exe")
            ))
            && s.split_whitespace().any(|v| {
                matches!(
                    v,
                    "--notify-stop" | "--acknowledge-session-start" | "--agent-progress"
                )
            })
    })
}
pub(super) fn desired(
    format: &str,
    events: &Value,
    exe: &str,
    profile: &str,
    client: &str,
) -> Result<BTreeMap<String, Vec<Value>>> {
    let mut wanted = BTreeMap::new();
    let cursor = format == "cursor-hooks";
    for (key, flag, status, matcher) in [
        ("userPromptSubmit", "--agent-progress", "", None),
        (
            "sessionStart",
            "--acknowledge-session-start",
            "Acknowledging DingDong reminders",
            Some(if format == "codex-hooks" {
                "^(startup|resume)$"
            } else {
                "startup|resume"
            }),
        ),
        (
            "stop",
            "--notify-stop",
            "Sending DingDong completion notification",
            None,
        ),
        // Observe prompts only. No decision is returned to the permission handler.
        (
            "permissionRequest",
            "--notify-stop",
            "Sending DingDong approval reminder",
            None,
        ),
        (
            "notification",
            "--notify-stop",
            "Sending DingDong attention reminder",
            Some(if events["permissionRequest"].is_string() {
                "^(agent_needs_input|elicitation_dialog|elicitation_url_dialog)$"
            } else {
                "^(permission_prompt|agent_needs_input|elicitation_dialog|elicitation_url_dialog)$"
            }),
        ),
        ("agentResponse", "--notify-stop", "", None),
    ] {
        if key != "userPromptSubmit" && cursor != (key == "agentResponse") {
            continue;
        }
        let Some(event) = events[key].as_str() else {
            continue;
        };
        let timeout = if matches!(
            key,
            "notification" | "permissionRequest" | "userPromptSubmit"
        ) {
            3
        } else {
            15
        };
        let mut handler =
            json!({"command":hook_command(exe,profile,flag,client)?,"timeout":timeout});
        let group = if cursor {
            handler
        } else {
            handler["type"] = json!("command");
            if format == "claude-hooks" && !status.is_empty() {
                handler["statusMessage"] = json!(status)
            }
            let mut group = json!({"hooks":[handler]});
            if let Some(matcher) = matcher {
                group["matcher"] = json!(matcher)
            }
            group
        };
        wanted
            .entry(event.to_owned())
            .or_insert_with(Vec::new)
            .push(group);
    }
    Ok(wanted)
}
fn patch(
    root: &mut Value,
    desired: &BTreeMap<String, Vec<Value>>,
    exe: &str,
    cursor: bool,
) -> Result<()> {
    ensure!(
        !cursor || root.get("version").is_none_or(|v| v == 1),
        "Cursor Hooks 版本不受支持"
    );
    let obj = root.as_object_mut().context("Hooks 配置须为对象")?;
    if !obj.contains_key("hooks") && desired.is_empty() {
        return Ok(());
    }
    let events = obj
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("hooks 必须是对象")?;
    let mut keys: std::collections::BTreeSet<String> = events.keys().cloned().collect();
    keys.extend(desired.keys().cloned());
    let mut any_changed = false;
    for key in keys {
        let empty = Vec::new();
        let old = events
            .get(&key)
            .map(|v| v.as_array().context("Hook 事件必须是数组"))
            .transpose()?
            .unwrap_or(&empty);
        let mut kept = Vec::new();
        let mut insert_at = None;
        for group in old {
            if cursor {
                if ours(group, exe) {
                    insert_at.get_or_insert(kept.len());
                } else {
                    kept.push(group.clone());
                }
            } else {
                let handlers = group["hooks"]
                    .as_array()
                    .context("Hook 分组缺少 hooks 数组")?;
                let remain: Vec<_> = handlers.iter().filter(|h| !ours(h, exe)).cloned().collect();
                if remain.len() == handlers.len() {
                    kept.push(group.clone());
                } else {
                    insert_at.get_or_insert(kept.len());
                    if !remain.is_empty() {
                        let mut copy = group.clone();
                        copy["hooks"] = json!(remain);
                        kept.push(copy);
                    }
                }
            }
        }
        if let Some(want) = desired.get(&key) {
            let at = insert_at.unwrap_or(kept.len());
            kept.splice(at..at, want.clone());
        }
        if old != &kept {
            any_changed = true;
            if kept.is_empty() {
                events.remove(&key);
            } else {
                events.insert(key, json!(kept));
            }
        }
    }
    if !any_changed {
        return Ok(());
    }
    if events.is_empty() {
        obj.remove("hooks");
        if cursor && obj.len() == 1 && obj.get("version") == Some(&json!(1)) {
            obj.remove("version");
        }
    } else if cursor && !obj.contains_key("version") {
        obj.insert("version".into(), json!(1));
    }
    Ok(())
}
pub(super) fn edit_json(
    raw: &str,
    wanted: &BTreeMap<String, Vec<Value>>,
    exe: &str,
    cursor: bool,
) -> Result<String> {
    json_edit(raw, |v| patch(v, wanted, exe, cursor))
}
pub(super) fn toml_has_hooks(raw: &str) -> Result<bool> {
    Ok(raw
        .parse::<DocumentMut>()
        .context("Codex TOML 格式无效")?
        .get("hooks")
        .is_some())
}
pub(super) fn edit_toml(
    raw: &str,
    wanted: &BTreeMap<String, Vec<Value>>,
    exe: &str,
) -> Result<String> {
    use crate::mcp::config::{as_json, to_toml};
    let mut doc = raw.parse::<DocumentMut>().context("Codex TOML 格式无效")?;
    let Some(table) = doc.get_mut("hooks").and_then(Item::as_table_like_mut) else {
        return Ok(raw.into());
    };
    let mut before = serde_json::Map::new();
    for (key, value) in table.iter() {
        // The Codex trust ledger is not an event. Never rewrite its keys or hashes.
        if key == "state" {
            continue;
        }
        before.insert(
            key.to_string(),
            as_json(value).context("Codex Hook 分组格式无效")?,
        );
    }
    let mut after = json!({"hooks":before});
    patch(&mut after, wanted, exe, false)?;
    let empty = serde_json::Map::new();
    let after = after["hooks"].as_object().unwrap_or(&empty);
    if &before == after {
        return Ok(raw.into());
    }
    for key in before.keys() {
        if !after.contains_key(key) {
            table.remove(key);
        }
    }
    for (k, v) in after {
        if before.get(k) != Some(v) {
            table.insert(k, Item::Value(to_toml(v).map_err(anyhow::Error::msg)?));
        }
    }
    if table.is_empty() {
        doc.remove("hooks");
    }
    Ok(doc.to_string())
}
