use super::*;
use rusqlite::{Transaction, TransactionBehavior};
use serde::Deserialize;
use std::fmt::Write;
fn write_tx(store: &Store) -> Result<Transaction<'_>> {
    Ok(Transaction::new_unchecked(
        &store.db,
        TransactionBehavior::Immediate,
    )?)
}

#[derive(Deserialize)]
struct Patch {
    title: Option<String>,
    group: Option<String>,
    groups: Option<Vec<String>>,
    tags: Option<Vec<String>>,
    pinned: Option<bool>,
}
pub(super) fn patch(store: &Store, id: &str, v: &Value) -> Result<Reply> {
    let Some(obj) = v.as_object() else {
        return Ok(err(400, "Invalid clipboard patch JSON body"));
    };
    if !["title", "group", "groups", "tags", "pinned"]
        .iter()
        .any(|k| obj.contains_key(*k))
    {
        return Ok(err(
            400,
            "title, group, groups, tags, or pinned is required",
        ));
    }
    if ["content", "type", "source"]
        .iter()
        .any(|k| obj.contains_key(*k))
    {
        return Ok(err(
            400,
            "clipboard patch cannot change type, content, or source",
        ));
    }
    let Ok(fields) = serde_json::from_value::<Patch>(v.clone()) else {
        return Ok(err(400, "Invalid clipboard patch JSON body"));
    };
    if ["tags", "groups"]
        .iter()
        .any(|key| obj.get(*key).is_some_and(Value::is_null))
    {
        return Ok(err(400, "Invalid clipboard patch JSON body"));
    }
    if fields.title.as_ref().is_some_and(|s| s.trim().is_empty()) {
        return Ok(err(400, "title cannot be empty"));
    }
    let tx = write_tx(store)?;
    let a = Access::read(&tx)?;
    if a.disabled {
        return Ok(disabled());
    }
    let Some(rid) = find_record(&tx, id, true)? else {
        return Ok(err(404, "Clipboard record not found"));
    };
    let (section, raw_tags): (String, String) = tx.query_row(
        "SELECT c.section,m.tags FROM list_cards c JOIN clip_api_meta m USING(rid) WHERE rid=?",
        [rid],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let groups = fields
        .groups
        .or_else(|| fields.group.map(|g| vec![g]))
        .map(terms::unique)
        .map(|g| serde_json::to_string(&g))
        .transpose()?;
    tx.execute("UPDATE items SET title=coalesce(?3,title),groups=coalesce(?4,groups),pinned=coalesce(?5,pinned),updated=?6 WHERE section=?1 AND id=?2",params![section,id,fields.title,groups,fields.pinned,chrono::Utc::now().timestamp_millis()])?;
    if let Some(more) = fields.tags {
        let tags = terms::unique(super::super::list(&raw_tags).into_iter().chain(more));
        tx.execute("INSERT INTO item_meta(section,id,tags) VALUES(?1,?2,?3) ON CONFLICT(section,id) DO UPDATE SET tags=excluded.tags",params![section,id,serde_json::to_string(&tags)?])?;
    }
    crate::store::refresh_search(&tx)?;
    let item = record(&tx, rid, a)?;
    tx.commit()?;
    Ok((200, json!({"status":"updated","item":item})))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ResourceFields {
    title: Option<String>,
    target_type: Option<String>,
    source: Option<String>,
    group: Option<String>,
    tags: Option<Vec<String>>,
    pinned: Option<bool>,
    include_sensitive_clipboard: Option<bool>,
    ids: Option<Vec<String>>,
    limit: Option<i64>,
    task: Option<String>,
    q: Option<String>,
}
struct ResourceDraft<'a> {
    kind: &'a str,
    title: &'a str,
    content: &'a str,
    group: Option<&'a str>,
    tags: Vec<String>,
    source: &'a str,
    pinned: bool,
}
impl ResourceDraft<'_> {
    fn insert(self, store: &Store, db: &Connection) -> Result<Value> {
        let now = super::super::stamp(chrono::Utc::now().timestamp_millis());
        let fallback = match self.kind {
            "prompt" => "Prompts",
            "skill" => "Skills",
            "mcp" => "MCP",
            _ => "Knowledge",
        };
        let group = self
            .group
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback);
        let doc = json!({
            "id": store.new_id()?, "type": self.kind, "title": self.title.trim(),
            "content": self.content, "group": group, "tags": self.tags, "source": self.source,
            "pinned": self.pinned, "enabled": true,
            "activation": if self.pinned { "always" } else { "taskMatch" },
            "createdAt": now, "updatedAt": now
        });
        crate::bridge::library_api::insert_resource(db, &doc)
    }
}
pub(super) fn promote(store: &Store, id: &str, v: &Value) -> Result<Reply> {
    let tx = write_tx(store)?;
    let mut a = Access::read(&tx)?;
    if !a.allowed {
        return Ok(a.denied());
    }
    let Some(rid) = find_record(&tx, id, false)? else {
        return Ok(err(404, "Clipboard record not found"));
    };
    let Ok(f) = serde_json::from_value::<ResourceFields>(v.clone()) else {
        return Ok(err(400, "Invalid promotion JSON body"));
    };
    let kind = f.target_type.as_deref().unwrap_or("prompt");
    if kind == "clipboard" {
        return Ok(err(400, "targetType cannot be clipboard"));
    }
    if !matches!(kind, "prompt" | "skill" | "mcp" | "knowledge") {
        return Ok(err(400, "Invalid promotion JSON body"));
    }
    a.content = true;
    a.sensitive = f.include_sensitive_clipboard.unwrap_or(false);
    let existing = record(&tx, rid, a)?;
    let Some(content) = existing["content"].as_str() else {
        return Ok(err(404, "Clipboard record not found"));
    };
    let title = f
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(field(&existing, "title"));
    let tags = f
        .tags
        .unwrap_or_else(|| serde_json::from_value(existing["tags"].clone()).unwrap_or_default());
    let item = ResourceDraft {
        kind,
        title,
        content,
        group: f.group.as_deref(),
        tags: terms::unique(tags.into_iter().chain(["from-clipboard".to_owned()])),
        source: "Clipboard",
        pinned: f.pinned.unwrap_or(false),
    }
    .insert(store, &tx)?;
    tx.commit()?;
    Ok((201, json!({"status":"promoted","sourceID":id,"item":item})))
}
pub(super) fn collect(store: &Store, v: &Value) -> Result<Reply> {
    let tx = write_tx(store)?;
    let mut a = Access::read(&tx)?;
    if !a.allowed {
        return Ok(a.denied());
    }
    let Ok(f) = serde_json::from_value::<ResourceFields>(v.clone()) else {
        return Ok(err(400, "Invalid clipboard collection JSON body"));
    };
    let title = f.title.as_deref().unwrap_or("").trim();
    if title.is_empty() {
        return Ok(err(400, "title is required"));
    }
    let task = f.task.as_deref().or(f.q.as_deref()).unwrap_or("").trim();
    let ids = f.ids.unwrap_or_default();
    if ids.is_empty() && task.is_empty() {
        return Ok(err(400, "task, q, or ids is required"));
    }
    let tokens = terms::collection_tokens(task);
    if ids.is_empty() && tokens.is_empty() {
        return Ok(err(404, "No matching clipboard records"));
    }
    a.content = true;
    a.sensitive = f.include_sensitive_clipboard.unwrap_or(false);
    let max = f.limit.unwrap_or(12).clamp(1, 30) as usize;
    let mut included = Vec::new();
    let mut markdown = format!("# {title}\n");
    if !task.is_empty() {
        writeln!(markdown, "\nTask: {task}")?;
    }
    queries::visit(&tx, a, &tokens, &ids, |row| {
        if row.sensitive && !a.sensitive {
            return Ok(true);
        }
        let mut item = record(&tx, row.rid, a)?;
        writeln!(
            markdown,
            "\n## {}\n{}",
            field(&item, "title"),
            field(&item, "content")
        )?;
        if let Some(fields) = item.as_object_mut() {
            fields.remove("content");
        }
        included.push(item);
        Ok(included.len() < max)
    })?;
    if included.is_empty() {
        return Ok(err(404, "No matching clipboard records"));
    }
    let mut tags = vec!["clipboard-collection".to_owned()];
    tags.extend(f.tags.unwrap_or_default());
    let item = ResourceDraft {
        kind: "knowledge",
        title,
        content: markdown.trim(),
        group: Some(f.group.as_deref().unwrap_or("Clipboard Collections")),
        tags,
        source: f.source.as_deref().unwrap_or("Clipboard Collection"),
        pinned: f.pinned.unwrap_or(false),
    }
    .insert(store, &tx)?;
    tx.commit()?;
    Ok((
        201,
        json!({"status":"created","item":item,"included":included,"privacy":{"sensitiveClipboardIncluded":a.sensitive,"default":"clipboard collections exclude sensitive records unless explicitly included"}}),
    ))
}
