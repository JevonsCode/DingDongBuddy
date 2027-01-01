use anyhow::{Context, Result, ensure};
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::bridge::library_api::document;
use crate::store::{Item, Store, prompts};
use crate::templates::Template;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fields {
    pub delivery: super::delivery::Settings,
    pub alias: String,
    pub hide: bool,
    pub pinned: bool,
    pub enabled: bool,
    pub update_url: String,
    pub groups: Vec<String>,
    pub note: String,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            delivery: Default::default(),
            alias: String::new(),
            hide: false,
            pinned: false,
            enabled: true,
            update_url: String::new(),
            groups: Vec::new(),
            note: String::new(),
        }
    }
}

pub fn from_doc(doc: &Value) -> Fields {
    Fields {
        delivery: super::delivery::Settings::read(doc),
        alias: normalized_alias(doc["agentSessionName"].as_str().unwrap_or("")),
        hide: doc["hideInAgentConversation"].as_bool().unwrap_or(false),
        pinned: doc["pinned"].as_bool().unwrap_or(false),
        enabled: doc["enabled"].as_bool().unwrap_or(true),
        update_url: doc["updateURL"].as_str().unwrap_or("").into(),
        groups: doc["triggerGroupIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        note: doc["note"].as_str().unwrap_or("").into(),
    }
}

pub fn normalized_alias(s: &str) -> String {
    crate::store::resources::session_name(s)
}

pub fn input_alias(s: &str) -> String {
    UnicodeSegmentation::graphemes(s, true).take(7).collect()
}

pub fn load(store: &Store, id: Option<&str>) -> Result<Fields> {
    let Some(id) = id else {
        return Ok(Fields::default());
    };
    let doc = document::get(&store.db, id)?.context("资源已被移除")?;
    Ok(from_doc(&doc))
}
pub fn group_choices(store: &Store) -> Result<Vec<(String, String)>> {
    let mut q = store
        .db
        .prepare_cached("SELECT id,name FROM trigger_groups ORDER BY name COLLATE NOCASE,id")?;
    Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
impl Fields {
    // Mirror the persisted result of triggers::propagate without disabling a
    // resource when an unrelated group (or an unsaved selection) is removed.
    pub(in crate::panel) fn detach_group(&mut self, id: &str) -> bool {
        let before = self.groups.len();
        self.groups.retain(|g| g != id);
        let lost_last = before != 0 && self.groups.is_empty();
        if lost_last {
            self.enabled = false;
        }
        lost_last
    }

    pub(super) fn properties(&self) -> Value {
        json!({"agentSessionName":self.alias,"hideInAgentConversation":self.hide,"pinned":self.pinned,"enabled":self.enabled,"updateURL":self.update_url,"triggerGroupIds":self.groups,"note":self.note})
    }
}
pub(crate) fn save(
    store: &Store,
    original: Option<&Item>,
    item: &Item,
    baseline: &Fields,
    draft: &Fields,
    prompt: Option<(Template, String, Option<u64>)>,
) -> Result<bool> {
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let current = document::get(&tx, &item.id)?;
    let mut updated = match (original, current) {
        (Some(orig), Some(current)) => {
            ensure!(
                item.kind == orig.kind
                    && current["type"] == orig.kind
                    && (current["title"] == orig.title || current["title"] == item.title)
                    && (item.kind == "prompt" || current["content"] == orig.body),
                "资源已在其他窗口中修改，请重新打开"
            );
            current
        }
        (None, None) => {
            let stamp = chrono::Utc::now().to_rfc3339();
            json!({"id":item.id,"type":item.kind,"createdAt":stamp,"source":item.source,"pinned":false,"enabled":true})
        }
        _ => anyhow::bail!("资源已被删除或替换，请重新打开"),
    };
    let latest = from_doc(&updated);
    let retry = item.kind == "skill" && super::delivery::pending(&tx, &item.id)?;
    if item.kind == "skill"
        && (baseline.delivery != draft.delivery
            || baseline.enabled != draft.enabled
            || draft.groups != baseline.groups
            || retry)
    {
        ensure!(
            latest.delivery == baseline.delivery
                && latest.groups == baseline.groups
                && latest.enabled == baseline.enabled,
            "Skill 投递设置已变化，请重新打开"
        );
    }
    let now = latest.properties();
    let previous = baseline.properties();
    let next = draft.properties();
    for (key, value) in next.as_object().context("编辑器设置无效")? {
        if &previous[key] == value {
            continue;
        }
        ensure!(
            now[key] == previous[key] || &now[key] == value,
            "资源设置已在其他窗口修改，请重新打开"
        );
        if key == "triggerGroupIds" {
            for id in draft.groups.iter().filter(|g| !baseline.groups.contains(g)) {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM trigger_groups WHERE id=?)",
                    [id],
                    |r| r.get(0),
                )?;
                ensure!(exists, "选择的触发分组已删除，请重新打开");
            }
        }
        if value.as_str().is_some_and(str::is_empty)
            || key == "hideInAgentConversation" && value == false
        {
            updated.as_object_mut().context("资源设置无效")?.remove(key);
        } else {
            updated[key] = value.clone();
        }
    }
    if item.kind == "skill" {
        super::delivery::apply(store, &mut updated, baseline, draft)?;
    }
    if let Some(original) = original
        && item.kind == "skill"
        && original.body != item.body
    {
        ensure!(
            !super::skill::has_package(&tx, &item.id)?,
            "该 Skill 已由完整文件夹管理，请打开来源或文件及版本更新"
        );
    }
    updated["title"] = json!(item.title);
    updated["content"] = json!(item.body);
    updated["updatedAt"] = json!(chrono::Utc::now().to_rfc3339());
    if let Some((template, activation, expected)) = prompt {
        let old = prompts::read_state(&tx, &item.id)?;
        ensure!(
            item.kind == "prompt"
                && template.body == item.body
                && old.as_ref().map(|s| s.revision) == expected,
            "提示词已在其他窗口修改，请重新打开"
        );
        ensure!(
            matches!(activation.as_str(), "always" | "taskMatch" | "manual")
                && (!template.manual
                    || activation == "manual"
                    || old
                        .as_ref()
                        .is_some_and(|s| s.template.manual && s.activation == activation)),
            "仅手动激活的提示词可启用变量模板"
        );
        updated["promptTemplateEnabled"] = json!(template.manual);
        updated["promptVariables"] = Value::Array(
            template
                .variables
                .iter()
                .map(
                    |v| json!({"name":v.name,"required":v.required,"defaultValue":v.default_value}),
                )
                .collect(),
        );
        updated["activation"] = json!(activation);
    }
    let sync = item.kind == "skill"
        && (baseline.enabled != draft.enabled
            || baseline.groups != draft.groups
            || baseline.delivery != draft.delivery
            || (baseline.delivery.has_native()
                && original
                    .is_some_and(|orig| orig.body != item.body || orig.title != item.title))
            || retry);
    if sync {
        ensure!(
            !crate::bridge::library_api::skill_destination_occupied(store, &updated)?,
            "{}",
            crate::bridge::library_api::COLLISION
        );
    }
    if original.is_none() {
        document::insert_resource(&tx, &updated)?;
    } else {
        document::replace_resource(&tx, &updated)?;
    }
    tx.commit()?;
    // Delivery operations are journalled separately, after settings commit.
    // A failed target must not be reported as a failed database transaction.
    Ok(sync
        && (crate::bridge::library_api::sync_editor_delivery(store, &updated).is_err()
            || super::delivery::pending(&store.db, &item.id).unwrap_or(true)))
}

#[cfg(test)]
mod tests;
