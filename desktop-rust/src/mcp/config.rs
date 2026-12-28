pub(crate) mod claude_status;
use super::{Res, Server, Transport, valid_var};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value as TomlValue};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Codex,
    Claude,
    Cursor,
    Gemini,
    Kiro,
    Qwen,
    OpenCode,
    ClaudeDesktop,
    Antigravity,
    AntigravityCli,
    Copilot,
}

impl Client {
    pub const ALL: [Self; 11] = [
        Client::Codex,
        Client::Claude,
        Client::Cursor,
        Client::Gemini,
        Client::Kiro,
        Client::Qwen,
        Client::OpenCode,
        Client::ClaudeDesktop,
        Client::Antigravity,
        Client::AntigravityCli,
        Client::Copilot,
    ];

    pub const fn id(&self) -> &'static str {
        match self {
            Client::Codex => "codex",
            Client::Claude => "claude-code",
            Client::Cursor => "cursor",
            Client::Gemini => "gemini-cli",
            Client::Kiro => "kiro",
            Client::Qwen => "qwen-code",
            Client::OpenCode => "opencode",
            Client::ClaudeDesktop => "claude-desktop",
            Client::Antigravity => "antigravity",
            Client::AntigravityCli => "antigravity-cli",
            Client::Copilot => "copilot-cli",
        }
    }

    pub const fn label(&self) -> &'static str {
        match self {
            Client::Codex => "Codex 项目",
            Client::Claude => "Claude Code 项目",
            Client::Cursor => "Cursor 项目",
            Client::Gemini => "Gemini CLI 项目",
            Client::Kiro => "Kiro 项目",
            Client::Qwen => "Qwen Code 项目",
            Client::OpenCode => "OpenCode 项目",
            Client::ClaudeDesktop => "Claude Desktop 全局",
            Client::Antigravity => "Antigravity 全局",
            Client::AntigravityCli => "Antigravity CLI 全局",
            Client::Copilot => "Copilot CLI 全局",
        }
    }

    pub const fn config_path(&self) -> &'static str {
        match self {
            Client::Codex => ".codex/config.toml",
            Client::Claude => ".mcp.json",
            Client::Cursor => ".cursor/mcp.json",
            Client::Gemini => ".gemini/settings.json",
            Client::Kiro => ".kiro/settings/mcp.json",
            Client::Qwen => ".qwen/settings.json",
            Client::OpenCode => "opencode.json",
            Client::ClaudeDesktop => "claude_desktop_config.json",
            Client::Antigravity | Client::AntigravityCli => "mcp_config.json",
            Client::Copilot => "mcp-config.json",
        }
    }

    pub const fn global(&self) -> bool {
        matches!(
            self,
            Client::ClaudeDesktop | Client::Antigravity | Client::AntigravityCli | Client::Copilot
        )
    }

    pub const fn table_key(&self) -> &'static str {
        match self {
            Client::OpenCode => "mcp",
            _ => "mcpServers",
        }
    }
}
impl Client {
    pub fn evidence_path(self, raw: &str) -> String {
        if self.global() {
            format!("global:{raw}")
        } else {
            raw.to_owned()
        }
    }

    pub fn reported_path(self, stored: &str) -> Option<&str> {
        if self.global() {
            stored.strip_prefix("global:")
        } else {
            (!stored.starts_with("global:")).then_some(stored)
        }
    }
}
impl Client {
    pub const fn global_hint(self) -> &'static str {
        match self {
            Client::ClaudeDesktop => {
                "Claude 全局目录（%APPDATA%/Claude），仅本地 STDIO；远程服务通过 Claude 连接器添加"
            }
            Client::Copilot => "选择用户目录下的 .copilot",
            Client::Antigravity | Client::AntigravityCli => "选择用户目录下的 .gemini/config",
            _ => "",
        }
    }
}

