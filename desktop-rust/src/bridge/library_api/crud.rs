use super::document::{self, api, default_group, get, insert_resource, replace_resource};
use crate::store::Store;
use anyhow::{Context, Result};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::BTreeSet;
pub(super) fn error(status: u16, message: &str) -> Result<(u16, Value)> {
    Ok((status, json!({"status": "error", "message": message})))
}

pub(super) fn bad_request(message: &str) -> Result<(u16, Value)> {
    error(400, message)
}

const SUMMARY: &str = "SELECT i.id,i.kind,i.title,'',i.groups,i.updated,i.pinned,i.enabled,coalesce(json_remove(m.document,'$.content'),'{}'),coalesce(m.tags,'[]'),0,clip_utf16_len(i.body) FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.kind IN ('prompt','skill','mcp','knowledge')";
pub(crate) fn limit(q: &Value) -> Option<i64> {
    q["limit"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| q["limit"].as_i64())
}
pub(crate) fn selected_ids(
    store: &Store,
    q: &Value,
    include_update_url: bool,
    maximum: Option<i64>,
) -> Result<Vec<String>> {
    let kind = q["type"].as_str().filter(|s| *s != "all");
    let needle = q["q"]
        .as_str()
        .or_else(|| q["query"].as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let selected = q["ids"].as_str().map(|v| {
        v.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<BTreeSet<_>>()
    });
    let fts = if needle.is_empty() {
        None
    } else {
        Some(
            json!(store.resource_text_candidates(&[needle.clone()].into_iter().collect())?)
                .to_string(),
        )
    };
    let sql = "SELECT i.id FROM list_cards c JOIN items i USING(section,id) LEFT JOIN item_meta m USING(section,id) WHERE c.section='library' AND c.kind IN('prompt','skill','mcp','knowledge') AND (?1 IS NULL OR c.kind=?1) AND (?2 IS NULL OR i.id IN(SELECT value FROM json_each(?2))) AND (?3='' OR instr(case_fold(i.title),?3)>0 OR EXISTS(SELECT 1 FROM json_each(i.groups) WHERE instr(case_fold(value),?3)>0) OR (?4 AND c.kind<>'mcp' AND instr(case_fold(coalesce(json_extract(m.document,'$.updateURL'),'')),?3)>0) OR (i.id IN (SELECT value FROM json_each(?5)) AND c.kind<>'mcp' AND instr(case_fold(i.body),?3)>0)) ORDER BY c.sort_key,c.pin_key,c.time_key,c.id LIMIT ?6";
    let mut st = store.db.prepare_cached(sql)?;
    Ok(st
        .query_map(
            params![
                kind,
                selected.map(|s| json!(s).to_string()),
                needle,
                include_update_url,
                fts,
                maximum.unwrap_or(-1)
            ],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?)
}
fn summary(db: &Connection, id: &str) -> Result<Option<Value>> {
    let mut s = db.prepare_cached(&format!("{SUMMARY} AND i.id=?1"))?;
    let mut rows = s.query([id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let mut doc = crate::resource_transfer::projected(row)?;
    doc["summaryLength"] = json!(row.get::<_, i64>(11)?);
    Ok(Some(doc))
}
pub(super) fn list(s: &Store, q: &Value) -> Result<(u16, Value)> {
    if q["type"]
        .as_str()
        .is_some_and(|v| v != "all" && default_group(v).is_none())
    {
        return bad_request("Invalid resource type");
    }
    let _tx = s.db.unchecked_transaction()?;
    let ids = selected_ids(
        s,
        q,
        true,
        limit(q).map(|n| n.clamp(0, i64::from(i32::MAX))),
    )?;
    let usage = crate::store::usage::read(&s.db, &serde_json::to_string(&ids)?)?;
    let mut out = Vec::new();
    for id in ids
        .iter()
        .take(limit(q).unwrap_or(i64::MAX).clamp(0, i64::from(i32::MAX)) as usize)
    {
        if let Some(doc) = summary(&s.db, id)? {
            let mut item = api(&doc, false);
            if let Some(stats) = usage.get(id) {
                stats.apply(&mut item);
            }
            out.push(item);
        }
    }
    Ok((200, json!({"status":"ok","items":out})))
}
pub(super) fn detail(
    s: &Store,
    id: &str,
    q: &Value,
    notify: &async_channel::Sender<super::Event>,
) -> Result<(u16, Value)> {
    let full = q["mode"] == "full";
    let track = q["trackUsage"] == "true";
    let mode = if track {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    };
    let tx = Transaction::new_unchecked(&s.db, mode)?;
    let Some(meta) = summary(&tx, id)? else {
        return error(404, "Resource not found");
    };
    if let Some(wanted) = q["expectedType"].as_str()
        && meta["type"] != wanted
    {
        return error(404, "Resource type does not match");
    }
    // Summaries are discoverable even for unavailable resources. Only count
    // requests that could actually open the full resource in this context.
    let allowed = (full || track) && super::allowed(&tx, id, q)?;
    let track = track && allowed;
    if full && !allowed {
        return error(404, "Resource is disabled, out of scope, or not found");
    }
    let mut doc = if full || track {
        get(&tx, id)?.context("Resource not found")?
    } else {
        meta
    };
    if track {
        doc["usageCount"] = json!(doc["usageCount"].as_u64().unwrap_or(0).saturating_add(1));
        doc["lastUsedAt"] = json!(chrono::Utc::now().to_rfc3339());
        replace_resource(&tx, &doc)?;
    }
    let item = document::with_usage(&tx, &doc, full)?;
    tx.commit()?;
    if track {
        let _ = notify.try_send(super::Event::Resources);
    }
    Ok((200, json!({"status":"ok","item":item})))
}
pub(super) fn create(s: &Store, input: &Value) -> Result<(u16, Value)> {
    mutate(s, None, input)
}
pub(super) fn update(s: &Store, id: &str, input: &Value) -> Result<(u16, Value)> {
    mutate(s, Some(id), input)
}
fn mutate(s: &Store, existing: Option<&str>, input: &Value) -> Result<(u16, Value)> {
    let Some(fields) = input.as_object() else {
        return bad_request("Invalid resource JSON body");
    };
    if existing.is_some() && fields.is_empty() {
        return bad_request("At least one resource field is required");
    }
    if fields.contains_key("skillDeliveryByAgent")
        || fields.contains_key("skillHooksEnabledByAgent")
    {
        return bad_request("Use the atomic Skill delivery endpoint to change delivery or Hooks");
    }
    if input["type"] == "clipboard" {
        return if existing.is_some() {
            error(404, "Resource not found")
        } else {
            bad_request("Clipboard history must be captured through /clipboard/capture")
        };
    }
    let now = chrono::Utc::now().to_rfc3339();
    let tx = Transaction::new_unchecked(&s.db, TransactionBehavior::Immediate)?;
    let mut doc = if let Some(id) = existing {
        let Some(d) = get(&tx, id)? else {
            return error(404, "Resource not found");
        };
        d
    } else {
        json!({"id":s.new_id()?,"createdAt":now})
    };
    for key in [
        "type",
        "title",
        "content",
        "group",
        "source",
        "updateURL",
        "agentSessionName",
        "activation",
    ] {
        if let Some(v) = fields.get(key) {
            if v.is_null() {
                if key == "agentSessionName" {
                    doc.as_object_mut().unwrap().remove(key);
                }
                continue;
            }
            let Some(v) = v.as_str() else {
                return bad_request("Invalid resource JSON body");
            };
            if key == "agentSessionName" {
                let value = crate::store::resources::session_name(v);
                if value.is_empty() {
                    doc.as_object_mut().unwrap().remove(key);
                } else {
                    doc[key] = json!(value);
                }
            } else {
                doc[key] = json!(if ["title", "group"].contains(&key) {
                    v.trim()
                } else {
                    v
                });
            }
        }
    }
    for key in ["pinned", "enabled", "hideInAgentConversation"] {
        if let Some(v) = fields.get(key) {
            if v.is_null() {
                if key == "hideInAgentConversation" {
                    doc[key] = json!(false);
                }
                continue;
            }
            let Some(b) = v.as_bool() else {
                return bad_request("Invalid resource JSON body");
            };
            doc[key] = json!(b);
        }
    }
    for key in ["tags", "triggerGroupIds"] {
        if let Some(v) = fields.get(key) {
            if !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
                return bad_request("Invalid resource JSON body");
            }
            doc[key] = v.clone();
        }
    }
    if let Some(v) = fields.get("sortOrder").filter(|v| !v.is_null()) {
        if !v.is_i64() {
            return bad_request("Invalid resource JSON body");
        }
        doc["sortOrder"] = v.clone();
    }
    let Some(group) = doc["type"].as_str().and_then(default_group) else {
        return if existing.is_some() {
            error(404, "Resource not found")
        } else {
            bad_request("Invalid resource type")
        };
    };
    if doc["group"].as_str().is_none_or(|s| s.trim().is_empty()) {
        doc["group"] = json!(group);
    }
    if doc["title"].as_str().is_none_or(|s| s.trim().is_empty())
        || doc["content"].as_str().is_none_or(|s| s.trim().is_empty())
    {
        return bad_request("title and content are required");
    }
    if doc["content"].as_str().unwrap().encode_utf16().count() > 100000 {
        return error(413, "content exceeds the 100000 character limit");
    }
    if fields.contains_key("triggerGroupIds") {
        super::triggers::validate_ids(&tx, &doc["triggerGroupIds"])?;
    }
    if fields.contains_key("activation") || existing.is_none() {
        let fallback = if doc["pinned"] == true {
            "always"
        } else {
            "taskMatch"
        };
        let value = doc["activation"].as_str().unwrap_or(fallback);
        if !matches!(value, "always" | "manual" | "taskMatch") {
            return bad_request("Unknown resource activation");
        }
        doc["activation"] = json!(value);
    }
    if existing.is_some()
        && doc["promptTemplateEnabled"] == true
        && doc["activation"] != "manual"
        && fields.contains_key("activation")
    {
        return bad_request("A manual template must keep manual activation");
    }
    doc["updatedAt"] = json!(now);
    if super::native_delivery::occupied(s, &doc)? {
        return Ok(super::native_delivery::collision());
    }
    let (code, status) = if existing.is_none() {
        insert_resource(&tx, &doc)?;
        (201, "created")
    } else {
        replace_resource(&tx, &doc)?;
        (200, "updated")
    };
    let item = document::with_usage(&tx, &doc, true)?;
    tx.commit()?;
    if doc["type"] == "skill" {
        super::native_delivery::sync(s, &doc)?;
    }
    Ok((code, json!({"status":status,"item":item})))
}
pub(super) fn delete(s: &Store, id: &str) -> Result<(u16, Value)> {
    let original = get(&s.db, id)?;
    let ids = if original.as_ref().is_some_and(|d| d["type"] == "skill") {
        std::slice::from_ref(&id)
    } else {
        &[]
    };
    let result = super::native_delivery::remove_after_withdrawal(s, ids, || {
        let tx = Transaction::new_unchecked(&s.db, TransactionBehavior::Immediate)?;
        anyhow::ensure!(get(&tx, id)? == original, "条目已变化，请重新选择");
        if tx.execute("DELETE FROM items WHERE section='library' AND id=?1 AND kind IN ('prompt','skill','mcp','knowledge')",[id])?==0{return error(404,"Resource not found");}
        crate::store::refresh_search(&tx)?;
        tx.commit()?;
        Ok((200, json!({"status":"deleted","id":id})))
    })?;
    Ok(result.unwrap_or_else(|| (409,json!({"status":"error","code":"skill_withdrawal_pending","message":super::native_delivery::RETAINED}))))
}
pub(super) fn groups(s: &Store, q: &Value) -> Result<(u16, Value)> {
    let kind = q["type"].as_str();
    if kind.is_some_and(|k| default_group(k).is_none()) {
        return bad_request("Invalid resource type");
    }
    let sql = "WITH grouped AS (SELECT i.kind AS kind,coalesce(nullif(json_extract(m.document,'$.group'),''),json_extract(i.groups,'$[0]'),CASE i.kind WHEN 'prompt' THEN 'Prompts' WHEN 'skill' THEN 'Skills' WHEN 'knowledge' THEN 'Knowledge' ELSE 'MCP' END) AS name,i.pinned AS pinned,i.updated AS stamp FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.kind IN ('prompt','skill','mcp','knowledge') AND (?1 IS NULL OR i.kind=?1)) SELECT kind,name,count(*),sum(pinned),max(stamp) FROM grouped GROUP BY kind,name ORDER BY CASE kind WHEN 'prompt' THEN 0 WHEN 'skill' THEN 1 WHEN 'mcp' THEN 2 ELSE 3 END,sum(pinned) DESC,count(*) DESC,max(stamp) DESC,case_fold(name)";
    let mut st = s.db.prepare_cached(sql)?;
    let mut rows = st.query([kind])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let stamp = row.get::<_, i64>(4)?;
        out.push(json!({"type":row.get::<_,String>(0)?,"group":row.get::<_,String>(1)?,"count":row.get::<_,i64>(2)?,"pinnedCount":row.get::<_,i64>(3)?,"latestUpdatedAt":chrono::DateTime::from_timestamp_millis(stamp).context("Invalid resource date")?.to_rfc3339()}));
    }
    Ok((200, json!({"status":"ok","groups":out})))
}
pub(super) fn seed(s: &Store) -> Result<(u16, Value)> {
    let id = super::bundled::MARKER;
    let tx = Transaction::new_unchecked(&s.db, TransactionBehavior::Immediate)?;
    if document::get(&tx, id)?.is_some() {
        return Ok((
            200,
            json!({"status":"ok","inserted":0,"skipped":1,"items":[]}),
        ));
    }
    let now = chrono::Utc::now().to_rfc3339();
    let doc = super::bundled::marker(&now);
    let item = insert_resource(&tx, &doc)?;
    tx.commit()?;
    Ok((
        200,
        json!({"status":"ok","inserted":1,"skipped":0,"items":[item]}),
    ))
}
