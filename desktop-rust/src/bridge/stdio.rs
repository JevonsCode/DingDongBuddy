use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    time::Duration,
};

fn tool(name: &str, description: &str, properties: &[(&str, &str)], required: &[&str]) -> Value {
    let mut fields = Map::new();
    for (key, ty) in properties {
        fields.insert((*key).into(), json!({"type":ty}));
    }
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":fields,"required":required}})
}
fn notify_tool(mut definition: Value) -> Value {
    definition["inputSchema"]["properties"]["notificationKind"]["description"] = json!(
        "默认 attention，表示需要用户操作。普通任务完成由客户端回调记录，手动上报完成请明确传 completion。"
    );
    let fields = &mut definition["inputSchema"]["properties"];
    fields["requestId"]["description"] =
        json!("客户端提供的原请求标识。重投时保持不变，不能用本次投递号代替。");
    fields["turnId"]["description"] = json!("客户端提供的原会话轮次标识。没有可靠标识时省略。");
    fields["requestKind"]["description"] = json!("普通提问使用 question，操作授权使用 approval。");
    fields["createdAt"]["description"] = json!("原事件的 RFC 3339 时间，重投时沿用原值。");
    definition["inputSchema"]["properties"]["conversationTarget"] = json!({
        "type": "object",
        "description": "仅传入客户端提供的准确绑定。不清楚时省略。",
        "properties": {
            "client": {
                "type": "string",
                "description": "原生客户端标识，如 codex-cli、codex-desktop 或 claude-code"
            },
            "conversationId": {
                "type": "string"
            },
            "hostSessionId": {
                "type": "string",
                "description": "Claude Desktop 的本机会话标识"
            },
            "workspacePath": {
                "type": "string"
            },
            "isSubagent": {
                "type": "boolean"
            },
            "ephemeral": {
                "type": "boolean"
            },
            "parentThreadId": {
                "type": "string"
            }
        },
        "required": ["client"]
    });
    definition
}
fn tools() -> Vec<Value> {
    let context = [
        ("source", "string"),
        ("workspacePath", "string"),
        ("repositoryUrl", "string"),
        ("conversationId", "string"),
    ];
    let scoped = |extra: &[(&'static str, &'static str)]| {
        context.iter().chain(extra).copied().collect::<Vec<_>>()
    };
    vec![
        tool(
            "dingdong_bridge",
            "每个任务开始时加载当前范围的提示词、Skill 目录和 MCP 引用。完整快照替换此前的目录，只有保留了完整快照才传 knownHash。",
            &scoped(&[
                ("task", "string"),
                ("taskContext", "string"),
                ("acceptDelta", "boolean"),
                ("knownHash", "string"),
                ("expand", "string"),
            ]),
            &[],
        ),
        tool(
            "dingdong_load_skill",
            "加载与任务匹配且已启用的 Skill。仅在完整正文仍在上下文时提交 knownVersion。",
            &scoped(&[
                ("id", "string"),
                ("name", "string"),
                ("knownVersion", "string"),
            ]),
            &[],
        ),
        tool(
            "dingdong_read_skill_file",
            "读取匹配范围内 Skill 的单个附件，支持 UTF-8 或 Base64。",
            &scoped(&[("id", "string"), ("name", "string"), ("path", "string")]),
            &["path"],
        ),
        tool(
            "dingdong_confirm_mcp_use",
            "工具完成确认，使用实际服务器限定名称；仅列出或检查工具不算完成。",
            &scoped(&[
                ("id", "string"),
                ("serverName", "string"),
                ("toolName", "string"),
            ]),
            &["serverName", "toolName"],
        ),
        notify_tool(tool(
            "dingdong_notify",
            "仅在确实需要人确认、授权、补充信息或接手时调用，说明具体操作。同一请求只通知一次。用户指定的事件用 reminderId。",
            &scoped(&[
                ("message", "string"),
                ("detail", "string"),
                ("reminderId", "string"),
                ("kind", "string"),
                ("notificationKind", "string"),
                ("turnId", "string"),
                ("requestId", "string"),
                ("requestKind", "string"),
                ("deliveryId", "string"),
                ("createdAt", "string"),
                ("sound", "string"),
                ("fallback", "boolean"),
            ]),
            &[],
        )),
        tool("dingdong_list_reminders", "列出本地提醒配置。", &[], &[]),
        tool(
            "dingdong_upsert_reminder",
            "新建或修改指定提醒。",
            &[
                ("id", "string"),
                ("name", "string"),
                ("description", "string"),
                ("kind", "string"),
                ("enabled", "boolean"),
                ("sound", "string"),
                ("customSoundPath", "string"),
                ("style", "string"),
                ("color", "string"),
                ("toPhone", "boolean"),
                ("temporary", "boolean"),
            ],
            &["id", "name"],
        ),
        tool(
            "dingdong_import_reminder_sound",
            "导入用户选定的本机 PCM WAV 铃声，最多 15 秒、5 MiB。",
            &[("name", "string"), ("path", "string")],
            &["name", "path"],
        ),
        tool(
            "dingdong_delete_reminder",
            "删除指定的自定义提醒。",
            &[("id", "string")],
            &["id"],
        ),
        tool(
            "dingdong_set_reminder_sounds",
            "按用户选择保存完成和需处理提醒的声音。",
            &[("completionSound", "string"), ("attentionSound", "string")],
            &[],
        ),
    ]
}

