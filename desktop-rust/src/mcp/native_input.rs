use super::Res;
use serde_json::Value;

pub(super) fn normalize(mut value: Value) -> Res<Value> {
    let root = value.as_object_mut().ok_or("配置应为对象")?;
    if root.contains_key("mcp") && root.contains_key("mcpServers") {
        return Err("重复的 MCP 配置包装".into());
    }
    let native = root.contains_key("mcp");
    if let Some(m) = root.remove("mcp") {
        root.insert("mcpServers".into(), m);
    }
    if let Some(wrapped) = root.get_mut("mcpServers") {
        let map = wrapped.as_object_mut().ok_or("MCP 包装应为对象")?;
        if map.len() != 1 {
            return Err("每条资源应包含一个 MCP 服务".into());
        }
        if let Some(server) = map.values_mut().next() {
            entry(server, native)?;
        }
    } else {
        entry(&mut value, false)?;
    }
    Ok(value)
}

fn entry(v: &mut Value, native: bool) -> Res<()> {
    let obj = v.as_object_mut().ok_or("服务器条目必须是对象")?;

    if obj.contains_key("serverUrl") {
        if obj.contains_key("url") || obj.contains_key("httpUrl") {
            return Err("原生字段冲突".into());
        }
        let val = obj.remove("serverUrl").unwrap();
        obj.insert("url".to_string(), val);
    }

    let local = obj.get("type").and_then(Value::as_str) == Some("local");
    let remote = obj.get("type").and_then(Value::as_str) == Some("remote");
    let open = native || remote || (local && obj.get("command").is_some_and(Value::is_array));

    if open {
        if obj.get("enabled").and_then(Value::as_bool) == Some(false) {
            return Err("此配置需在原生客户端保留启用或认证选项".into());
        }
        if obj
            .get("oauth")
            .map(|o| o.is_object() || o.is_boolean() && o.as_bool() == Some(false))
            .unwrap_or(false)
        {
            return Err("此配置需在原生客户端保留启用或认证选项".into());
        }
    }

    if local && obj.get("command").map(|c| c.is_array()).unwrap_or(false) {
        command_vector(obj)?;
    }

    if local {
        obj.insert("type".to_string(), Value::String("stdio".to_string()));
    }
    if remote {
        obj.insert("type".to_string(), Value::String("http".to_string()));
    }

    if obj.contains_key("environment") {
        if obj.contains_key("env") {
            return Err("原生字段冲突".into());
        }
        let val = obj.remove("environment").unwrap();
        obj.insert("env".to_string(), val);
    }

    if open {
        translate_refs(v)?;
    }

    Ok(())
}

fn command_vector(obj: &mut serde_json::Map<String, Value>) -> Res<()> {
    if obj.contains_key("args") {
        return Err(String::from("错误：对象中已存在 args 字段"));
    }
    match obj.remove("command") {
        Some(Value::Array(parts)) => {
            let mut all = parts.into_iter();
            let first = match all.next() {
                Some(Value::String(s)) if !s.is_empty() => s,
                Some(Value::String(_)) => {
                    return Err(String::from("错误：命令数组首项不能为空字符串"));
                }
                Some(_) => return Err(String::from("错误：命令数组首项必须是非空字符串")),
                None => return Err(String::from("错误：命令数组不能为空")),
            };
            let rest: Vec<Value> = all
                .map(|v| {
                    if v.is_string() {
                        Ok(v)
                    } else {
                        Err(String::from("错误：命令数组其余项必须全部是字符串"))
                    }
                })
                .collect::<Res<Vec<Value>>>()?;
            obj.insert("command".to_string(), Value::String(first));
            obj.insert("args".to_string(), Value::Array(rest));
            Ok(())
        }
        Some(_) => Err(String::from("错误：command 字段必须是数组")),
        None => Err(String::from("错误：缺少 command 字段")),
    }
}

