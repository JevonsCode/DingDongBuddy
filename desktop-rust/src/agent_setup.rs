use crate::mcp::{
    Server,
    config::{self, Client},
};
use anyhow::{Context, Result};
use std::path::Path;

pub(crate) const ACKNOWLEDGED_REVISION: &str = "dingdong.agentApi.acknowledgedSetupRevision";
pub(crate) const ACCESS_SEEN: &str = "dingdong.onboarding.mcpAccessSeen";
pub(crate) const CURRENT_REVISION: i64 = 2;

pub(crate) fn needs_update(store: &crate::store::Store) -> bool {
    store
        .setting(ACKNOWLEDGED_REVISION)
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or_else(|| {
            if store.setting(ACCESS_SEEN).as_deref() == Some("true") {
                1
            } else {
                CURRENT_REVISION
            }
        })
        < CURRENT_REVISION
}

pub(crate) fn setup_prompt(exe: &Path, profile: &Path) -> String {
    // The native executable doubles as the GUI. Its stdio entry point requires --mcp.
    let profile = format!(r#"--profile "{}""#, profile.display());
    let exe = exe.display();
    match crate::locale::language_code() {
        "zh" => format!(
            r#"请将「{exe}」配置为当前 Agent 的用户级 STDIO MCP 服务 dingdong，参数为 --mcp {profile}。保留已有设置并验证 dingdong_bridge。若支持任务完成 Hook，用同一程序加 --notify-stop {profile} --source "<当前 Agent 名称>" 测试提醒。若 SessionStart 支持 startup 和 resume，添加 --acknowledge-session-start {profile} --source "<当前 Agent 名称>"，使打开对话时只核销该会话的提醒。"#
        ),
        "es" => format!(
            r#"Conecta «{exe}» como servidor MCP STDIO de usuario llamado dingdong con los argumentos --mcp {profile}. Conserva los ajustes existentes y verifica dingdong_bridge. Si el Agent admite hooks de finalización, prueba el aviso con el mismo ejecutable y --notify-stop {profile} --source "<nombre del Agent>". Si SessionStart admite startup y resume, añade --acknowledge-session-start {profile} --source "<nombre del Agent>" para confirmar solo los avisos de esa conversación."#
        ),
        _ => format!(
            r#"Connect “{exe}” as a user-level STDIO MCP server named dingdong with arguments --mcp {profile}. Preserve existing settings and verify dingdong_bridge. If the Agent supports completion hooks, test the alert with the same executable and --notify-stop {profile} --source "<current Agent name>". If SessionStart supports startup and resume, add --acknowledge-session-start {profile} --source "<current Agent name>" to acknowledge only that conversation’s reminders."#
        ),
    }
}

pub(crate) fn install(
    executable: &Path,
    profile: &Path,
    project: &Path,
    client: Client,
    preview: bool,
) -> Result<String> {
    let executable_text = executable.to_str().context("应用程序路径格式无效")?;
    let profile_text = profile.to_str().context("数据目录格式无效")?;
    let mut args = vec!["--mcp", "--profile", profile_text];
    if !client.global() {
        args.extend(["--workspace", project.to_str().context("项目目录格式无效")?]);
    }
    args.extend(["--agent", client.id()]);
    let body = serde_json::json!({"command":executable_text,"args":args});
    let server = Server::parse(&body.to_string(), "dingdong").map_err(anyhow::Error::msg)?;
    if preview {
        let plan = config::preview(&server, client, project).map_err(anyhow::Error::msg)?;
        if client == Client::Claude {
            let status = config::claude_status::preview(executable, profile, project)?;
            return Ok(format!("{plan}。{status}"));
        }
        return Ok(plan);
    }
    let installed = config::install(&server, client, project).map_err(anyhow::Error::msg)?;
    if client == Client::Claude {
        let note = config::claude_status::install(executable, profile, project)
            .unwrap_or_else(|e| format!("项目状态栏未写入：{e}"));
        return Ok(format!("{installed}。{note}"));
    }
    Ok(installed)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dev_preview_never_writes_project_or_client_files() -> Result<()> {
        let path = tempfile::tempdir()?;
        let profile = path.path().join("profile");
        let exe = path.path().join("DingDong DEV.exe");
        for client in [
            Client::Codex,
            Client::Claude,
            Client::ClaudeDesktop,
            Client::Cursor,
        ] {
            let root = path.path().join(client.id());
            std::fs::create_dir(&root)?;
            assert!(install(&exe, &profile, &root, client, true)?.contains("预计创建"));
            assert_eq!(std::fs::read_dir(&root)?.count(), 0);
            let target = root.join(client.config_path());
            std::fs::create_dir_all(target.parent().unwrap())?;
            let original = if client == Client::Codex {
                "# sentinel\n"
            } else {
                r#"{"mcpServers":{"original":{"command":"sentinel"}}}"#
            };
            std::fs::write(&target, original)?;
            let before = target.metadata()?.modified()?;
            install(&exe, &profile, &root, client, true)?;
            assert_eq!(std::fs::read_to_string(&target)?, original);
            assert_eq!(target.metadata()?.modified()?, before);
            if client == Client::Claude {
                assert!(!root.join(".claude").exists());
                std::fs::create_dir(root.join(".claude"))?;
                let status = root.join(".claude/settings.local.json");
                let user = r#"{"statusLine":{"type":"command","command":"keep"}}"#;
                std::fs::write(&status, user)?;
                assert!(install(&exe, &profile, &root, client, true)?.contains("保留原设置"));
                assert_eq!(std::fs::read_to_string(status)?, user);
            }
        }
        assert!(!profile.exists());
        Ok(())
    }
    #[test]
    fn directory_scope_in_process_args_matches_the_selected_client() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile = tmp.path().join("数据");
        let executable = tmp.path().join("DingDong DEV.exe");
        for (client, global) in [(Client::Cursor, false), (Client::ClaudeDesktop, true)] {
            let root = tmp.path().join(client.id());
            let config = root.join(client.config_path());
            std::fs::create_dir_all(config.parent().unwrap())?;
            std::fs::write(&config, r#"{"mcpServers":{"existing":{"command":"keep"}}}"#)?;
            install(&executable, &profile, &root, client, false)?;
            let doc: serde_json::Value = serde_json::from_reader(std::fs::File::open(config)?)?;
            assert_eq!(doc["mcpServers"]["existing"]["command"], "keep");
            let entry = &doc["mcpServers"]["dingdong"];
            assert_eq!(entry["command"], executable.to_str().unwrap());
            let expected = if global {
                serde_json::json!(["--mcp", "--profile", profile, "--agent", client.id()])
            } else {
                serde_json::json!([
                    "--mcp",
                    "--profile",
                    profile,
                    "--workspace",
                    root,
                    "--agent",
                    client.id()
                ])
            };
            assert_eq!(entry["args"], expected);
        }
        Ok(())
    }
}