pub fn entry(s: &Server, client: Client) -> Res<Value> {
    let mut keys = std::collections::BTreeSet::new();
    for k in s.headers.keys().chain(s.env_headers.keys()) {
        if !keys.insert(k.to_ascii_lowercase()) {
            return Err("请求头配置冲突".into());
        }
    }
    if s.bearer.is_some() && keys.contains("authorization") {
        return Err("Authorization 凭据配置冲突".into());
    }
    let schema = if client == Client::Codex {
        Client::Codex
    } else {
        Client::Claude
    };
    let d = if s.transport == Transport::Stdio {
        stdio_entry(s, schema)?
    } else {
        http_entry(s, schema)?
    };
    extra_entry(s, client, d)
}
fn extra_entry(s: &Server, client: Client, mut d: Value) -> Res<Value> {
    match client {
        Client::Cursor => {
            translate(&mut d, client)?;
        }
        Client::Gemini | Client::Qwen => {
            let obj = d.as_object_mut().ok_or("配置格式错误")?;
            obj.remove("type");
            if s.transport == Transport::Http {
                let url = obj.remove("url").ok_or("配置格式错误")?;
                obj.insert("httpUrl".to_string(), url);
            }
        }
        Client::Kiro => {
            if s.transport == Transport::LegacySse {
                return Err("LegacySse 不支持 Kiro 客户端".into());
            }
            let obj = d.as_object_mut().ok_or("配置格式错误")?;
            obj.remove("type");
        }
        Client::OpenCode => {
            translate(&mut d, client)?;
            if s.transport == Transport::Stdio {
                let mut args = vec![d["command"].clone()];
                if let Some(extra) = d["args"].as_array() {
                    args.extend(extra.iter().cloned());
                }
                return Ok(
                    json!({"type": "local", "command": args, "environment": d["env"].clone()}),
                );
            }
            if s.transport == Transport::Http {
                return Ok(
                    json!({"type": "remote", "url": d["url"].clone(), "headers": d["headers"].clone()}),
                );
            }
            return Err("LegacySse 不支持 OpenCode 客户端".into());
        }
        Client::ClaudeDesktop => {
            if s.transport != Transport::Stdio {
                return Err("远程服务需在 Claude 的连接器中添加".into());
            }
            if !s.vars().is_empty() {
                return Err("Claude Desktop 本地配置无法展开这些变量".into());
            }
            let obj = d.as_object_mut().ok_or("配置格式错误")?;
            obj.remove("type");
        }
        Client::Antigravity | Client::AntigravityCli => {
            if s.transport == Transport::LegacySse {
                return Err("Antigravity 不支持 Legacy SSE".to_string());
            }
            if !s.vars().is_empty() {
                return Err("当前适配器无法保留此变量引用，请在客户端原生界面配置".to_string());
            }
            let obj = d.as_object_mut().ok_or("配置格式错误")?;
            obj.remove("type");
            if s.transport == Transport::Http
                && let Some(url) = obj.remove("url")
            {
                obj.insert("serverUrl".to_string(), url);
            }
        }

        Client::Copilot => {
            if s.transport == Transport::Stdio {
                d["type"] = json!("local");
            }
        }
        Client::Codex | Client::Claude => {}
    }
    Ok(d)
}
fn translate(d: &mut Value, c: Client) -> Res<()> {
    match d {
        Value::String(s) => {
            *s = super::expand_with(s, |name| {
                Some(match c {
                    Client::Cursor => format!("${{env:{name}}}"),
                    Client::OpenCode => format!("{{env:{name}}}"),
                    _ => format!("${{{name}}}"),
                })
            })?;
        }
        Value::Array(xs) => {
            for x in xs {
                translate(x, c)?;
            }
        }
        Value::Object(map) => {
            for x in map.values_mut() {
                translate(x, c)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn full_var(s: &str) -> Option<&str> {
    let inner = s.strip_prefix("${")?.strip_suffix('}')?;
    let name = inner.strip_prefix("env:").unwrap_or(inner);
    valid_var(name).then_some(name)
}

fn claude(s: &str) -> String {
    super::expand_with(s, |name| Some(format!("${{{name}}}"))).unwrap_or_else(|_| s.to_owned())
}

fn stdio_entry(s: &Server, client: Client) -> Res<Value> {
    match client {
        Client::Claude
        | Client::Cursor
        | Client::Gemini
        | Client::Kiro
        | Client::Qwen
        | Client::OpenCode
        | Client::ClaudeDesktop
        | Client::Antigravity
        | Client::AntigravityCli
        | Client::Copilot => Ok(json!({
            "type": "stdio",
            "command": claude(&s.command),
            "args": s.args.iter().map(|x| claude(x)).collect::<Vec<_>>(),
            "env": s.env.iter().map(|(k, v)| (k, claude(v))).collect::<std::collections::BTreeMap<_, _>>()
        })),
        Client::Codex => {
            if s.command.contains("${") {
                return Err("Codex 环境变量引用格式不兼容".into());
            }
            for x in &s.args {
                if x.contains("${") {
                    return Err("Codex 环境变量引用格式不兼容".into());
                }
            }
            let mut env = std::collections::BTreeMap::new();
            let mut pass = Vec::new();
            for (k, v) in &s.env {
                if full_var(v) == Some(k.as_str()) {
                    pass.push(k.clone());
                } else if v.contains("${") {
                    return Err("Codex 环境变量引用格式不兼容".into());
                } else {
                    env.insert(k.clone(), v.clone());
                }
            }
            let mut config = json!({ "command": &s.command, "args": &s.args });
            if !env.is_empty() {
                config["env"] = json!(env);
            }
            if !pass.is_empty() {
                config["env_vars"] = json!(pass);
            }
            Ok(config)
        }
    }
}

fn http_entry(s: &Server, client: Client) -> Res<Value> {
    if client == Client::Codex {
        if s.transport == Transport::LegacySse {
            return Err("Codex 不支持 LegacySse 传输".into());
        }
        if s.url.contains("${") {
            return Err("Codex 不支持 URL 中的变量".into());
        }
        let mut h: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
        let mut vars = s.env_headers.clone();
        for (k, v) in &s.headers {
            if let Some(var) = full_var(v) {
                vars.insert(k.clone(), var.to_string());
            } else if v.contains("${") {
                return Err("Codex 不支持复合请求头变量".into());
            } else {
                h.insert(k.clone(), v.clone());
            }
        }
        let mut doc = json!({"url": &s.url});
        if !h.is_empty() {
            doc["http_headers"] = json!(h);
        }
        if !vars.is_empty() {
            doc["env_http_headers"] = json!(vars);
        }
        if let Some(var) = &s.bearer {
            doc["bearer_token_env_var"] = json!(var);
        }
        Ok(doc)
    } else {
        let mut h: std::collections::BTreeMap<String, String> = s
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), claude(v)))
            .collect();
        for (k, var) in &s.env_headers {
            h.insert(k.clone(), format!("${{{var}}}"));
        }
        if let Some(var) = &s.bearer {
            h.insert("Authorization".into(), format!("Bearer ${{{var}}}"));
        }
        Ok(json!({
            "type": if s.transport == Transport::LegacySse { "sse" } else { "http" },
            "url": claude(&s.url),
            "headers": h
        }))
    }
}

pub(crate) fn to_toml(v: &Value) -> Res<TomlValue> {
    match v {
        Value::String(s) => Ok(TomlValue::from(s.as_str())),
        Value::Object(obj) => {
            let mut table = InlineTable::new();
            for (k, val) in obj {
                table.insert(k, to_toml(val)?);
            }
            Ok(TomlValue::InlineTable(table))
        }
        Value::Array(arr) => {
            let mut array = Array::new();
            for val in arr {
                array.push(to_toml(val)?);
            }
            Ok(TomlValue::Array(array))
        }
        Value::Number(n) => {
            if n.is_i64() {
                Ok(TomlValue::from(n.as_i64().unwrap()))
            } else {
                Err("不支持的数值类型".to_string())
            }
        }
        Value::Bool(b) => Ok(TomlValue::from(*b)),
        _ => Err("不支持的 JSON 类型".to_string()),
    }
}

pub(crate) fn as_json(item: &Item) -> Option<Value> {
    let value = item.clone().into_value().ok()?;
    normalize_toml_value(&value)
}

fn normalize_toml_value(v: &toml_edit::Value) -> Option<Value> {
    if let Some(s) = v.as_str() {
        return Some(Value::String(s.to_owned()));
    }
    if let Some(i) = v.as_integer() {
        return Some(Value::Number(i.into()));
    }
    if let Some(b) = v.as_bool() {
        return Some(Value::Bool(b));
    }
    if let Some(arr) = v.as_array() {
        let mut out = Vec::new();
        for elem in arr.iter() {
            out.push(normalize_toml_value(elem)?);
        }
        return Some(Value::Array(out));
    }
    if let Some(table) = v.as_inline_table() {
        let mut map = serde_json::Map::new();
        for (key, val) in table.iter() {
            map.insert(key.to_owned(), normalize_toml_value(val)?);
        }
        return Some(Value::Object(map));
    }
    None
}

fn merge(client: Client, raw: &str, name: &str, want: &Value) -> Res<Option<String>> {
    if client == Client::Codex {
        merge_toml(raw, name, want)
    } else {
        super::config_json::merge(raw, client.table_key(), name, want)
    }
}
fn merge_toml(raw: &str, name: &str, want: &Value) -> Res<Option<String>> {
    let mut doc = raw
        .parse::<DocumentMut>()
        .map_err(|_| "项目 TOML 格式无效")?;
    let item = doc
        .as_table_mut()
        .entry("mcp_servers")
        .or_insert(Item::Table(Table::new()));
    let table = item
        .as_table_like_mut()
        .ok_or("项目 mcp_servers 必须为表")?;
    if let Some(old) = table.get(name) {
        return if as_json(old).as_ref() == Some(want) {
            Ok(None)
        } else {
            Err("同名服务配置冲突".into())
        };
    }
    table.insert(name, Item::Value(to_toml(want)?));
    Ok(Some(doc.to_string()))
}

use sha2::{Digest, Sha256};

pub(crate) fn reject_link(path: &Path) -> Res<()> {
    let md = match fs::symlink_metadata(path) {
        Ok(md) => md,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("配置路径不可访问".into()),
    };
    if md.file_type().is_symlink() {
        return Err("配置路径不可访问".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err("配置路径是重解析点".into());
        }
    }
    Ok(())
}

pub(crate) fn read_bounded(path: &std::path::Path, cap: u64) -> Result<Option<Vec<u8>>, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("项目配置不可读".into()),
    };
    let mut bytes = Vec::new();
    use std::io::Read as _;
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "项目配置不可读")?;
    if bytes.len() as u64 > cap {
        return Err("项目配置过大".into());
    }
    Ok(Some(bytes))
}

