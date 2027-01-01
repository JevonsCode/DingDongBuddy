use super::Bridge;
use crate::{platform::Event, store::Store};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tiny_http::{Header, Request, Response, Server, StatusCode};

const MAX_BODY: usize = 8 * 1024 * 1024;

fn api_listener(requested: u16) -> std::io::Result<TcpListener> {
    let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, requested)).or_else(|error| {
        if requested != 0 {
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        } else {
            Err(error)
        }
    })?;
    // On Windows accepted connections inherit this listener option. A short final write
    // otherwise sometimes waits for a delayed ACK, even on loopback.
    #[cfg(windows)]
    let _ = socket2::SockRef::from(&tcp).set_tcp_nodelay(true);
    Ok(tcp)
}

pub(crate) struct Service {
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    port: u16,
    dir: PathBuf,
    _profile_lock: File,
}
impl Service {
    #[cfg(test)]
    pub fn start(dir: &Path, requested: u16, notify: async_channel::Sender<Event>) -> Result<Self> {
        Self::start_claimed(
            dir,
            crate::desktop_instance::for_service(dir)?,
            requested,
            notify,
        )
    }
    pub(crate) fn start_claimed(
        dir: &Path,
        lock: File,
        requested: u16,
        notify: async_channel::Sender<Event>,
    ) -> Result<Self> {
        let tcp = api_listener(requested)?;
        let port = tcp.local_addr()?.port();
        let server =
            Arc::new(Server::from_listener(tcp, None).map_err(|e| anyhow::anyhow!("{e}"))?);
        let stop = Arc::new(AtomicBool::new(false));
        let db = Store::open(dir, false)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        write!(tmp, "{port}")?;
        tmp.as_file().sync_all()?;
        tmp.persist(dir.join("api-port"))?;
        let service = Self {
            server: server.clone(),
            dir: dir.to_owned(),
            port,
            stop: stop.clone(),
            _profile_lock: lock,
        };
        if !cfg!(test) {
            crate::store::attention::watch(dir.to_path_buf(), stop.clone(), notify.clone())?;
        }
        let queue = |name: &str, capacity: usize| -> std::io::Result<_> {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Request>(capacity);
            let folder = dir.to_path_buf();
            let pending_runs = db.pending_runs.clone();
            let notify = notify.clone();
            let stop = stop.clone();
            thread::Builder::new().name(name.into()).spawn(move || {
                let mut bridge = Bridge::default();
                let mut store = None;
                while let Ok(request) = rx.recv() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    if store.is_none() {
                        store = Store::open(&folder, false).ok().map(|mut s| {
                            s.pending_runs = pending_runs.clone();
                            s
                        });
                    }
                    if let Some(s) = &store {
                        serve(request, &mut bridge, s, &notify, port);
                    } else {
                        let _ = request.respond(Response::empty(StatusCode(503)));
                    }
                }
            })?;
            Ok(tx)
        };
        let catalog_tx = queue("DingDong resource catalog", 8)?;
        // Keep the order of stop, progress and receipt hooks while a Codex
        // metadata lookup is pending. Clipboard and library requests stay live.
        let reminder_tx = queue("DingDong reminder delivery", 32)?;
        thread::Builder::new()
            .name("DingDong Agent API".into())
            .spawn(move || {
                let mut bridge = Bridge::default();
                while !stop.load(Ordering::Acquire) {
                    let Ok(req) = server.recv() else {
                        break;
                    };
                    let queue = match (
                        req.method().as_str(),
                        req.url().split('?').next().unwrap_or_default(),
                    ) {
                        ("GET" | "POST", "/agent/bridge") => Some(&catalog_tx),
                        (
                            "POST",
                            "/ding" | "/agent/conversation/progress" | "/agent/conversation/opened",
                        ) => Some(&reminder_tx),
                        _ => None,
                    };
                    if let Some(queue) = queue {
                        if let Err(err) = queue.try_send(req) {
                            let req = match err {
                                std::sync::mpsc::TrySendError::Full(r)
                                | std::sync::mpsc::TrySendError::Disconnected(r) => r,
                            };
                            let _ = req.respond(Response::empty(StatusCode(503)));
                        }
                    } else {
                        serve(req, &mut bridge, &db, &notify, port);
                    }
                }
            })?;
        Ok(service)
    }
    pub fn port(&self) -> u16 {
        self.port
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.server.unblock();
        let path = self.dir.join("api-port");
        if std::fs::read_to_string(&path).ok().as_deref() == Some(&self.port.to_string()) {
            let _ = std::fs::remove_file(path);
        }
    }
}
fn header<'a>(q: &'a Request, name: &'static str) -> Option<&'a str> {
    q.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}
