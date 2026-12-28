use super::{delivery_disk, knowledge::display_path, scan::online_name};
use crate::{
    agent_adapters::Repository,
    skill_packages::{self, Objects, Snapshot},
    skill_store,
    store::{Store, resources},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
struct Target {
    agent: String,
    workspace: String,
    base: PathBuf,
    relative: PathBuf,
    slug: String,
    #[serde(default)]
    issue: Option<String>,
}
impl Target {
    fn path(&self) -> String {
        if self.issue.is_some() {
            String::new()
        } else {
            display_path(&self.base.join(&self.relative).join(&self.slug))
        }
    }
    fn destination(&self) -> String {
        stable(&["destination-v1", &self.path()])
    }
    fn key(&self, id: &str) -> String {
        stable(&[
            "deployment-v1",
            id,
            &self.agent,
            &self.workspace,
            &self.destination(),
        ])
    }
    fn coordinates(&self, id: &str) -> Value {
        json!({"deploymentKey":self.key(id),"destinationKey":self.destination(),"resourceId":id,"agentId":self.agent,"workspace":self.workspace,"destinationPath":self.path()})
    }
}
fn stable(parts: &[&str]) -> String {
    format!(
        "dingdong:{}",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(parts).expect("strings serialize"))
    )
}
pub(super) fn records(db: &Connection, id: &str) -> Result<(Vec<Value>, Vec<Value>)> {
    let mut q = db.prepare_cached(
        "SELECT observed,operation FROM api_skill_targets WHERE resource_id=? ORDER BY rowid",
    )?;
    let mut rows = q.query([id])?;
    let mut observed = Vec::new();
    let mut pending = Vec::new();
    while let Some(r) = rows.next()? {
        if let Some(raw) = r.get::<_, Option<String>>(0)? {
            observed.push(serde_json::from_str(&raw)?);
        }
        if let Some(raw) = r.get::<_, Option<String>>(1)? {
            pending.push(serde_json::from_str(&raw)?);
        }
    }
    Ok((observed, pending))
}
fn make_snapshot(store: &Store, doc: &Value, id: &str) -> Result<Snapshot> {
    if let Some(snapshot) = skill_store::active_snapshot(store, id)? {
        return Ok(snapshot);
    }
    let objs = Objects::profile(&store.dir)?;
    if let Some(path) = doc["packagePath"].as_str().filter(|s| !s.is_empty()) {
        let root = Path::new(path);
        ensure!(root.is_absolute(), "Skill package path must be absolute");
        return Ok(Snapshot::read_into(&objs, root)?);
    }
    let staged = tempfile::Builder::new()
        .prefix(".api-skill-")
        .tempdir_in(&store.dir)?;
    fs::write(
        staged.path().join("SKILL.md"),
        doc["content"].as_str().context("Missing Skill content")?,
    )?;
    Ok(Snapshot::read_into(&objs, staged.path())?)
}
fn desired(store: &Store, doc: &Value, id: &str) -> Result<BTreeMap<String, Target>> {
    let mut targets = BTreeMap::new();
    let Some(modes) = doc["skillDeliveryByAgent"].as_object() else {
        return Ok(targets);
    };
    if modes.is_empty() {
        return Ok(targets);
    }
    let slug = online_name(doc["content"].as_str().unwrap_or(""))
        .unwrap_or_else(|_| resources::slug(doc["title"].as_str().unwrap_or("skill")));
    skill_packages::valid_slug(&slug)?;
    let repo = Repository::for_profile(&store.dir)?;
    for (agent, mode) in modes {
        let global = mode == "nativeUser";
        let scopes: Vec<&str> = if global {
            vec!["user"]
        } else if mode == "nativeProject" {
            doc["skillProjectPaths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect()
        } else {
            continue;
        };
        let paths = repo.native_skill_paths(agent);
        for workspace in scopes {
            let mut t = Target {
                agent: agent.clone(),
                workspace: workspace.into(),
                base: PathBuf::new(),
                relative: PathBuf::new(),
                slug: slug.clone(),
                issue: None,
            };
            if let Ok(Some((user_path, project_dir))) = &paths {
                if global {
                    t.base = repo.home.canonicalize()?;
                    t.relative = user_path
                        .strip_prefix(&t.base)
                        .context("Global Skill folder must be in the Agent home")?
                        .to_owned();
                    ensure!(
                        t.relative.components().next().is_some(),
                        "Invalid global Skill directory"
                    );
                } else {
                    t.base = PathBuf::from(workspace);
                    t.relative = project_dir.clone();
                }
            } else {
                t.issue=Some("Agent Adapter has no available native Skill directory; review its settings or select dynamic delivery.".into());
            }
            targets.insert(t.key(id), t);
        }
    }
    Ok(targets)
}
fn prior(db: &Connection, id: &str) -> Result<BTreeMap<String, Target>> {
    let mut stmt=db.prepare_cached("SELECT key,target FROM api_skill_targets WHERE resource_id=? AND (owned IS NOT NULL OR operation IS NOT NULL OR json_extract(observed,'$.status')<>'absent')")?;
    let mut rows = stmt.query([id])?;
    let mut out = BTreeMap::new();
    while let Some(r) = rows.next()? {
        out.insert(r.get(0)?, serde_json::from_str(r.get_ref(1)?.as_str()?)?);
    }
    Ok(out)
}
fn apply_target(
    store: &Store,
    id: &str,
    t: &Target,
    artifact: Option<&Snapshot>,
    wanted: bool,
    shared: bool,
    hooks: bool,
) -> Result<()> {
    let key = t.key(id);
    let dest = t.destination();
    let old: Option<String> = store
        .db
        .prepare_cached("SELECT owned FROM api_skill_targets WHERE key=?1")?
        .query_row([&key], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten();
    let other:Option<(String,String)>=store.db.prepare_cached("SELECT resource_id,owned FROM api_skill_targets WHERE destination=?1 AND key<>?2 AND owned IS NOT NULL ORDER BY resource_id<>?3 DESC LIMIT 1")?.query_row(params![dest,key,id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let source = t.coordinates(id);
    let mut op = source.clone();
    op["operationId"] = json!(store.new_id()?);
    op["phase"] = json!("staging");
    op["desiredState"] = json!(if wanted { "present" } else { "absent" });
    if let Some(d) = artifact.map(Snapshot::digest) {
        op["contentDigest"] = json!(d);
    }
    store.db.execute("INSERT INTO api_skill_targets(key,resource_id,destination,target,operation) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(key) DO UPDATE SET target=excluded.target,operation=excluded.operation",params![key,id,dest,serde_json::to_string(t)?,op.to_string()])?;
    let known = old
        .as_deref()
        .or_else(|| other.as_ref().filter(|r| r.0 == id).map(|r| r.1.as_str()));
    let integration =
        t.agent == "codex" && t.slug == "impeccable" && t.workspace != "user" && t.issue.is_none();
    let previously_observed: Option<String> = store
        .db
        .prepare_cached("SELECT observed FROM api_skill_targets WHERE key=?")?
        .query_row([&key], |r| r.get(0))?;
    let mut hook_state = None;
    let mut hook_error = None;
    let applied = (|| -> Result<(String, Option<String>)> {
        if let Some(why) = &t.issue {
            anyhow::bail!("{why}");
        }
        if other.as_ref().is_some_and(|row| row.0 != id) {
            return Ok(("ownershipConflict".into(), old.clone()));
        }
        let root = delivery_disk::ensure_tree(&t.base, &t.relative, wanted)?;
        let folder = t.relative.join(&t.slug);
        if integration && !hooks {
            let state = super::managed_hooks::reconcile(&t.base, &folder, &key, None)?;
            ensure!(
                state.0 != "externalSatisfied",
                "An external Codex source still supplies the design Hook. Review the source in Codex /hooks before removing this Skill"
            );
            hook_state = Some(state);
        }
        if !wanted && shared {
            let current = Snapshot::inspect_selected(&root.join(&t.slug))?.digest();
            return Ok((
                if known == Some(&current) {
                    "present"
                } else {
                    "ownershipConflict"
                }
                .into(),
                None,
            ));
        }
        ensure!(
            !wanted || artifact.is_some(),
            "Skill package content could not be verified; check SKILL.md and package scope"
        );
        let pkg =
            delivery_disk::apply(if wanted { artifact } else { None }, &root, &t.slug, known)?;
        if integration && hooks && pkg.0 == "present" {
            if !artifact.is_some_and(|snap| snap.files().contains_key("scripts/hook.mjs")) {
                hook_error =
                    Some("The accepted Impeccable package has no scripts/hook.mjs".to_owned());
            } else {
                match super::managed_hooks::reconcile(&t.base, &folder, &key, pkg.1.as_deref()) {
                    Ok(state) => hook_state = Some(state),
                    Err(e) => hook_error = Some(format!("{e:#}")),
                }
            }
        }
        Ok(pkg)
    })();
    let tx = store.db.unchecked_transaction()?;
    match applied {
        Ok((status, owned)) => {
            let mut observed = source;
            observed["status"] = json!(status);
            if let Some(hash) = &owned {
                observed["contentDigest"] = json!(hash);
            }
            if integration {
                observed["hookDesiredState"] = json!(if hooks { "enabled" } else { "disabled" });
                if let Some((state, trust)) = hook_state {
                    observed["hookDisposition"] = json!(state);
                    observed["hookTrustState"] = json!(trust);
                }
            }
            let installed = if wanted {
                status == "present"
            } else {
                status == "absent" || (shared && status == "present")
            };
            let ok = installed && hook_error.is_none();
            if let Some(e) = hook_error {
                op["detail"] = json!(e);
            } else if !ok {
                op["detail"] = json!(
                    "The Skill directory is unowned or differs from its last verified copy. Review it before reconciling."
                );
            }
            tx.execute(
                "UPDATE api_skill_targets SET observed=?2,owned=?3,operation=?4 WHERE key=?1",
                params![
                    key,
                    observed.to_string(),
                    owned,
                    if ok { None } else { Some(op.to_string()) }
                ],
            )?;
            if !ok || previously_observed.as_deref() != Some(observed.to_string().as_str()) {
                resources::record_evidence(
                    &tx,
                    id,
                    &t.agent,
                    &t.workspace,
                    "configured",
                    ok,
                    &status,
                )?;
            }
        }
        Err(error) => {
            op["detail"] = json!(format!("{error:#}"));
            tx.execute(
                "UPDATE api_skill_targets SET operation=?2 WHERE key=?1",
                params![key, op.to_string()],
            )?;
            resources::record_evidence(
                &tx,
                id,
                &t.agent,
                &t.workspace,
                "configured",
                false,
                op["detail"].as_str().unwrap_or("Skill deployment failed"),
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}
pub(super) fn sync_affected(store: &Store, ids: &[String]) -> Result<()> {
    for id in ids {
        if let Some(doc) = super::document::get(&store.db, id)?.filter(|d| d["type"] == "skill") {
            sync(store, &doc)?;
        }
    }
    Ok(())
}
pub(crate) fn sync(store: &Store, doc: &Value) -> Result<()> {
    let id = doc["id"].as_str().context("Missing resource ID")?;
    let desired = desired(store, doc, id)?;
    let enabled = doc["enabled"].as_bool().unwrap_or(true);
    let active: BTreeSet<_> = desired.keys().filter(|_| enabled).cloned().collect();
    let destinations: BTreeSet<_> = desired
        .values()
        .filter(|_| enabled)
        .map(Target::destination)
        .collect();
    let mut all = prior(&store.db, id)?;
    all.extend(desired);
    if all.is_empty() {
        return Ok(());
    }
    let snapshot = if active.is_empty() {
        None
    } else {
        make_snapshot(store, doc, id).ok()
    };
    // Publish current destinations first; retiring a shared target must retain the new owner's verified copy.
    for active_pass in [true, false] {
        for (key, t) in &all {
            let wanted = active.contains(key);
            if wanted != active_pass {
                continue;
            }
            let hooks = wanted && doc["skillHooksEnabledByAgent"][&t.agent] == true;
            apply_target(
                store,
                id,
                t,
                snapshot.as_ref(),
                wanted,
                destinations.contains(&t.destination()),
                hooks,
            )?;
        }
    }
    resources::project(&store.db, id)?;
    Ok(())
}