fn selected_name(client: Client, base: &Path) -> Res<&'static str> {
    if client != Client::OpenCode {
        return Ok(client.config_path());
    }

    let mut found: Option<&'static str> = None;

    for candidate in [
        "opencode.json",
        "opencode.jsonc",
        ".opencode/opencode.json",
        ".opencode/opencode.jsonc",
    ] {
        if base
            .join(candidate)
            .try_exists()
            .map_err(|_| "无法检查 OpenCode 配置")?
        {
            if found.is_some() {
                return Err("存在多个 OpenCode 项目配置，请先确认配置优先级".into());
            }
            found = Some(candidate);
        }
    }

    Ok(found.unwrap_or(client.config_path()))
}

fn target_for(
    client: Client,
    base: &Path,
    create: bool,
) -> Res<(std::path::PathBuf, std::path::PathBuf)> {
    let relative = selected_name(client, base)?;
    let r = Path::new(relative);
    let mut dir = base.to_path_buf();
    for part in r.parent().into_iter().flat_map(|p| p.components()) {
        let std::path::Component::Normal(p) = part else {
            return Err("配置路径无效".into());
        };
        dir.push(p);
        reject_link(&dir)?;
        if create {
            fs::create_dir_all(&dir).map_err(|_| "无法创建配置目录")?;
            reject_link(&dir)?;
        }
    }
    let target = dir.join(r.file_name().ok_or("配置文件名无效")?);
    reject_link(&target)?;
    Ok((dir, target))
}
fn project_dir(project: &Path) -> Res<std::path::PathBuf> {
    if !project.is_absolute() {
        return Err("项目路径必须为绝对路径".into());
    }
    if !project.is_dir() {
        return Err("项目路径必须为目录".into());
    }
    project
        .canonicalize()
        .map_err(|_| "无法解析项目路径".into())
}
fn proposed_content(
    existing: Option<&[u8]>,
    server: &Server,
    client: Client,
) -> Res<Option<String>> {
    let raw =
        std::str::from_utf8(existing.unwrap_or_default()).map_err(|_| "项目配置不是 UTF-8")?;
    merge(
        client,
        raw.trim_start_matches('\u{feff}'),
        &server.name,
        &entry(server, client)?,
    )
}
pub(crate) fn preview(server: &Server, client: Client, project: &Path) -> Res<String> {
    let project = project_dir(project)?;
    let (_, target) = target_for(client, &project, false)?;
    let existing = read_bounded(&target, 4 * 1024 * 1024)?;
    let state = match proposed_content(existing.as_deref(), server, client)? {
        None => "配置已一致",
        Some(_) if existing.is_some() => "预计更新",
        Some(_) => "预计创建",
    };
    Ok(format!(
        "{state} {}",
        target.strip_prefix(&project).unwrap_or(&target).display()
    ))
}
pub fn install(server: &Server, client: Client, project: &Path) -> Res<String> {
    let project = project_dir(project)?;
    let (cfg_dir, target) = target_for(client, &project, true)?;
    let hash = Sha256::digest(target.as_os_str().as_encoded_bytes());
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(std::env::temp_dir().join(format!("dingdong-mcp-{hash:x}.lock")))
        .map_err(|_| "无法打开配置锁")?;
    lock.lock().map_err(|_| "无法锁定配置")?;

    let existing = read_bounded(&target, 4 * 1024 * 1024)?;
    let Some(content) = proposed_content(existing.as_deref(), server, client)? else {
        return Ok(if client.global() {
            "全局配置已一致"
        } else {
            "项目配置已一致"
        }
        .into());
    };
    let mut tmp = tempfile::NamedTempFile::new_in(&cfg_dir).map_err(|_| "无法建立临时配置")?;
    if existing.is_some() {
        tmp.as_file()
            .set_permissions(
                fs::metadata(&target)
                    .map_err(|_| "无法读取权限")?
                    .permissions(),
            )
            .map_err(|_| "无法复制文件权限")?;
    }
    tmp.write_all(content.as_bytes())
        .and_then(|_| tmp.flush())
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| "无法写入临时配置")?;
    reject_link(&cfg_dir)?;
    reject_link(&target)?;
    if read_bounded(&target, 4 * 1024 * 1024)? != existing {
        return Err("配置被其他进程修改".into());
    }
    if existing.is_some() {
        tmp.persist(&target).map_err(|_| "无法替换配置")?;
    } else {
        tmp.persist_noclobber(&target)
            .map_err(|_| "目标配置已存在或不可写")?;
    }
    Ok(if client.global() {
        "已写入全局配置"
    } else {
        "已写入项目配置"
    }
    .into())
}