fn localhost(h: &str) -> bool {
    let Ok(authority) = h.parse::<http::uri::Authority>() else {
        return false;
    };
    matches!(
        authority.host().to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "[::1]"
    )
}
fn error(status: u16, msg: &str) -> (u16, Value) {
    (status, json!({"status":"error","message":msg}))
}
fn serve(
    mut req: Request,
    bridge: &mut Bridge,
    db: &Store,
    notify: &async_channel::Sender<Event>,
    port: u16,
) {
    let result = (|| -> Result<(u16, Value)> {
        let verb = req.method().as_str().to_owned();
        let path = req.url().to_owned();
        ensure!(
            path.starts_with('/') && !path.starts_with("//"),
            "无效的请求路径"
        );
        let endpoint = url::Url::parse(&format!("http://127.0.0.1{path}"))?;
        if !header(&req, "Host").is_some_and(localhost) {
            return Ok(error(403, "只接受本机请求"));
        }
        if !(verb == "GET" && endpoint.path() == "/health")
            && (header(&req, "Origin").is_some_and(|v| !v.trim().is_empty())
                || header(&req, "Sec-Fetch-Site").is_some_and(|v| {
                    !matches!(
                        v.trim().to_ascii_lowercase().as_str(),
                        "none" | "same-origin"
                    )
                }))
        {
            return Ok(error(403, "不接受跨来源请求"));
        }
        let query = Value::Object(
            endpoint
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), Value::String(v.into_owned())))
                .collect(),
        );
        let input = if matches!(verb.as_str(), "POST" | "PATCH" | "PUT") {
            let ct = header(&req, "Content-Type")
                .unwrap_or_default()
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let no_body = ct.is_empty()
                && req.body_length().unwrap_or(0) == 0
                && header(&req, "Transfer-Encoding").is_none();
            let clipboard_action = endpoint.path() == "/clipboard/capture"
                || endpoint.path().starts_with("/clipboard/restore/")
                || endpoint.path().starts_with("/clipboard/snippet/")
                || endpoint.path().starts_with("/clipboard/promote/");
            if ct != "application/json" && !ct.ends_with("+json") && !(no_body && clipboard_action)
            {
                return Ok(error(415, "请求需要 JSON"));
            }
            if req.body_length().is_some_and(|l| l > MAX_BODY) {
                return Ok(error(413, "请求正文过大"));
            }
            let mut body = Vec::new();
            req.as_reader()
                .take(MAX_BODY as u64 + 1)
                .read_to_end(&mut body)?;
            if body.len() > MAX_BODY {
                return Ok(error(413, "请求正文过大"));
            }
            if body.is_empty() {
                json!({})
            } else {
                serde_json::from_slice(&body)?
            }
        } else {
            query.clone()
        };
        let modules = crate::clipboard_mode::Modules::read(&db.db)?;
        if let Some(response) = modules.response(&verb, endpoint.path()) {
            return Ok(response);
        }
        if let Some(response) = crate::store::clipboard_api::workflow_route(
            db, &verb, &endpoint, &query, &input, notify,
        )? {
            return Ok(response);
        }
        if let Some(reply) =
            super::library_api::route(db, &verb, &endpoint, &query, &input, notify)?
        {
            return Ok(reply);
        }
        match (verb.as_str(), endpoint.path()) {
            ("POST", "/ui/show") => {
                let requested = endpoint
                    .query_pairs()
                    .find(|(k, _)| k == "tab")
                    .map(|(_, v)| v.into_owned())
                    .unwrap_or_else(|| input["tab"].as_str().unwrap_or("today").into());
                let (name, event) = match requested.trim().to_lowercase().as_str() {
                    "current" => ("current", Event::ShowCurrent),
                    "development-test-panel" if cfg!(feature = "preview") => {
                        ("development-test-panel", Event::DevPanel)
                    }
                    "clipboard" if modules.clipboard => ("clipboard", Event::ShowWorkspace(2)),
                    "settings" => ("settings", Event::Settings),
                    "voice" if modules.notifications => {
                        let Some(n) = input["issueNumber"]
                            .as_u64()
                            .filter(|n| (1..=2147483647).contains(n))
                        else {
                            return Ok(error(400, "Invalid voice issue number"));
                        };
                        ("voice", Event::Voice(n as u32))
                    }
                    "today" | "home" if modules.notifications => ("today", Event::ShowWorkspace(0)),
                    "library" | "resources" if modules.library => {
                        ("library", Event::ShowWorkspace(1))
                    }
                    "api" | "agent-api" if modules.library || modules.notifications => {
                        ("api", Event::AgentApi)
                    }
                    "plugins" | "market" if modules.library => ("plugins", Event::Plugins),
                    "today" | "home" | "library" | "resources" | "api" | "agent-api"
                    | "plugins" | "market" | "voice" | "clipboard" => {
                        return Ok(error(403, "Module disabled."));
                    }
                    _ => return Ok(error(400, "Invalid UI tab")),
                };
                notify.try_send(event)?;
                Ok((
                    200,
                    json!({"status":"shown","service":"DingDong","tab":name}),
                ))
            }
            ("POST", "/clipboard/monitor") => {
                let query = endpoint
                    .query_pairs()
                    .find(|(k, _)| k == "enabled")
                    .and_then(|(_, v)| v.parse::<bool>().ok());
                let Some(on) = query.or_else(|| input["enabled"].as_bool()) else {
                    return Ok(error(400, "enabled must be true or false"));
                };
                notify.try_send(Event::SetMonitoring(on))?;
                Ok((
                    200,
                    json!({"status":if on{"enabled"}else{"disabled"},"feature":"clipboard-monitor"}),
                ))
            }
            ("GET", "/clipboard/history") => crate::store::clipboard_api::history(db, &input),
            ("GET", "/clipboard/overview") => crate::store::clipboard_api::summary(db, false),
            ("GET", "/clipboard/groups") => crate::store::clipboard_api::summary(db, true),
            ("GET", "/health") => Ok((
                200,
                json!({"status":"ok","app":"DingDong","version":env!("CARGO_PKG_VERSION")}),
            )),
            (
                "GET",
                "/agent/manifest"
                | "/.well-known/dingdong-agent.json"
                | "/agent/capabilities"
                | "/system/status",
            ) => Ok((
                200,
                super::compatibility::discovery(db, endpoint.path(), port)?,
            )),
            ("GET" | "POST", "/agent/bridge") => {
                let input = if verb == "GET" {
                    super::compatibility::bridge_query(&input)
                } else {
                    input
                };
                let (catalog, tracked) = bridge.catalog_with_usage(db, &input)?;
                if tracked {
                    let _ = notify.try_send(Event::Resources);
                }
                if input["task"].as_str().is_some_and(|v| !v.trim().is_empty())
                    && crate::clipboard_mode::Modules::read(&db.db)?.notifications
                {
                    let _ = notify.try_send(Event::AgentProgress);
                }
                Ok((200, catalog))
            }
            ("GET", "/agent/skills/load" | "/skill") => {
                let res = bridge.load_skill(db, &input)?;
                if res.0 == 200 && res.1["unchanged"] != true {
                    let _ = notify.try_send(Event::Resources);
                }
                Ok(res)
            }
            ("GET", "/agent/skills/file") => bridge.read_file(db, &input),
            ("GET", "/agent/mcps/confirm-use") => {
                let res = bridge.confirm(db, &input)?;
                if res.0 == 200 {
                    let _ = notify.try_send(Event::Resources);
                }
                Ok(res)
            }
            ("POST", "/agent/conversation/progress") => {
                let (response, changed) = db.conversation_progress(&input)?;
                if changed {
                    let _ = notify.try_send(Event::ConversationOpened);
                }
                Ok((200, response))
            }
            ("POST", "/agent/conversation/opened") => {
                let (response, updated) = db.conversation_opened(&input)?;
                if updated {
                    let _ = notify.try_send(Event::ConversationOpened);
                }
                Ok((200, response))
            }
            ("POST", "/ding") => match db.notify_tracking(&input, || {
                let _ = notify.try_send(Event::AgentProgress);
            })? {
                Some(v) => {
                    let reply = json!({"status":"triggered","message":v.message,"alertDesktop":v.alert_desktop,"silent":!v.alert_desktop});
                    let _ = notify.try_send(Event::Reminder(v));
                    Ok((200, reply))
                }
                None => Ok((200, json!({"status":"suppressed"}))),
            },
            ("GET", "/settings/reminders") => Ok((
                200,
                json!({"status":"ok","reminders":db.reminder_profiles()?,"sounds":db.sound_catalog()?,"attentionOnly":db.attention_only()?}),
            )),
            ("POST", "/settings/reminders" | "/settings/reminder-sounds") => {
                let output = if endpoint.path() == "/settings/reminders" {
                    db.change_reminder(&input)?
                } else {
                    db.set_reminder_sounds(&input)?
                };
                let _ = notify.try_send(Event::RemindersChanged);
                Ok((200, output))
            }
            _ => Ok(error(404, "没有此接口")),
        }
    })();
    let (code, value) = result.unwrap_or_else(|_| error(400, "请求参数或本地资源无效"));
    let catalog = req.url().split('?').next() == Some("/agent/bridge");
    let headers = vec![
        Header::from_bytes(
            &b"Content-Type"[..],
            &b"application/json; charset=utf-8"[..],
        )
        .expect("static header"),
        Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).expect("static header"),
    ];
    if catalog
        && *req.http_version() > (1, 0)
        && large_catalog(&value)
        && let Ok((reader, writer)) = std::io::pipe()
    {
        // Serialization starts only after the catalog transaction commits.
        // Backpressure is bounded by the pipe, including for one huge prompt.
        // Dropping the reader on disconnect also unblocks a pending write.
        let body = &value;
        return thread::scope(|scope| {
            let encoder = thread::Builder::new()
                .name("DingDong catalog JSON".into())
                .spawn_scoped(scope, move || {
                    let mut sink = std::io::BufWriter::with_capacity(64 * 1024, writer);
                    if serde_json::to_writer(&mut sink, body).is_ok() {
                        let _ = sink.flush();
                    }
                });
            if encoder.is_ok() {
                let _ = req.respond(Response::new(StatusCode(code), headers, reader, None, None));
            } else {
                buffered_reply(req, code, headers, body);
            }
        });
    }
    buffered_reply(req, code, headers, &value);
}

