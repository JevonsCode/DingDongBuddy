use crate::mcp::{
    config::{as_json, to_toml},
    config_json::{as_input, unique},
};
use anyhow::{Context, Result, bail, ensure};
use jsonc_parser::{
    ParseOptions,
    cst::{CstObject, CstRootNode},
};
use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, Table};

const START: &str = "<!-- BEGIN DINGDONG MANAGED PROMPTS -->";
const END: &str = "<!-- END DINGDONG MANAGED PROMPTS -->";
const GUIDANCE: &str = include_str!("../../assets/agent-bridge-guidance.md");

pub(super) fn instructions(raw: &str, remove: bool) -> Result<String> {
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let starts: Vec<_> = raw.match_indices(START).map(|(i, _)| i).collect();
    let ends: Vec<_> = raw.match_indices(END).map(|(i, _)| i).collect();
    let block = format!(
        "{START}{eol}{}{eol}{END}",
        GUIDANCE.trim_end().lines().collect::<Vec<_>>().join(eol)
    );
    if starts.is_empty() && ends.is_empty() {
        return Ok(if remove {
            raw.to_owned()
        } else if raw.trim().is_empty() {
            format!("{block}{eol}")
        } else {
            format!(
                "{}{eol}{eol}{block}{eol}",
                raw.trim_end_matches(['\n', '\r'])
            )
        });
    }
    ensure!(
        starts.len() == 1 && ends.len() == 1 && starts[0] < ends[0],
        "指引标记不完整或重复"
    );
    let (before, tail) = (&raw[..starts[0]], &raw[ends[0] + END.len()..]);
    ensure!(
        (before.is_empty() || before.ends_with('\n'))
            && (tail.is_empty() || tail.starts_with(['\r', '\n'])),
        "指引标记必须单独成行"
    );
    Ok(if remove {
        format!(
            "{}{}",
            before.strip_suffix(eol).unwrap_or(before),
            tail.strip_prefix(eol).unwrap_or(tail)
        )
    } else {
        format!("{before}{block}{tail}")
    })
}
fn json(raw: &str) -> Result<Value> {
    let doc = if raw.trim().is_empty() {
        json!({})
    } else {
        jsonc_parser::parse_to_serde_value(raw, &ParseOptions::default())
            .map_err(|_| anyhow::anyhow!("JSON 配置格式无效"))?
    };
    ensure!(doc.is_object(), "配置必须是对象");
    Ok(doc)
}
fn reconcile(object: CstObject, old: &Value, new: &Value) -> Result<()> {
    let old = old.as_object().context("配置字段必须是对象")?;
    let new = new.as_object().context("配置字段必须是对象")?;
    for (key, val) in old {
        if new.get(key) == Some(val) {
            continue;
        }
        unique(&object, key).map_err(anyhow::Error::msg)?;
        let prop = object.get(key).context("配置在读取期间变化")?;
        match new.get(key) {
            None => prop.remove(),
            Some(want) if val.is_object() && want.is_object() => reconcile(
                prop.object_value().context("配置字段必须是对象")?,
                val,
                want,
            )?,
            Some(want) => prop.set_value(as_input(want)),
        }
    }
    for (key, val) in new {
        if !old.contains_key(key) {
            object.append(key, as_input(val));
        }
    }
    Ok(())
}
pub(super) fn json_edit(
    raw: &str,
    change: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<String> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let original = json(raw)?;
    let mut next = original.clone();
    change(&mut next)?;
    if original == next {
        return Ok(raw.into());
    }
    let root = CstRootNode::parse(
        if raw.trim().is_empty() { "{}" } else { raw },
        &ParseOptions::default(),
    )
    .map_err(|_| anyhow::anyhow!("JSON 配置无效"))?;
    let object = root.object_value_or_create().context("配置必须是对象")?;
    reconcile(object, &original, &next)?;
    let text = root.to_string();
    if text.trim() == "{}" {
        Ok(String::new())
    } else {
        Ok(text)
    }
}
fn command(doc: &Value) -> Option<&str> {
    doc["command"]
        .as_str()
        .or_else(|| doc["command"].get(0)?.as_str())
}
fn owned(command: &str, exe: &str) -> bool {
    let path = command
        .trim()
        .trim_matches('"')
        .replace('\\', "/")
        .to_lowercase();
    path == exe.replace('\\', "/").to_lowercase()
        || matches!(
            path.rsplit('/').next(),
            Some("dingdong_mcp" | "dingdong_mcp.exe")
        )
}
fn server_entry(
    old: Option<&Value>,
    format: &str,
    exe: &str,
    profile: &str,
    remove: bool,
) -> Result<Option<Value>> {
    if let Some(old) = old {
        ensure!(
            command(old).is_some_and(|cmd| owned(cmd, exe)),
            "已有其他同名 dingdong 服务，请先检查"
        )
    }
    if remove {
        return Ok(None);
    }
    let args = ["--mcp", "--profile", profile];
    let mut v = old.cloned().unwrap_or_else(|| json!({}));
    let map = v.as_object_mut().context("MCP 配置必须是对象")?;
    for key in ["type", "url", "httpUrl", "headers", "oauth"] {
        map.remove(key);
    }
    if format == "opencode-json" {
        map.remove("args");
        v["type"] = json!("local");
        v["command"] = json!([exe, args[0], args[1], args[2]]);
        v["enabled"] = json!(true);
    } else {
        v["command"] = json!(exe);
        v["args"] = json!(args);
        if format == "claude-json" {
            v["type"] = json!("stdio")
        }
        if format == "kiro-json" {
            v["disabled"] = json!(false)
        }
    }
    Ok(Some(v))
}
pub(super) fn mcp(
    raw: &str,
    format: &str,
    exe: &str,
    profile: &str,
    remove: bool,
) -> Result<String> {
    if format == "codex-toml" {
        let mut doc: DocumentMut = raw.parse().context("Codex TOML 配置无效")?;
        if remove && doc.get("mcp_servers").is_none() {
            return Ok(raw.into());
        }
        let table = doc
            .entry("mcp_servers")
            .or_insert(Item::Table(Table::new()))
            .as_table_like_mut()
            .context("mcp_servers 必须为表")?;
        let old = table
            .get("dingdong")
            .map(|i| as_json(i).context("dingdong MCP 表无效"))
            .transpose()?;
        let next = server_entry(old.as_ref(), format, exe, profile, remove)?;
        if old == next {
            return Ok(raw.into());
        }
        if let Some(next) = next {
            if let Some(entry) = table.get_mut("dingdong").and_then(Item::as_table_like_mut) {
                for (key, val) in next.as_object().unwrap() {
                    if old.as_ref().and_then(|v| v.get(key)) != Some(val) {
                        entry.insert(key, Item::Value(to_toml(val).map_err(anyhow::Error::msg)?));
                    }
                }
                for key in ["type", "url", "httpUrl", "headers", "oauth"] {
                    entry.remove(key);
                }
            } else {
                table.insert(
                    "dingdong",
                    Item::Value(to_toml(&next).map_err(anyhow::Error::msg)?),
                );
            }
        } else {
            table.remove("dingdong");
            if table.is_empty() {
                doc.remove("mcp_servers");
            }
        }
        return Ok(doc.to_string());
    }
    json_edit(raw, |doc| {
        let key = if format == "opencode-json" {
            "mcp"
        } else {
            "mcpServers"
        };
        if doc.get(key).is_none() {
            if remove {
                return Ok(());
            }
            doc[key] = json!({});
        }
        let table = doc[key].as_object_mut().context("MCP 配置字段必须是对象")?;
        if remove && !table.contains_key("dingdong") {
            return Ok(());
        }
        if let Some(value) = server_entry(table.get("dingdong"), format, exe, profile, remove)? {
            table.insert("dingdong".into(), value);
        } else {
            table.remove("dingdong");
            if table.is_empty() {
                doc.as_object_mut().unwrap().remove(key);
            }
        }
        Ok(())
    })
}
const TOOLS: [&str; 5] = [
    "dingdong_bridge",
    "dingdong_load_skill",
    "dingdong_read_skill_file",
    "dingdong_confirm_mcp_use",
    "dingdong_notify",
];
pub(super) fn permissions(raw: &str, remove: bool) -> Result<String> {
    json_edit(raw, |doc| {
        if remove && doc.get("permissions").is_none() {
            return Ok(());
        }
        let perms = doc
            .as_object_mut()
            .unwrap()
            .entry("permissions")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .context("permissions 必须是对象")?;
        if remove && !perms.contains_key("allow") {
            return Ok(());
        }
        let allow = perms
            .entry("allow")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .context("permissions.allow 必须是数组")?;
        if remove && allow.is_empty() {
            return Ok(());
        }
        for tool in TOOLS {
            let name = json!(format!("mcp__dingdong__{tool}"));
            if remove {
                allow.retain(|v| v != &name);
            } else if !allow.contains(&name) {
                allow.push(name);
            }
        }
        if allow.is_empty() {
            perms.remove("allow");
        }
        if perms.is_empty() {
            doc.as_object_mut().unwrap().remove("permissions");
        }
        Ok(())
    })
}
pub(super) fn hook_command(exe: &str, profile: &str, flag: &str, client: &str) -> Result<String> {
    fn quote(s: &str) -> Result<String> {
        if s.contains(['\0', '\r', '\n', '"']) {
            bail!("Hook 参数含有无法引用的字符")
        }
        #[cfg(windows)]
        {
            ensure!(
                !s.contains(['%', '!']),
                "Hook 路径中含有 Windows 命令解释器变量"
            );
            Ok(format!("\"{}\"", s.trim_end_matches('\\')))
        }
        #[cfg(not(windows))]
        {
            Ok(format!("'{}'", s.replace('\'', "'\"'\"'")))
        }
    }
    Ok(format!(
        "{} --profile {} {} --source {}",
        quote(exe)?,
        quote(profile)?,
        flag,
        quote(client)?
    ))
}
