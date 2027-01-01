mod actions;
mod desktop;
mod queries;
mod terms;
#[cfg(test)]
mod tests;
use super::{history, query};
use crate::{platform::Event, store::Store};
use anyhow::Result;
pub(crate) use desktop::DesktopCommand;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

type Reply = (u16, Value);
fn err(code: u16, message: &str) -> Reply {
    (code, json!({"status":"error","message":message}))
}
pub(super) fn disabled() -> Reply {
    err(403, "Clipboard is disabled in DingDong Settings.")
}
pub(super) fn forbidden(only: bool) -> Reply {
    if only {
        return err(403, "Clipboard content access requires Content Management.");
    }
    (
        403,
        json!({"status":"forbidden","message":"Clipboard content access is disabled in DingDong Settings.","setting":"allowAgentClipboardContent"}),
    )
}
#[derive(Default, Copy, Clone)]
struct Access {
    disabled: bool,
    allowed: bool,
    only: bool,
    content: bool,
    sensitive: bool,
}
impl Access {
    fn read(db: &Connection) -> Result<Self> {
        let modules = crate::clipboard_mode::Modules::read(db)?;
        let only = !modules.library;
        let allowed = modules.clipboard
            && !only
            && db
                .prepare_cached("SELECT 1 FROM settings WHERE key=? AND value='true'")?
                .exists([super::PERMISSION])?;
        Ok(Self {
            disabled: !modules.clipboard,
            allowed,
            only,
            ..Self::default()
        })
    }
    fn denied(self) -> Reply {
        if self.disabled {
            disabled()
        } else {
            forbidden(self.only)
        }
    }
    fn flags(mut self, v: &Value) -> std::result::Result<Self, Reply> {
        self.content = query::flag(v, "includeContent").map_err(|e| err(400, e))?;
        self.sensitive = query::flag(v, "includeSensitiveClipboard").map_err(|e| err(400, e))?;
        if self.content && !self.allowed {
            return Err(forbidden(self.only));
        }
        Ok(self)
    }
    fn private_text(&self) -> bool {
        self.allowed && self.content && self.sensitive
    }
}
fn field<'a>(doc: &'a Value, key: &str) -> &'a str {
    doc.get(key).and_then(Value::as_str).unwrap_or("")
}
fn limit(doc: &Value, default: i64, max: i64) -> usize {
    field(doc, "limit")
        .parse::<i64>()
        .unwrap_or(default)
        .clamp(0, max) as usize
}
fn bounded_history() -> String {
    format!(
        "(SELECT c.rid FROM list_cards c WHERE c.section='clip' ORDER BY {} LIMIT 5000)",
        super::ORDER
    )
}
fn find_record(db: &Connection, id: &str, archives: bool) -> Result<Option<i64>> {
    let archive = if archives {
        " UNION ALL SELECT rid FROM list_cards WHERE section='archive' AND id=?1"
    } else {
        ""
    };
    let sql = format!(
        "SELECT c.rid FROM list_cards c JOIN clip_api_meta m USING(rid)
         WHERE c.rid=(SELECT rid FROM list_cards WHERE section='clip' AND id=?1 AND rid IN {} {archive} LIMIT 1)
           AND {}",
        bounded_history(),
        query::guard(true),
    );
    Ok(db
        .prepare_cached(&sql)?
        .query_row([id], |r| r.get(0))
        .optional()?)
}
fn record(db: &Connection, rid: i64, a: Access) -> Result<Value> {
    let spec = query::Query {
        term: String::new(),
        original: String::new(),
        group: String::new(),
        filter: String::new(),
        limit: 1,
        content: a.content,
        sensitive: a.sensitive,
    };
    let (title, body) = query::columns(a.allowed, &spec);
    Ok(db.prepare_cached(&format!("SELECT c.id,{title},c.groups_text,m.classification,m.tags,c.pinned,c.enabled,m.activation,m.sensitive,m.characters,c.copies,m.sources,m.created,c.updated,{body} FROM list_cards c JOIN clip_api_meta m USING(rid) WHERE c.rid=? AND {}", query::guard(a.allowed)))?.query_row([rid],|r|history::row_json(r,a.allowed,a.content,a.sensitive))?)
}
pub(crate) fn route(
    store: &Store,
    method: &str,
    url: &url::Url,
    query: &Value,
    body: &Value,
    sender: &async_channel::Sender<Event>,
) -> Result<Option<Reply>> {
    if !url.path().starts_with("/clipboard/") {
        return Ok(None);
    }
    let raw = url
        .path_segments()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let decoded = raw
        .iter()
        .map(|segment| terms::decoded(segment))
        .collect::<Result<Vec<_>>>();
    let Ok(decoded) = decoded else {
        return Ok(Some(err(400, "Invalid clipboard path encoding")));
    };
    let path: Vec<_> = decoded.iter().map(String::as_str).collect();
    let parts = path.as_slice();
    let response = match (method, parts) {
        ("GET", ["clipboard", kind @ ("snippets" | "digest" | "insights")]) => {
            queries::read(store, kind, query)?
        }
        ("PATCH", ["clipboard", id]) => actions::patch(store, id, body)?,
        ("POST", ["clipboard", "collect"]) => actions::collect(store, body)?,
        ("POST", ["clipboard", "promote", id]) => actions::promote(store, id, body)?,
        ("POST", ["clipboard", "restore", id]) => {
            desktop::restore(store, id, false, query, sender)?
        }
        ("POST", ["clipboard", "snippet", alias, "restore"]) => {
            desktop::restore(store, alias, true, query, sender)?
        }
        ("POST", ["clipboard", "capture"]) => desktop::capture(store, query, sender)?,
        _ => return Ok(None),
    };
    if (200..=201).contains(&response.0)
        && matches!(
            (method, parts),
            ("PATCH", ["clipboard", _])
                | (
                    "POST",
                    ["clipboard", "capture"]
                        | ["clipboard", "collect"]
                        | ["clipboard", "promote", _]
                )
        )
    {
        if parts == ["clipboard", "capture"] {
            let _ = sender.try_send(Event::ClipboardCaptured);
        }
        let _ = sender.try_send(Event::ContentChanged);
    }
    Ok(Some(response))
}
