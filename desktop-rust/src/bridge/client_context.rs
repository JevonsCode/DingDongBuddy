use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

fn small_file(path: &Path, limit: u64) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() || file.metadata().ok()?.len() > limit {
        return None;
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= limit).then_some(text)
}
fn public_origin(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_matches('"');
    if let Ok(mut url) = url::Url::parse(raw) {
        if !matches!(url.scheme(), "http" | "https" | "ssh" | "git") || url.host().is_none() {
            return None;
        }
        url.set_password(None).ok()?;
        url.set_username("").ok()?;
        url.set_fragment(None);
        url.set_query(None);
        return Some(url.into());
    }
    let (_, tail) = raw.split_once('@')?;
    let (host, path) = tail.split_once(':')?;
    if host.is_empty()
        || path.is_empty()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
    {
        return None;
    }
    let mut url =
        url::Url::parse(&format!("ssh://{host}/{}", path.trim_start_matches('/'))).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}
fn repository(workspace: &Path) -> Option<String> {
    if !workspace.is_absolute() {
        return None;
    }
    let dot = workspace
        .ancestors()
        .map(|p| p.join(".git"))
        .find(|p| p.exists())?;
    let mut git_dir = if dot.is_file() {
        let info = small_file(&dot, 4096)?;
        let dir = info.trim().strip_prefix("gitdir:")?.trim();
        dot.parent()?.join(dir)
    } else {
        dot
    };
    if let Some(common) = small_file(&git_dir.join("commondir"), 4096) {
        git_dir = git_dir.join(common.trim());
    }
    let config = small_file(&git_dir.join("config"), 256 * 1024)?;
    let mut origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            origin = line.eq_ignore_ascii_case("[remote \"origin\"]");
            continue;
        }
        if origin
            && let Some((name, value)) = line.split_once('=')
            && name.trim().eq_ignore_ascii_case("url")
        {
            return public_origin(value);
        }
    }
    None
}
fn return_client(raw: &str) -> Option<&'static str> {
    let key = raw.trim().to_lowercase().replace([' ', '_'], "-");
    match key.as_str() {
        "codex-cli" => Some("codex-cli"),
        "codex-app" | "codex-desktop" => Some("codex-desktop"),
        "claude-code" | "claude-code-mcp" | "claude-code-cli" => Some("claude-code"),
        "claude-desktop" => Some("claude-desktop"),
        "gemini-cli" => Some("gemini-cli"),
        "opencode-cli" => Some("opencode-cli"),
        "github-copilot-cli" | "copilot-cli" => Some("copilot-cli"),
        "kiro-cli" => Some("kiro-cli"),
        "cursor" | "cursor-vscode" => Some("cursor"),
        _ => None,
    }
}
pub(super) struct ClientContext(Value);
impl ClientContext {
    pub fn detect(args: &[OsString]) -> Self {
        let param = |name: &str| {
            args.iter()
                .position(|s| s == name)
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.to_str())
                .filter(|v| !v.trim().is_empty())
                .map(str::to_owned)
        };
        let env = |k| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let codex = env("CODEX_THREAD_ID");
        let source = param("--agent")
            .or_else(|| env("DINGDONG_AGENT_SOURCE"))
            .or_else(|| codex.as_ref().map(|_| "Codex".to_owned()));
        let conversation = param("--conversation")
            .or_else(|| env("DINGDONG_CONVERSATION_ID"))
            .or(codex);
        let path = param("--workspace")
            .or_else(|| env("DINGDONG_WORKSPACE"))
            .or_else(|| env("CLAUDE_PROJECT_DIR"))
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok());
        let repo = path.as_deref().and_then(repository);
        Self(
            json!({"source":source,"workspacePath":path,"conversationId":conversation,"repositoryUrl":repo}),
        )
    }
    pub(super) fn initialize(&mut self, params: &Value) {
        self.0["returnClient"] = json!(
            params["clientInfo"]["name"]
                .as_str()
                .and_then(return_client)
        );
        if self.0["source"]
            .as_str()
            .map(|s| !s.is_empty())
            .unwrap_or(false)
        {
            return;
        }

        let client_name = params
            .get("clientInfo")
            .and_then(|info| info.get("name"))
            .and_then(|name| name.as_str())
            .map(|name| name.to_ascii_lowercase().replace([' ', '_'], "-"))
            .unwrap_or_default();

        let known = match client_name.as_str() {
            "claude-code" | "claude-code-mcp" => "claude-code",
            "codex" | "codex-mcp-client" | "codex-cli" | "codex-app" => "codex",
            "cursor" | "cursor-vscode" => "cursor",
            "gemini-cli" => "gemini-cli",
            "qwen-code" => "qwen-code",
            "opencode" => "opencode",
            "kiro" => "kiro",
            "claude-desktop" => "claude-desktop",
            "github-copilot-cli" | "copilot-cli" => "copilot-cli",
            "antigravity" => "antigravity",
            "antigravity-cli" => "antigravity-cli",
            _ => "",
        };

        if !known.is_empty() {
            self.0["source"] = serde_json::json!(known);
        }
    }
    pub(super) fn bind_notification(&self, args: &mut Value) {
        if args.get("conversationTarget").is_some() {
            return;
        }

        let Some(native) = self.0["returnClient"].as_str() else {
            return;
        };

        let Some(id) = self.0["conversationId"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };

        if args["conversationId"].as_str() != Some(id)
            || args["workspacePath"] != self.0["workspacePath"]
            || args["source"] != self.0["source"]
        {
            args["conversationTarget"] = json!({"client":"unknown"});
            return;
        }

        let family = |s: &str| match s
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '_'], "-")
            .as_str()
        {
            "codex" | "codex-app" | "codex-cli" | "codex-desktop" => "codex".to_owned(),
            "claude" | "claude-code" | "claude-code-cli" => "claude-code".to_owned(),
            "open-code" | "opencode" | "opencode-cli" => "opencode".to_owned(),
            k => k.to_owned(),
        };

        if let Some(source) = args["source"].as_str() {
            if family(source) != family(native) {
                args["conversationTarget"] = json!({"client":"unknown"});
                return;
            }
            if let Some(explicit) = return_client(source)
                && explicit != native
            {
                args["conversationTarget"] = json!({"client":"unknown"});
                return;
            }
        }

        args["conversationTarget"] = json!({
            "client": native,
            "conversationId": id,
            "workspacePath": self.0["workspacePath"]
        });
    }
    pub fn apply(&self, args: &mut Value) {
        for key in ["source", "workspacePath", "conversationId", "repositoryUrl"] {
            if args[key].as_str().is_none_or(|v| v.trim().is_empty())
                && let Some(value) = self.0[key].as_str()
            {
                // An explicitly selected workspace may have a different origin from the stdio process.
                if key == "repositoryUrl" && args["workspacePath"] != self.0["workspacePath"] {
                    continue;
                }
                args[key] = json!(value);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_worktree_origin_without_forwarding_credentials() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("main/.git");
        let work = root.path().join("work");
        fs::create_dir_all(repo.join("worktrees/work")).unwrap();
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(
            work.join(".git"),
            format!("gitdir: {}", repo.join("worktrees/work").display()),
        )
        .unwrap();
        fs::write(repo.join("worktrees/work/commondir"), "../..").unwrap();
        fs::write(repo.join("config"),"[remote \"origin\"]\nurl = https://user:private@example.invalid/aa/bb.git?token=private").unwrap();
        assert_eq!(
            repository(&work.join("src")).as_deref(),
            Some("https://example.invalid/aa/bb.git")
        );
        let ctx = ClientContext(
            json!({"source":"Codex","workspacePath":"A","repositoryUrl":"B","conversationId":"x"}),
        );
        let mut custom = json!({"workspacePath":"C"});
        ctx.apply(&mut custom);
        assert!(custom.get("repositoryUrl").is_none());
    }
    #[test]
    fn handshake_binding_is_exact_and_does_not_replace_supplied_target() {
        use super::*;

        let mut c = ClientContext(json!({
            "source": "codex",
            "workspacePath": "T:/QA/one",
            "conversationId": "qa-one"
        }));
        c.initialize(&json!({"clientInfo": {"name": "codex-cli"}}));

        let mut a = json!({});
        c.apply(&mut a);
        c.bind_notification(&mut a);
        assert_eq!(a["conversationTarget"]["client"], "codex-cli");
        assert_eq!(a["conversationTarget"]["conversationId"], "qa-one");

        let mut other = json!({"conversationId": "qa-other"});
        c.apply(&mut other);
        c.bind_notification(&mut other);
        assert_eq!(other["conversationTarget"]["client"], "unknown");

        let mut explicit = json!({
            "conversationTarget": {
                "client": "claude-desktop",
                "hostSessionId": "local_a"
            }
        });
        c.apply(&mut explicit);
        c.bind_notification(&mut explicit);
        assert_eq!(explicit["conversationTarget"]["hostSessionId"], "local_a");

        let mut c2 = ClientContext(json!({
            "source": "codex",
            "workspacePath": "T:/QA/one",
            "conversationId": "qa-one"
        }));
        c2.initialize(&json!({"clientInfo": {"name": "codex-mcp-client"}}));

        let mut generic = json!({});
        c2.apply(&mut generic);
        c2.bind_notification(&mut generic);
        assert!(generic.get("conversationTarget").is_none());
    }
}
