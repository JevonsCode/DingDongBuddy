use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};

use super::Res;

pub const VERSION: &str = "2025-11-25";

const LIMIT: usize = 1 << 20;

fn check_envelope(value: &Value, expected_id: i64) -> Res<Value> {
    if value.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Err("协议格式错误".into());
    }
    match value.get("id").and_then(|v| v.as_i64()) {
        Some(id) if id == expected_id => {}
        _ => return Err("请求标识不匹配".into()),
    }
    if value.get("error").is_some() {
        return Err("服务端返回错误".into());
    }
    match value.get("result") {
        Some(result) if result.is_object() => Ok(result.clone()),
        _ => Err("结果格式错误".into()),
    }
}

fn is_negotiated(version: &str) -> bool {
    matches!(version, "2025-11-25" | "2025-06-18" | "2025-03-26")
}

pub fn handshake<F>(mut rpc: F) -> Res<usize>
where
    F: FnMut(&Value, Option<i64>, Option<&str>) -> Res<Option<Value>>,
{
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": VERSION,
            "clientInfo": {
                "name": "DingDong",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "capabilities": {},
        },
    });

    let response = rpc(&request, Some(1), None)?.ok_or_else(|| "初始化响应缺失".to_string())?;
    let result = check_envelope(&response, 1)?;

    let negotiated = result
        .get("protocolVersion")
        .and_then(|v| v.as_str())
        .filter(|v| is_negotiated(v))
        .ok_or_else(|| "协议版本协商失败".to_string())?;
    let server_info = result
        .get("serverInfo")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "服务端信息缺失".to_string())?;
    if !server_info
        .get("name")
        .and_then(|v| v.as_str())
        .map(|v| !v.is_empty())
        .unwrap_or(false)
    {
        return Err("服务端名称无效".into());
    }
    if !server_info
        .get("version")
        .and_then(|v| v.as_str())
        .map(|v| !v.is_empty())
        .unwrap_or(false)
    {
        return Err("服务端版本无效".into());
    }
    if !result
        .get("capabilities")
        .and_then(|v| v.as_object())
        .is_some_and(|c| c.get("tools").is_some_and(serde_json::Value::is_object))
    {
        return Err("工具能力缺失".into());
    }

    let notification = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
    });
    if rpc(&notification, None, Some(negotiated))?.is_some() {
        return Err("初始化通知响应异常".into());
    }

    let list_request = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {},
    });

    let response = rpc(&list_request, Some(2), Some(negotiated))?
        .ok_or_else(|| "工具列表响应缺失".to_string())?;
    let result = check_envelope(&response, 2)?;

    let tools = result
        .get("tools")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "工具列表格式错误".to_string())?;

    for tool in tools {
        if !tool
            .get("name")
            .and_then(|v| v.as_str())
            .map(|v| !v.is_empty())
            .unwrap_or(false)
        {
            return Err("工具名称无效".into());
        }
        if !tool
            .get("inputSchema")
            .and_then(|v| v.as_object())
            .map(|v| !v.is_empty())
            .unwrap_or(false)
        {
            return Err("工具参数模式无效".into());
        }
    }

    Ok(tools.len())
}

pub fn decode<R: Read>(mut reader: R, content_type: &str, id: i64) -> Res<Value> {
    let base = content_type.split(';').next().unwrap_or("").trim();
    if base.eq_ignore_ascii_case("application/json") {
        let mut buffer = Vec::new();
        reader
            .by_ref()
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut buffer)
            .map_err(|_| "读取失败".to_string())?;
        if buffer.len() > LIMIT {
            return Err("响应超出大小限制".into());
        }
        let value: Value =
            serde_json::from_slice(&buffer).map_err(|_| "JSON 解析失败".to_string())?;
        if value.get("id").and_then(|v| v.as_i64()) != Some(id) {
            return Err("响应标识不匹配".into());
        }
        return Ok(value);
    }

    if !base.eq_ignore_ascii_case("text/event-stream") {
        return Err("响应类型不支持".into());
    }

    let mut reader = BufReader::new(reader.by_ref().take(LIMIT as u64 + 1));
    let mut line = Vec::new();
    let mut data = Vec::new();

    loop {
        line.clear();
        let read = reader
            .read_until(b'\n', &mut line)
            .map_err(|_| "读取失败".to_string())?;
        if read == 0 {
            return Err("响应不完整".into());
        }
        if line.len() > LIMIT {
            return Err("响应超出大小限制".into());
        }
        if line.ends_with(b"\n") {
            line.pop();
        }
        if line.ends_with(b"\r") {
            line.pop();
        }
        if line.is_empty() {
            if !data.is_empty() {
                let value: Value =
                    serde_json::from_slice(&data).map_err(|_| "JSON 解析失败".to_string())?;
                if value.get("id").and_then(|v| v.as_i64()) == Some(id) {
                    return Ok(value);
                }
            }
            data.clear();
            continue;
        }
        if line[0] == b':' {
            continue;
        }
        let (field, value) = match line.iter().position(|&b| b == b':') {
            Some(pos) => {
                let field = String::from_utf8_lossy(&line[..pos]).to_string();
                let mut value = &line[pos + 1..];
                if value.first() == Some(&b' ') {
                    value = &value[1..];
                }
                (field, value.to_vec())
            }
            None => continue,
        };
        if field.as_str() == "data" {
            if !data.is_empty() {
                data.push(b'\n');
            }
            data.extend(value);
        }
    }
}