fn buffered_reply(req: Request, code: u16, headers: Vec<Header>, value: &Value) {
    let bytes = serde_json::to_vec(value).expect("JSON response");
    let len = bytes.len();
    let response = Response::new(
        StatusCode(code),
        headers,
        std::io::Cursor::new(bytes),
        Some(len),
        None,
    );
    let _ = req.respond(response);
}

fn large_catalog(value: &Value) -> bool {
    let mut remaining = 1024 * 1024;
    for prompt in [&value["active"], &value["delta"]["upsert"]]
        .into_iter()
        .filter_map(|part| part["prompts"].as_array())
        .flatten()
    {
        if let Some(content) = prompt["content"].as_str() {
            if content.len() >= remaining {
                return true;
            }
            remaining -= content.len();
        }
    }
    false
}

#[cfg(all(test, windows))]
#[test]
fn local_agent_connections_inherit_nodelay_even_on_a_fallback_port() -> Result<()> {
    let first = api_listener(0)?;
    let second = api_listener(first.local_addr()?.port())?;
    assert_ne!(first.local_addr()?, second.local_addr()?);
    for listener in [first, second] {
        let address = listener.local_addr()?;
        assert_eq!(address.ip(), Ipv4Addr::LOCALHOST);
        let _client =
            std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(3))?;
        let (stream, peer) = listener.accept()?;
        assert!(peer.ip().is_loopback());
        assert!(stream.nodelay()?);
    }
    Ok(())
}
