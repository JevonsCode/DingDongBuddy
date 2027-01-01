pub(crate) mod bundled;
pub(crate) mod crud;
mod delivery;
mod delivery_disk;
pub(crate) mod document;
pub(crate) mod editor_skill;
mod github;
mod install;
mod knowledge;
mod managed_hooks;
mod native_delivery;
pub(crate) mod scan;
#[cfg(test)]
mod tests;
mod triggers;
use crate::{
    platform::Event,
    store::{
        Store,
        resources::{self, Policy},
    },
};
use anyhow::Result;
pub(crate) use document::insert_resource;
pub(crate) use github::{historical_source, verify_history_source};
pub(crate) use install::cache_snapshot;
pub(crate) use native_delivery::{
    COLLISION, RETAINED, occupied as skill_destination_occupied, pending as delivery_pending,
    remove_reviewed, retry_pending, revision_pending, sync as sync_editor_delivery, toggle_skill,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
pub(crate) use triggers::{editor_groups, strict_paths as exact_editor_roots};
#[cfg(test)]
pub(crate) fn remove_editor_resource(store: &Store, id: &str) -> Result<()> {
    let (code, result) = crud::delete(store, id)?;
    anyhow::ensure!(
        code < 300,
        "{}",
        result["message"].as_str().unwrap_or("资源已删除或无法移除")
    );
    Ok(())
}
pub(crate) fn supports_skill_hooks(body: &str, agent: &str) -> bool {
    agent == "codex" && scan::online_name(body).as_deref().ok() == Some("impeccable")
}
fn allowed(db: &Connection, id: &str, q: &Value) -> Result<bool> {
    let raw=db.prepare_cached("SELECT p.policy FROM resource_policy p JOIN items i ON i.section='library' AND i.id=p.id WHERE p.id=?1 AND i.enabled=1")?.query_row([id],|r|r.get::<_,String>(0)).optional()?;
    let Some(raw) = raw else {
        return Ok(false);
    };
    let policy: Policy = serde_json::from_str(&raw)?;
    Ok(super::scope::Scope::from(q).allows(&policy, &resources::groups(db)?))
}
fn decode(part: &str) -> String {
    url::form_urlencoded::parse(
        format!("x={}", part.replace('+', "%2B").replace('&', "%26")).as_bytes(),
    )
    .next()
    .map(|(_, v)| v.into_owned())
    .unwrap_or_default()
}
pub(super) fn route(
    store: &Store,
    verb: &str,
    path: &url::Url,
    q: &Value,
    input: &Value,
    notify: &async_channel::Sender<Event>,
) -> Result<Option<(u16, Value)>> {
    let p = path.path();
    if p != "/knowledge/index" && p != "/library" && !p.starts_with("/library/") {
        return Ok(None);
    }
    let parts = path
        .path_segments()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let result = match (verb, parts.as_slice()) {
        ("GET", ["knowledge", "index"]) => knowledge::index(q),
        ("GET", ["library"]) => crud::list(store, q),
        ("POST", ["library"]) => crud::create(store, input),
        ("PUT", ["library", "skills", id, "delivery"]) => {
            delivery::configure(store, &decode(id), input)
        }
        ("GET", ["library", "skills", id, "deployments"]) => {
            delivery::state(store, &decode(id), false)
        }
        ("POST", ["library", "skills", id, "reconcile"]) => {
            delivery::state(store, &decode(id), true)
        }
        ("POST", ["library", "skills", "install"]) => install::install(store, input),
        ("GET", ["library", "export"]) => crate::resource_transfer::http::export(store, q),
        ("POST", ["library", "import"]) => crate::resource_transfer::http::import(store, input),
        ("GET", ["library", "groups"]) => crud::groups(store, q),
        ("POST", ["library", "seed-defaults"]) => crud::seed(store),
        ("GET" | "POST", ["library", "trigger-groups"]) => {
            triggers::route(store, verb, None, false, input)
        }
        ("POST", ["library", "trigger-groups", "upsert"]) => {
            triggers::route(store, verb, None, true, input)
        }
        ("PATCH" | "DELETE", ["library", "trigger-groups", id]) => {
            triggers::route(store, verb, Some(&decode(id)), false, input)
        }
        ("POST", ["library", id, "scope"]) => triggers::bind(store, &decode(id), input),
        ("GET", ["library", id]) => crud::detail(store, &decode(id), q, notify),
        ("PATCH", ["library", id]) => crud::update(store, &decode(id), input),
        ("DELETE", ["library", id]) => crud::delete(store, &decode(id)),
        _ => return Ok(None),
    }?;
    if (200..300).contains(&result.0)
        && verb != "GET"
        && result.1["status"] != "unchanged"
        && result.1["inserted"] != 0
    {
        let _ = notify.try_send(Event::ContentChanged);
    }
    Ok(Some(result))
}
