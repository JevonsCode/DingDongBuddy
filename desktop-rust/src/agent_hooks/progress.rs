//! A prompt hook can run alongside another hook that rejects the prompt.
//! Acknowledge only a matching new transcript record, never the hook alone.
use super::{IDS, first};
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) const ROUTE: &str = "/agent/conversation/progress";
const LIMIT: u64 = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(42);

pub(super) fn conversation<'a>(input: &'a Value, source: &str) -> Option<&'a str> {
    if source.eq_ignore_ascii_case("Cursor") {
        // Cursor may provide both. session_id changes when the editor reopens.
        first(input, &["conversation_id", "conversationId"]).or_else(|| first(input, IDS))
    } else {
        first(input, IDS)
    }
}
pub(super) fn turn(input: &Value) -> Option<&str> {
    first(
        input,
        &["turn_id", "turnId", "generation_id", "generationId"],
    )
}
pub(super) fn request_id(input: &Value) -> Option<&str> {
    first(
        input,
        &[
            "tool_use_id",
            "toolUseId",
            "request_id",
            "requestId",
            "call_id",
            "callId",
        ],
    )
}
pub(super) fn approval(kind: &str) -> bool {
    matches!(
        kind.trim()
            .to_ascii_lowercase()
            .replace([' ', '-'], "_")
            .as_str(),
        "permission"
            | "permission_prompt"
            | "permission_request"
            | "permissionrequest"
            | "approval"
            | "approval_request"
            | "approval_required"
            | "requires_approval"
            | "awaiting_approval"
    )
}
fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn metadata(
    source: &str,
    id: &str,
    phase: &str,
    created_at: &str,
    turn: Option<&str>,
    request: Option<&str>,
) -> Value {
    let mut doc = json!({"source":source,"conversationId":id,"phase":phase,"createdAt":created_at});
    if let Some(v) = turn {
        doc["turnId"] = json!(v)
    }
    if let Some(v) = request {
        doc["requestId"] = json!(v)
    }
    doc
}

pub(super) fn from_hook(
    event: &str,
    input: &Value,
    source: &str,
    id: &str,
) -> Option<(&'static str, Value)> {
    let (phase, request) = match event {
        "userpromptsubmit" | "beforesubmitprompt" => ("submitted", None),
        // Also accept explicitly configured tool receipts. The default install
        // does not launch DingDong for every tool run.
        // A failed execution is still evidence the permission prompt ended.
        "posttooluse" | "posttoolusefailure" => ("resolved", Some(request_id(input)?)),
        _ => return None,
    };
    Some((
        ROUTE,
        metadata(source, id, phase, &now(), turn(input), request),
    ))
}

// The regular bridge allows slow MCP calls to take 12 seconds. A progress
// signal gets a short loopback-only deadline and never changes hook decisions.
pub(super) fn post(profile: &Path, doc: &Value) -> bool {
    let Some(port) = fs::read_to_string(profile.join("api-port"))
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|p| *p != 0)
    else {
        return false;
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .timeout_global(Some(Duration::from_millis(300)))
        .max_redirects(0)
        .build()
        .into();
    agent
        .post(format!("http://127.0.0.1:{port}{ROUTE}"))
        .send_json(doc)
        .is_ok_and(|r| r.status().is_success())
}

fn local_size(path: &Path) -> Option<u64> {
    if !path.is_absolute() || path.extension()? != "jsonl" {
        return None;
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Some(m.len()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(0),
        _ => None,
    }
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.trim().replace("\r\n", "\n").as_bytes()).into()
}

// On Windows, Command can inherit every inheritable handle in the parent,
// even with Stdio::null() for both output streams. In the short-lived hook
// process, prevent the observer from keeping the client's pipes open. The
// parent still writes its normal JSON reply on those same handles.
#[cfg(windows)]
fn isolate_hook_stdio() -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        if !handle.is_null()
            && handle != INVALID_HANDLE_VALUE
            && unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Only the local child receives this struct through an anonymous pipe.
/// The transcript path and prompt fingerprint never appear in HTTP or argv.
#[derive(Serialize, Deserialize)]
pub(super) struct Watch {
    source: String,
    id: String,
    turn: Option<String>,
    request: Option<String>,
    created_at: String,
    fingerprint: Option<[u8; 32]>,
    file: PathBuf,
    offset: u64,
}

