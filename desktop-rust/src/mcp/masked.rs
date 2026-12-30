use std::io::Write;
mod url_parts;
use super::{Res, valid_var};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const PREFIX: &str = "DINGDONG_REPLACE_";

use super::input::document;

fn marker(path: &str) -> String {
    let hash = Sha256::digest(path.as_bytes());
    let hex = format!("{:x}", hash);
    format!("${{DINGDONG_REPLACE_{}}}", &hex[..16])
}

fn path(parent: &str, key: &str) -> String {
    let escaped = key.replace('~', "~0").replace('/', "~1");
    format!("{}/{}", parent, escaped)
}

fn safe_leaf(key: &str, value: &Value) -> bool {
    if value.is_number() || value.is_boolean() {
        return matches!(
            key,
            "timeout"
                | "startup_timeout_sec"
                | "tool_timeout_sec"
                | "enabled"
                | "disabled"
                | "readOnly"
        );
    }

    let Some(s) = value.as_str() else {
        return false;
    };

    let ref_s = s.strip_prefix("Bearer ").unwrap_or(s);
    if let Some(inner) = ref_s.strip_prefix("${").and_then(|s| s.strip_suffix('}'))
        && valid_var(inner.strip_prefix("env:").unwrap_or(inner))
    {
        return true;
    }

    match key {
        "env-ref" | "bearerTokenEnvVar" | "bearer_token_env_var" => valid_var(s),
        "type" | "transport" => matches!(
            s,
            "stdio" | "http" | "sse" | "streamableHttp" | "streamable-http" | "local" | "remote"
        ),
        "command" => matches!(
            s,
            "node" | "npm" | "npx" | "python" | "python3" | "uv" | "uvx"
        ),
        "args" => matches!(s, "--stdio" | "--http" | "--verbose" | "-y"),
        _ => false,
    }
}

fn visible_key(parent_role: &str, name: &str, index: usize) -> String {
    if matches!(parent_role, "mcpServers" | "mcp")
        || matches!(parent_role, "env" | "environment")
        || parent_role == "literal"
    {
        return format!("__DINGDONG_FIELD_{index}__");
    }

    if parent_role == "headers"
        || parent_role == "http_headers"
        || parent_role == "env_http_headers"
    {
        let lower = name.to_lowercase();
        if lower == "authorization"
            || lower == "proxy-authorization"
            || lower == "x-api-key"
            || lower == "api-key"
            || lower == "x-auth-token"
            || lower == "x-access-token"
            || lower == "accept"
            || lower == "content-type"
            || lower == "user-agent"
        {
            return name.to_string();
        }
        return format!("__DINGDONG_FIELD_{index}__");
    }

    if private_key(name) {
        return format!("__DINGDONG_FIELD_{index}__");
    }

    if matches!(name, "mcpServers" | "mcp" | "serverUrl" | "environment")
        || name == "type"
        || name == "transport"
        || name == "url"
        || name == "httpUrl"
        || name == "command"
        || name == "args"
        || name == "env"
        || name == "headers"
        || name == "http_headers"
        || name == "env_http_headers"
        || name == "bearerTokenEnvVar"
        || name == "bearer_token_env_var"
        || name == "timeout"
        || name == "startup_timeout_sec"
        || name == "tool_timeout_sec"
        || name == "enabled"
        || name == "disabled"
        || name == "readOnly"
        || name == "cwd"
        || name == "env_vars"
    {
        return name.to_string();
    }

    format!("__DINGDONG_FIELD_{index}__")
}