#[cfg(test)]
mod extra_client_tests {
    use super::*;

    #[test]
    fn native_formats_scope_comments_and_conflicts() {
        let tmp = tempfile::tempdir().unwrap();
        let s = Server::parse(
            &json!({"url": "https://sample.invalid/mcp", "headers": {"Authorization": "${QA_AUTH}"}})
                .to_string(),
            "sample",
        )
        .unwrap();

        for c in [
            Client::Cursor,
            Client::Gemini,
            Client::Kiro,
            Client::Qwen,
            Client::OpenCode,
        ] {
            let base = tmp.path().join(c.id());
            fs::create_dir_all(&base).unwrap();
            let dest = if c == Client::OpenCode {
                base.join("opencode.jsonc")
            } else {
                base.join(c.config_path())
            };
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::write(&dest, "{\n // keep me\n \"other\":true,\n}").unwrap();

            install(&s, c, &base).unwrap();
            let body = fs::read_to_string(&dest).unwrap();
            assert!(body.contains("// keep me"));

            let doc: Value =
                jsonc_parser::parse_to_serde_value(&body, &Default::default()).unwrap();
            let e = &doc[c.table_key()]["sample"];
            let endpoint = if matches!(c, Client::Gemini | Client::Qwen) {
                "httpUrl"
            } else {
                "url"
            };
            assert_eq!(e[endpoint], s.url);

            let auth = match c {
                Client::Cursor => "${env:QA_AUTH}",
                Client::OpenCode => "{env:QA_AUTH}",
                _ => "${QA_AUTH}",
            };
            assert_eq!(e["headers"]["Authorization"], auth);

            install(&s, c, &base).unwrap();
            assert_eq!(fs::read_to_string(&dest).unwrap(), body);

            let mut different = s.clone();
            different.url = "https://different.invalid".into();
            assert!(install(&different, c, &base).is_err());
            assert_eq!(fs::read_to_string(&dest).unwrap(), body);
        }
    }
}
#[cfg(test)]
mod local_config_cases {
    use super::*;

