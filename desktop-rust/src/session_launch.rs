mod codex;
pub(crate) use codex::{ThreadFlags, notification_flags};
pub(crate) mod codex_rpc;
mod native;
#[cfg(test)]
mod tests;
pub(crate) use native::executable;
pub(crate) use native::{open_project, run};
use serde_json::Value;
use std::path::{Component, Path, PathBuf, Prefix};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Destination {
    Uri {
        scheme: &'static str,
        url: String,
        codex_id: Option<String>,
    },
    Cli {
        program: &'static str,
        args: Vec<String>,
        directory: PathBuf,
        codex_id: Option<String>,
    },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ReturnTarget {
    pub(crate) client: String,
    pub(crate) conversation: String,
    pub(crate) host_session: String,
    pub(crate) workspace: String,
    pub(crate) background: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Options {
    pub(crate) target: Option<Destination>,
    pub(crate) project: Option<PathBuf>,
    pub(crate) reason: &'static str,
}

pub(crate) fn safe_id(s: &str) -> bool {
    if s.is_empty() || s.len() > 256 {
        return false;
    }
    let first = s.as_bytes()[0];
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    for &b in s.as_bytes().iter() {
        if !b.is_ascii_alphanumeric() && b != b'-' && b != b'_' && b != b'.' && b != b':' {
            return false;
        }
    }
    true
}

fn uuid(s: &str) -> bool {
    if s.len() != 36 {
        return false;
    }
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if i == 8 || i == 13 || i == 18 || i == 23 {
            if b != b'-' {
                return false;
            }
        } else {
            if !b.is_ascii_hexdigit() {
                return false;
            }
        }
    }
    true
}

fn host_id(s: &str) -> bool {
    let prefix = b"local_";
    let bytes = s.as_bytes();
    if bytes.len() < 7 {
        return false;
    }
    if &bytes[0..6] != prefix {
        return false;
    }
    let tail = &bytes[6..];
    if tail.is_empty() || tail.len() > 64 {
        return false;
    }
    for &b in tail {
        if !b.is_ascii_alphanumeric() && b != b'-' {
            return false;
        }
    }
    true
}

fn local_directory(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.len() > 32767 {
        return None;
    }
    if raw.chars().any(|c| c.is_control()) {
        return None;
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return None;
    }
    if cfg!(windows) {
        match path.components().next() {
            Some(Component::Prefix(v)) => match v.kind() {
                Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {}
                _ => return None,
            },
            _ => return None,
        }
    }
    path.is_dir().then(|| path.to_owned())
}

fn client_name(raw: &str, source: &str) -> String {
    let normalize = |s: &str| -> String { s.trim().to_lowercase().replace(' ', "-") };

    if !raw.is_empty() {
        if raw.trim().eq_ignore_ascii_case("Claude Code")
            || (raw.trim().eq_ignore_ascii_case("codex") && raw.trim() != "codex")
        {
            return String::new();
        }
        let normalized = normalize(raw);
        match normalized.as_str() {
            "codex" | "codex-app" => return "codex-desktop".to_string(),
            "kiro" => return "kiro-cli".to_string(),
            "claude-code-cli" => return "claude-code".to_string(),
            "github-copilot-cli" => return "copilot-cli".to_string(),
            _ => return normalized,
        }
    }

    if source.trim().eq_ignore_ascii_case("Claude Code") {
        return String::new();
    }
    let normalized_source = normalize(source);
    match normalized_source.as_str() {
        "codex-app" => "codex-desktop".into(),
        "claude-code-cli" => "claude-code".into(),
        "github-copilot-cli" => "copilot-cli".into(),
        "claude-desktop" | "cursor" | "pi" | "claude-code" | "codex-desktop" | "codex-cli"
        | "opencode-cli" | "gemini-cli" | "kiro-cli" | "copilot-cli" | "antigravity-cli"
        | "grok-build" => normalized_source,
        _ => String::new(),
    }
}

pub(crate) fn from_row(
    document: &str,
    saved_client: &str,
    saved_conversation: &str,
    saved_project: &str,
    source: &str,
) -> ReturnTarget {
    let doc = serde_json::from_str::<Value>(document).unwrap_or(Value::Null);
    let n = &doc["conversationTarget"];
    fn first(v: &Value, k: &str, f: &str) -> String {
        v[k].as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(f.trim())
            .to_owned()
    }
    ReturnTarget {
        client: client_name(&first(n, "client", saved_client), source),
        conversation: first(n, "conversationId", saved_conversation),
        host_session: first(n, "hostSessionId", ""),
        workspace: first(n, "workspacePath", saved_project),
        background: n["isSubagent"] == true
            || n["ephemeral"] == true
            || !first(n, "parentThreadId", "").is_empty(),
    }
}

fn cli(client: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match client {
        "claude-code" => ("claude", &["--resume"]),
        "codex-cli" => ("codex", &["resume"]),
        "gemini-cli" => ("gemini", &["--resume"]),
        "kiro-cli" => ("kiro-cli", &["chat", "--resume-id"]),
        "opencode-cli" => ("opencode", &["--session"]),
        "copilot-cli" => ("copilot", &["--resume"]),
        "grok-build" => ("grok", &["--resume"]),
        "antigravity-cli" => ("agy", &["--conversation"]),
        "pi" => ("pi", &["--session"]),
        _ => return None,
    })
}

