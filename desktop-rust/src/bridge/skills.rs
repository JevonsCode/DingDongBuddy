//! Scope, delivery and conflict checks shared by routing, catalog and reads.
//! Only compare stored artifact identities. No SKILL.md or attachment needs
//! to be opened to list the available Skills.
use super::{RESOURCE, Resource, Scope, resource, scope::field};
use crate::{
    clipboard_mode::Modules,
    store::{Store, resources},
};
use anyhow::{Result, ensure};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

fn agent_id(source: &str) -> Option<&'static str> {
    let key = source
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    let id = match key.as_str() {
        "codex-cli" | "codex-app" | "codex-desktop" | "openai-codex" => "codex",
        "claude" | "claude-desktop" | "anthropic-claude" | "claude-code-cli"
        | "claude-code-mcp" => "claude-code",
        "cursor-agent" | "cursor-vscode" => "cursor",
        "gemini-cli" | "google-gemini" => "gemini",
        "grok" | "grok-build-cli" => "grok-build",
        "kiro-cli" => "kiro",
        "pi-coding-agent" => "pi",
        "open-code" | "opencode-cli" | "opencode-desktop" => "opencode",
        "antigravity-ide" | "antigravity-app" => "antigravity",
        "agy" => "antigravity-cli",
        "github-copilot-cli" => "copilot-cli",
        other => other,
    };
    crate::agent_adapters::BUILTINS
        .iter()
        .find_map(|&(name, _)| (name == id).then_some(name))
}

struct Conflict {
    name: String,
    ids: Vec<String>,
}

pub(super) struct Skills<'a> {
    ctx: &'a Scope,
    client: Option<&'static str>,
    candidates: Vec<Resource>,
    suppressed: Vec<(String, &'static str)>,
    conflicts: Vec<Conflict>,
}

impl<'a> Skills<'a> {
    pub(super) fn new(ctx: &'a Scope) -> Self {
        Self {
            ctx,
            client: agent_id(&ctx.source),
            candidates: Vec::new(),
            suppressed: Vec::new(),
            conflicts: Vec::new(),
        }
    }

    /// Call only for enabled, in-scope resources. An unbound package is
    /// private, not a suppressed public candidate.
    pub(super) fn push(&mut self, item: Resource) {
        let p = &item.policy;
        if p.skill_artifact.as_deref().is_none_or(str::is_empty) {
            return;
        }
        let client = self.client;
        let matches = |s: &str| match client {
            Some(id) => s == id || agent_id(s) == client,
            None => {
                !self.ctx.source.eq_ignore_ascii_case("agent")
                    && s.eq_ignore_ascii_case(self.ctx.source.trim())
            }
        };
        let mut native = false;
        if let Some(targets) = &p.package_targets {
            let mut dynamic = false;
            for t in targets.iter().filter(|t| matches(&t.agent)) {
                if t.on_demand {
                    dynamic |= self.ctx.same_project(&t.project);
                } else if t.project.is_empty() || self.ctx.same_project(&t.project) {
                    native = true;
                }
            }
            if !dynamic && !native {
                return;
            }
        }
        let reason = if client.is_none() && p.modes.values().any(|mode| mode != "dynamic") {
            "unknownAgentWithNativeRoute"
        } else if native
            || p.modes
                .iter()
                .any(|(agent, mode)| mode != "dynamic" && matches(agent))
        {
            "nativeDelivery"
        } else if p.native_present.iter().any(|(agent, path)| {
            (client.is_none() || matches(agent)) && (path == "user" || self.ctx.same_project(path))
        }) {
            "nativePresenceUncertain"
        } else {
            self.candidates.push(item);
            return;
        };
        self.suppressed.push((item.id, reason));
    }

    /// Fold identical copies to the lexicographically first ID. Resolve
    /// before optional AI filtering, so choosing one ID cannot hide a peer.
    pub(super) fn resolve(&mut self) -> Vec<Resource> {
        self.candidates
            .sort_unstable_by(|a, b| (&a.skill_name, &a.id).cmp(&(&b.skill_name, &b.id)));
        let mut winners = Vec::new();
        let mut iter = std::mem::take(&mut self.candidates).into_iter().peekable();
        while let Some(first) = iter.next() {
            let mut ids = Vec::new();
            let mut conflict = false;
            while let Some(other) = iter.next_if(|v| v.skill_name == first.skill_name) {
                if ids.is_empty() {
                    ids.push(first.id.clone());
                }
                conflict |= other.policy.skill_artifact != first.policy.skill_artifact;
                ids.push(other.id);
            }
            if conflict {
                self.conflicts.push(Conflict {
                    name: first.skill_name,
                    ids,
                });
            } else {
                winners.push(first);
            }
        }
        winners
    }

    pub(super) fn diagnostics(mut self, active: &mut Value) {
        if !self.conflicts.is_empty() {
            active["skillConflicts"] = Value::Array(self.conflicts.into_iter().map(|c|
                json!({"name":c.name, "candidateIds":c.ids, "reason":"different-artifacts-share-one-skill-name"})
            ).collect());
        }
        if !self.suppressed.is_empty() {
            self.suppressed.sort_unstable();
            active["skillSuppressions"] = Value::Array(
                self.suppressed
                    .into_iter()
                    .map(|(id, reason)| json!({"resourceId":id, "reason":reason}))
                    .collect(),
            );
        }
    }
}

pub(super) fn lookup(
    s: &Store,
    req: &Value,
    ctx: &Scope,
) -> Result<Result<Resource, (u16, Value)>> {
    if !Modules::read(&s.db)?.library {
        return Ok(Err((
            403,
            json!({"status":"error","message":"Module disabled."}),
        )));
    }
    let id = field(req, &["id"]);
    let requested = field(req, &["name"]);
    ensure!(
        !id.is_empty() || !requested.is_empty(),
        "需要 Skill ID 或名称"
    );
    let missing = || {
        (
            404,
            json!({"status":"error","message":"Skill 不在当前可用范围"}),
        )
    };
    let name = if requested.is_empty() {
        let Some(name) =
            s.db.prepare_cached("SELECT skill_name FROM resource_policy WHERE id=?1")?
                .query_row([id], |r| r.get::<_, String>(0))
                .optional()?
        else {
            return Ok(Err(missing()));
        };
        name
    } else {
        requested.to_ascii_lowercase()
    };
    let groups = resources::groups(&s.db)?;
    let mut skills = Skills::new(ctx);
    let mut q = s.db.prepare_cached(&format!(
        "{RESOURCE} AND c.kind='skill' AND p.skill_name<>'' AND p.skill_name=?1 COLLATE NOCASE"
    ))?;
    for row in q.query_map([name], resource)? {
        let item = row?;
        if ctx.allows(&item.policy, &groups) {
            skills.push(item);
        }
    }
    if let Some(winner) = skills
        .resolve()
        .into_iter()
        .find(|r| id.is_empty() || r.id == id)
    {
        return Ok(Ok(winner));
    }
    if let Some(c) = skills
        .conflicts
        .into_iter()
        .find(|c| id.is_empty() || c.ids.iter().any(|v| v == id))
    {
        return Ok(Err((
            409,
            json!({"status":"error","message":"Skill 名称冲突，请先选择一个投递来源","name":c.name,"candidateIds":c.ids}),
        )));
    }
    Ok(Err(missing()))
}

#[cfg(test)]
mod tests;