fn translate_refs(v: &mut Value) -> Res<()> {
    match v {
        Value::String(s) => {
            *s = canonical(s)?;
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                translate_refs(item)?;
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                translate_refs(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn canonical(s: &str) -> Res<String> {
    if s.contains("{file:") {
        return Err("原生变量或外部文件引用无效".into());
    }

    let mut out = String::new();
    let mut rest = s;

    while let Some(start) = rest.find("{env:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 5..];

        let end = after.find('}');
        if end.is_none() {
            return Err("原生变量或外部文件引用无效".into());
        }
        let end = end.unwrap();

        let name = &after[..end];
        if !super::valid_var(name) {
            return Err("原生变量或外部文件引用无效".into());
        }

        if out.ends_with('$') {
            out.push('{');
            out.push_str(name);
            out.push('}');
        } else {
            out.push_str("${");
            out.push_str(name);
            out.push('}');
        }

        rest = &after[end + 1..];
    }

    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::mcp::{Server, Transport};
    use serde_json::json;

    #[test]
    fn test_local_server_with_env_refs() {
        let body = json!({
            "mcp": {
                "qing": {
                    "type": "local",
                    "command": ["native-fixture", "参数 {env:QA_TOKEN}"],
                    "environment": {
                        "SYN": "{env:QA_OTHER}"
                    }
                }
            }
        })
        .to_string();

        let s = Server::parse(&body, "fallback").unwrap();
        assert_eq!(s.name, "qing");
        assert_eq!(s.command, "native-fixture");
        assert_eq!(s.args[0], "参数 ${QA_TOKEN}");
        assert_eq!(s.env["SYN"], "${QA_OTHER}");
    }

    #[test]
    fn test_remote_opencode_transport() {
        let body = json!({
            "mcp": {
                "test": {
                    "type": "remote",
                    "url": "https://qa.invalid/mcp",
                    "headers": {
                        "X-Test": "{env:QA_TOKEN}"
                    }
                }
            }
        })
        .to_string();

        let s = Server::parse(&body, "fallback").unwrap();
        assert!(matches!(s.transport, Transport::Http));
        assert_eq!(s.url, "https://qa.invalid/mcp");
        assert_eq!(s.headers["X-Test"], "${QA_TOKEN}");
    }

    #[test]
    fn test_antigravity_transport() {
        let body = json!({
            "mcp": {
                "test": {
                    "serverUrl": "https://qa.invalid/mcp"
                }
            }
        })
        .to_string();

        let s = Server::parse(&body, "fallback").unwrap();
        assert!(matches!(s.transport, Transport::Http));
        assert_eq!(s.url, "https://qa.invalid/mcp");
    }

    #[test]
    fn test_copilot_local_transport() {
        let body = json!({
            "mcp": {
                "test": {
                    "type": "local",
                    "command": "native"
                }
            }
        })
        .to_string();

        let s = Server::parse(&body, "fallback").unwrap();
        assert!(matches!(s.transport, Transport::Stdio));
        assert_eq!(s.command, "native");
    }

    #[test]
    fn test_invalid_empty_server() {
        let body = json!({
            "mcp": {
                "a": {},
                "b": {}
            }
        })
        .to_string();

        let result = Server::parse(&body, "fallback");
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_command_object_element() {
        let body = json!({
            "mcp": {
                "test": {
                    "type": "local",
                    "command": ["file", {}]
                }
            }
        })
        .to_string();

        let result = Server::parse(&body, "fallback");
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_file_ref_url() {
        let body = json!({
            "mcp": {
                "test": {
                    "type": "remote",
                    "url": "{file:never-read}"
                }
            }
        })
        .to_string();

        let result = Server::parse(&body, "fallback");
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_conflicting_urls() {
        let body = json!({
            "mcp": {
                "test": {
                    "url": "https://qa.invalid/old",
                    "serverUrl": "https://qa.invalid/new"
                }
            }
        })
        .to_string();

        let result = Server::parse(&body, "fallback");
        assert!(result.is_err());
    }
}
