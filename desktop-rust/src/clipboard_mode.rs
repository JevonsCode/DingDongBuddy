use crate::store::Store;
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{Value, json};

pub(crate) const KEY: &str = "dingdong.mode.clipboardOnly";

#[derive(Clone, Default)]
pub(crate) struct Mode(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Mode {
    pub(crate) fn new(on: bool) -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(on)))
    }
    pub(crate) fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }
    pub(crate) fn set(&self, on: bool) {
        self.0.store(on, std::sync::atomic::Ordering::Release);
    }
}

pub(crate) fn read(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key=? AND value='true')",
        [KEY],
        |row| row.get(0),
    )?)
}

pub(crate) fn enabled(store: &Store) -> bool {
    read(&store.db).unwrap_or(true)
}

pub(crate) fn silent_delivery() -> Value {
    json!({"completion":false,"attention":false,"clipboardOnly":true})
}

pub(crate) fn empty_catalog() -> Value {
    json!({"status":"ok","hash":"clipboard-only",
            "active":{"prompts":[],"skills":[],"mcps":[]}})
}

pub(crate) fn response(method: &str, path: &str) -> Option<(u16, Value)> {
    match (method, path) {
        ("GET" | "POST", "/agent/bridge") => Some((200, empty_catalog())),
        ("POST", "/ding") => Some((200, json!({"status":"suppressed"}))),
        ("POST", "/agent/conversation/progress") => None,
        ("POST", "/agent/conversation/opened") => {
            Some((200, json!({"status":"unchanged","acknowledgedCount":0})))
        }
        ("GET", "/health" | "/clipboard/history" | "/clipboard/groups" | "/clipboard/overview") => {
            None
        }
        ("POST", "/ui/show" | "/clipboard/monitor" | "/clipboard/capture") => None,
        ("GET", "/clipboard/snippets" | "/clipboard/digest" | "/clipboard/insights") => None,
        ("PATCH", path) if path.starts_with("/clipboard/") => None,
        ("POST", path)
            if path.starts_with("/clipboard/restore/")
                || (path.starts_with("/clipboard/snippet/") && path.ends_with("/restore")) =>
        {
            None
        }
        _ => Some((
            403,
            json!({"status":"error","message":"Unavailable in clipboard-only mode."}),
        )),
    }
}

#[cfg(test)]
mod tests;
