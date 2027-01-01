use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
pub(super) fn default_group(kind: &str) -> Option<&'static str> {
    match kind {
        "prompt" => Some("Prompts"),
        "skill" => Some("Skills"),
        "mcp" => Some("MCP"),
        "knowledge" => Some("Knowledge"),
        _ => None,
    }
}

pub(super) const SELECT_DOC: &str = "SELECT i.id,i.kind,i.title,i.body,i.groups,i.updated,i.pinned,i.enabled,coalesce(json_remove(m.document,'$.content'),'{}'),coalesce(m.tags,'[]'),0 FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.kind IN ('prompt','skill','mcp','knowledge')";
pub(crate) fn get(db: &Connection, id: &str) -> Result<Option<Value>> {
    let mut query = db.prepare_cached(&format!("{SELECT_DOC} AND i.id=?1"))?;
    let mut rows = query.query([id])?;
    rows.next()?
        .map(crate::resource_transfer::projected)
        .transpose()
}
pub(crate) fn api(doc: &Value, full: bool) -> Value {
    let kind = doc["type"].as_str().unwrap_or("");
    let pinned = doc["pinned"].as_bool().unwrap_or(false);
    let mut out = json!({"id":doc["id"],"type":kind,"title":doc["title"],"group":doc["group"].as_str().unwrap_or_else(||default_group(kind).unwrap_or("")),
        "tags":doc.get("tags").cloned().unwrap_or_else(||json!([])),"pinned":pinned,"enabled":doc["enabled"].as_bool().unwrap_or(true),
        "activation":doc["activation"].as_str().unwrap_or(if pinned{"always"}else{"taskMatch"}),
        "triggerGroupIds":doc.get("triggerGroupIds").cloned().unwrap_or_else(||json!([])),
        "usageCount":doc["usageCount"].as_u64().unwrap_or(0),"candidateCount":doc["candidateCount"].as_u64().unwrap_or_else(||if kind=="mcp"{doc["usageCount"].as_u64().unwrap_or(0)}else{0}),
        "invocationCount":doc["invocationCount"].as_u64().unwrap_or(0),"createdAt":doc["createdAt"],"updatedAt":doc["updatedAt"]});
    for key in [
        "source",
        "note",
        "agentSessionName",
        "lastCandidateAt",
        "lastUsedAt",
        "lastInvokedAt",
    ] {
        if !doc[key].is_null() {
            out[key] = doc[key].clone();
        }
    }
    if kind == "mcp" && out["lastCandidateAt"].is_null() && !out["lastUsedAt"].is_null() {
        out["lastCandidateAt"] = out["lastUsedAt"].clone();
    }
    if doc["hideInAgentConversation"] == true {
        out["hideInAgentConversation"] = json!(true);
    }
    if doc["skillProjectPaths"]
        .as_array()
        .is_some_and(|a| !a.is_empty())
    {
        out["skillProjectPaths"] = doc["skillProjectPaths"].clone();
    }
    if kind == "skill" {
        out["strictProjectSkill"] = json!(
            doc["strictProjectSkill"]
                .as_bool()
                .unwrap_or(!out["skillProjectPaths"].is_null())
        );
        for key in ["skillDeliveryByAgent", "skillHooksEnabledByAgent"] {
            out[key] = doc.get(key).cloned().unwrap_or_else(|| json!({}));
        }
        if !doc["skillPackageDigest"].is_null() {
            out["skillPackageDigest"] = doc["skillPackageDigest"].clone();
        }
    }
    if full {
        out["content"] = doc["content"].clone();
    } else {
        out["contentCharacterCount"] = json!(doc["summaryLength"].as_u64().unwrap_or_else(|| {
            doc["content"].as_str().unwrap_or("").encode_utf16().count() as u64
        }));
    }
    out
}
pub(crate) fn with_usage(db: &Connection, doc: &Value, full: bool) -> Result<Value> {
    let mut item = api(doc, full);
    if let Some(id) = doc["id"].as_str()
        && let Some(stats) = crate::store::usage::one(db, id)?
    {
        stats.apply(&mut item);
    }
    Ok(item)
}

pub(crate) fn insert_resource(db: &Connection, doc: &Value) -> Result<Value> {
    write(db, doc, true)?;
    Ok(api(doc, true))
}
pub(crate) fn replace_resource(db: &Connection, doc: &Value) -> Result<()> {
    write(db, doc, false)
}
fn write(db: &Connection, input: &Value, create: bool) -> Result<()> {
    use crate::store::{prompts, refresh_search, resources};
    if db.is_autocommit() && input["type"] == "skill" {
        let tx =
            rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        write(&tx, input, create)?;
        return Ok(tx.commit()?);
    }
    let mut doc = input
        .as_object()
        .context("Resource must be a JSON object")?
        .clone();
    let content = doc.remove("content").context("content is required")?;
    let body = content.as_str().context("invalid content")?;
    let id = input["id"].as_str().context("id is required")?;
    let kind = input["type"].as_str().context("type is required")?;
    let fallback = default_group(kind).context("invalid resource type")?;
    let title = input["title"].as_str().context("title is required")?;
    ensure!(
        !id.is_empty() && !title.trim().is_empty() && !body.trim().is_empty(),
        "title and content are required"
    );
    let stamp = chrono::DateTime::parse_from_rfc3339(
        input["updatedAt"]
            .as_str()
            .context("updatedAt is required")?,
    )?
    .timestamp_millis();
    let group = input["group"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    let tags: Vec<String> = input
        .get("tags")
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()?
        .unwrap_or_default();
    let mut labels = vec![group];
    for tag in &tags {
        if !tag.is_empty() && !labels.contains(&tag.as_str()) {
            labels.push(tag);
        }
    }
    doc.insert("group".into(), json!(group));
    doc.insert("tags".into(), json!(tags));
    doc.remove("summaryLength");
    let old = if kind == "prompt" && !create {
        prompts::read_state(db, id)?
    } else {
        None
    };
    let version_text =
        kind == "skill" && input["skillPackageDigest"].is_null() && input["packagePath"].is_null();
    let previous = if version_text && !create {
        crate::skill_store::text::before(db, id)?
    } else {
        None
    };
    let sql = if create {
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies) VALUES('library',?1,?2,?3,?4,?5,?6,?7,?8,?9,1)"
    } else {
        "UPDATE items SET kind=?2,title=?3,body=?4,groups=?5,source=?6,updated=?7,pinned=?8,enabled=?9 WHERE section='library' AND id=?1"
    };
    ensure!(
        db.execute(
            sql,
            params![
                id,
                kind,
                title,
                body,
                json!(labels).to_string(),
                input["source"].as_str().unwrap_or("本地"),
                stamp,
                input["pinned"].as_bool().unwrap_or(false),
                input["enabled"].as_bool().unwrap_or(true)
            ]
        )? == 1,
        "Resource not found"
    );
    db.execute("INSERT INTO item_meta(section,id,document,tags) VALUES('library',?1,?2,?3) ON CONFLICT(section,id) DO UPDATE SET document=excluded.document,tags=excluded.tags",params![id,Value::Object(doc).to_string(),json!(tags).to_string()])?;
    if kind == "prompt" {
        if let Some(next) = prompts::read_state(db, id)? {
            prompts::record_versions(db, id, old.as_ref(), &next.template)?;
        }
    } else {
        db.execute("DELETE FROM prompt_versions WHERE id=?1", [id])?;
    }
    if version_text {
        crate::skill_store::text::record(db, id, previous, title, body, stamp)?;
    }
    resources::project(db, id)?;
    refresh_search(db)
}
