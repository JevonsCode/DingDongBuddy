mod message;
mod progress;
pub(crate) use progress::observe;
#[cfg(test)]
mod recognition_tests;
#[cfg(test)]
mod tests;
mod transcript;
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
};

const IDS: &[&str] = &[
    "session_id",
    "sessionId",
    "conversation_id",
    "conversationId",
    "thread_id",
    "threadId",
];
fn first<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| v.get(*key)?.as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
}
fn option<'a>(args: &'a [OsString], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|s| s[0] == name)
        .and_then(|s| s[1].to_str())
        .or_else(|| {
            args.iter()
                .filter_map(|s| s.to_str())
                .find_map(|s| s.strip_prefix(name)?.strip_prefix('='))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
fn source(provided: Option<&str>, env: impl Fn(&str) -> Option<String>) -> &str {
    let inferred = if env("CODEX_THREAD_ID").is_some_and(|v| !v.is_empty()) {
        "Codex"
    } else if env("CLAUDE_CODE_ENTRYPOINT")
        .is_some_and(|v| v.eq_ignore_ascii_case("claude-desktop"))
    {
        "Claude Desktop"
    } else if ["CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID", "CLAUDECODE"]
        .iter()
        .any(|k| env(k).is_some())
    {
        "Claude Code"
    } else if env("CURSOR_SESSION_ID").is_some() {
        "Cursor"
    } else if env("GEMINI_SESSION_ID").is_some() {
        "Gemini CLI"
    } else if env("KIRO_SESSION_ID").is_some() {
        "Kiro"
    } else if env("PI_SESSION_ID").is_some()
        || env("AI_AGENT").is_some_and(|v| v.eq_ignore_ascii_case("pi"))
        || env("PI_CODING_AGENT").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    {
        "Pi"
    } else {
        "Codex"
    };
    if inferred == "Claude Desktop"
        && provided.is_none_or(|s| {
            matches!(
                crate::bridge::client_id(s).as_str(),
                "claude-code" | "claude-desktop" | "anthropic-claude"
            )
        })
    {
        inferred
    } else {
        provided.unwrap_or(inferred)
    }
}
fn attention_kind(value: &str) -> Option<bool> {
    match value
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '-'], "_")
        .as_str()
    {
        "attention"
        | "needs_attention"
        | "needs_input"
        | "input"
        | "input_required"
        | "action_required"
        | "question"
        | "ask"
        | "approval"
        | "permission"
        | "permission_prompt"
        | "permission_request"
        | "permissionrequest"
        | "approval_required"
        | "approval_request"
        | "requires_approval"
        | "awaiting_approval"
        | "request_user_input"
        | "ask_user_question"
        | "user_input_required"
        | "needs_user_input"
        | "waiting_for_user"
        | "waiting_for_input"
        | "human_required"
        | "agent_needs_input"
        | "elicitation_url_dialog"
        | "elicitation_dialog" => Some(true),
        "completion" | "completed" | "done" | "success" | "progress" | "running" | "info"
        | "status" | "auth_success" => Some(false),
        _ => None,
    }
}
/// Only infer intent from prose if the producer did not send an authoritative kind.
/// A hook has already classified its raw reply before formatting and truncating it.
pub(crate) fn needs_attention(input: &Value) -> bool {
    first(input, &["notificationKind", "kind", "notification_type"])
        .and_then(attention_kind)
        .unwrap_or_else(|| {
            input["fallback"] != true
                && ["message", "detail"]
                    .iter()
                    .any(|key| input[*key].as_str().is_some_and(message::attention))
        })
}
/// Keep the MCP tool and recognition of its transcript in sync. A positively
/// identified action in a mixed status/help message wins over passive wording.
pub(crate) fn untyped_help(input: &Value) -> bool {
    needs_attention(input)
        || !["message", "detail"]
            .iter()
            .any(|key| input[*key].as_str().is_some_and(message::passive_status))
}

