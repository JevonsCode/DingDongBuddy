use super::{Res, Server, Transport, expand_with, wire};
use std::collections::BTreeMap;
use std::time::Duration;
use url::Url;

pub fn check(server: &Server) -> Res<usize> {
    match &server.transport {
        Transport::Http => http(server),
        Transport::Stdio => super::stdio::check(server),
        Transport::LegacySse => Err("旧版 SSE 端点需使用支持的客户端".into()),
    }
}

fn resolve(s: &str) -> Res<String> {
    expand_with(s, |k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

fn headers(server: &Server) -> Res<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    let mut add = |name: &str, value: String| -> Res<()> {
        let name = name.to_ascii_lowercase();
        ureq::http::HeaderName::from_bytes(name.as_bytes()).map_err(|_| "请求头名称无效")?;
        ureq::http::HeaderValue::from_str(&value).map_err(|_| "请求头值无效")?;
        if matches!(
            name.as_str(),
            "host"
                | "connection"
                | "content-length"
                | "transfer-encoding"
                | "accept"
                | "content-type"
                | "mcp-session-id"
                | "mcp-protocol-version"
        ) || map.insert(name, value).is_some()
        {
            return Err("重复或保留的请求头".into());
        }
        Ok(())
    };
    fn env_value(name: &str) -> Res<String> {
        std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("缺少变量 {name}"))
    }
    for (k, v) in &server.headers {
        add(k, resolve(v)?)?;
    }
    for (k, var) in &server.env_headers {
        add(k, env_value(var)?)?;
    }
    if let Some(var) = &server.bearer {
        add("authorization", format!("Bearer {}", env_value(var)?))?;
    }
    Ok(map)
}

fn http(server: &Server) -> Res<usize> {
    let url = Url::parse(&resolve(&server.url)?).map_err(|_| "地址格式无效")?;
    if url.host().is_none() || !matches!(url.scheme(), "http" | "https") {
        return Err("MCP 地址必须使用 HTTP 或 HTTPS".into());
    }

    if !url.username().is_empty() || url.password().is_some() {
        return Err("请在请求头或环境变量中配置 HTTP 凭据".into());
    }
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(7)))
            .http_status_as_error(false)
            .max_redirects(0)
            .build(),
    );

    let headers = headers(server)?;
    let mut session: Option<String> = None;

    wire::handshake(
        |message: &serde_json::Value,
         id: Option<i64>,
         version: Option<&str>|
         -> Res<Option<serde_json::Value>> {
            let mut req = agent
                .post(url.as_str())
                .header("Accept", "application/json, text/event-stream")
                .header("Content-Type", "application/json");

            for (k, v) in &headers {
                req = req.header(k.as_str(), v.as_str());
            }

            if let Some(ver) = version {
                req = req.header("Mcp-Protocol-Version", ver);
                if let Some(ref sid) = session {
                    req = req.header("Mcp-Session-Id", sid.as_str());
                }
            }

            let mut resp = req.send_json(message).map_err(|_| "网络连接失败或超时")?;
            let status = resp.status().as_u16();

            if matches!(status, 401 | 403) {
                return Err("凭据无效或已过期".into());
            }
            let Some(id) = id else {
                return if status == 202 {
                    Ok(None)
                } else {
                    Err(format!("初始化通知返回 HTTP {status}"))
                };
            };
            if status != 200 {
                return Err(format!("服务返回 HTTP {status}"));
            }
            if id == 1
                && let Some(v) = resp.headers().get("Mcp-Session-Id")
            {
                let s = v.to_str().map_err(|_| "会话标识无效")?;
                if s.is_empty() || s.len() > 1024 || !s.bytes().all(|b| (0x21..=0x7e).contains(&b))
                {
                    return Err("会话标识无效".into());
                }
                session = Some(s.to_owned());
            }
            let ct = resp
                .headers()
                .get("Content-Type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            wire::decode(resp.body_mut().as_reader(), &ct, id).map(Some)
        },
    )
}
