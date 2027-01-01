mod view;
use super::storage::Fields;
pub(super) use crate::bridge::library_api::delivery_pending as pending;
use crate::{agent_adapters::Repository, bridge::library_api, store::Store};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

#[derive(Default, Clone, Debug, Eq, PartialEq)]
pub(crate) struct Settings {
    modes: BTreeMap<String, String>,
    hooks: BTreeMap<String, bool>,
    paths: Vec<String>,
    invalid: bool,
}

impl Settings {
    pub(super) fn read(doc: &Value) -> Self {
        fn read<T: serde::de::DeserializeOwned + Default>(v: &Value, invalid: &mut bool) -> T {
            if v.is_null() {
                return T::default();
            }
            serde_json::from_value(v.clone()).unwrap_or_else(|_| {
                *invalid = true;
                T::default()
            })
        }
        let mut invalid = false;
        Self {
            modes: read(&doc["skillDeliveryByAgent"], &mut invalid),
            hooks: read(&doc["skillHooksEnabledByAgent"], &mut invalid),
            paths: read(&doc["skillProjectPaths"], &mut invalid),
            invalid,
        }
    }
    pub(super) fn has_native(&self) -> bool {
        self.modes
            .values()
            .any(|m| matches!(m.as_str(), "nativeUser" | "nativeProject"))
    }
    pub(super) fn project(&self) -> bool {
        self.modes.values().any(|v| v == "nativeProject")
    }
    fn mode(&self, id: &str) -> &str {
        self.modes.get(id).map_or("dynamic", String::as_str)
    }
    fn select(&mut self, id: &str, mode: &str) {
        if mode == "dynamic" {
            self.modes.remove(id);
        } else {
            self.modes.insert(id.into(), mode.into());
        }
        if mode != "nativeProject" {
            self.hooks.remove(id);
        }
    }
}
pub(super) struct Agent {
    id: String,
    name: String,
    available: bool,
}
fn adapters(profile: &Path) -> Result<BTreeMap<String, Agent>> {
    let entries = Repository::for_profile(profile)?.entries(false)?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| {
            let a = entry.adapter?;
            Some((
                a.id.clone(),
                Agent {
                    id: a.id,
                    name: a.display_name,
                    available: entry.installed && a.skills.is_some(),
                },
            ))
        })
        .collect())
}

#[derive(Default)]
pub(super) struct Options {
    agents: Vec<Agent>,
    expanded: bool,
    others: bool,
    unavailable: bool,
    pending: bool,
    impeccable: bool,
}

impl Options {
    pub(super) fn load(store: &Store, item: &crate::store::Item, settings: &Settings) -> Self {
        let choices = adapters(&store.dir);
        let unavailable = choices.is_err();
        let mut agents = choices.unwrap_or_default();
        for id in settings.modes.keys().chain(settings.hooks.keys()) {
            agents.entry(id.clone()).or_insert_with(|| Agent {
                id: id.clone(),
                name: id.clone(),
                available: false,
            });
        }
        let mut agents = agents.into_values().collect::<Vec<_>>();
        agents.sort_by_cached_key(|a| a.name.to_lowercase());
        Self {
            agents,
            expanded: true,
            others: false,
            unavailable,
            impeccable: library_api::supports_skill_hooks(&item.body, "codex"),
            pending: pending(&store.db, &item.id).unwrap_or(false),
        }
    }
}

fn complete(store: &Store, doc: &Value) -> Result<bool> {
    let Some(id) = doc["id"].as_str() else {
        return Ok(false);
    };
    if let Some(snapshot) = crate::skill_store::active_snapshot(store, id)? {
        return Ok(doc["content"] == snapshot.body()?);
    }
    let Some(path) = doc["packagePath"]
        .as_str()
        .map(Path::new)
        .filter(|p| p.is_absolute())
    else {
        return Ok(false);
    };
    use sha2::{Digest, Sha256};
    let snapshot = crate::skill_packages::Snapshot::inspect_selected(path)?;
    let digest = format!(
        "{:x}",
        Sha256::digest(doc["content"].as_str().unwrap_or_default().as_bytes())
    );
    Ok(snapshot
        .files()
        .get("SKILL.md")
        .is_some_and(|file| file.hash == digest))
}