fn exact_cli_id(client: &str, id: &str) -> bool {
    if !safe_id(id) {
        return false;
    }

    if id.eq_ignore_ascii_case("latest")
        || id.eq_ignore_ascii_case("last")
        || id.eq_ignore_ascii_case("most-recent")
    {
        return false;
    }

    match client {
        "claude-code" | "gemini-cli" | "codex-cli" | "pi" => uuid(id),
        "opencode-cli" => id.starts_with("ses_") && id.len() > 4,
        _ => true,
    }
}

fn destination(t: &ReturnTarget, project: Option<&Path>) -> Option<Destination> {
    let id = t.conversation.as_str();

    match t.client.as_str() {
        "codex-desktop" => uuid(id).then(|| Destination::Uri {
            scheme: "codex",
            url: format!("codex://threads/{id}"),
            codex_id: Some(id.into()),
        }),
        "claude-desktop" => {
            let h = &t.host_session;
            host_id(h).then(|| Destination::Uri {
                scheme: "claude",
                url: format!("claude://code/continue?session={h}"),
                codex_id: None,
            })
        }
        "cursor" => id
            .strip_prefix("bc-")
            .filter(|x| {
                !x.is_empty()
                    && x.len() < 126
                    && x.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            .map(|_| Destination::Uri {
                scheme: "cursor",
                url: format!("cursor://anysphere.cursor-deeplink/background-agent?bcId={id}"),
                codex_id: None,
            }),
        _ => {
            let (program, flags) = cli(&t.client)?;
            let directory = project?.to_path_buf();

            if !exact_cli_id(&t.client, id) {
                return None;
            }

            let mut args: Vec<String> = flags.iter().map(|s| s.to_string()).collect();
            args.push(id.into());

            Some(Destination::Cli {
                program,
                args,
                directory,
                codex_id: (t.client == "codex-cli").then(|| id.to_owned()),
            })
        }
    }
}

pub(crate) fn options(t: &ReturnTarget) -> Options {
    let project = local_directory(&t.workspace);
    if t.background {
        return Options {
            target: None,
            project,
            reason: "后台任务无法在客户端恢复",
        };
    }

    let target = destination(t, project.as_deref());
    let reason = if target.is_some() {
        "已记录客户端提供的会话标识。"
    } else if cli(&t.client).is_some() && project.is_none() {
        "会话需要可用的本地项目目录。"
    } else if t.client.is_empty() {
        "此提醒没有明确的客户端信息。请在发出提醒的客户端查看任务。"
    } else if matches!(
        t.client.as_str(),
        "codex-desktop" | "claude-desktop" | "cursor"
    ) || cli(&t.client).is_some()
    {
        "此提醒缺少可恢复的会话标识。请在原客户端查找此任务。"
    } else {
        "请在原客户端按会话标识查找此任务。"
    };
    Options {
        target,
        project,
        reason,
    }
}

fn checked_options(t: &ReturnTarget, available: impl FnOnce(&Destination) -> bool) -> Options {
    let mut choice = options(t);
    if let Some(dest) = &choice.target
        && !available(dest)
    {
        choice.target = None;
        choice.reason = "本机缺少对应的客户端或命令行工具。请在原客户端查看任务。";
    }
    choice
}

/// Run off the UI thread. Directory or PATH entries can be on slow volumes.
pub(crate) fn local_options(t: &ReturnTarget) -> Options {
    checked_options(t, native::available)
}

impl crate::store::Store {
    pub(crate) fn activity_return(
        &self,
        id: i64,
    ) -> anyhow::Result<crate::session_launch::ReturnTarget> {
        let row = self.db.query_row(
            "SELECT coalesce(x.document,'{}'),coalesce(n.client,''),coalesce(n.conversation,''),coalesce(n.workspace,''),a.source FROM activity a LEFT JOIN reminder_events n ON n.id=a.id LEFT JOIN activity_context x ON x.id=a.id WHERE a.id=?1",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, String>(4)?)),
        )?;
        Ok(crate::session_launch::from_row(
            &row.0, &row.1, &row.2, &row.3, &row.4,
        ))
    }
}
