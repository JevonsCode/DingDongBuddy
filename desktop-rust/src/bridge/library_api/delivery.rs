use super::{crud, document, knowledge::display_path, native_delivery, triggers};
use crate::store::{
    Store,
    resources::{self, Rule},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Update {
    enabled: Option<bool>,
    agent_id: String,
    mode: String,
    hooks_enabled: Option<bool>,
    project_paths: Option<Vec<String>>,
}
fn conflict(code: &str, message: &str) -> Result<(u16, Value)> {
    Ok((409, json!({"status":"error","code":code,"message":message})))
}
fn string_list(doc: &Value, key: &str) -> Result<Vec<String>> {
    doc.get(key)
        .filter(|s| !s.is_null())
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map(|v| v.unwrap_or_default())
        .map_err(Into::into)
}
fn project_paths(input: Option<Vec<String>>) -> Result<Vec<String>> {
    let mut paths = BTreeSet::new();
    for p in input.unwrap_or_default() {
        let p = p.trim();
        if p.is_empty() {
            continue;
        }
        let selected = Path::new(p);
        ensure!(
            selected.is_absolute() && selected.parent().is_some() && selected.is_dir(),
            "nativeProject requires an existing absolute project path"
        );
        paths.insert(display_path(&selected.canonicalize()?));
    }
    Ok(paths.into_iter().collect())
}
fn exact_groups(
    db: &Connection,
    current: &[String],
    paths: &[String],
    stamp: &str,
) -> Result<Vec<String>> {
    if !current.is_empty() && triggers::strict_paths(db, current).is_ok_and(|p| p == paths) {
        return Ok(current.into());
    }
    let mut singles = BTreeMap::new();
    for (id, rules) in resources::groups(db)? {
        if !rules
            .iter()
            .all(|r| r.field == "projectPath" && r.operator == "equals")
        {
            continue;
        }
        let Ok(actual) = triggers::strict_paths(db, std::slice::from_ref(&id)) else {
            continue;
        };
        if actual == paths {
            return Ok(vec![id]);
        }
        if let [only] = actual.as_slice() {
            singles.entry(only.clone()).or_insert(id);
        }
    }
    let mut ids = Vec::new();
    for path in paths {
        if let Some(id) = singles.remove(path) {
            ids.push(id);
            continue;
        }
        let rule = Rule {
            field: "projectPath".into(),
            operator: "equals".into(),
            value: path.clone(),
        };
        ids.push(triggers::insert_group(
            db,
            &format!("DingDong project: {path}"),
            &[rule],
            stamp,
        )?);
    }
    ensure!(
        triggers::strict_paths(db, &ids)? == paths,
        "Could not establish exact project scope"
    );
    Ok(ids)
}
pub(super) fn configure(s: &Store, id: &str, input: &Value) -> Result<(u16, Value)> {
    let Ok(update) = serde_json::from_value::<Update>(input.clone()) else {
        return crud::bad_request("Invalid or unknown Skill delivery fields");
    };
    let agent = update.agent_id.trim();
    let mode = update.mode.as_str();
    let hooks = update.hooks_enabled.unwrap_or(false);
    if agent.is_empty()
        || agent.len() > 128
        || !agent.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return crud::bad_request("agentId must be a lowercase Agent Adapter id");
    }
    if !matches!(mode, "dynamic" | "nativeUser" | "nativeProject") {
        return crud::bad_request("Unknown Skill delivery mode");
    }
    let Ok(paths) = project_paths(update.project_paths) else {
        return crud::bad_request("nativeProject requires an existing absolute project path");
    };
    if (mode == "nativeProject" && paths.is_empty())
        || (mode != "nativeProject" && (!paths.is_empty() || hooks))
    {
        return crud::bad_request(
            "Project paths and Hooks require nativeProject delivery and an existing project",
        );
    }
    let tx = Transaction::new_unchecked(&s.db, TransactionBehavior::Immediate)?;
    let Some(mut doc) = document::get(&tx, id)?.filter(|d| d["type"] == "skill") else {
        return crud::error(404, "Resource not found");
    };
    if hooks && !super::supports_skill_hooks(doc["content"].as_str().unwrap_or_default(), agent) {
        return crud::bad_request(
            "Managed Hooks are currently available only for Impeccable on Codex",
        );
    }
    let mut modes: BTreeMap<String, String> = serde_json::from_value(
        doc.get("skillDeliveryByAgent")
            .cloned()
            .unwrap_or_else(|| json!({})),
    )?;
    let mut hook_flags: BTreeMap<String, bool> = serde_json::from_value(
        doc.get("skillHooksEnabledByAgent")
            .cloned()
            .unwrap_or_else(|| json!({})),
    )?;
    let other = |want: &str| modes.iter().any(|(k, m)| k != agent && m == want);
    let shared = other("nativeProject");
    if (mode == "nativeUser" && shared) || (mode == "nativeProject" && other("nativeUser")) {
        return conflict(
            "skill_native_scope_conflict",
            "One Skill cannot mix user-native and project-native delivery across Agents.",
        );
    }
    let current_paths = project_paths(Some(string_list(&doc, "skillProjectPaths")?));
    let groups = string_list(&doc, "triggerGroupIds")?;
    if mode == "nativeProject" && shared {
        if current_paths.as_ref().ok() != Some(&paths) {
            return conflict(
                "skill_project_scope_conflict",
                "Project-native delivery uses one shared exact project scope across all Agents for this Skill.",
            );
        }
        if triggers::strict_paths(&tx, &groups).ok().as_ref() != Some(&paths) {
            return conflict(
                "skill_project_scope_invalid",
                "The existing shared scope has an invalid exact trigger group.",
            );
        }
    }
    let now = chrono::Utc::now().to_rfc3339();
    let before = document::api(&doc, true);
    if mode == "dynamic" {
        modes.remove(agent);
    } else {
        modes.insert(agent.into(), mode.into());
    }
    if hooks {
        hook_flags.insert(agent.into(), true);
    } else {
        hook_flags.remove(agent);
    }
    let strict = modes.values().any(|m| m == "nativeProject");
    if mode == "nativeProject" {
        doc["triggerGroupIds"] = json!(exact_groups(&tx, &groups, &paths, &now)?);
        doc["skillProjectPaths"] = json!(paths);
    } else {
        if mode == "nativeUser" {
            doc["triggerGroupIds"] = json!([]);
        }
        if !strict {
            doc["skillProjectPaths"] = json!([]);
        }
    }
    doc["skillDeliveryByAgent"] = json!(modes);
    doc["skillHooksEnabledByAgent"] = json!(hook_flags);
    doc["strictProjectSkill"] = json!(strict);
    if let Some(on) = update.enabled {
        doc["enabled"] = json!(on);
    }
    let changed = before != document::api(&doc, true);
    if changed && native_delivery::occupied(s, &doc)? {
        return Ok(native_delivery::collision());
    }
    if changed {
        doc["updatedAt"] = json!(now);
        document::replace_resource(&tx, &doc)?;
    }
    tx.commit()?;
    if changed {
        native_delivery::sync(s, &doc)?;
    }
    let mut out = skill_delivery_guidance(mode, doc["enabled"].as_bool().unwrap_or(true), changed);
    out["status"] = json!(if changed { "updated" } else { "unchanged" });
    out["item"] = document::with_usage(&s.db, &doc, true)?;
    Ok((200, out))
}
pub(super) fn state(s: &Store, id: &str, reconcile: bool) -> Result<(u16, Value)> {
    let Some(doc) = document::get(&s.db, id)?.filter(|d| d["type"] == "skill") else {
        return crud::error(404, "Resource not found");
    };
    if reconcile {
        native_delivery::sync(s, &doc)?;
    }
    let (deployments, operations) = native_delivery::records(&s.db, id)?;
    Ok((
        200,
        json!({"status":"ok","desired":document::with_usage(&s.db,&doc,false)?,"deployments":deployments,"operations":operations}),
    ))
}

fn skill_delivery_guidance(mode: &str, enabled: bool, changed: bool) -> Value {
    if mode == "dynamic" {
        return serde_json::json!({
            "discovery": "bridgeAfterNativeAbsenceVerified",
            "taskBoundaryRecommended": changed,
            "restartAgentIfMissing": false,
            "message": if enabled {
                "Dynamic delivery becomes available through a new Agent task after DingDong verifies native copies are absent."
            } else {
                "Dynamic delivery is configured but the Skill master switch is off."
            },
        });
    }

    serde_json::json!({
        "discovery": "automaticNativeScan",
        "taskBoundaryRecommended": changed,
        "restartAgentIfMissing": enabled,
        "message": if enabled {
            "Supported Agents discover native Skill changes automatically; start a new task, and restart the Agent only if the Skill is still missing."
        } else {
            "Native delivery is configured but the Skill master switch is off."
        },
    })
}
