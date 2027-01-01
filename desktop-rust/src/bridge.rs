mod catalog;
mod client_context;
mod compatibility;
pub(crate) mod library_api;
mod receipt;
pub(crate) use receipt::{symbols as footer_symbols, valid_symbol};
mod scope;
mod skills;
pub(crate) use scope::client_id;
use skills::{Skills, lookup as lookup_skill};
pub(crate) mod statusline;
pub(crate) mod stdio;
#[cfg(test)]
mod tests;
pub(crate) mod transport;
pub(crate) use catalog::version as content_version;

use crate::clipboard_mode::Modules;
use crate::store::{
    Section, Store,
    resources::{self, Policy},
};
use anyhow::{Result, ensure};
use catalog::CatalogCache;

use rusqlite::OptionalExtension;
use scope::{Scope, field};
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct Bridge {
    cache: CatalogCache,
    router: crate::manager_companion::routing::Router,
}

struct Resource {
    id: String,
    kind: String,
    title: String,
    tags: String,
    activation: String,
    template: bool,
    policy: Policy,
    skill_name: String,
    description: String,
    version: String,
}
const RESOURCE:&str="SELECT c.id,c.kind,c.title,c.groups_text,p.activation,p.template,p.policy,p.skill_name,p.skill_description,p.version
    FROM list_cards c JOIN resource_policy p ON p.id=c.id WHERE c.section='library' AND c.enabled=1";