impl Watch {
    pub(super) fn new(input: &Value, doc: &Value) -> Option<Self> {
        let source = doc["source"].as_str()?;
        if !matches!(
            crate::bridge::client_id(source).as_str(),
            "codex" | "claude-code" | "claude-desktop" | "cursor"
        ) {
            return None;
        }
        let (fingerprint, request) = if doc["phase"] == "submitted" {
            (
                Some(digest(first(
                    input,
                    &["prompt", "user_prompt", "userPrompt"],
                )?)),
                None,
            )
        } else if doc["notificationKind"] == "attention" {
            (None, Some(doc["requestId"].as_str()?.to_owned()))
        } else {
            return None;
        };
        let file = PathBuf::from(first(input, &["transcript_path", "transcriptPath"])?);
        Some(Self {
            source: source.into(),
            id: doc["conversationId"].as_str()?.into(),
            turn: doc["turnId"].as_str().map(str::to_owned),
            request,
            created_at: doc["createdAt"].as_str()?.into(),
            fingerprint,
            offset: local_size(&file)?,
            file,
        })
    }
    pub(super) fn spawn(self, profile: &Path) -> io::Result<()> {
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg("--observe-submission")
            .arg("--profile")
            .arg(profile)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            isolate_hook_stdio()?;
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let mut worker = cmd.spawn()?;
        let pipe = worker
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("missing observer pipe"))?;
        serde_json::to_writer(pipe, &self)?;
        // The hook must return before the client can append its user record.
        drop(worker);
        Ok(())
    }

    fn check(&self, v: &Value) -> Option<&'static str> {
        let p = &v["payload"];
        if let Some(ts) = v["timestamp"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            && let Ok(start) = chrono::DateTime::parse_from_rfc3339(&self.created_at)
            && ts.timestamp_millis() < start.timestamp_millis() - 2000
        {
            return None;
        }
        if first(v, IDS).is_some_and(|id| id != self.id)
            || self
                .turn
                .as_deref()
                .is_some_and(|id| turn(p).or_else(|| turn(v)).is_some_and(|t| t != id))
        {
            return None;
        }
        if let Some(request) = self.request.as_deref() {
            return receipt(v, request);
        }
        let fingerprint = self.fingerprint?;
        let m = &v["message"];
        let content = match crate::bridge::client_id(&self.source).as_str() {
            "codex" if v["type"] == "event_msg" && p["type"] == "user_message" => &p["message"],
            "codex"
                if v["type"] == "response_item"
                    && p["type"] == "message"
                    && p["role"] == "user" =>
            {
                &p["content"]
            }
            "claude-code" | "claude-desktop"
                if v["type"] == "user"
                    && m["role"] == "user"
                    && v["isMeta"] != true
                    && v["isSidechain"] != true
                    && v["toolUseResult"].is_null()
                    && v["origin"]["kind"]
                        .as_str()
                        .is_none_or(|kind| kind == "human") =>
            {
                &m["content"]
            }
            "cursor" if v["role"] == "user" => &m["content"],
            _ => return None,
        };
        let matches_prompt = |s: &str| {
            digest(s) == fingerprint
                || self.source.eq_ignore_ascii_case("Cursor")
                    && s.trim_end()
                        .strip_suffix("</user_query>")
                        .and_then(|s| s.rsplit_once("<user_query>"))
                        .is_some_and(|(_, user)| digest(user) == fingerprint)
        };
        let matches = if let Some(s) = content.as_str() {
            matches_prompt(s)
        } else {
            let parts = content.as_array()?;
            if parts.iter().any(|x| x["type"] == "tool_result") {
                return None;
            }
            let text = parts
                .iter()
                .filter(|x| matches!(x["type"].as_str(), Some("input_text" | "text")))
                .filter_map(|x| x["text"].as_str())
                .collect::<Vec<_>>();
            text.iter().any(|s| matches_prompt(s)) || matches_prompt(&text.join("\n"))
        };
        matches.then_some("continued")
    }

    fn result(&self, phase: &str) -> Value {
        // Reuse the exact original cutoff even when the confirmation arrives
        // after another reminder. An approval instead uses the specific call ID.
        let at = if matches!(phase, "continued" | "failed") {
            self.created_at.clone()
        } else {
            now()
        };
        metadata(
            &self.source,
            &self.id,
            phase,
            &at,
            self.turn.as_deref(),
            self.request.as_deref(),
        )
    }

    fn poll(&mut self, pending: &mut Vec<u8>) -> io::Result<Option<Value>> {
        let size = local_size(&self.file).ok_or_else(|| io::Error::other("invalid transcript"))?;
        if size < self.offset || size - self.offset + pending.len() as u64 > LIMIT {
            return Err(io::Error::other("transcript replaced or record too large"));
        }
        if size == self.offset {
            return Ok(None);
        }
        let mut file = File::open(&self.file)?;
        file.seek(SeekFrom::Start(self.offset))?;
        self.offset += file.take(size - self.offset).read_to_end(pending)? as u64;
        let mut start = 0;
        for (end, _) in pending.iter().enumerate().filter(|(_, c)| **c == b'\n') {
            if let Ok(record) = serde_json::from_slice::<Value>(&pending[start..end]) {
                if let Some(phase) = self.check(&record) {
                    return Ok(Some(self.result(phase)));
                }
                let p = &record["payload"];
                if p["type"] == "task_started"
                    && self
                        .turn
                        .as_deref()
                        .is_some_and(|t| turn(p).is_some_and(|id| id != t))
                {
                    return Err(io::Error::other("turn replaced"));
                }
            }
            start = end + 1;
        }
        pending.drain(..start);
        if !pending.is_empty()
            && let Ok(record) = serde_json::from_slice::<Value>(pending)
            && let Some(phase) = self.check(&record)
        {
            return Ok(Some(self.result(phase)));
        }
        Ok(None)
    }
}

