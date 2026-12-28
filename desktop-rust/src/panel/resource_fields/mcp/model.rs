use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::panel) enum Mode {
    Stdio,
    Http,
    Raw,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::panel) struct Model {
    pub(in crate::panel) mode: Mode,
    pub(in crate::panel) command: String,
    pub(in crate::panel) args: String,
    pub(in crate::panel) env: String,
    pub(in crate::panel) url: String,
    pub(in crate::panel) headers: String,
    pub(in crate::panel) bearer: String,
}

impl Model {
    pub(super) fn empty(mode: Mode) -> Self {
        Self {
            mode,
            command: String::new(),
            args: String::new(),
            env: String::new(),
            url: String::new(),
            headers: String::new(),
            bearer: String::new(),
        }
    }
}
fn server_key(doc: &Value) -> Option<(&str, &str)> {
    for key in ["mcpServers", "mcp"] {
        if let Some(servers) = doc[key].as_object() {
            return if servers.len() == 1 {
                Some((key, servers.keys().next()?.as_str()))
            } else {
                None
            };
        }
    }
    None
}
fn alternate<'a>(object: &Value, keys: &[&'a str]) -> &'a str {
    keys.iter()
        .find(|k| object.get(**k).is_some())
        .copied()
        .unwrap_or(keys[0])
}
fn text_pairs(value: &Value) -> String {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some(format!("{k}={}", v.as_str()?)))
        .collect::<Vec<_>>()
        .join("\n")
}
fn pairs(input: &str) -> Value {
    let mut result = serde_json::Map::new();
    for line in input.lines() {
        if let Some((k, v)) = line.split_once('=')
            && !k.trim().is_empty()
        {
            result.insert(k.trim().into(), v.trim().into());
        }
    }
    Value::Object(result)
}
pub(super) fn decode(doc: &Value) -> Model {
    let info = server_key(doc).map_or(doc, |(key, id)| &doc[key][id]);
    let get = |opts: &[&str]| {
        info[alternate(info, opts)]
            .as_str()
            .unwrap_or("")
            .to_owned()
    };
    let mut model = Model::empty(Mode::Raw);
    if !info.is_object() || info["command"].is_array() || info["env_http_headers"].is_object() {
        return model;
    }
    model.command = get(&["command"]);
    model.url = get(&["url", "httpUrl", "serverUrl"]);
    model.mode = if !model.url.is_empty() {
        Mode::Http
    } else if !model.command.is_empty() {
        Mode::Stdio
    } else {
        Mode::Raw
    };
    model.args = info["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    model.env = text_pairs(&info[alternate(info, &["env", "environment"])]);
    model.headers = text_pairs(&info[alternate(info, &["headers", "http_headers"])]);
    model.bearer = get(&["bearerTokenEnvVar", "bearer_token_env_var"]);
    model
}
pub(super) fn encode(original: &Value, baseline: &Model, draft: &Model) -> Result<String, String> {
    let mut root = original.clone();
    let entry = if let Some((key, id)) = server_key(original) {
        &mut root[key][id]
    } else {
        &mut root
    };
    let changed = baseline.mode != draft.mode;
    let save = |s: &str| Value::String(s.trim().into());
    let args = |s: &str| {
        Value::Array(
            s.lines()
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(|s| s.into())
                .collect(),
        )
    };
    let mut properties = Vec::new();
    match draft.mode {
        Mode::Http => {
            properties.push((
                vec!["url", "httpUrl", "serverUrl"],
                save(&baseline.url),
                save(&draft.url),
            ));
            properties.push((
                vec!["headers", "http_headers"],
                pairs(&baseline.headers),
                pairs(&draft.headers),
            ));
            properties.push((
                vec!["bearerTokenEnvVar", "bearer_token_env_var"],
                save(&baseline.bearer),
                save(&draft.bearer),
            ));
        }
        Mode::Stdio => {
            properties.push((
                vec!["command"],
                save(&baseline.command),
                save(&draft.command),
            ));
            properties.push((vec!["args"], args(&baseline.args), args(&draft.args)));
            properties.push((
                vec!["env", "environment"],
                pairs(&baseline.env),
                pairs(&draft.env),
            ));
        }
        Mode::Raw => return Err("请选择原始配置输入框".into()),
    }
    let obj = entry.as_object_mut().ok_or("MCP 配置需要对象")?;
    if changed {
        for k in [
            "type",
            "transport",
            "command",
            "args",
            "env",
            "environment",
            "url",
            "httpUrl",
            "serverUrl",
            "headers",
            "http_headers",
            "env_http_headers",
            "bearerTokenEnvVar",
            "bearer_token_env_var",
        ] {
            obj.remove(k);
        }
    }
    if changed || obj.is_empty() {
        obj.insert(
            "type".into(),
            if draft.mode == Mode::Http {
                "http"
            } else {
                "stdio"
            }
            .into(),
        );
    }
    for (keys, old, new) in properties {
        if !changed && old == new {
            continue;
        }
        let key = keys
            .iter()
            .copied()
            .find(|k| obj.contains_key(*k))
            .unwrap_or(keys[0]);
        if new.as_str() == Some("")
            || new.as_object().is_some_and(|m| m.is_empty())
            || new.as_array().is_some_and(|a| a.is_empty())
        {
            obj.remove(key);
        } else {
            obj.insert(key.into(), new);
        }
    }
    serde_json::to_string_pretty(&root).map_err(|_| "无法生成 MCP 配置".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn compact_url_and_header_previews_never_become_configuration_values() {
        let original = r#"{"mcpServers":{"Docs":{"url":"https://example.invalid/path?q=PRIVATE","headers":{"Authorization":"Bearer SYNTHETIC"}}}}"#;
        let template = crate::mcp::masked::template(original).unwrap();
        let root = serde_json::from_str(&template).unwrap();
        let base = decode(&root);
        for field in [&base.url, &base.headers] {
            let summary = crate::resource_manager::widgets::masked_preview(field).unwrap();
            assert!(summary.contains("••••") && !summary.contains("DINGDONG_"));
            assert!(!summary.contains("SYNTHETIC") && !summary.contains("PRIVATE"));
            assert!(!field.contains("••••"));
        }
        assert!(crate::resource_manager::widgets::masked_preview("node").is_none());
        let encoded = encode(&root, &base, &base).unwrap();
        assert!(!encoded.contains("••••"));
        assert_eq!(
            crate::mcp::masked::edited(original, &encoded).unwrap(),
            original
        );
    }

    #[test]
    fn editable_mask_preserves_wrappers_argv_headers_and_unrelated_properties() {
        let original = r#"{"mcpServers":{"secret-server":{"type":"http","httpUrl":"https://example.invalid/mcp?key=PRIVATE_TOKEN","http_headers":{"Authorization":"Bearer PRIVATE_HEADER"},"timeout":28}}}"#;
        let safe = crate::mcp::masked::template(original).unwrap();
        let doc: Value = serde_json::from_str(&safe).unwrap();
        let base = decode(&doc);
        assert_eq!(base.mode, Mode::Http);
        assert!(!base.headers.contains("PRIVATE_HEADER"));
        let mut draft = base.clone();
        draft.bearer = "QA_TOKEN".into();
        let encoded = encode(&doc, &base, &draft).unwrap();
        let saved = crate::mcp::masked::edited(original, &encoded).unwrap();
        let actual: Value = serde_json::from_str(&saved).unwrap();
        let server = &actual["mcpServers"]["secret-server"];
        assert_eq!(
            server["http_headers"]["Authorization"],
            "Bearer PRIVATE_HEADER"
        );
        assert_eq!(
            server["httpUrl"],
            "https://example.invalid/mcp?key=PRIVATE_TOKEN"
        );
        assert_eq!(server["bearerTokenEnvVar"], "QA_TOKEN");
        assert_eq!(server["timeout"], 28);
        let flat = json!({"type":"stdio","command":"node","args":["-y"],"env":{"A":"a=b"}});
        let base = decode(&flat);
        assert_eq!(base.env, "A=a=b");
        let mut edited = base.clone();
        edited.args = "-y\nfixture.js".into();
        let out: Value = serde_json::from_str(&encode(&flat, &base, &edited).unwrap()).unwrap();
        assert_eq!(out["args"], json!(["-y", "fixture.js"]));
        assert_eq!(out["env"], flat["env"]);
    }
}
