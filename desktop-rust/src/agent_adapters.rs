mod diff;
mod hook;
mod migration;
mod model;
mod repository;
pub(crate) mod targets;
mod view;
pub(crate) use view::AdapterView;
#[cfg(test)]
mod tests;
use anyhow::Result;
pub(crate) use migration::legacy_present;
pub(crate) use model::AgentAdapter;
pub(crate) use repository::Repository;
use std::path::{Path, PathBuf};
pub(crate) const DIRECTORY: &str = "Agent Adapters";
pub(crate) const HISTORY: &str = "Agent Adapter History";
static CHANGE_NUMBER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) fn change_number() -> u64 {
    CHANGE_NUMBER.load(std::sync::atomic::Ordering::Acquire)
}
fn changed() {
    CHANGE_NUMBER.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}
macro_rules! builtin {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../assets/agent-adapters/", $name, ".yaml")),
        )
    };
}
pub(super) const BUILTINS: &[(&str, &str)] = &[
    builtin!("antigravity"),
    builtin!("antigravity-cli"),
    builtin!("claude-code"),
    builtin!("codex"),
    builtin!("copilot-cli"),
    builtin!("cursor"),
    builtin!("gemini"),
    builtin!("grok-build"),
    builtin!("kiro"),
    builtin!("opencode"),
    builtin!("pi"),
    builtin!("windsurf"),
];

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}
pub(crate) fn discover(profile: &Path) -> Result<Vec<agent_discovery::Client>> {
    let repo = Repository::for_profile(profile)?;
    let native = agent_discovery::discover();
    compose(&repo, native)
}
fn compose(
    repo: &Repository,
    results: Vec<agent_discovery::Client>,
) -> Result<Vec<agent_discovery::Client>> {
    Ok(merge_clients(repo.effective()?, results))
}

pub(crate) fn client_id(id: &str) -> &str {
    if id == "gemini" { "gemini-cli" } else { id }
}

pub(crate) fn discover_for_panel(profile: &Path) -> Result<Vec<agent_discovery::Client>> {
    panel_clients(
        &Repository::for_profile(profile)?,
        agent_discovery::discover(),
    )
}

// The panel can show individual configuration conflicts. Never fall back to
// an overridden native client when its local definition cannot be trusted.
fn panel_clients(
    repo: &Repository,
    mut native: Vec<agent_discovery::Client>,
) -> Result<Vec<agent_discovery::Client>> {
    let entries = repo.entries(false)?;
    let invalid: std::collections::BTreeSet<_> = entries
        .iter()
        .filter(|e| e.adapter.is_none())
        .map(|e| client_id(&e.id).to_owned())
        .collect();
    native.retain(|v| !invalid.contains(&v.id));
    let adapters = entries
        .into_iter()
        .filter_map(|e| e.adapter)
        .filter(|a| !invalid.contains(client_id(&a.id)));
    Ok(merge_clients(adapters, native))
}

fn merge_clients(
    adapters: impl IntoIterator<Item = AgentAdapter>,
    mut results: Vec<agent_discovery::Client>,
) -> Vec<agent_discovery::Client> {
    // The rewrite also discovers native package/command evidence and clients without an Adapter YAML.
    for adapter in adapters {
        let client_id = client_id(&adapter.id);
        let row = if let Some(row) = results.iter_mut().find(|row| row.id == client_id) {
            row
        } else {
            results.push(agent_discovery::Client {
                id: client_id.to_owned(),
                name: adapter.display_name.clone(),
                supported: true,
                evidence: vec![],
                manual_env: None,
            });
            results.last_mut().expect("just inserted")
        };
        row.name = adapter.display_name.clone();
        if adapter.local_definition {
            row.evidence.clear();
        }
        if adapter.directory_exists && !row.evidence.contains(&adapter.detect.directory) {
            row.evidence.push(adapter.detect.directory.clone());
        }
    }
    results.sort_by_key(|row| row.name.to_lowercase());
    results
}