fn receipt(record: &Value, request: &str) -> Option<&'static str> {
    let p = &record["payload"];
    if record["type"] == "response_item"
        && matches!(
            p["type"].as_str(),
            Some("function_call_output" | "custom_tool_call_output")
        )
        && p["call_id"] == request
    {
        return Some("resolved");
    }
    if record["type"] == "user" && record["isSidechain"] != true {
        record["message"]["content"]
            .as_array()?
            .iter()
            .find(|x| x["type"] == "tool_result" && x["tool_use_id"] == request)?;
        return Some("resolved");
    }
    None
}

// PermissionRequest can omit tool_use_id. Match only a unique pending call
// from the same turn. No tool name, arguments or result leave this function.
pub(super) fn pending_tool(
    input: &Value,
    source: &str,
    transcript: Option<&str>,
) -> Option<String> {
    let client = crate::bridge::client_id(source);
    let codex = client == "codex";
    if !codex && !matches!(client.as_str(), "claude-code" | "claude-desktop") {
        return None;
    }
    let name = first(input, &["tool_name", "toolName"])?;
    let args = input.get("tool_input")?.as_object()?;
    let path = Path::new(transcript?);
    let size = local_size(path)?;
    let mut file = File::open(path).ok()?;
    let offset = size.saturating_sub(1_048_576);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.take(size - offset).read_to_end(&mut bytes).ok()?;
    let mut candidates = Vec::<String>::new();
    let mut in_turn = false;
    for line in bytes.split(|x| *x == b'\n').skip(usize::from(offset != 0)) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if first(&v, IDS).is_some_and(|id| Some(id) != conversation(input, source)) {
            return None;
        }
        let p = &v["payload"];
        if codex && (v["type"] == "turn_context" || p["type"] == "task_started") {
            if p["type"] == "task_started" || !in_turn {
                candidates.clear()
            }
            in_turn = turn(p) == Some(turn(input)?);
        }
        if !codex
            && v["type"] == "user"
            && v["isMeta"] != true
            && v["isSidechain"] != true
            && !v["message"]["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "tool_result"))
        {
            candidates.clear();
            in_turn = true;
        }
        if !in_turn {
            continue;
        }
        candidates.retain(|id| receipt(&v, id).is_none());
        if codex && v["type"] == "response_item" && p["type"] == "function_call" {
            let decoded;
            let actual = if let Some(s) = p["arguments"].as_str() {
                decoded = serde_json::from_str::<Value>(s).unwrap_or_default();
                &decoded
            } else {
                &p["arguments"]
            };
            let exact = p["name"] == name && actual.as_object() == Some(args);
            let shell = name == "Bash"
                && p["name"] == "exec_command"
                && actual["cmd"].is_string()
                && args.get("command") == actual.get("cmd");
            if (exact || shell)
                && let Some(id) = first(p, &["call_id"])
            {
                candidates.push(id.to_owned())
            }
        } else if !codex
            && v["type"] == "assistant"
            && v["isSidechain"] != true
            && let Some(parts) = v["message"]["content"].as_array()
        {
            for part in parts {
                if part["type"] == "tool_use"
                    && part["name"] == name
                    && part["input"].as_object() == Some(args)
                    && let Some(id) = first(part, &["id"])
                {
                    candidates.push(id.to_owned())
                }
            }
        }
    }
    if in_turn && candidates.len() == 1 {
        candidates.pop()
    } else {
        None
    }
}

pub(crate) fn observe(profile: &Path) {
    let Ok(mut job) = serde_json::from_reader::<_, Watch>(io::stdin().lock().take(64 * 1024))
    else {
        return;
    };
    let mut pending = Vec::new();
    let start = Instant::now();
    while start.elapsed() < TIMEOUT {
        match job.poll(&mut pending) {
            Ok(Some(body)) => {
                post(profile, &body);
                return;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        let ms = if start.elapsed() < Duration::from_secs(3) {
            120
        } else {
            600
        };
        std::thread::sleep(Duration::from_millis(ms));
    }
    // Only release this submit's temporary hold. Never close a reminder
    // when another hook blocked the prompt or the log was unavailable.
    if job.fingerprint.is_some() {
        post(profile, &job.result("failed"));
    }
}
