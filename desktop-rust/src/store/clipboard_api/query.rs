use super::ORDER;
use rusqlite::types::Value;
pub(super) fn flag(v: &serde_json::Value, k: &str) -> std::result::Result<bool, &'static str> {
    let val = match v.get(k) {
        Some(val) => val,
        None => return Ok(false),
    };
    match val {
        serde_json::Value::Bool(b) => Ok(*b),
        serde_json::Value::String(s) => {
            let lower = s.to_lowercase();
            match lower.as_str() {
                "true" | "1" | "yes" | "on" => Ok(true),
                "false" | "0" | "no" | "off" => Ok(false),
                _ => Err("includeContent and includeSensitiveClipboard must be true or false"),
            }
        }
        _ => Err("includeContent and includeSensitiveClipboard must be true or false"),
    }
}

pub(super) struct Query {
    pub term: String,
    pub original: String,
    pub group: String,
    pub filter: String,
    pub limit: i64,
    pub content: bool,
    pub sensitive: bool,
}

impl Query {
    pub fn parse(v: &serde_json::Value) -> std::result::Result<Self, &'static str> {
        let text = |k: &str| v.get(k).and_then(serde_json::Value::as_str).unwrap_or("");
        let original = text("q").to_owned();
        let term = original.trim().to_lowercase();
        let group = text("group").trim().to_owned();
        let requested = text("filter").trim().to_lowercase();
        let filter = if requested.is_empty() {
            "all".to_owned()
        } else {
            requested
        };
        if !matches!(
            filter.as_str(),
            "all"
                | "url"
                | "command"
                | "code"
                | "json"
                | "path"
                | "image"
                | "file"
                | "email"
                | "sensitive"
        ) {
            return Err(
                "filter must be one of all, url, command, code, json, path, image, file, email, or sensitive",
            );
        }
        let limit = text("limit").parse::<i64>().unwrap_or(20).clamp(0, 50);
        let content = flag(v, "includeContent")?;
        let sensitive = flag(v, "includeSensitiveClipboard")?;
        Ok(Self {
            term,
            original,
            group,
            filter,
            limit,
            content,
            sensitive,
        })
    }
}
fn fts(term: &str) -> Option<(&'static str, String)> {
    if term.is_empty() || term.contains('\0') {
        return None;
    }
    let mut it = term.chars();
    let first = it.next().unwrap();
    let second = it.next();
    if it.next().is_none() {
        return Some((
            "c.rid IN (SELECT rowid FROM search_short WHERE search_short MATCH ?)",
            format!("x{:x}", super::super::search::short_key(first, second)),
        ));
    }
    Some((
        "c.rid IN (SELECT rowid FROM search_long WHERE search_long MATCH ?)",
        format!("\"{}\"", term.replace('"', "\"\"")),
    ))
}
fn scope(q: &Query) -> (String, Vec<Value>) {
    if q.group.is_empty() {
        return (
            format!(
                "WITH base AS MATERIALIZED (SELECT c.rid FROM list_cards c WHERE c.section='clip' ORDER BY {ORDER} LIMIT 5000)"
            ),
            vec![],
        );
    }

    (
        "WITH base AS MATERIALIZED (SELECT c.rid FROM clip_api_groups g JOIN list_cards c ON c.rid=g.rid WHERE g.folded=? AND c.section='archive')".to_owned(),
        vec![q.group.to_lowercase().into()],
    )
}
// Check after selecting the bounded history window. Invalid cards must not
// bring records older than the API's 5,000-row boundary into scope.
pub(super) fn guard(allowed: bool) -> String {
    use crate::store::Store;
    let mut sql = format!(
        "m.sensitive=(c.kind='sensitive') AND {}",
        Store::CLIP_PROJECTION_READY
    );
    // Metadata-only requests must never inspect the original title or body.
    if allowed {
        sql.push_str(" AND ");
        sql.push_str(Store::CURRENT_CLIP_CARD);
    }
    sql
}

pub(super) fn plan(q: &Query, allowed: bool) -> (String, Vec<Value>) {
    let (mut sql, mut binds) = scope(q);
    sql.push_str(", matched AS MATERIALIZED (SELECT c.rid,m.sensitive FROM base b JOIN list_cards c ON c.rid=b.rid JOIN clip_api_meta m ON m.rid=c.rid WHERE ");
    sql.push_str(&guard(allowed));
    if q.filter != "all" {
        sql.push_str(" AND c.rid IN (SELECT rid FROM clip_api_tags WHERE label=?)");
        binds.push(q.filter.clone().into());
    }
    if !q.term.is_empty() {
        sql.push_str(" AND (EXISTS(SELECT 1 FROM list_labels l WHERE l.rid=c.rid AND l.category='group' AND instr(case_fold(l.label),?)>0) OR EXISTS(SELECT 1 FROM clip_api_tags t WHERE t.rid=c.rid AND instr(case_fold(t.label),?)>0)");
        binds.push(q.term.clone().into());
        binds.push(q.term.clone().into());
        if allowed {
            sql.push_str(" OR (m.sensitive=0 AND ");
            if let Some((pred, key)) = fts(&q.term) {
                sql.push('(');
                sql.push_str(pred);
                sql.push_str(" OR c.rid IN (SELECT rid FROM search_text_pending)) AND ");
                binds.push(key.into());
            }
            sql.push_str("(clip_contains(c.title,?) OR EXISTS(SELECT 1 FROM items i WHERE i.section=c.section AND i.id=c.id AND clip_contains(i.body,?))))");
            binds.push(q.term.clone().into());
            binds.push(q.term.clone().into());
        }
        if allowed && q.sensitive && q.content {
            sql.push_str(" OR (m.sensitive=1 AND EXISTS(SELECT 1 FROM items i WHERE i.section=c.section AND i.id=c.id AND (clip_contains(i.title,?) OR clip_contains(i.body,?))))");
            binds.push(q.term.clone().into());
            binds.push(q.term.clone().into());
        }
        sql.push(')');
    }
    sql.push_str(") ");
    (sql, binds)
}
pub(super) fn columns(allowed: bool, q: &Query) -> (&'static str, &'static str) {
    let title = if !allowed {
        "NULL"
    } else if q.sensitive && q.content {
        "CASE WHEN m.sensitive=1 THEN (SELECT i.title FROM items i WHERE i.section=c.section AND i.id=c.id) ELSE c.title END"
    } else {
        "CASE WHEN m.sensitive=0 THEN c.title END"
    };
    let body = if !allowed || !q.content {
        "NULL"
    } else if q.sensitive {
        "(SELECT i.body FROM items i WHERE i.section=c.section AND i.id=c.id)"
    } else {
        "CASE WHEN m.sensitive=0 THEN (SELECT i.body FROM items i WHERE i.section=c.section AND i.id=c.id) END"
    };
    (title, body)
}