// Apply the entire set in the editor transaction, never one HTTP request per
// Agent. A scope change and the associated delivery choices are indivisible.
pub(super) fn apply(
    store: &Store,
    doc: &mut Value,
    baseline: &Fields,
    draft: &Fields,
) -> Result<()> {
    let desired = &draft.delivery;
    let changed = desired != &baseline.delivery;
    if !changed && draft.groups == baseline.groups {
        return Ok(());
    }
    ensure!(
        Settings::read(doc) == baseline.delivery && !baseline.delivery.invalid,
        "Skill 投递设置已变化，请重新打开"
    );
    let project = desired.project();
    let user = desired.modes.values().any(|v| v == "nativeUser");
    ensure!(!(project && user), "同一 Skill 不能同时按用户和项目安装");
    ensure!(
        !user || draft.groups.is_empty(),
        "用户级 Skill 面向所有项目，请先清除触发分组"
    );
    if changed {
        let new_native = desired
            .modes
            .iter()
            .filter(|(id, mode)| {
                mode.as_str() != "dynamic" && baseline.delivery.mode(id) != mode.as_str()
            })
            .collect::<Vec<_>>();
        if !new_native.is_empty() {
            ensure!(
                complete(store, doc).unwrap_or(false),
                "请先在「文件及版本」中导入完整的 Skill 文件夹"
            );
            let available = adapters(&store.dir)?;
            for (id, mode) in new_native {
                ensure!(
                    matches!(mode.as_str(), "nativeProject" | "nativeUser")
                        && available.get(id).is_some_and(|a| a.available),
                    "该 Agent 暂不支持本地安装"
                );
            }
        }
        for (id, on) in &desired.hooks {
            if *on && baseline.delivery.hooks.get(id) != Some(&true) {
                ensure!(
                    desired.mode(id) == "nativeProject"
                        && library_api::supports_skill_hooks(
                            doc["content"].as_str().unwrap_or_default(),
                            id
                        ),
                    "仅 Codex 的 Impeccable 项目安装可以启用 Hooks"
                );
            }
        }
        doc["skillDeliveryByAgent"] = json!(desired.modes);
        doc["skillHooksEnabledByAgent"] = json!(desired.hooks);
    }
    if project {
        ensure!(
            !draft.groups.is_empty(),
            "项目级 Skill 需要精确的项目触发分组"
        );
        let paths = library_api::exact_editor_roots(&store.db, &draft.groups)
            .map_err(|_| anyhow::anyhow!("项目级 Skill 需要现有项目路径的精确匹配分组"))?;
        if baseline.delivery.project() && draft.groups == baseline.groups {
            ensure!(
                paths == baseline.delivery.paths,
                "Skill 投递设置已变化，请重新打开"
            );
        }
        doc["skillProjectPaths"] = json!(paths);
    } else if changed {
        doc["skillProjectPaths"] = json!([]);
    }
    doc["strictProjectSkill"] = json!(project);
    Ok(())
}
use crate::panel::{EditorReset, Page, Panel};
use gpui::{Context, Window};

impl Panel {
    pub(in crate::panel) fn start_skill_delivery_save(
        &mut self,
        title: &str,
        body: &str,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> bool {
        let (Page::Edit(original), Some(form)) = (&self.page, &mut self.form) else {
            return false;
        };
        if original.kind != "skill" {
            return false;
        }
        let draft = form.extra.values(c);
        let baseline = &form.extra.baseline;
        if draft.delivery == baseline.delivery
            && draft.groups == baseline.groups
            && draft.enabled == baseline.enabled
            && ((body == original.body && title == original.title)
                || !baseline.delivery.has_native())
            && !form.extra.agents.pending
        {
            return false;
        }
        let Some(skill) = form.skill.as_mut() else {
            return false;
        };
        if skill.busy {
            return true;
        }
        let baseline = baseline.clone();
        let original = original.clone();
        let mut saved = original.clone();
        saved.title = title.into();
        saved.body = body.into();
        saved.enabled = draft.enabled;
        saved.pinned = draft.pinned;
        let here = form.title.entity_id();
        let dir = self.store.dir.clone();
        // The busy view unmounts the save button and all inputs. Keep
        // keyboard focus on the containing editor if a retry is needed.
        w.focus(&self.focus);
        skill.busy = true;
        form.extra.delivering = true;
        self.error.clear();
        c.notify();
        let job = c.background_executor().spawn(async move {
            let store = Store::open(&dir, false)?;
            super::storage::save(&store, Some(&original), &saved, &baseline, &draft, None)
                .map(|pending| (saved, draft, pending))
        });
        c.spawn_in(w, async move |this, aw| {
            let result = job.await;
            let _ = aw.update(|w, app| {
                this.update(app, |panel, c| {
                    let Some(form) = panel.form.as_mut().filter(|f| f.title.entity_id() == here)
                    else {
                        return;
                    };
                    form.extra.delivering = false;
                    if let Some(skill) = form.skill.as_mut() {
                        skill.busy = false
                    }
                    match result {
                        Err(e) => panel.error = e.to_string(),
                        Ok((item, committed, pending)) => {
                            if pending {
                                panel.changed(c);
                                if panel.reopen_saved(item.clone(), w, c) {
                                    panel.error = "设置已保存，部分投递未完成，请检查后重试".into();
                                } else {
                                    // Storage already committed. Keep this editor attached
                                    // to the saved values even if reloading groups failed.
                                    panel.page = Page::Edit(item);
                                    if let Some(form) = &mut panel.form {
                                        form.extra.baseline = committed;
                                        form.extra.agents.pending = true;
                                    }
                                    panel.bind_dialog(c);
                                    panel.error = "设置已保存，部分投递未完成。无法刷新资源设置，请重新打开后重试。".into();
                                }
                                c.emit(EditorReset);
                            } else {
                                panel.finish_resource_save(item.id, w, c);
                            }
                        }
                    }
                    c.notify();
                })
            });
        })
        .detach();
        true
    }
}
#[cfg(test)]
mod tests;