    #[test]
    fn desktop_global_and_local_command_paths() {
        let base = tempfile::tempdir().unwrap();
        let c = Client::ClaudeDesktop;
        let s = Server::parse(r#"{"command":"node","args":["native-fixture"]}"#, "demo").unwrap();
        install(&s, c, base.path()).unwrap();
        let raw = fs::read_to_string(base.path().join("claude_desktop_config.json")).unwrap();
        let doc: Value = jsonc_parser::parse_to_serde_value(&raw, &Default::default()).unwrap();
        assert_eq!(doc["mcpServers"]["demo"]["command"], "node");
        assert_eq!(doc["mcpServers"]["demo"]["args"][0], "native-fixture");
        assert!(c.evidence_path("sandbox").starts_with("global:"));
        assert!(Client::Codex.reported_path("global:sandbox").is_none());

        let r = Server::parse(r#"{"url":"https://example.test/mcp"}"#, "remote").unwrap();
        assert!(install(&r, c, base.path()).is_err());

        let local = Server::parse(
            r#"{"command":"node","args":["serve"],"env":{"TOKEN":"${SYNTHETIC}"}}"#,
            "local",
        )
        .unwrap();
        let target = tempfile::tempdir().unwrap();
        install(&local, Client::OpenCode, target.path()).unwrap();
        let doc: Value = jsonc_parser::parse_to_serde_value(
            &fs::read_to_string(target.path().join("opencode.json")).unwrap(),
            &Default::default(),
        )
        .unwrap();
        assert_eq!(doc["mcp"]["local"]["command"], json!(["node", "serve"]));
        assert_eq!(
            doc["mcp"]["local"]["environment"]["TOKEN"],
            "{env:SYNTHETIC}"
        );
    }
    #[test]
    fn files_conflict() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join(".opencode")).unwrap();
        let file1 = t.path().join("opencode.jsonc");
        let file2 = t.path().join(".opencode/opencode.json");
        fs::write(&file1, b"sentinel1").unwrap();
        fs::write(&file2, b"sentinel2").unwrap();
        assert!(target_for(Client::OpenCode, t.path(), true).is_err());
        assert_eq!(fs::read(&file1).unwrap(), b"sentinel1");
        assert_eq!(fs::read(&file2).unwrap(), b"sentinel2");
        assert!(!t.path().join("opencode.json").exists());
    }

