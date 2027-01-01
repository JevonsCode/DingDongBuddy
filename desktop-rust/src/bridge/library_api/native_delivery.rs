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
    // Keep persisted keys and all writes anchored to the original selection.
    // Windows may spell one project with a short name or a different drive case.
    // Resolve only a pinned, link-free base for comparisons, never for access.
    fn location(&self) -> String {
        if self.issue.is_none()
            && let Ok(_pins) = skill_packages::pin_selected_directory(&self.base)
            && let Ok(base) = self.base.canonicalize()
        {
            return display_path(&base.join(&self.relative).join(&self.slug));
        }
        self.path()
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
fn prior(db: &Connection, id: &str, revision: bool) -> Result<BTreeMap<String, Target>> {
    let mut stmt=db.prepare_cached("SELECT key,target FROM api_skill_targets WHERE resource_id=?1 AND (owned IS NOT NULL OR operation IS NOT NULL OR json_extract(observed,'$.status') IS NOT 'absent')
          AND (?2=0 OR json_extract(operation,'$.desiredState') IS NOT 'absent')")?;
    let mut rows = stmt.query(params![id, revision])?;
    let mut out = BTreeMap::new();
    while let Some(r) = rows.next()? {
        out.insert(r.get(0)?, serde_json::from_str(r.get_ref(1)?.as_str()?)?);
    }
    Ok(out)
}
// The indexed receipt is authoritative. Also recognize older receipts written
// before a project selection was normalized, even if the owner is now disabled.
fn other_owner(
    db: &Connection,
    t: &Target,
    id: &str,
    key: &str,
    dest: &str,
) -> Result<Option<(String, String)>> {
    let exact:Option<(String,String)>=db.prepare_cached(
        "SELECT resource_id,owned FROM api_skill_targets WHERE destination=?1 AND key<>?2 AND owned IS NOT NULL ORDER BY resource_id<>?3 DESC LIMIT 1"
    )?.query_row(params![dest,key,id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    if t.issue.is_some() || exact.as_ref().is_some_and(|r| r.0 != id) {
        return Ok(exact);
    }
    let mut stmt = db.prepare_cached(
        "SELECT resource_id,owned,target FROM api_skill_targets
         WHERE owned IS NOT NULL AND destination<>?1 AND json_extract(target,'$.slug')=?2
         ORDER BY resource_id<>?3 DESC",
    )?;
    let mut rows = stmt.query(params![dest, t.slug, id])?;
    let mut location = None;
    while let Some(row) = rows.next()? {
        let peer: Target = serde_json::from_str(row.get_ref(2)?.as_str()?)?;
        if peer.issue.is_none()
            && peer.relative == t.relative
            && peer.location() == *location.get_or_insert_with(|| t.location())
        {
            return Ok(Some((row.get(0)?, row.get(1)?)));
        }
    }
    Ok(exact)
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
    let other = other_owner(&store.db, t, id, &key, &dest)?;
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
            // An explicitly rejected attempt never owned the other resource's
            // directory. Cancelling it must not inspect or change those files.
            if !wanted
                && old.is_none()
                && previously_observed
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                    .is_some_and(|o| o["status"] == "ownershipConflict")
            {
                return Ok(("absent".into(), None));
            }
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
    sync_by_id(store, id, Reconcile::Configured)
}

enum Reconcile {
    Configured,
    Revision,
    Withdraw,
}

/// The library version is committed. Report incomplete delivery separately,
/// including work queued before this revision.
pub(crate) fn revision_pending(store: &Store, id: &str) -> bool {
    sync_revision(store, id).is_err() || pending(&store.db, id).unwrap_or(true)
}

pub(super) fn sync_revision(store: &Store, id: &str) -> Result<()> {
    sync_by_id(store, id, Reconcile::Revision)
}

pub(crate) fn retry_pending(store: &Store, id: &str) -> bool {
    sync_by_id(store, id, Reconcile::Configured).is_err() || pending(&store.db, id).unwrap_or(true)
}

fn sync_by_id(store: &Store, id: &str, action: Reconcile) -> Result<()> {
    if !store.db.query_row("SELECT EXISTS(SELECT 1 FROM api_skill_targets WHERE resource_id=?1)
        OR EXISTS(SELECT 1 FROM resource_policy p, json_each(p.policy,'$.modes') m WHERE p.id=?1 AND m.value IN ('nativeUser','nativeProject'))",
        [id], |r| r.get::<_,bool>(0))? {
        return Ok(());
    }
    let _guard = delivery_lock(store)?;
    reconcile_locked(store, id, action)
}

pub(crate) const RETAINED: &str = "删除前请检查原生副本。文件有改动或暂时无法访问，已保留资源。";

/// Keep the receipt until withdrawal and database deletion agree. If a
/// sibling fails, put earlier verified installations back using current intent.
pub(crate) fn remove_after_withdrawal<T>(
    store: &Store,
    ids: &[&str],
    remove: impl FnOnce() -> Result<T>,
) -> Result<Option<T>> {
    remove_reviewed(store, !ids.is_empty(), ids, || Ok(()), remove)
}

/// A Skill that had no receipt at confirmation can acquire one while we
/// wait. Verify under the delivery lock, before touching any directory.
pub(crate) fn remove_reviewed<T>(
    store: &Store,
    has_skills: bool,
    ids: &[&str],
    verify: impl FnOnce() -> Result<()>,
    remove: impl FnOnce() -> Result<T>,
) -> Result<Option<T>> {
    let _guard = if has_skills || !ids.is_empty() {
        let (lock, pins) = delivery_lock_file(store)?;
        let started = std::time::Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock)
                    if started.elapsed() < std::time::Duration::from_secs(3) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(30))
                }
                Err(fs::TryLockError::WouldBlock) => {
                    anyhow::bail!("原生安装正忙，未删除资源，请稍后重试。")
                }
                Err(fs::TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Some((lock, pins))
    } else {
        None
    };
    verify()?;
    let mut touched = Vec::new();
    let result = (|| {
        for &id in ids {
            touched.push(id);
            reconcile_locked(store, id, Reconcile::Withdraw)?;
            if store.db.query_row("SELECT EXISTS(SELECT 1 FROM api_skill_targets WHERE resource_id=? AND owned IS NOT NULL)",[id],|r|r.get::<_,bool>(0))? {
                return Ok(None);
            }
        }
        remove().map(Some)
    })();
    if !matches!(&result, Ok(Some(_))) {
        for id in touched {
            if reconcile_locked(store, id, Reconcile::Configured).is_err() {
                // Attempt every restoration and preserve the original failure.
                eprintln!("部分原生 Skill 恢复未完成，请检查资源管理中的安装状态");
            }
        }
    }
    result
}

fn delivery_lock(store: &Store) -> Result<(fs::File, Vec<fs::File>)> {
    // UI switches and HTTP requests commit independently. Serialize the
    // filesystem phase and read the latest committed intent after waiting.
    let (lock, pins) = delivery_lock_file(store)?;
    lock.lock()?;
    Ok((lock, pins))
}
fn delivery_lock_file(store: &Store) -> Result<(fs::File, Vec<fs::File>)> {
    let pins = skill_packages::pin_selected_directory(&store.dir)?;
    const NAME: &str = "native-delivery.lock";
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(store.dir.join(NAME))
    {
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    let lock = skill_packages::open_selected_child(&store.dir, NAME)?;
    Ok((lock, pins))
}

fn reconcile_locked(store: &Store, id: &str, action: Reconcile) -> Result<()> {
    let Some(mut doc) = super::document::get(&store.db, id)?.filter(|d| d["type"] == "skill")
    else {
        return Ok(());
    };
    if matches!(action, Reconcile::Withdraw) {
        doc["enabled"] = json!(false);
    }
    let doc = &doc;
    let desired = desired(store, doc, id)?;
    let enabled = doc["enabled"].as_bool().unwrap_or(true);
    // A version change must not implicitly retry an earlier withdrawal.
    // Check the latest intent under the same lock as the filesystem work.
    if matches!(action, Reconcile::Revision) && (!enabled || desired.is_empty()) {
        return Ok(());
    }
    let active: BTreeSet<_> = desired.keys().filter(|_| enabled).cloned().collect();
    let destinations: BTreeSet<_> = desired
        .values()
        .filter(|_| enabled)
        .map(Target::location)
        .collect();
    let revision = matches!(action, Reconcile::Revision);
    let mut all = prior(&store.db, id, revision)?;
    if revision {
        // Retire an old name on a still-selected route, but do not touch a
        // project or Agent removed from scope before this review.
        let routes = desired
            .values()
            .map(|t| (&t.agent, &t.workspace))
            .collect::<BTreeSet<_>>();
        all.retain(|_, t| routes.contains(&(&t.agent, &t.workspace)));
    }
    all.extend(desired);
    if all.is_empty() {
        return Ok(());
    }
    let snapshot = if active.is_empty() {
        None
    } else {
        // apply_target journals a safe verification error on each wanted
        // destination. Raw filesystem errors may contain private source paths.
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
                destinations.contains(&t.location()),
                hooks,
            )?;
        }
    }
    resources::project(&store.db, id)?;
    Ok(())
}
const PENDING: &str = "设置已保存，部分投递未完成，请检查后重试";
pub(crate) const COLLISION: &str = "已有同名 Skill 使用此安装目录，请先停用其中一个";

pub(super) fn collision() -> (u16, Value) {
    (
        409,
        json!({"status":"error","code":"skill_destination_conflict","message":"Another Skill already uses this installation directory."}),
    )
}

/// A receipt stays authoritative even if a different Skill has identical bytes.
/// Also check desired destinations that have not acquired their receipt yet.
pub(crate) fn occupied(store: &Store, doc: &Value) -> Result<bool> {
    if doc["type"] != "skill" || doc["enabled"] == false {
        return Ok(false);
    }
    let id = doc["id"].as_str().context("Missing resource ID")?;
    let targets = desired(store, doc, id)?;
    let Some(first) = targets.values().next() else {
        return Ok(false);
    };
    let paths = targets
        .values()
        .filter(|t| t.issue.is_none())
        .map(Target::location)
        .collect::<BTreeSet<_>>();
    if paths.is_empty() {
        return Ok(false);
    }
    for (key, t) in &targets {
        if t.issue.is_none()
            && other_owner(&store.db, t, id, key, &t.destination())?.is_some_and(|r| r.0 != id)
        {
            return Ok(true);
        }
    }
    let name = &first.slug;
    // Old documents may use a title-derived folder when their frontmatter
    // is incomplete. Check both projections before opening a peer's body.
    let mut q = store.db.prepare_cached(
        "SELECT p.id,p.skill_name,i.title FROM resource_policy p INDEXED BY resource_native_routes
         CROSS JOIN items i ON i.section='library' AND i.id=p.id
         WHERE json_extract(p.policy,'$.modes')<>'{}' AND p.id<>?1 AND i.enabled=1 AND i.kind='skill'
         AND EXISTS (SELECT 1 FROM json_each(p.policy,'$.modes') WHERE value IN ('nativeProject','nativeUser'))")?;
    let mut rows = q.query([id])?;
    while let Some(row) = rows.next()? {
        if row.get_ref(1)?.as_str()? != name && resources::slug(row.get_ref(2)?.as_str()?) != *name
        {
            continue;
        }
        let other = row.get_ref(0)?.as_str()?;
        if let Some(peer) = super::document::get(&store.db, other)?
            && desired(store, &peer, other)?
                .values()
                .any(|t| t.issue.is_none() && paths.contains(&t.location()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Run on a background executor; no filesystem deployment inside a DB transaction.
pub(crate) fn toggle_skill(dir: &Path, item: &crate::store::Item) -> Result<()> {
    let store = Store::open(dir, false)?;
    let tx =
        rusqlite::Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)?;
    ensure!(
        item.section == crate::store::Section::Library
            && item.kind == "skill"
            && store.matches_card(item)?,
        "条目已变化，请重新选择"
    );
    let mut doc = super::document::get(&tx, &item.id)?.context("该资源已被移除")?;
    doc["enabled"] = json!(!item.enabled);
    ensure!(!occupied(&store, &doc)?, "{COLLISION}");
    store.flip(item.section, &item.id)?;
    tx.commit()?;
    let notice = if item.enabled {
        "已停用，原生副本可能仍可用。请检查安装目录后重试。"
    } else {
        PENDING
    };
    sync(&store, &doc).context(notice)?;
    ensure!(!pending(&store.db, &item.id).context(notice)?, "{notice}");
    Ok(())
}

pub(crate) fn pending(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM api_skill_targets WHERE resource_id=? AND operation IS NOT NULL)",[id],|r|r.get(0))?)
}

#[cfg(test)]
mod tests;