fn antigravity<'a>(source: &'a str, input: &Value, home: Option<PathBuf>) -> &'a str {
    if !source.eq_ignore_ascii_case("antigravity") {
        return source;
    }
    let Some(id) = first(input, &["conversationId"]) else {
        return source;
    };
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return source;
    }
    let Some(path) = first(input, &["transcriptPath"]) else {
        return source;
    };
    let Some(home) = home.filter(|p| p.is_absolute()) else {
        return source;
    };
    let actual = path
        .strip_prefix("~/")
        .map(|p| home.join(p))
        .unwrap_or_else(|| PathBuf::from(path));
    for (sub, label) in [
        ("antigravity-cli", "Antigravity CLI"),
        ("antigravity-ide", "Antigravity IDE"),
        ("antigravity", "Antigravity App"),
    ] {
        if actual
            == home
                .join(".gemini")
                .join(sub)
                .join("brain")
                .join(id)
                .join(".system_generated/logs/transcript.jsonl")
        {
            return label;
        }
    }
    source
}
fn request(opened: bool, input: &Value, source: &str) -> Option<(&'static str, Value)> {
    let event = first(input, &["hook_event_name", "hookEventName"])
        .unwrap_or(if opened { "" } else { "Stop" })
        .to_ascii_lowercase()
        .replace(['_', '-'], "");
    let conv = progress::conversation(input, source);
    let workspace = first(input, &["cwd", "workspace_path", "workspacePath"]);
    if opened {
        let reason = first(input, &["source"])?.to_ascii_lowercase();
        if event != "sessionstart" || !matches!(reason.as_str(), "startup" | "resume") {
            return None;
        }
        let mut doc = json!({"source":source,"conversationId":conv?});
        if let Some(w) = workspace {
            doc["workspacePath"] = json!(w);
        }
        return Some(("/agent/conversation/opened", doc));
    }
    if (source.to_ascii_lowercase().contains("antigravity") || source.eq_ignore_ascii_case("agy"))
        && input["fullyIdle"] != true
    {
        return None;
    }
    if matches!(
        event.as_str(),
        "userpromptsubmit" | "beforesubmitprompt" | "posttooluse" | "posttoolusefailure"
    ) {
        return progress::from_hook(&event, input, source, conv?);
    }
    let transcript = first(input, &["transcript_path", "transcriptPath"]);
    let (last, asked) = transcript
        .filter(|_| {
            matches!(
                event.as_str(),
                "stop" | "agentresponse" | "afteragentresponse"
            )
        })
        .and_then(|p| transcript::tail(Path::new(p)))
        .unwrap_or_default();
    let raw = first(
        input,
        &[
            "last_assistant_message",
            "last-assistant-message",
            "lastAssistantMessage",
            "assistant_message",
            "prompt_response",
            "assistant_response",
            "message",
            "text",
            "summary",
        ],
    )
    .or(last.as_deref())
    .unwrap_or("");
    let explicit = first(input, &["notificationKind", "notification_type", "kind"]);
    let attention = match event.as_str() {
        "sessionend" => false,
        "permissionrequest" | "approvalrequest" | "askuserquestion" | "requestuserinput" => true,
        "notification" => explicit
            .and_then(attention_kind)
            .unwrap_or_else(|| message::attention(raw)),
        _ => explicit
            .and_then(attention_kind)
            .unwrap_or_else(|| asked || message::attention(raw)),
    };
    // Idle and background status hooks are not task completions either.
    if event == "notification" && !attention {
        return None;
    }
    let permission = matches!(event.as_str(), "permissionrequest" | "approvalrequest")
        || explicit.is_some_and(progress::approval);
    // Do not forward tool arguments, command lines or policy details to a desktop or phone.
    let question_tool = first(input, &["tool_name", "toolName"])
        .is_some_and(|v| matches!(v, "AskUserQuestion" | "request_user_input"));
    let (summary, detail) = if permission && question_tool {
        (Some("请在当前会话中回答问题。".to_owned()), None)
    } else if permission {
        (Some("请在当前会话中确认操作权限。".to_owned()), None)
    } else {
        message::display(raw, attention)
    };
    let workspace = workspace
        .or_else(|| {
            input["workspace_roots"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .find(|s| !s.is_empty())
        })
        .or_else(|| {
            let mut roots = input["workspacePaths"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let first = roots.next()?;
            roots.all(|v| v == first).then_some(first)
        });
    let mut doc = json!({"source":source,"flashCount":4,"fallback":true,"createdAt":chrono::Utc::now().to_rfc3339()});
    for (key, val) in [
        ("message", summary.as_deref()),
        ("detail", detail.as_deref()),
        ("conversationId", conv),
        ("workspacePath", workspace),
        ("transcriptPath", transcript),
    ] {
        if let Some(val) = val {
            doc[key] = json!(val)
        }
    }
    if source == "Claude Desktop"
        && let Ok(id) = std::env::var("CLAUDE_CODE_HOST_SESSION_ID")
    {
        doc["hostSessionId"] = json!(id)
    }
    let turn = progress::turn(input);
    if let Some(turn) = turn {
        doc["turnId"] = json!(turn);
    }
    let mut request_id = progress::request_id(input).map(str::to_owned);
    if permission && request_id.is_none() {
        request_id = progress::pending_tool(input, source, transcript);
    }
    if attention {
        doc["notificationKind"] = json!("attention");
        doc["requestKind"] = json!(if permission && !question_tool {
            "approval"
        } else {
            "question"
        });
        if let Some(id) = &request_id {
            doc["requestId"] = json!(id);
        }
        if event == "stop" && asked {
            doc["followsAttention"] = json!(true);
        }
    }
    if attention
        && event != "stop"
        && let Some(request_id) = request_id
    {
        let category = if question_tool {
            "question"
        } else {
            event.as_str()
        };
        doc["deliveryId"] = json!(format!("{category}:{request_id}"));
    } else if permission && let Some(turn) = turn {
        // Codex supplies a turn id, but one turn may require several approvals.
        // Use only an opaque digest to distinguish operations with the same summary.
        let token =
            crate::bridge::content_version(&(turn, &input["tool_name"], &input["tool_input"]));
        let category = if question_tool {
            "question"
        } else {
            "approval"
        };
        doc["deliveryId"] = json!(format!("{category}:{token}"));
    }
    if matches!(
        event.as_str(),
        "stop" | "afteragentresponse" | "agentresponse"
    ) && conv.is_some()
        && let Some(turn) = turn
    {
        doc["deliveryId"] = json!(format!("stop:{turn}"))
    }
    Some(("/ding", doc))
}
pub(crate) fn run(profile: &Path, args: &[OsString], opened: bool) {
    let mut data = Vec::new();
    let mut cursor_submit = false;
    if std::io::stdin()
        .lock()
        .take(8_388_609)
        .read_to_end(&mut data)
        .is_ok()
        && data.len() <= 8_388_608
    {
        let input: Value = serde_json::from_slice(&data).unwrap_or(Value::Null);
        let requested = option(args, "--source").or_else(|| first(&input, &["agent_name"]));
        let source = source(requested, |k| std::env::var(k).ok());
        let source = antigravity(
            source,
            &input,
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
        );
        if let Some((route, body)) = request(opened, &input, source)
            && (!args.iter().any(|v| v == "--agent-progress") || route == progress::ROUTE)
        {
            cursor_submit = body["phase"] == "submitted" && source.eq_ignore_ascii_case("cursor");
            let watch = progress::Watch::new(&input, &body);
            let sent = if route == progress::ROUTE {
                progress::post(profile, &body)
            } else {
                crate::bridge::stdio::request(profile, "POST", route, &body)
                    .is_ok_and(|(status, _)| (200..300).contains(&status))
            };
            if sent && let Some(watch) = watch {
                let _ = watch.spawn(profile);
            }
        }
    }
    print!(
        "{}",
        if cursor_submit {
            r#"{"continue":true}"#
        } else if !opened && args.iter().any(|v| v == "--antigravity-hook") {
            r#"{"decision":"allow"}"#
        } else {
            "{}"
        }
    );
}
