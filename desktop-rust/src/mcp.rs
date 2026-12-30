use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub mod config;
pub(super) mod config_json;
pub(crate) mod input;
pub mod masked;
mod native_input;
pub mod probe;
mod stdio;
#[cfg(test)]
mod tests;
pub mod wire;

pub type Res<T> = Result<T, String>;

#[derive(Clone, PartialEq, Eq)]
pub enum Transport {
    Http,
    Stdio,
    LegacySse,
}

#[derive(Clone)]
pub struct Server {
    pub name: String,
    pub transport: Transport,
    pub url: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub env_headers: BTreeMap<String, String>,
    pub bearer: Option<String>,
}

pub fn valid_var(name: &str) -> bool {
    let mut chars = name.chars();
    let first = match chars.next() {
        Some(c) => c,
        None => return false,
    };
    if !first.is_ascii_alphabetic() && first != '_' {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn expand_with<F: FnMut(&str) -> Option<String>>(raw: &str, mut lookup: F) -> Res<String> {
    let mut result = String::new();
    let mut remaining = raw;

    while let Some(start) = remaining.find("${") {
        result.push_str(&remaining[..start]);
        let tail = &remaining[start + 2..];
        let end = match tail.find('}') {
            Some(pos) => pos,
            None => {
                result.push('$');
                remaining = &remaining[start + 1..];
                continue;
            }
        };
        let inner = &tail[..end];
        let name = inner.strip_prefix("env:").unwrap_or(inner);
        if !valid_var(name) {
            result.push_str(&remaining[start..start + end + 3]);
            remaining = &remaining[start + end + 3..];
            continue;
        }
        match lookup(name) {
            Some(value) => result.push_str(&value),
            None => return Err(format!("缺少变量 {name}")),
        }
        remaining = &remaining[start + end + 3..];
    }

    result.push_str(remaining);
    Ok(result)
}

impl Server {
    pub fn parse(body: &str, fallback: &str) -> Res<Self> {
        let value = input::document(body)?;
        let value = native_input::normalize(value)?;
        let obj = match &value {
            Value::Object(o) => o,
            _ => return Err("期望 JSON 对象".to_string()),
        };

        let (name, entry) = if obj.contains_key("mcpServers") {
            let wrapped = &obj["mcpServers"];
            if !wrapped.is_object() {
                return Err("mcpServers 必须是对象".to_string());
            }
            let wrapped_obj = wrapped.as_object().unwrap();
            if wrapped_obj.len() != 1 {
                return Err("mcpServers 包装器必须包含恰好一个服务器".to_string());
            }
            let key = wrapped_obj.keys().next().unwrap();
            if safe_name(key).is_none() {
                return Err("包装键名格式无效".to_string());
            }
            (key.clone(), &wrapped_obj[key])
        } else {
            (
                safe_name(fallback).ok_or("回退名称格式无效".to_string())?,
                &value,
            )
        };

        if !entry.is_object() {
            return Err("服务器条目必须是对象".to_string());
        }
        let entry_obj = entry.as_object().unwrap();

        let transport = infer_transport(entry_obj)?;
        let url = if entry_obj.contains_key("url") {
            get_string(entry_obj, "url")?
        } else {
            get_string(entry_obj, "httpUrl")?
        };
        let command = get_string(entry_obj, "command")?;
        let args = get_string_array(entry_obj, "args")?;
        let env = get_string_map(entry_obj, "env")?;
        let headers = if entry_obj.contains_key("headers") {
            get_string_map(entry_obj, "headers")?
        } else {
            get_string_map(entry_obj, "http_headers")?
        };
        let env_headers = get_env_header_map(entry_obj, "env_http_headers")?;
        let bearer = get_bearer(entry_obj)?;

        if transport == Transport::Http {
            if url.is_empty() {
                return Err("HTTP 传输需要 URL".to_string());
            }
            if !command.is_empty() {
                return Err("HTTP 传输不应包含命令".to_string());
            }
        } else if transport == Transport::Stdio {
            if command.is_empty() {
                return Err("stdio 传输需要命令".to_string());
            }
            if !url.is_empty() {
                return Err("stdio 传输不应包含 URL".to_string());
            }
        } else {
            if url.is_empty() {
                return Err("LegacySse 传输需要 URL".to_string());
            }
            if !command.is_empty() {
                return Err("LegacySse 传输不应包含命令".to_string());
            }
        }

        Ok(Server {
            name,
            transport,
            url,
            command,
            args,
            env,
            headers,
            env_headers,
            bearer,
        })
    }

    pub fn vars(&self) -> BTreeSet<String> {
        let mut vars = BTreeSet::new();

        if let Some(ref b) = self.bearer {
            vars.insert(b.clone());
        }

        for v in self.env_headers.values() {
            vars.insert(v.clone());
        }

        collect_placeholders(&self.url, &mut vars);
        collect_placeholders(&self.command, &mut vars);
        for arg in &self.args {
            collect_placeholders(arg, &mut vars);
        }
        for v in self.env.values() {
            collect_placeholders(v, &mut vars);
        }
        for v in self.headers.values() {
            collect_placeholders(v, &mut vars);
        }

        vars
    }
}

fn safe_name(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() && c != '_' && c != '-' {
            return None;
        }
    }
    Some(name.to_string())
}

fn infer_transport(obj: &serde_json::Map<String, Value>) -> Res<Transport> {
    if let Some(t) = obj.get("type") {
        if !t.is_string() {
            return Err("type 字段必须是字符串".to_string());
        }
        let t_str = t.as_str().unwrap();
        match t_str {
            "http" | "streamableHttp" | "streamable-http" => return Ok(Transport::Http),
            "sse" => return Ok(Transport::LegacySse),
            "stdio" => return Ok(Transport::Stdio),
            _ => return Err("未知的传输类型".to_string()),
        }
    }

    let has_url = obj.contains_key("url") || obj.contains_key("httpUrl");
    let has_command = obj.contains_key("command");

    if has_url && has_command {
        return Err("不能同时指定 URL 和 command".to_string());
    }
    if has_url {
        return Ok(Transport::Http);
    }
    if has_command {
        return Ok(Transport::Stdio);
    }

    Err("无法推断传输类型".to_string())
}

fn get_string(obj: &serde_json::Map<String, Value>, key: &str) -> Res<String> {
    if !obj.contains_key(key) {
        return Ok(String::new());
    }
    let v = &obj[key];
    if !v.is_string() {
        return Err(format!("{} 必须是字符串", key));
    }
    Ok(v.as_str().unwrap().to_string())
}

fn get_string_array(obj: &serde_json::Map<String, Value>, key: &str) -> Res<Vec<String>> {
    if !obj.contains_key(key) {
        return Ok(Vec::new());
    }
    let v = &obj[key];
    if !v.is_array() {
        return Err(format!("{} 必须是字符串数组", key));
    }
    let arr = v.as_array().unwrap();
    let mut result = Vec::new();
    for item in arr {
        if !item.is_string() {
            return Err(format!("{} 数组元素必须是字符串", key));
        }
        result.push(item.as_str().unwrap().to_string());
    }
    Ok(result)
}

fn get_string_map(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Res<BTreeMap<String, String>> {
    if !obj.contains_key(key) {
        return Ok(BTreeMap::new());
    }
    let v = &obj[key];
    if !v.is_object() {
        return Err(format!("{} 必须是字符串映射", key));
    }
    let map = v.as_object().unwrap();
    let mut result = BTreeMap::new();
    for (k, val) in map {
        if !val.is_string() {
            return Err(format!("{} 映射值必须是字符串", key));
        }
        result.insert(k.clone(), val.as_str().unwrap().to_string());
    }
    Ok(result)
}

fn get_env_header_map(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Res<BTreeMap<String, String>> {
    if !obj.contains_key(key) {
        return Ok(BTreeMap::new());
    }
    let v = &obj[key];
    if !v.is_object() {
        return Err(format!("{} 必须是字符串映射", key));
    }
    let map = v.as_object().unwrap();
    let mut result = BTreeMap::new();
    for (k, val) in map {
        if !val.is_string() {
            return Err(format!("{} 映射值必须是字符串", key));
        }
        let env_name = val.as_str().unwrap();
        if !valid_var(env_name) {
            return Err(format!("{} 映射值必须是有效的环境变量名", key));
        }
        result.insert(k.clone(), env_name.to_string());
    }
    Ok(result)
}

fn get_bearer(obj: &serde_json::Map<String, Value>) -> Res<Option<String>> {
    let env_key = obj
        .get("bearerTokenEnvVar")
        .or_else(|| obj.get("bearer_token_env_var"));
    if env_key.is_none() {
        return Ok(None);
    }
    let v = env_key.unwrap();
    if !v.is_string() {
        return Err("bearer token env var 必须是字符串".to_string());
    }
    let name = v.as_str().unwrap();
    if !valid_var(name) {
        return Err("bearer token env var 必须是有效的环境变量名".to_string());
    }
    Ok(Some(name.to_string()))
}

fn collect_placeholders(raw: &str, vars: &mut BTreeSet<String>) {
    let _ = expand_with(raw, |name| {
        vars.insert(name.to_owned());
        Some(String::new())
    });
}

impl Server {
    pub fn credential_names(&self) -> Vec<String> {
        let mut names: BTreeSet<String> = BTreeSet::new();

        for key in self.headers.keys().chain(self.env_headers.keys()) {
            let canonical = match key.to_ascii_lowercase().as_str() {
                "authorization" => "Authorization",
                "proxy-authorization" => "Proxy-Authorization",
                "x-api-key" => "X-API-Key",
                "api-key" => "API-Key",
                "x-auth-token" => "X-Auth-Token",
                "x-access-token" => "X-Access-Token",
                _ => continue,
            };
            names.insert(canonical.to_string());
        }

        if self.bearer.is_some() {
            names.insert("Authorization".to_string());
        }

        names.into_iter().collect()
    }
}
