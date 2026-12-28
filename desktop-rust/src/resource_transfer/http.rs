use super::{files, format, persist};
use crate::{
    bridge::library_api::{crud, document, scan},
    store::{Store, resources},
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
pub(crate) fn export(store: &Store, q: &Value) -> Result<(u16, Value)> {
    let kind = q["type"].as_str();
    if kind.is_some_and(|v| !matches!(v, "prompt" | "skill" | "mcp" | "knowledge")) {
        return Ok((
            400,
            json!({"status":"error","message":"Invalid resource type"}),
        ));
    }
    let tx = store.db.unchecked_transaction()?;
    let ids = crud::selected_ids(store, q, false, None)?;
    let limit = crud::limit(q)
        .map(|n| n.clamp(0, 100000) as usize)
        .unwrap_or(ids.len());
    let groups = resources::groups(&tx)?;
    let mut out = Vec::new();
    let mut unused = Vec::new();
    let mut dupes: BTreeMap<[u8; 32], Vec<&str>> = BTreeMap::new();
    let mut counts = json!({"prompt":0,"skill":0,"mcp":0,"knowledge":0,"clipboard":0});
    for id in &ids {
        let mut doc = document::get(&tx, id)?.context("Missing resource")?;
        let kind = doc["type"]
            .as_str()
            .context("Invalid resource type")?
            .to_owned();
        let body = doc["content"].as_str().unwrap_or("");
        counts[&kind] = json!(counts[&kind].as_u64().unwrap_or(0) + 1);
        dupes
            .entry(format::content_key(&kind, body))
            .or_default()
            .push(id);
        if doc["usageCount"].as_u64().unwrap_or(0) == 0 {
            unused.push(id);
        }
        if out.len() < limit {
            if !doc["updateURL"].is_string()
                && let Some(contents) = scan::portable_file(&kind, body)?
            {
                doc["content"] = json!(contents);
            }
            out.push(format::portable_for(&doc, &groups, true)?);
        }
    }
    let mut filter =
        json!({"type":kind.unwrap_or("all"),"q":q["q"].as_str().unwrap_or(""),"limit":limit});
    if let Some(raw) = q["ids"].as_str() {
        let mut seen = HashSet::new();
        filter["ids"] = json!(
            raw.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty() && seen.insert(*x))
                .collect::<Vec<_>>()
        );
    }
    let duplicates = dupes
        .into_values()
        .filter(|v| v.len() > 1)
        .collect::<Vec<_>>();
    Ok((
        200,
        json!({"status":"ok","service":"DingDong","schemaVersion":2,"generatedAt":chrono::Utc::now().to_rfc3339(),"filter":filter,
       "privacy":{"clipboardIncluded":false,"sensitiveClipboardIncluded":false,"hiddenClipboardItems":0,"default":"library exports always exclude clipboard resources","sensitiveDefault":"clipboard access requires the separate clipboard API and its content and sensitivity permissions"},
       "counts":{"matched":ids.len(),"visible":ids.len(),"returned":out.len(),"byType":counts,"unused":unused.len()},"analysis":{"unusedIds":unused,"duplicateGroups":duplicates},
       "limits":{"defaultItems":"all","maxItems":100000,"resourceContentCharacters":100000,"clipboardContentCharacters":20000},"items":out}),
    ))
}
pub(crate) fn import(store: &Store, p: &Value) -> Result<(u16, Value)> {
    if !p["items"].is_array() {
        return scan::import_path(store, p);
    }
    let mut payload = p.clone();
    let mut snapshots = BTreeMap::new();
    for item in payload["items"]
        .as_array_mut()
        .context("Invalid resource bundle")?
    {
        if item["content"].is_string()
            && !item["contentURL"].is_string()
            && !item["sourceURL"].is_string()
            && let Some(url) = item
                .get("updateURL")
                .and_then(Value::as_str)
                .map(str::to_owned)
            && let Some(id) = item["id"].as_str()
        {
            snapshots.insert(id.to_owned(), url);
            item.as_object_mut()
                .context("Invalid resource")?
                .remove("updateURL");
        }
    }
    let mut selected = format::parse_bundle(&serde_json::to_vec(&payload)?)?;
    for item in &mut selected {
        if let Some(link) = snapshots.get(item.id()) {
            item.doc["updateURL"] = json!(link);
        }
    }
    let plan = persist::prepare(store, selected, files::fetch_online)?;
    let receipt = persist::commit_from(store, &plan, "api", "Agent API")?;
    let mut out = Vec::new();
    let mut review = Vec::new();
    for id in &receipt.inserted_ids {
        let doc = document::get(&store.db, id)?.context("Missing imported resource")?;
        if doc["requiresRuleReview"] == true {
            review.push(id);
        }
        out.push(document::api(&doc, true));
    }
    let mut reply = json!({"status":"imported","importedCount":receipt.imported,"skippedCount":receipt.duplicates.len()+receipt.conflicts.len(),"duplicateIds":receipt.duplicates,"conflictIds":receipt.conflicts,"items":out});
    if !review.is_empty() {
        reply["disabledForRuleReview"] = json!(review);
    }
    Ok((200, reply))
}