fn resource(r: &rusqlite::Row<'_>) -> rusqlite::Result<Resource> {
    let raw = r.get_ref(6)?.as_str()?;
    let policy = serde_json::from_str(raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(Resource {
        id: r.get(0)?,
        kind: r.get(1)?,
        title: r.get(2)?,
        tags: r.get(3)?,
        activation: r.get(4)?,
        template: r.get(5)?,
        policy,
        skill_name: r.get(7)?,
        description: r.get(8)?,
        version: r.get(9)?,
    })
}
impl Bridge {
    fn model_candidates(
        &mut self,
        s: &Store,
        req: &Value,
        ctx: &Scope,
    ) -> crate::manager_companion::routing::Selection {
        use crate::manager_companion::routing::{self, Candidate};
        let task = field(req, &["task"]);
        let context = field(req, &["taskContext"]);
        if field(req, &["expand"]) == "all"
            || task.is_empty()
            || task.chars().count() > 4000
            || context.chars().count() > 4000
            || !routing::enabled(s)
        {
            return None;
        }
        let groups = resources::groups(&s.db).ok()?;
        let mut stmt=s.db.prepare_cached(&format!("{RESOURCE} AND (c.kind='skill' OR (p.activation='taskMatch' AND p.template=0 AND c.kind IN ('prompt','mcp'))) ORDER BY c.sort_key,c.pin_key,c.time_key,c.id")).ok()?;
        let mut ordinary = Vec::new();
        let mut skills = Skills::new(ctx);
        for item in stmt.query_map([], resource).ok()? {
            let item = item.ok()?;
            if !ctx.allows(&item.policy, &groups) {
                continue;
            }
            if item.kind == "skill" {
                skills.push(item);
            } else {
                if ordinary.len() == 64 {
                    return None;
                }
                ordinary.push(item);
            }
        }
        drop(stmt);
        let mut named = std::collections::BTreeSet::new();
        let mut items = Vec::new();
        for item in ordinary.into_iter().chain(skills.resolve()) {
            if items.len() == 64 {
                return None;
            }
            let title = if item.kind == "skill" {
                item.skill_name.clone()
            } else {
                item.title.clone()
            };
            if routing::named(task, &item.title)
                || routing::named(task, &title)
                || (item.kind == "mcp"
                    && routing::named(task, &resources::server_name(&item.title, &item.id)))
            {
                named.insert(item.id.clone());
            }
            let description = if item.kind == "skill" {
                item.description
            } else {
                s.db.prepare_cached("SELECT coalesce(nullif(json_extract(document,'$.note'),''),(SELECT group_concat(value,', ') FROM json_each(tags)),'') FROM item_meta WHERE section='library' AND id=?").ok()?.query_row([&item.id],|r|r.get::<_,String>(0)).optional().ok()?.unwrap_or_default()
            };
            items.push(Candidate {
                id: item.id,
                kind: item.kind,
                title,
                description,
                version: item.version,
            });
        }
        let mut chosen = self
            .router
            .choose(
                s,
                [
                    &ctx.source,
                    &ctx.workspace,
                    &ctx.repository,
                    &ctx.conversation,
                ],
                task,
                context,
                &items,
            )
            .ok()??;
        chosen.extend(named);
        Some(chosen)
    }
    #[cfg(test)]
    pub fn catalog(&mut self, s: &Store, req: &Value) -> Result<Value> {
        Ok(self.catalog_with_usage(s, req)?.0)
    }
    fn catalog_with_usage(&mut self, s: &Store, req: &Value) -> Result<(Value, bool)> {
        ensure!(req.is_object(), "请求需要 JSON 对象");
        let ctx = Scope::from(req);
        let task_title = field(req, &["task"]);
        let start = (!task_title.is_empty())
            .then(|| {
                s.pending_runs
                    .begin(&ctx.source, &ctx.conversation, &ctx.workspace)
            })
            .flatten();
        let record_task = || {
            let Some(start) = start.as_deref() else {
                return;
            };
            let _ = s.record_start(
                start,
                &ctx.source,
                &ctx.conversation,
                &ctx.workspace,
                task_title,
                req["knownHash"]
                    .as_str()
                    .is_some_and(|hash| !hash.is_empty()),
            );
        };
        let modules = Modules::read(&s.db)?;
        if !modules.library {
            if modules.notifications {
                record_task();
            }
            return Ok((crate::clipboard_mode::empty_catalog(), false));
        }
        let chosen = self.model_candidates(s, req, &ctx);
        let transaction =
            rusqlite::Transaction::new_unchecked(&s.db, rusqlite::TransactionBehavior::Immediate)?;
        // Model routing can finish after a settings change. Recheck before
        // reading any bodies, even when a client supplies a cached hash.
        let modules = Modules::read(&transaction)?;
        if !modules.library {
            transaction.commit()?;
            if modules.notifications {
                record_task();
            }
            return Ok((crate::clipboard_mode::empty_catalog(), false));
        }
        let expand = field(req, &["expand"]);
        let groups = resources::groups(&s.db)?;
        let task: String = [field(req, &["task"]), field(req, &["taskContext"])]
            .join(" ")
            .chars()
            .take(4000)
            .collect();
        let query = scope::terms(&task);
        let text_matches = s.resource_text_candidates(&query)?;
        let mut prompts = Vec::new();
        let mut delivery = Skills::new(&ctx);
        let mut mcps = Vec::new();
        let mut knowledge = Vec::new();
        let mut q = s.db.prepare_cached(&format!(
            "{RESOURCE} AND c.id IN (SELECT id FROM resource_policy WHERE activation='always' AND template=0
                UNION SELECT id FROM list_cards WHERE section='library' AND (kind='skill' OR (kind='mcp' AND ?2))
                UNION SELECT value FROM json_each(?1)
                UNION SELECT value FROM json_each(?3))
              ORDER BY c.sort_key,c.pin_key,c.time_key,c.id"
        ))?;
        let candidates = serde_json::to_string(&text_matches)?;
        let rows = q.query_map(
            rusqlite::params![
                candidates,
                !query.is_empty(),
                serde_json::to_string(&chosen)?
            ],
            resource,
        )?;
        for r in rows {
            let item = r?;
            if !ctx.allows(&item.policy, &groups) {
                continue;
            }
            if item.kind == "skill" {
                delivery.push(item);
                continue;
            }
            if item.template || item.activation == "manual" {
                continue;
            }
            let mut body = None;
            if item.activation != "always"
                && item.kind != "knowledge"
                && let Some(ids) = &chosen
            {
                if !ids.contains(&item.id) {
                    continue;
                }
            } else if item.activation != "always" {
                if query.is_empty() {
                    continue;
                }
                let mut matched =
                    scope::matches_text(&format!("{} {}", item.title, item.tags), &query);
                if !matched && item.kind != "mcp" && text_matches.contains(&item.id) {
                    let text = s.body(Section::Library, &item.id)?;
                    matched = scope::matches_text(&text, &query);
                    body = Some(text);
                }
                if !matched {
                    continue;
                }
            }
            match item.kind.as_str(){
                "prompt"=>{
                    let mut v=json!({"id":item.id,"title":item.title});
                    if expand!="none" {v["content"]=Value::String(match body{Some(v)=>v,None=>s.body(Section::Library,&item.id)?});}
                    prompts.push(v);
                }
                "mcp"=>mcps.push(json!({"id":item.id,"title":item.title,"serverName":resources::server_name(&item.title,&item.id)})),
                "knowledge"=>knowledge.push(json!({"id":item.id,"title":item.title})),_=>{}
            }
        }
        let skills = delivery.resolve().into_iter()
            .filter(|item| chosen.as_ref().is_none_or(|ids| ids.contains(&item.id)))
            .map(|item| json!({"id":item.id,"name":item.skill_name,"description":item.description,"version":item.version}))
            .collect::<Vec<_>>();
        // Move the resource arrays. Serializing them again via json! would
        // duplicate every expanded prompt while the originals are still live.
        let mut active = json!({});
        active["prompts"] = Value::Array(prompts);
        active["skills"] = Value::Array(skills);
        active["mcps"] = Value::Array(mcps);
        delivery.diagnostics(&mut active);
        if !knowledge.is_empty() {
            active["knowledge"] = Value::Array(knowledge);
        }
        let key = content_version(&(
            &ctx.source,
            &ctx.workspace,
            &ctx.repository,
            &ctx.conversation,
            expand,
        ));
        let presentation = receipt::catalog(s, &ctx.source, &active)?;
        let tracked = crate::store::usage::record_catalog(&transaction, &active)?;
        transaction.commit()?;
        if modules.notifications {
            record_task();
        }
        let mut answer = self.cache.reply(
            &key,
            active,
            req["knownHash"].as_str(),
            req["acceptDelta"] == true,
            &presentation,
        );
        if let (Some(target), Some(fields)) = (answer.as_object_mut(), presentation.as_object()) {
            target.extend(fields.clone());
        }
        Ok((answer, tracked))
    }
    pub fn load_skill(&self, s: &Store, req: &Value) -> Result<(u16, Value)> {
        let tx =
            rusqlite::Transaction::new_unchecked(&s.db, rusqlite::TransactionBehavior::Immediate)?;
        let ctx = Scope::from(req);
        let item = match lookup_skill(s, req, &ctx)? {
            Ok(i) => i,
            Err(reply) => return Ok(reply),
        };
        if req["knownVersion"].as_str() == Some(&item.version) {
            let mut reply = json!({"status":"ok","unchanged":true,"skill":{"id":item.id,"version":item.version}});
            receipt::mark(s, &ctx.source, &item.id, "skill", &mut reply)?;
            return Ok((200, reply));
        }
        let id = &item.id;
        let body = s.body(Section::Library, id)?;
        let summary = if let Some(manifest) = crate::skill_store::active_manifest(s, id)? {
            let mut files = manifest
                .files
                .iter()
                .filter(|(p, _)| p.as_str() != "SKILL.md" && p.as_str() != ".dingdong-managed");
            let visible: Vec<_> = files
                .by_ref()
                .take(200)
                .map(|(p, e)| json!({"path":p,"byteCount":e.bytes}))
                .collect();
            json!({"available":true,"digest":manifest.digest,"fileCount":visible.len(),"files":visible,"truncated":files.next().is_some(),"emptyDirectoryCount":manifest.empty_directories.len()})
        } else {
            json!({"available":false,"fileCount":0,"files":[],"truncated":false})
        };
        resources::record_evidence(
            &s.db,
            id,
            &ctx.source,
            &ctx.workspace,
            "loaded",
            true,
            "已返回 Skill 正文",
        )?;
        let mut reply = json!({"status":"ok","skill":{"id":id,"name":item.skill_name,"description":item.description,"version":item.version,"content":body,"package":summary}});
        receipt::mark(s, &ctx.source, id, "skill", &mut reply)?;
        tx.commit()?;
        Ok((200, reply))
    }
    pub fn read_file(&self, s: &Store, req: &Value) -> Result<(u16, Value)> {
        use base64::Engine;
        const MAX_FILE: usize = 5 * 1024 * 1024;
        let _snapshot = s.db.unchecked_transaction()?;
        let ctx = Scope::from(req);
        let path = field(req, &["path"]);
        crate::skill_packages::valid_relative(path)?;
        let item = match lookup_skill(s, req, &ctx)? {
            Ok(i) => i,
            Err(reply) => return Ok(reply),
        };
        let missing = || (404, json!({"status":"error","message":"找不到 Skill 附件"}));
        let Some(m) = crate::skill_store::active_manifest(s, &item.id)? else {
            return Ok(missing());
        };
        let Some(entry) = m.files.get(path) else {
            return Ok(missing());
        };
        if entry.bytes > MAX_FILE as u64 {
            return Ok((413, json!({"status":"error","message":"附件超过 5 MiB"})));
        }
        let Some(bytes) = crate::skill_store::read_active_file(s, &item.id, path, MAX_FILE)? else {
            return Ok(missing());
        };
        let size = bytes.len();
        let (encoding, content) = match String::from_utf8(bytes) {
            Ok(text) => ("utf-8", text),
            Err(invalid) => (
                "base64",
                base64::engine::general_purpose::STANDARD.encode(invalid.as_bytes()),
            ),
        };
        Ok((
            200,
            json!({"status":"ok","skill":{"id":item.id,"name":item.skill_name},"file":{"path":path,"byteCount":size,"encoding":encoding,"content":content}}),
        ))
    }
    pub fn confirm(&self, s: &Store, req: &Value) -> Result<(u16, Value)> {
        let tx =
            rusqlite::Transaction::new_unchecked(&s.db, rusqlite::TransactionBehavior::Immediate)?;
        let id = field(req, &["id"]);
        if !Modules::read(&tx)?.library {
            return Ok((403, json!({"status":"error","message":"Module disabled."})));
        }
        let name = field(req, &["serverName"]).to_ascii_lowercase();
        let tool = field(req, &["toolName"]);
        ensure!(
            !name.is_empty() && !tool.is_empty() && tool.chars().count() <= 512,
            "缺少有效的服务器名或工具名"
        );
        let ctx = Scope::from(req);
        ensure!(
            receipt::valid_tool(&ctx.source, &name, tool),
            "工具名称与所选 MCP 不匹配"
        );
        let groups = resources::groups(&s.db)?;
        let mut q = s.db.prepare_cached(&format!(
            "{RESOURCE} AND c.kind='mcp' AND (?1='' OR c.id=?1)"
        ))?;
        let mut found = None;
        for row in q.query_map([id], resource)? {
            let item = row?;
            if resources::server_name(&item.title, &item.id) == name
                && ctx.allows(&item.policy, &groups)
            {
                ensure!(found.is_none(), "MCP 标识不唯一");
                found = Some(item);
            }
        }
        let Some(item) = found else {
            return Ok((
                404,
                json!({"status":"error","message":"MCP 不在当前可用范围"}),
            ));
        };
        resources::record_evidence(
            &s.db,
            &item.id,
            &ctx.source,
            &ctx.workspace,
            "invoked",
            true,
            tool,
        )?;
        let stats = crate::store::usage::one(&s.db, &item.id)?
            .ok_or_else(|| anyhow::anyhow!("Resource not found"))?;
        let (count, at) = (stats.invoked, stats.last_call.unwrap_or_default());
        let mut reply = json!({"status":"ok","mcp":{"id":item.id,"title":item.title,"serverName":name,"toolName":tool,"invocationCount":count,"lastInvokedAt":chrono::DateTime::from_timestamp_millis(at)}});
        receipt::mark(s, &ctx.source, &item.id, "mcp", &mut reply)?;
        tx.commit()?;
        Ok((200, reply))
    }
}
