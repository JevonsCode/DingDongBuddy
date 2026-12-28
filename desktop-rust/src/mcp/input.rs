use crate::mcp::config::as_json;
use serde_json::Value;

pub(crate) fn document(raw: &str) -> Result<Value, String> {
    let raw = raw.trim().trim_start_matches('\u{feff}').trim();
    if raw.starts_with("https://") || raw.starts_with("http://") {
        if raw.chars().any(char::is_whitespace) {
            return Err("URL 不可包含空白".into());
        }
        return Ok(serde_json::json!({"url":raw}));
    }
    let mut data = serde_json::from_str::<Value>(raw)
        .ok()
        .or_else(|| {
            if !raw.contains('=') {
                return None;
            }
            raw.parse::<toml_edit::DocumentMut>()
                .ok()
                .and_then(|doc| as_json(&doc.into_item()))
        })
        .or_else(|| serde_yaml::from_str::<Value>(raw).ok())
        .filter(Value::is_object)
        .ok_or_else(|| "MCP 配置需要 JSON、TOML 或 YAML 对象".to_owned())?;
    let obj = data.as_object_mut().unwrap();
    if obj
        .keys()
        .filter(|k| matches!(k.as_str(), "mcp_servers" | "mcpServers" | "mcp"))
        .count()
        > 1
    {
        return Err("MCP 包装字段冲突".into());
    }
    if let Some(servers) = obj.remove("mcp_servers") {
        obj.insert("mcpServers".into(), servers);
    }
    Ok(data)
}
#[cfg(test)]
mod tests {
    use super::document;
    #[test]
    fn explicit_codecs_keep_wrapped_settings_and_arbitrary_text_never_becomes_a_command() {
        let toml = "[mcp_servers.sample]\ntype = 'stdio'\ncommand = 'fixture'\nargs = ['--test']";
        let d = document(toml).unwrap();
        assert_eq!(d["mcpServers"]["sample"]["args"][0], "--test");
        let yaml = "type: http\nurl: https://example.invalid/mcp\nheaders:\n  Authorization: Bearer TEST_ONLY";
        let d = document(yaml).unwrap();
        assert_eq!(d["headers"]["Authorization"], "Bearer TEST_ONLY");
        assert!(document("unrecognized arbitrary text").is_err());
        assert!(document(r#"{"mcp":{},"mcp_servers":{}}"#).is_err());
        assert!(
            !super::super::masked::template(yaml)
                .unwrap()
                .contains("TEST_ONLY")
        );
        let original = super::super::masked::template(toml).unwrap();
        assert_eq!(super::super::masked::edited(toml, &original).unwrap(), toml);
    }
}