fn private_key(s: &str) -> bool {
    s.strip_prefix("__DINGDONG_FIELD_")
        .and_then(|n| n.strip_suffix("__"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn protect(
    input: &Value,
    pointer: &str,
    key: &str,
    secret_map: &mut BTreeMap<String, (String, Value)>,
) -> Value {
    if matches!(key, "url" | "httpUrl" | "serverUrl")
        && let Some(raw) = input.as_str()
        && let Some(view) = url_parts::view(raw, pointer)
    {
        secret_map.insert(pointer.to_owned(), (view.clone(), input.clone()));
        return Value::String(view);
    }
    match input {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (index, (name, child)) in map.iter().enumerate() {
                let shown = visible_key(key, name, index);
                let ptr = path(pointer, &shown);
                if private_key(&shown) {
                    secret_map.insert(
                        format!("K:{ptr}"),
                        (shown.clone(), Value::String(name.clone())),
                    );
                }
                let role = match key {
                    "mcpServers" | "mcp" => "server",
                    "env_http_headers" => "env-ref",
                    "headers" | "http_headers" | "env" | "environment" | "literal" => "literal",
                    _ if private_key(&shown) => "literal",
                    _ => name.as_str(),
                };
                out.insert(shown, protect(child, &ptr, role, secret_map));
            }
            Value::Object(out)
        }
        Value::Array(arr) => {
            let mut out = Vec::new();
            for (i, v) in arr.iter().enumerate() {
                let child_key = i.to_string();
                let child_pointer = path(pointer, &child_key);
                out.push(protect(v, &child_pointer, key, secret_map));
            }
            Value::Array(out)
        }
        Value::Null => Value::Null,
        _ => {
            if safe_leaf(key, input) {
                input.clone()
            } else {
                let marker = marker(pointer);
                secret_map.insert(pointer.to_owned(), (marker.clone(), input.clone()));
                Value::String(marker)
            }
        }
    }
}

pub fn template(raw: &str) -> Res<String> {
    super::Server::parse(raw, "mcp-preview").map_err(|_| "MCP 配置格式无效".to_owned())?;
    let original = document(raw)?;
    serde_json::to_string_pretty(&protect(&original, "", "", &mut BTreeMap::new()))
        .map_err(|_| "无法生成配置模板".into())
}

pub fn edited(original: &str, draft: &str) -> Res<String> {
    if draft.trim().is_empty() {
        return Ok(original.to_owned());
    }

    if super::Server::parse(original, "mcp-editor").is_err() {
        return replacement(draft);
    }
    let orig = document(original)?;
    let mut held = BTreeMap::new();
    let view = protect(&orig, "", "", &mut held);

    let mut new = document(draft)?;

    if new == view {
        return Ok(original.to_owned());
    }

    restore(&mut new, "", &held)?;

    serde_json::to_string_pretty(&new).map_err(|_| "无法保存 MCP 配置".into())
}

fn restore(
    current: &mut Value,
    pointer: &str,
    held: &BTreeMap<String, (String, Value)>,
) -> Res<()> {
    if let Value::String(draft) = current
        && let Some((expected, Value::String(raw))) = held.get(pointer)
        && url_parts::view(raw, pointer).as_ref() == Some(expected)
    {
        *current = Value::String(url_parts::merge(raw, draft, pointer)?);
        return Ok(());
    }
    if let Value::String(s) = current
        && is_keep(s)
    {
        if let Some((expected, old)) = held.get(pointer)
            && s == expected
        {
            *current = old.clone();
            return Ok(());
        }
        return Err("请将保留占位符留在原位置或输入新值".into());
    }

    match current {
        Value::Object(map) => {
            let mut rebuilt = serde_json::Map::new();
            for (shown, mut value) in std::mem::take(map) {
                let p = path(pointer, &shown);
                restore(&mut value, &p, held)?;
                let name = if private_key(&shown) {
                    held.get(&format!("K:{p}"))
                        .and_then(|(_, v)| v.as_str())
                        .ok_or("私有字段占位符已移动")?
                        .to_owned()
                } else {
                    shown
                };
                if rebuilt.insert(name, value).is_some() {
                    return Err("配置字段重复".into());
                }
            }
            *map = rebuilt;
        }
        Value::Array(arr) => {
            for (index, val) in arr.iter_mut().enumerate() {
                let child_pointer = path(pointer, &index.to_string());
                restore(val, &child_pointer, held)?;
            }
        }
        _ => {}
    }

    Ok(())
}

fn is_keep(s: &str) -> bool {
    s.strip_prefix("${")
        .and_then(|v| v.strip_suffix('}'))
        .and_then(|v| v.strip_prefix(PREFIX))
        .is_some_and(|suffix| suffix.len() == 16 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn export_new(path: &std::path::Path, raw: &str) -> Res<()> {
    let parent = path.parent().ok_or("路径缺少父目录")?;
    if !parent.exists() {
        return Err("父目录不存在".into());
    }

    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| "无法创建临时文件")?;

    temp.write_all(raw.as_bytes())
        .and_then(|_| temp.flush())
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|_| "写入失败")?;

    temp.persist_noclobber(path)
        .map_err(|_| "目标已存在或不可写，请选择新文件")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{edited, template};

    #[test]
    fn edited_and_copied_config_hide_and_preserve_credentials() {
        let source = serde_json::json!({"mcpServers":{"sample":{"url":"https://test.invalid/SECRET_URL","headers":{"Authorization":"${QA_REF}","X-API-Key":"SECRET_HEADER"},"args":["--stdio","SECRET_ARG"],"env":{"TOKEN":"SECRET_ENV"},"tool_timeout_sec":12}}});
        let raw = source.to_string();
        let text = template(&raw).unwrap();
        assert!(
            !["SECRET_URL", "SECRET_HEADER", "SECRET_ARG", "SECRET_ENV"]
                .iter()
                .any(|secret| text.contains(secret))
        );
        assert!(text.contains("${QA_REF}"));
        assert!(text.contains("--stdio"));
        assert_eq!(edited(&raw, &text).unwrap(), raw);

        let mut view: serde_json::Value = serde_json::from_str(&text).unwrap();
        let server_key = view["mcpServers"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        view["mcpServers"][&server_key]["tool_timeout_sec"] = 55.into();
        let preserved: serde_json::Value =
            serde_json::from_str(&edited(&raw, &view.to_string()).unwrap()).unwrap();
        let mut wanted = source;
        wanted["mcpServers"]["sample"]["tool_timeout_sec"] = 55.into();
        assert_eq!(preserved, wanted);

        let header = view["mcpServers"][&server_key]["headers"]["X-API-Key"].clone();
        view["mcpServers"][&server_key]["url"] = header;
        assert!(edited(&raw, &view.to_string()).is_err());
    }

    #[test]
    fn raw_url_exact_when_unchanged() {
        let source =
            serde_json::json!({"mcpServers":{"sample":{"url":"https://test.invalid/SECRET_URL"}}});
        let raw = source.to_string();
        let text = template(&raw).unwrap();
        assert!(!text.contains("SECRET_URL"));
        assert_eq!(edited(&raw, &text).unwrap(), raw);
    }
    #[test]
    fn test_masked_output_preserves_stable_keys_and_removes_private_values() {
        let raw = serde_json::json!({
            "mcp": {
                "private-server-lab": {
                    "type": "remote",
                    "url": "https://qa.invalid/secret-present",
                    "headers": {
                        "X-PRIVATE-INTERNAL": "synthetic-value"
                    }
                }
            }
        })
        .to_string();

        let out = super::template(&raw).unwrap();
        assert!(out.contains("\"mcp\""));
        assert!(out.contains("\"remote\""));
        assert!(!out.contains("private-server-lab"));
        assert!(!out.contains("secret-present"));
        assert!(!out.contains("X-PRIVATE-INTERNAL"));
        assert!(!out.contains("synthetic-value"));

        let raw2 = serde_json::json!({
            "serverUrl": "https://demo:opaque-value@qa.invalid/private-frag"
        })
        .to_string();

        let out2 = super::template(&raw2).unwrap();
        assert!(out2.contains("serverUrl"));
        assert!(!out2.contains("qa.invalid"));
        assert!(!out2.contains("opaque-value"));
        assert!(!out2.contains("private-frag"));
    }
}

#[cfg(test)]
#[test]
fn explicit_file_export_is_exact_and_never_overwrites() {
    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("explicit.json");
    let raw = r#"{"headers":{"Authorization":"TEST_ONLY"}}"#;
    export_new(&dest, raw).unwrap();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), raw);
    assert!(export_new(&dest, "different").is_err());
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), raw);
}

