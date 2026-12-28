mod config;
mod endpoints;
mod skills;
#[cfg(test)]
mod tests;
use super::{Issue, cleanup::Conflict};
use crate::{
    agent_adapters::Repository,
    mcp::{Server, Transport},
    store::resources::{Policy, Rule, groups, server_name},
};
use anyhow::{Context, Result};
use rusqlite::Connection;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

pub(super) use config::remove_entry;
#[derive(Clone)]
pub(super) struct Resource {
    pub id: String,
    pub title: String,
    pub version: String,
}
pub(super) struct Skill {
    pub row: Resource,
    pub name: String,
    pub projects: Vec<PathBuf>,
}
struct Mcp {
    row: Resource,
    name: String,
    policy: Policy,
    endpoint: [u8; 32],
    antigravity_supported: bool,
}
#[derive(Default)]
pub(super) struct Resources {
    pub skills: Vec<Skill>,
    mcps: Vec<Mcp>,
}
impl Resources {
    pub(super) fn add_mcp(&mut self, row: Resource, server: &Server, policy: Policy) {
        let endpoint = match server.transport {
            Transport::Http | Transport::LegacySse => endpoints::url(&server.url),
            Transport::Stdio => endpoints::command(&server.command, &server.args),
        };
        if let Some(endpoint) = endpoint {
            self.mcps.push(Mcp {
                name: server_name(&row.title, &row.id),
                row,
                endpoint,
                policy,
                antigravity_supported: server.bearer.is_none()
                    || server.headers.contains_key("Authorization"),
            });
        }
    }
    pub(super) fn inspect(
        &self,
        db: &Connection,
        repo: &Repository,
        issues: &mut Vec<Issue>,
    ) -> Result<()> {
        if self.skills.is_empty() && self.mcps.is_empty() {
            return Ok(());
        }
        let targets = match repo.resource_targets() {
            Ok(targets) => targets,
            Err(_) => {
                issues.push(Issue::problem(
                    "",
                    "Agent Adapter",
                    "无法检查 Agent 配置",
                    crate::locale::ui("请在高级配置中检查适配器和共享文件格式。").into(),
                ));
                return Ok(());
            }
        };
        if !self.skills.is_empty() {
            skills::inspect(db, repo, &targets, &self.skills, issues)?;
        }
        if self.mcps.is_empty() {
            return Ok(());
        }
        let groups = groups(db)?;
        for (path, target) in targets.mcp_files {
            let ((client_id, client), other_readers) =
                target.readers.split_first().context("配置没有 Agent")?;
            let mut endpoints = BTreeMap::new();
            let mut managed = BTreeSet::new();
            for item in &self.mcps {
                let permitted = permits(&item.policy, client_id, client, &groups);
                if other_readers
                    .iter()
                    .any(|(id, name)| permits(&item.policy, id, name, &groups) != permitted)
                {
                    issues.push(Issue::warning(
                        &item.row,
                        "MCP 来源范围与共享配置冲突",
                        client.clone(),
                    ));
                    continue;
                }
                if !permitted {
                    continue;
                }
                if target.format == "antigravity-json" && !item.antigravity_supported {
                    issues.push(Issue::warning(
                        &item.row,
                        "客户端不支持此 MCP 认证方式",
                        client.clone(),
                    ));
                    continue;
                }
                endpoints.insert(item.endpoint, item);
                managed.insert(item.name.as_str());
            }
            if endpoints.is_empty()
                || target.format == "codex-toml"
                || matches!(path.try_exists(), Ok(false))
            {
                continue;
            }
            let table = if target.format == "opencode-json" {
                "mcp"
            } else {
                "mcpServers"
            };
            let entries = match config::entries(&path, table) {
                Ok(entries) => entries,
                Err(_) => {
                    // The parser may include an offending line in its error. Display only client and path.
                    issues.push(Issue::problem(
                        "",
                        client,
                        "Agent 配置文件无效",
                        super::display_path(&path),
                    ));
                    continue;
                }
            };
            for (key, value) in entries {
                if managed.contains(key.as_str()) {
                    continue;
                }
                let Some(item) = endpoints::external(&value).and_then(|e| endpoints.get(&e)) else {
                    continue;
                };
                issues.push(Issue::external(
                    &item.row,
                    key.clone(),
                    Conflict::Mcp {
                        client: client.clone(),
                        path: path.clone(),
                        table,
                        key,
                        proof: endpoints::entry_proof(&value),
                    },
                ));
            }
        }
        Ok(())
    }
}

fn permits(policy: &Policy, id: &str, source: &str, groups: &BTreeMap<String, Vec<Rule>>) -> bool {
    let name = source.to_lowercase();
    if policy.exclude_unrecognized
        || (!policy.clients.is_empty()
            && !policy.clients.iter().any(|s| {
                let key = crate::bridge::client_id(s);
                key == crate::bridge::client_id(source) || key == id
            }))
    {
        return false;
    }
    policy.groups.is_empty()
        || policy
            .groups
            .iter()
            .filter_map(|id| groups.get(id))
            .any(|rules| {
                !rules.is_empty()
                    && (rules.iter().any(|r| r.field != "source")
                        || rules.iter().any(|r| {
                            let value = r.value.trim().to_lowercase();
                            !value.is_empty()
                                && match r.operator.as_str() {
                                    "equals" => name == value,
                                    "contains" => name.contains(&value),
                                    _ => false,
                                }
                        }))
            })
}
