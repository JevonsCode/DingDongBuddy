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
fn pairs(input: &str, headers: bool) -> Result<Value, String> {
    let mut result = serde_json::Map::new();
    let mut seen = std::collections::BTreeSet::new();
    for line in input.lines().filter(|line| !line.trim().is_empty()) {
        let Some((k, v)) = line.split_once('=') else {
            return Err("请按 KEY=VALUE 格式填写，每行一项".into());
        };
        let key = k.trim();
        if key.is_empty() {
            return Err("请按 KEY=VALUE 格式填写，每行一项".into());
        }
        let canonical = if headers {
            key.to_ascii_lowercase()
        } else {
            key.to_owned()
        };
        if !seen.insert(canonical) {
            return Err("存在重复的键，请每个键只填写一次".into());
        }
        result.insert(key.into(), v.trim().into());
    }
    Ok(Value::Object(result))
}

// A pasted config may seed a blank transport once. It never replaces edits
// from a different tab, and its wrapper belongs only to this transport.
pub(super) struct Source {
    pub doc: Value,
    pub model: Model,
}

impl Model {
    pub(super) fn blank(&self, mode: Mode) -> bool {
        let fields = match mode {
            Mode::Stdio => [&self.command, &self.args, &self.env],
            Mode::Http => [&self.url, &self.headers, &self.bearer],
            Mode::Raw => return false,
        };
        fields.iter().all(|text| text.is_empty())
    }

    pub(super) fn prefill(&self, target: Mode, raw: &str) -> Option<Source> {
        if !self.blank(target) || raw.trim().is_empty() {
            return None;
        }
        let doc = crate::mcp::input::document(raw).ok()?;
        let model = decode(&doc);
        if model.mode != target {
            return None;
        }
        crate::mcp::Server::parse(raw, "mcp-editor").ok()?;
        Some(Source { doc, model })
    }
}
// The line editors cannot represent all values accepted by raw JSON.
// Check the entire collection before exposing it to form edits.
fn lossless_fields(info: &Value) -> bool {
    if let Some(args) = info.get("args")
        && !args.as_array().is_some_and(|values| {
            values.iter().all(|value| {
                value
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s == s.trim() && !s.contains(['\r', '\n']))
            })
        })
    {
        return false;
    }
    for key in ["env", "environment", "headers", "http_headers"] {
        if let Some(value) = info.get(key) {
            let headers = matches!(key, "headers" | "http_headers");
            if pairs(&text_pairs(value), headers).as_ref() != Ok(value) {
                return false;
            }
        }
    }
    true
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
    if !info.is_object()
        || info["command"].is_array()
        || info["env_http_headers"].is_object()
        || !lossless_fields(info)
    {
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
            if changed || baseline.headers != draft.headers {
                properties.push((
                    vec!["headers", "http_headers"],
                    Value::Null,
                    pairs(&draft.headers, true)?,
                ));
            }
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
            if changed || baseline.env != draft.env {
                properties.push((
                    vec!["env", "environment"],
                    Value::Null,
                    pairs(&draft.env, false)?,
                ));
            }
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

    #[test]
    fn pasted_drafts_only_seed_an_empty_matching_form() {
        let raw = "[mcp_servers.tide]\nurl='https://example.invalid/mcp'\ntimeout=17";
        let mut typed = Model::empty(Mode::Raw);
        typed.command = "sample".into();
        assert!(typed.prefill(Mode::Stdio, raw).is_none());
        assert!(typed.prefill(Mode::Stdio, "command: other").is_none());
        assert!(typed.prefill(Mode::Http, "{").is_none());
        assert!(typed.prefill(Mode::Http, "type: http").is_none());
        assert!(typed.prefill(Mode::Http, "command: sample").is_none());
        let s = typed.prefill(Mode::Http, raw).unwrap();
        let mut changed = s.model.clone();
        changed.url = "https://example.invalid/next".into();
        changed.command = typed.command;
        let out: Value =
            serde_json::from_str(&encode(&s.doc, &s.model, &changed).unwrap()).unwrap();
        assert_eq!(
            out,
            json!({"mcpServers":{"tide":{"url":"https://example.invalid/next","timeout":17}}})
        );
        assert!(changed.prefill(Mode::Http, raw).is_none());
        let mut secondary = Model::empty(Mode::Stdio);
        secondary.args = "--option".into();
        assert!(secondary.prefill(Mode::Stdio, "command: sample").is_none());
        secondary.headers = "Accept=plain".into();
        assert!(secondary.prefill(Mode::Http, raw).is_none());
        let open = Model::empty(Mode::Raw);
        assert!(open.prefill(Mode::Stdio, "command: sample").is_some());
        assert!(
            open.prefill(
                Mode::Stdio,
                r#"{"mcp":{"srv":{"type":"local","command":["fixture"]}}}"#
            )
            .is_none()
        );
    }
    #[test]
    fn invalid_or_duplicated_lines_cannot_silently_drop_values() {
        let base = Model::empty(Mode::Stdio);
        let mut draft = base.clone();
        draft.command = "sample".into();
        for bad in ["A=42\nB", "=v", "A=old\n  A = new", " =bad"] {
            draft.env = bad.into();
            let err = encode(&json!({}), &base, &draft).unwrap_err();
            assert!(!err.contains("old") && !err.contains("bad"));
        }
        draft.env = "A=sample=v\r\n \nB=\n".into();
        let saved: Value =
            serde_json::from_str(&encode(&json!({}), &base, &draft).unwrap()).unwrap();
        assert_eq!(saved["env"], json!({"A":"sample=v","B":""}));
        draft.mode = Mode::Http;
        draft.url = "https://example.invalid".into();
        draft.headers = "Accept=text\naccept=other".into();
        assert!(encode(&json!({}), &base, &draft).is_err());
        draft.mode = Mode::Stdio;
        assert!(encode(&json!({}), &base, &draft).is_ok());
    }

    #[test]
    fn complex_entries_remain_raw_instead_of_dropping_or_splitting_values() {
        for entry in [
            json!({"command":"sample","args":[false,"--stdio"]}),
            json!({"command":"sample","args":["two\nlines"]}),
            json!({"command":"sample","args":["", " padded "]}),
            json!({"command":"sample","env":{"A":"one\nB=two"}}),
            json!({"command":"sample","environment":{"A":12}}),
            json!({"url":"https://example.invalid","headers":{"A":false}}),
            json!({"url":"https://example.invalid","http_headers":{"A":"one","a":"two"}}),
            json!({"url":"https://example.invalid","http_headers":{"A=B":"one"}}),
        ] {
            assert_eq!(decode(&entry).mode, Mode::Raw);
            let wrapped = json!({"mcpServers":{"demo":entry}});
            assert_eq!(decode(&wrapped).mode, Mode::Raw);
        }
        let raw = r#"{"command":"sample","env":{"A":"multi\nline"}}"#;
        assert!(crate::mcp::Server::parse(raw, "mcp-editor").is_ok());
        assert!(Model::empty(Mode::Raw).prefill(Mode::Stdio, raw).is_none());
    }
}