#[cfg(test)]
#[test]
fn plain_url_keeps_original_bytes() {
    let raw = "https://test.invalid/path?token=SECRET_LEGACY";
    let display = template(raw).unwrap();
    assert!(!display.contains("SECRET_LEGACY"));
    assert_eq!(edited(raw, &display).unwrap(), raw);
}
#[cfg(test)]
#[test]
fn endpoint_edit_preserves_hidden_url_credentials() {
    let raw =
        r#"{"url":"https://user:SECRET@old.invalid/path/SECRET_PATH?token=SECRET_Q#SECRET_FRAG"}"#;
    let mut draft: Value = serde_json::from_str(&template(raw).unwrap()).unwrap();
    let url = draft["url"].as_str().unwrap();
    assert!(!url.contains("SECRET"));
    let target = marker("/url/@1");
    let new = url.replace(&target, "new.invalid");
    assert_ne!(new, url);
    draft["url"] = Value::String(new);
    let merged: Value = serde_json::from_str(&edited(raw, &draft.to_string()).unwrap()).unwrap();
    assert_eq!(
        merged["url"],
        "https://user:SECRET@new.invalid/path/SECRET_PATH?token=SECRET_Q#SECRET_FRAG"
    );
}

#[cfg(test)]
#[test]
fn private_keys_and_values_remain_hidden() {
    let source = serde_json::json!({"mcpServers":{"PRIVATE_WRAPPER":{"headers":{"X-PRIVATE-ORGANIZATION":"HEADER_SECRET","Authorization":"${QA_REF}"},"env":{"PRIVATE_ENV_NAME":"ENV_SECRET"},"args":["--stdio","ARG_SECRET"],"metadata":{"alice@private.test":"BODY_SECRET"},"tool_timeout_sec":17,"url":"https://alice:password@private.test/privatepath?token=QUERY_SECRET"}}});
    let raw = source.to_string();
    let text = template(&raw).unwrap();
    for secret in [
        "PRIVATE_",
        "X-PRIVATE",
        "HEADER_SECRET",
        "ENV_SECRET",
        "ARG_SECRET",
        "BODY_SECRET",
        "private.test",
        "alice",
        "password",
        "QUERY_SECRET",
    ] {
        assert!(!text.contains(secret));
    }
    assert!(text.contains("${QA_REF}"));
    let mut draft: Value = serde_json::from_str(&text).unwrap();
    let server = draft["mcpServers"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    server["tool_timeout_sec"] = 24.into();
    let restored: Value = serde_json::from_str(&edited(&raw, &draft.to_string()).unwrap()).unwrap();
    let mut expected = source;
    expected["mcpServers"]["PRIVATE_WRAPPER"]["tool_timeout_sec"] = 24.into();
    assert_eq!(restored, expected);
}

fn replacement(draft: &str) -> Res<String> {
    let value = document(draft).map_err(|_| "请输入完整、有效的 MCP 配置".to_owned())?;
    let canonical = serde_json::to_string(&value).map_err(|_| "新配置格式无效")?;
    if canonical.contains("DINGDONG_REPLACE_") || canonical.contains("__DINGDONG_FIELD_") {
        return Err("新配置仍含无法还原的保留占位符".into());
    }
    super::Server::parse(draft, "repair").map_err(|_| "请输入完整、有效的 MCP 配置".to_owned())?;
    Ok(draft.to_owned())
}

#[cfg(test)]
#[test]
fn legacy_invalid_can_be_repaired_without_reusing_secrets() {
    let old = "truncated PRIVATE_OLD_SECRET {";
    assert!(!template(old).unwrap_err().contains("PRIVATE_OLD_SECRET"));

    let good = r#"{"type":"stdio","command":"known-executable","args":[]}"#;
    assert_eq!(edited(old, good).unwrap(), good);

    for bad in [
        r#"{"x":"old"}"#,
        r#"{"url":"https://example.test/${DINGDONG_REPLACE_0123456789ABCDEF}"}"#,
        r#"{"command":"demo","env":{"__DINGDONG_FIELD_3__":"x"}}"#,
    ] {
        let err = edited(old, bad).unwrap_err();
        assert!(!err.contains("PRIVATE_OLD_SECRET"));
    }

    let old_json = r#"{"obsolete_private":"PRIVATE_OLD_SECRET"}"#;
    assert!(template(old_json).is_err());
    assert_eq!(edited(old_json, good).unwrap(), good);
}

#[cfg(test)]
#[test]
fn details_do_not_expose_custom_credential_keys() {
    let raw = r#"{"url":"http://127.0.0.1/mcp","env":{"ALICE_PRIVATE_TOKEN":"ALICE_SECRET"},"headers":{"X-Acme-Secret-Name":"PRIVATE_VALUE","Authorization":"${QA_REF}"}}"#;
    let server = super::Server::parse(raw, "server").unwrap();
    assert_eq!(server.credential_names(), ["Authorization"]);
    assert_eq!(server.vars().into_iter().collect::<Vec<_>>(), ["QA_REF"]);
}