    #[test]
    fn wrong_cursor_json() {
        assert!(
            super::super::config_json::merge(
                "{broken",
                "mcpServers",
                "fixture",
                &json!({"url":"https://test.invalid"})
            )
            .is_err()
        );
        assert!(
            super::super::config_json::merge(
                "[]",
                "mcpServers",
                "fixture",
                &json!({"url":"https://test.invalid"})
            )
            .is_err()
        );
    }

    #[test]
    fn reject_unresolved_desktop_vars() {
        let d = tempfile::tempdir().unwrap();
        let s = Server::parse(
            r#"{"command":"dummy","env":{"KEY":"${QA_VAR}"}}"#,
            "fixture",
        )
        .unwrap();
        assert!(install(&s, Client::ClaudeDesktop, d.path()).is_err());
        assert!(!d.path().join("claude_desktop_config.json").exists());
    }
    #[test]
    fn duplicate_targets_preserved() {
        assert!(
            super::super::config_json::merge(
                "{\"mcpServers\":{},\"mcpServers\":{}}",
                "mcpServers",
                "qa",
                &json!({"url":"https://example.invalid"})
            )
            .is_err()
        );
        assert!(
            super::super::config_json::merge(
                "{\"mcpServers\":{\"qa\":{},\"qa\":{}}}",
                "mcpServers",
                "qa",
                &json!({"url":"https://example.invalid"})
            )
            .is_err()
        );
    }
    #[test]
    fn legacy_rendering_keeps_source_values() {
        let http = Server::parse(
            r#"{"url":"https://qa.invalid/mcp","headers":{"X-Fixture":"local-synthetic"}}"#,
            "svc",
        )
        .unwrap();

        for client in [Client::Antigravity, Client::AntigravityCli] {
            let entry = entry(&http, client).unwrap();
            assert_eq!(entry["serverUrl"], "https://qa.invalid/mcp");
            assert_eq!(entry["headers"]["X-Fixture"], "local-synthetic");
        }

        let var_http = Server::parse(
            r#"{"url":"https://qa.invalid/mcp","headers":{"Authorization":"Bearer ${QA_VAR}"}}"#,
            "svc",
        )
        .unwrap();
        assert!(entry(&var_http, Client::Antigravity).is_err());

        let copilot_entry = entry(&var_http, Client::Copilot).unwrap();
        assert_eq!(
            copilot_entry["headers"]["Authorization"],
            "Bearer ${QA_VAR}"
        );

        let copilot_stdio = Server::parse(r#"{"command":"cmd-fixture"}"#, "svc").unwrap();
        let copilot_stdio_entry = entry(&copilot_stdio, Client::Copilot).unwrap();
        assert_eq!(copilot_stdio_entry["type"], "local");
    }
    #[test]
    fn legacy_global_destinations_isolated() {
        use super::*;
        let s = Server::parse(r#"{"command":"fixture-no-run","args":["serve"]}"#, "sv").unwrap();
        let cases = [
            (Client::Antigravity, "mcp_config.json"),
            (Client::AntigravityCli, "mcp_config.json"),
            (Client::Copilot, "mcp-config.json"),
        ];

        for (c, filename) in cases {
            let d = tempfile::tempdir().unwrap();
            assert!(c.global());
            install(&s, c, d.path()).unwrap();

            let raw = std::fs::read_to_string(d.path().join(filename)).unwrap();
            let doc: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(doc["mcpServers"]["sv"]["command"], "fixture-no-run");

            assert_eq!(
                c.reported_path(&c.evidence_path("staging")),
                Some("staging")
            );
        }
    }
}
