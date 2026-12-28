use super::{
    list,
    query::{Query, columns, plan},
    stamp,
};
use anyhow::Result;
use rusqlite::Connection;
use rusqlite::params_from_iter;
use serde_json::Value;

fn collected(tx: &Connection, q: &Query, allowed: bool) -> Result<(i64, i64, Vec<Value>)> {
    let (prefix, mut binds) = plan(q, allowed);
    let (title, body) = columns(allowed, q);

    let order = super::ORDER;

    let sql = format!(
        "{prefix},
         tally AS (SELECT count(*) n, coalesce(sum(sensitive),0) priv FROM matched),
         page AS MATERIALIZED (
            SELECT c.rid FROM matched b JOIN list_cards c ON c.rid=b.rid
            WHERE b.sensitive=0 OR ? ORDER BY {order} LIMIT ?
         )
         SELECT c.id,{title},c.groups_text,m.classification,m.tags,c.pinned,c.enabled,
                m.activation,m.sensitive,m.characters,c.copies,m.sources,m.created,
                c.updated,{body},t.n,t.priv
         FROM tally t LEFT JOIN page p ON 1
         LEFT JOIN list_cards c ON c.rid=p.rid LEFT JOIN clip_api_meta m ON m.rid=c.rid
         ORDER BY {order}",
    );

    binds.push(i64::from(q.sensitive).into());
    binds.push(q.limit.into());

    let params = params_from_iter(binds);
    let mut stmt = tx.prepare(&sql)?;
    let mut rows = stmt.query(params)?;

    let mut values: Vec<Value> = Vec::new();
    let mut n_total: i64 = 0;
    let mut priv_total: i64 = 0;

    while let Some(row) = rows.next()? {
        n_total = row.get::<_, i64>(15)?;
        priv_total = row.get::<_, i64>(16)?;

        if row.get_ref(0)? == rusqlite::types::ValueRef::Null {
            continue;
        }

        let value = row_json(row, allowed, q.content, q.sensitive)?;
        values.push(value);
    }

    Ok((n_total, priv_total, values))
}
pub(super) fn row_json(
    row: &rusqlite::Row<'_>,
    allowed: bool,
    content: bool,
    include_private: bool,
) -> rusqlite::Result<serde_json::Value> {
    let id: String = row.get(0)?;
    let title: Option<String> = row.get(1)?;
    let groups = list(row.get::<_, String>(2)?.as_str());
    let classification: String = row.get(3)?;
    let tags = list(row.get::<_, String>(4)?.as_str());
    let pinned: bool = row.get(5)?;
    let enabled: bool = row.get(6)?;
    let activation: String = row.get(7)?;
    let sensitive: bool = row.get(8)?;
    let chars: i64 = row.get(9)?;
    let copies: i64 = row.get(10)?;
    let sources = list(row.get::<_, String>(11)?.as_str());
    let created: i64 = row.get(12)?;
    let updated: i64 = row.get(13)?;
    let body: Option<String> = row.get(14)?;

    let group = groups.first().map(String::as_str).unwrap_or("");
    let last_source = sources.last().cloned();
    let show_title = allowed && (!sensitive || (content && include_private));
    let show_body = allowed && content && (!sensitive || include_private);

    let mut obj = serde_json::json!({
        "id": id,
        "group": group,
        "groups": groups,
        "classification": classification,
        "tags": tags,
        "pinned": pinned,
        "enabled": enabled,
        "activation": activation,
        "sensitive": sensitive,
        "contentCharacterCount": chars,
        "copyCount": copies,
        "sources": sources,
        "createdAt": stamp(created),
        "updatedAt": stamp(updated),
    });

    if show_title && let Some(t) = title {
        obj["title"] = serde_json::Value::String(t);
    }

    if show_body && let Some(b) = body {
        obj["content"] = serde_json::Value::String(b);
    }

    if let Some(s) = last_source {
        obj["source"] = serde_json::Value::String(s);
    }

    Ok(obj)
}
pub(crate) fn history(
    store: &crate::store::Store,
    req: &serde_json::Value,
) -> anyhow::Result<(u16, serde_json::Value)> {
    let tx = store.db.unchecked_transaction()?;
    let allowed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key=? AND value='true')",
        [super::PERMISSION],
        |r| r.get(0),
    )?;
    let clipboard_only = crate::clipboard_mode::read(&tx)?;
    let allowed = allowed && !clipboard_only;
    let requested = super::query::flag(req, "includeContent").unwrap_or(false);
    if requested && clipboard_only {
        return Ok((
            403,
            serde_json::json!({"status":"error","message":"Clipboard content access is unavailable in clipboard-only mode."}),
        ));
    }
    if requested && !allowed {
        return Ok((
            403,
            serde_json::json!({
                "status": "forbidden",
                "message": "Clipboard content access is disabled in DingDong Settings.",
                "setting": "allowAgentClipboardContent",
            }),
        ));
    }

    let q = match Query::parse(req) {
        Ok(q) => q,
        Err(msg) => return Ok((400, serde_json::json!({"status":"error","message":msg}))),
    };
    let (matched, private, items) = collected(&tx, &q, allowed)?;
    let hidden = if q.sensitive { 0 } else { private };
    let visible = matched - hidden;
    tx.commit()?;
    let group = if q.group.is_empty() { "all" } else { &q.group };
    let filter = &q.filter;

    Ok((
        200,
        serde_json::json!({
            "status": "ok",
            "filter": {
                "q": q.original,
                "group": group,
                "filter": filter,
                "limit": q.limit,
                "includeContent": q.content,
                "includeSensitiveClipboard": q.sensitive,
            },
            "counts": {
                "matched": matched,
                "visible": visible,
                "returned": items.len(),
                "hiddenSensitive": hidden,
            },
            "privacy": {
                "contentIncluded": q.content,
                "sensitiveClipboardIncluded": q.sensitive,
                "default": "clipboard history returns metadata only; pass includeContent=true to read content",
                "sensitiveDefault": "sensitive clipboard records are hidden unless includeSensitiveClipboard=true",
            },
            "items": items,
        }),
    ))
}