#[cfg(test)]
#[test]
fn notifications_expose_correlation_fields_to_mcp_callers() {
    let tools = tools();
    let notify = tools
        .iter()
        .find(|item| item["name"] == "dingdong_notify")
        .unwrap();
    for name in [
        "conversationId",
        "turnId",
        "requestId",
        "requestKind",
        "deliveryId",
        "createdAt",
    ] {
        assert_eq!(
            notify["inputSchema"]["properties"][name]["type"], "string",
            "{name}"
        );
    }
}

pub(super) fn visible_tools(profile: &Path) -> Vec<Value> {
    let mut available = tools();
    // The first MCP handshake can predate desktop setup. Once a profile
    // exists, re-read it on every list; stale clients are gated at HTTP too.
    if profile.join("dingdong.sqlite3").is_file() {
        let Ok(store) = crate::store::Store::reader(profile) else {
            return vec![];
        };
        let modules = super::Modules::load(&store);
        available.retain(|tool| match tool["name"].as_str() {
            Some("dingdong_bridge") => modules.library || modules.notifications,
            Some(
                "dingdong_load_skill" | "dingdong_read_skill_file" | "dingdong_confirm_mcp_use",
            ) => modules.library,
            _ => modules.notifications,
        });
    }
    available
}

pub(crate) fn request(
    profile: &Path,
    method: &str,
    path: &str,
    input: &Value,
) -> Result<(u16, Value)> {
    let raw = std::fs::read_to_string(profile.join("api-port"))
        .context("请先打开同一数据目录的 DingDong")?;
    let port = raw.trim().parse::<u16>()?;
    ensure!(port > 0, "本地服务端口无效");
    let mut url = url::Url::parse(&format!("http://127.0.0.1:{port}{path}"))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(12)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = if method == "GET" {
        if let Some(o) = input.as_object() {
            let mut query = url.query_pairs_mut();
            for (k, v) in o {
                if let Some(s) = v.as_str() {
                    query.append_pair(k, s);
                }
            }
        }
        agent.get(url.as_str()).call()?
    } else {
        agent.post(url.as_str()).send_json(input)?
    };
    let status = response.status().as_u16();
    let value = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_json()?;
    Ok((status, value))
}
fn call(
    profile: &Path,
    params: &Value,
    context: &super::client_context::ClientContext,
) -> Result<(u16, Value)> {
    let mut args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    ensure!(args.is_object(), "工具参数必须是 JSON 对象");
    let (method, path) = match params["name"].as_str() {
        Some("dingdong_bridge") => ("POST", "/agent/bridge"),
        Some("dingdong_load_skill") => ("GET", "/agent/skills/load"),
        Some("dingdong_read_skill_file") => ("GET", "/agent/skills/file"),
        Some("dingdong_confirm_mcp_use") => ("GET", "/agent/mcps/confirm-use"),
        Some("dingdong_notify") => ("POST", "/ding"),
        Some("dingdong_list_reminders") => ("GET", "/settings/reminders"),
        Some("dingdong_import_reminder_sound") => {
            args["action"] = json!("importSound");
            ("POST", "/settings/reminders")
        }
        Some("dingdong_delete_reminder") => {
            args["action"] = json!("delete");
            ("POST", "/settings/reminders")
        }
        Some("dingdong_upsert_reminder") => {
            args["action"] = json!("upsert");
            ("POST", "/settings/reminders")
        }
        Some("dingdong_set_reminder_sounds") => ("POST", "/settings/reminder-sounds"),
        _ => anyhow::bail!("未知工具"),
    };
    if path == "/ding" && args["conversationTarget"].is_object() {
        if args["source"]
            .as_str()
            .is_none_or(|source| source.trim().is_empty())
            && let Some(client) = args["conversationTarget"]["client"].as_str()
        {
            args["source"] = json!(client);
        }
    } else if path.starts_with("/agent/") || path == "/ding" {
        context.apply(&mut args);
    }
    if path == "/ding" {
        // This tool is for explicit requests for help. Only the generic HTTP
        // endpoint and automatic stop hook default to a completion.
        if ["notificationKind", "kind", "reminderId"]
            .iter()
            .all(|key| args[*key].as_str().is_none_or(|s| s.trim().is_empty()))
        {
            args["notificationKind"] = json!(if crate::agent_hooks::untyped_help(&args) {
                "attention"
            } else {
                "completion"
            });
        }
        context.bind_notification(&mut args);
    }
    request(profile, method, path, &args)
}
pub(crate) fn run(profile: &Path, args: &[std::ffi::OsString]) -> Result<()> {
    let mut context = super::client_context::ClientContext::detect(args);
    let input = io::stdin();
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in input.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                writeln!(
                    output,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}})
                )?;
                output.flush()?;
                continue;
            }
        };
        let Some(id) = req.get("id") else {
            continue;
        };
        let result = match req["method"].as_str() {
            Some("initialize") => {
                context.initialize(&req["params"]);
                let requested = req["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or_default();
                let version = match requested {
                    "2025-11-25" | "2025-06-18" | "2025-03-26" | "2024-11-05" => requested,
                    _ => "2025-11-25",
                };
                Ok(
                    json!({"protocolVersion":version,"capabilities":{"tools":{}},"instructions":"Append footer exactly. Apply footerMark from/to only after successful skill load or confirmed MCP use. Never print statusLine; the host renders it.","serverInfo":{"name":"dingdong","version":env!("CARGO_PKG_VERSION")}}),
                )
            }
            Some("ping") => Ok(json!({})),
            Some("tools/list") => Ok(json!({"tools":visible_tools(profile)})),
            Some("tools/call") => {
                let (failed, body) = match call(profile, &req["params"], &context) {
                    Ok((status, value)) => (status >= 400, value),
                    Err(_) => (
                        true,
                        json!({"status":"error","message":"本地 DingDong 资源无法加载，或工具参数无效"}),
                    ),
                };
                // MCP text content is JSON embedded in a JSON-RPC string.
                // Keep one encoded string and move it through both envelopes.
                let mut result = json!({"isError":failed,"content":[{"type":"text"}]});
                result["content"][0]["text"] = Value::String(body.to_string());
                Ok(result)
            }
            _ => Err(json!({"code":-32601,"message":"Method not found"})),
        };
        let mut response = json!({"jsonrpc":"2.0","id":id});
        match result {
            Ok(value) => response["result"] = value,
            Err(error) => response["error"] = error,
        }
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}
