use super::Store;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS resource_policy(
 id TEXT PRIMARY KEY,section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),activation TEXT NOT NULL,
 template INTEGER NOT NULL, policy TEXT NOT NULL, title_key TEXT NOT NULL,skill_name TEXT NOT NULL,skill_description TEXT NOT NULL,version TEXT NOT NULL,
 FOREIGN KEY(section,id) REFERENCES items(section,id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS resource_activation ON resource_policy(activation,template,id);
CREATE INDEX IF NOT EXISTS resource_skill_name ON resource_policy(skill_name COLLATE NOCASE,id) WHERE skill_name<>'';
CREATE INDEX IF NOT EXISTS resource_native_routes ON resource_policy(id)
 WHERE json_extract(policy,'$.modes')<>'{}';
CREATE TABLE IF NOT EXISTS skill_text_history(
 id TEXT PRIMARY KEY,section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),
 token TEXT NOT NULL DEFAULT (hex(randomblob(16))),history TEXT NOT NULL,
 FOREIGN KEY(section,id) REFERENCES items(section,id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS managed_skill_heads(
 id TEXT PRIMARY KEY,section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),digest TEXT NOT NULL,bindings TEXT NOT NULL,
 FOREIGN KEY(section,id) REFERENCES items(section,id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS legacy_managed_skill_import(id TEXT PRIMARY KEY,binding_ids TEXT NOT NULL,preserve_scope INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS trigger_groups(id TEXT PRIMARY KEY,name TEXT NOT NULL,rules TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS trigger_group_times(id TEXT PRIMARY KEY REFERENCES trigger_groups(id) ON DELETE CASCADE,created TEXT NOT NULL,updated TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS api_skill_targets(
 key TEXT PRIMARY KEY,section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),resource_id TEXT NOT NULL,
 destination TEXT NOT NULL,target TEXT NOT NULL,owned TEXT,observed TEXT,operation TEXT,
 FOREIGN KEY(section,resource_id) REFERENCES items(section,id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS api_skill_by_resource ON api_skill_targets(resource_id);
CREATE INDEX IF NOT EXISTS api_skill_by_destination ON api_skill_targets(destination);
CREATE TABLE IF NOT EXISTS resource_scope_labels(
 id TEXT NOT NULL REFERENCES resource_policy(id) ON DELETE CASCADE,dimension TEXT NOT NULL,value TEXT NOT NULL,
 PRIMARY KEY(id,dimension,value)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS scope_resources ON resource_scope_labels(dimension,value,id);
CREATE TABLE IF NOT EXISTS resource_offers(
 section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),resource_id TEXT PRIMARY KEY,count INTEGER NOT NULL,at INTEGER NOT NULL,
 FOREIGN KEY(section,resource_id) REFERENCES items(section,id) ON DELETE CASCADE) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS resource_evidence(
 section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),resource_id TEXT NOT NULL,client TEXT NOT NULL,project TEXT NOT NULL,
 event TEXT NOT NULL,ok INTEGER NOT NULL,at INTEGER NOT NULL,detail TEXT NOT NULL,count INTEGER NOT NULL,
 PRIMARY KEY(resource_id,client,project,event),FOREIGN KEY(section,resource_id) REFERENCES items(section,id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS evidence_errors ON resource_evidence(ok,resource_id);
CREATE INDEX IF NOT EXISTS evidence_resource_time ON resource_evidence(resource_id,at DESC);
CREATE INDEX IF NOT EXISTS activity_time ON activity(stamp);
"#;

pub(super) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch(SCHEMA)?;
    super::usage::initialize(db)
}
pub(super) fn backfill(db: &mut Connection) -> Result<()> {
    let ready: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key='library-policy-v2')",
        [],
        |r| r.get(0),
    )?;
    if ready {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if tx.execute(
        "INSERT OR IGNORE INTO settings VALUES('library-policy-v2','1')",
        [],
    )? != 0
    {
        // Rebuild only legacy Skill projections and genuinely missing rows.
        // Advance by key, including invalid documents that stay out of the catalog.
        let mut after: Option<String> = None;
        loop {
            let ids = tx
                .prepare_cached(
                    "SELECT i.id FROM items i LEFT JOIN resource_policy p ON i.id=p.id
                WHERE i.section='library' AND i.id>=coalesce(?1,'') AND (?1 IS NULL OR i.id>?1)
                AND (p.id IS NULL OR i.kind='skill') ORDER BY i.id LIMIT 192",
                )?
                .query_map([&after], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if ids.is_empty() {
                break;
            }
            for id in &ids {
                project(&tx, id)?;
            }
            after = ids.into_iter().last();
        }
    }
    tx.commit()?;
    Ok(())
}
fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect()
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PackageTarget {
    pub agent: String,
    pub project: String,
    pub on_demand: bool,
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Policy {
    // Distinct from the ID-specific version the client acknowledges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_artifact: Option<String>,
    pub groups: Vec<String>,
    pub strict: bool,
    pub roots: Vec<String>,
    pub local_projects: Vec<String>,
    pub clients: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_present: Vec<(String, String)>,
    pub modes: BTreeMap<String, String>,
    pub exclude_unrecognized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_targets: Option<Vec<PackageTarget>>,
}
impl Policy {
    fn from_json(doc: &Value) -> Self {
        let scope = &doc["scope"];
        let local_projects = strings(&scope["projects"]);
        let clients = strings(&scope["agents"]);
        let roots = strings(&doc["skillProjectPaths"]);
        let modes = doc["skillDeliveryByAgent"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|m| (k.clone(), m.to_owned())))
            .collect();
        Self {
            skill_artifact: None,
            groups: strings(&doc["triggerGroupIds"]),
            native_present: vec![],
            package_targets: None,
            strict: doc["strictProjectSkill"]
                .as_bool()
                .unwrap_or(!roots.is_empty()),
            roots,
            local_projects,
            clients,
            modes,
            exclude_unrecognized: !scope.is_null()
                && (scope
                    .as_object()
                    .is_none_or(|m| m.keys().any(|k| k != "projects" && k != "agents"))
                    || ["projects", "agents"].iter().any(|key| {
                        scope.get(*key).is_some_and(|v| {
                            !v.is_array()
                                || v.as_array().is_some_and(|values| {
                                    values
                                        .iter()
                                        .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
                                })
                        })
                    })),
        }
    }
}

pub(crate) fn slug(title: &str) -> String {
    let chunks: Vec<_> = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if chunks.is_empty() {
        return "untitled-skill".into();
    }
    chunks.join("-").to_ascii_lowercase()
}
pub(crate) fn server_name(title: &str, id: &str) -> String {
    let suffix: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    format!("dingdong-{}-{suffix}", slug(title))
}
pub(crate) fn skill_meta(title: &str, body: &str, doc: &Value) -> (String, String) {
    let (name, description, _) = skill_header(title, body, doc);
    (name, description)
}

fn skill_header(title: &str, body: &str, doc: &Value) -> (String, String, bool) {
    let head = body.trim_start_matches('\u{feff}');
    let front = head
        .split_once('\n')
        .filter(|(open, _)| open.trim_end() == "---")
        .and_then(|(_, s)| {
            let mut pos = 0;
            for line in s.split_inclusive('\n') {
                if line.trim_end() == "---" {
                    return Some(&s[..pos]);
                }
                pos += line.len();
            }
            None
        });
    let data = front.and_then(|s| serde_yaml::from_str::<Value>(s).ok());
    let fields = data.as_ref().unwrap_or(&Value::Null);
    let name = fields["name"].as_str().unwrap_or_default().trim();
    let description = fields["description"].as_str().unwrap_or_default().trim();
    let valid = validate_skill_metadata(name, description).is_ok();
    let title = if name.is_empty() {
        slug(title)
    } else {
        name.to_owned()
    };
    let desc = fields["description"]
        .as_str()
        .or_else(|| doc["note"].as_str())
        .unwrap_or_default()
        .trim();
    (title, desc.to_owned(), valid)
}

pub(crate) fn validate_skill_metadata(name: &str, desc: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name.split('-').all(|p| !p.is_empty()
                && p.bytes()
                    .all(|v| v.is_ascii_lowercase() || v.is_ascii_digit())),
        "Invalid Skill name"
    );
    ensure!(
        !desc.is_empty() && desc.encode_utf16().count() <= 1024,
        "Invalid Skill description"
    );
    Ok(())
}
pub(crate) fn project(db: &Connection, id: &str) -> Result<()> {
    let (kind,title,body,pinned,doc):(String,String,String,bool,String)=db.prepare_cached("SELECT i.kind,i.title,i.body,i.pinned,coalesce(json_remove(m.document,'$.content'),'{}') FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.id=?")?.query_row([id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
    let doc: Value = serde_json::from_str(&doc)?;
    let activation =
        doc["activation"]
            .as_str()
            .unwrap_or(if pinned { "always" } else { "taskMatch" });
    let manual = doc["promptTemplateEnabled"].as_bool() == Some(true);
    let mut rule = Policy::from_json(&doc);
    let mut package_digest: Option<String> = None;
    if kind == "skill" {
        // A missing observation cannot confirm removal. Keep this in sync
        // with native_delivery::prior so the next reconcile can resolve it.
        rule.native_present=db.prepare_cached("SELECT json_extract(target,'$.agent'), json_extract(target,'$.workspace') FROM api_skill_targets WHERE resource_id=? AND (operation IS NOT NULL OR json_extract(observed,'$.status') IS NOT 'absent')")?.query_map([id],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let head = db
            .prepare_cached("SELECT digest,bindings FROM managed_skill_heads WHERE id=?")?
            .query_row([id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?;
        if let Some((digest, bindings)) = head {
            package_digest = Some(digest);
            rule.package_targets = serde_json::from_str::<Option<Vec<PackageTarget>>>(&bindings)?;
        }
    }
    let digest = package_digest
        .as_deref()
        .or_else(|| doc["skillPackageDigest"].as_str());
    let (name, desc) = if kind == "skill" {
        let (name, desc, valid) = skill_header(&title, &body, &doc);
        if valid {
            // Include both the actual text and managed manifest. An imported
            // digest alone must not make different documents look identical.
            rule.skill_artifact = Some(crate::bridge::content_version(&(&body, digest)));
        }
        (name, desc)
    } else {
        (String::new(), String::new())
    };
    let version = crate::bridge::content_version(&(id, &body, digest));
    db.prepare_cached("INSERT INTO resource_policy(id,activation,template,policy,title_key,skill_name,skill_description,version)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(id) DO UPDATE SET activation=excluded.activation,template=excluded.template,policy=excluded.policy,title_key=excluded.title_key,skill_name=excluded.skill_name,skill_description=excluded.skill_description,version=excluded.version")?.execute(
        params![id,activation,manual,serde_json::to_string(&rule)?,title.to_lowercase(),name,desc,version])?;
    db.prepare_cached("DELETE FROM resource_scope_labels WHERE id=?")?
        .execute([id])?;
    let mut add =
        db.prepare_cached("INSERT OR IGNORE INTO resource_scope_labels VALUES(?1,?2,?3)")?;
    for (dim, list) in [
        ("project", &rule.local_projects),
        ("project", &rule.roots),
        ("agent", &rule.clients),
        ("group", &rule.groups),
    ] {
        for value in list {
            add.execute(params![id, dim, value])?;
        }
    }
    for target in rule.package_targets.iter().flatten() {
        add.execute(params![id, "agent", target.agent])?;
        if !target.project.is_empty() {
            add.execute(params![id, "project", target.project])?;
        }
    }
    for group in &rule.groups {
        if let Some(raw) = db
            .prepare_cached("SELECT rules FROM trigger_groups WHERE id=?")?
            .query_row([group], |r| r.get::<_, String>(0))
            .optional()?
        {
            let rules: Vec<Rule> = serde_json::from_str(&raw)?;
            for rule in rules {
                let dim = match rule.field.as_str() {
                    "projectPath" => "project",
                    "source" => "agent",
                    _ => continue,
                };
                add.execute(params![id, dim, rule.value])?;
            }
        }
    }
    Ok(())
}
pub(crate) fn skill_saved(
    db: &Connection,
    id: &str,
    digest: &str,
    bindings: &[crate::skill_store::Binding],
    attempts: &[crate::skill_packages::DeliveryOutcome],
) -> Result<()> {
    use crate::skill_packages::{DeliveryMode, DeliveryStatus};
    let targets: Vec<_> = bindings
        .iter()
        .map(|b| PackageTarget {
            agent: b.agent.clone(),
            project: b
                .project
                .as_deref()
                .and_then(Path::to_str)
                .unwrap_or_default()
                .to_owned(),
            on_demand: b.mode == DeliveryMode::OnDemand,
        })
        .collect();
    let bindings_str = if crate::legacy::managed_skills::preserves_policy(db, id, bindings)? {
        "null".to_string()
    } else {
        serde_json::to_string(&targets)?
    };
    db.execute(
        "INSERT INTO managed_skill_heads(id,digest,bindings) VALUES(?1,?2,?3)
        ON CONFLICT(id) DO UPDATE SET digest=excluded.digest,bindings=excluded.bindings",
        params![id, digest, bindings_str],
    )?;
    let indexed_by_save: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM list_pending WHERE section='library' AND id=?)",
        [id],
        |r| r.get(0),
    )?;
    if !indexed_by_save {
        project(db, id)?;
    }
    for attempted in attempts {
        if attempted.status == DeliveryStatus::AwaitingMatch {
            continue;
        }
        let b = bindings
            .iter()
            .find(|b| b.id() == attempted.target.id)
            .context("交付结果的目标已不存在")?;
        let ok = attempted.status == DeliveryStatus::Installed;
        let detail = if ok {
            "已安装完整 Skill 包"
        } else {
            &attempted.detail
        };
        record_evidence(
            db,
            id,
            &b.agent,
            b.project
                .as_deref()
                .and_then(Path::to_str)
                .unwrap_or_default(),
            "delivered",
            ok,
            detail,
        )?;
    }
    Ok(())
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Rule {
    pub field: String,
    pub operator: String,
    pub value: String,
}
#[derive(Deserialize)]
struct TriggerGroup {
    #[serde(rename = "createdAt", default)]
    created: Option<String>,
    #[serde(rename = "updatedAt", default)]
    updated: Option<String>,
    id: String,
    name: String,
    rules: Vec<Rule>,
}
pub(crate) fn import_groups(db: &Connection, path: &Path) -> Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let groups: Vec<TriggerGroup> = serde_json::from_reader(std::io::BufReader::new(
        crate::skill_packages::open_selected_child(
            path.parent().context("invalid trigger groups path")?,
            "trigger-groups.json",
        )?,
    ))
    .context("触发组格式无效")?;
    for g in groups {
        ensure!(
            !g.id.trim().is_empty()
                && g.rules.iter().all(|r| matches!(
                    r.field.as_str(),
                    "projectPath" | "repositoryUrl" | "source"
                ) && matches!(
                    r.operator.as_str(),
                    "equals" | "contains"
                ) && !r.value.trim().is_empty()),
            "触发组规则无效"
        );
        if db.execute(
            "INSERT OR IGNORE INTO imported(section,id) VALUES('legacy-trigger-group',?)",
            [&g.id],
        )? == 0
        {
            continue;
        }
        if db.execute(
            "INSERT OR IGNORE INTO trigger_groups VALUES(?1,?2,?3)",
            params![g.id, g.name, serde_json::to_string(&g.rules)?],
        )? != 0
        {
            if let (Some(created), Some(updated)) = (&g.created, &g.updated)
                && chrono::DateTime::parse_from_rfc3339(created).is_ok()
                && chrono::DateTime::parse_from_rfc3339(updated).is_ok()
            {
                db.execute("INSERT OR IGNORE INTO trigger_group_times(id,created,updated) VALUES(?1,?2,?3)",params![g.id,created,updated])?;
            }
            db.execute("INSERT OR IGNORE INTO list_pending(section,id,full) SELECT 'library',id,1 FROM resource_scope_labels WHERE dimension='group' AND value=?",[&g.id])?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalScope {
    pub projects: Vec<String>,
    pub agents: Vec<String>,
}

fn local_scope(db: &Connection, id: &str) -> Result<LocalScope> {
    let raw: String = db.prepare_cached("SELECT coalesce(json_extract(m.document,'$.scope'),'{}') FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.id=?")?
        .query_row([id],|r|r.get(0)).context("资源已不存在或存储范围无效")?;
    let value: Value = serde_json::from_str(&raw)?;
    ensure!(value.is_object(), "原有范围格式不支持编辑");
    let list = |key: &str| -> Result<Vec<String>> {
        if let Some(v) = value.get(key) {
            let a = v.as_array().context("范围清单格式无效")?;
            return a
                .iter()
                .map(|s| {
                    s.as_str()
                        .filter(|v| !v.trim().is_empty())
                        .map(str::to_owned)
                        .context("范围清单包含无效值")
                })
                .collect();
        }
        Ok(vec![])
    };
    Ok(LocalScope {
        projects: list("projects")?,
        agents: list("agents")?,
    })
}
impl Store {
    pub(crate) fn local_scope(&self, id: &str) -> Result<LocalScope> {
        local_scope(&self.db, id)
    }
    pub(crate) fn save_local_scope(
        &self,
        id: &str,
        base: &LocalScope,
        next: &LocalScope,
    ) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        ensure!(
            local_scope(&tx, id)? == *base,
            "范围已发生变化，请重新打开后再保存"
        );
        ensure!(
            next.agents
                .iter()
                .all(|a| !a.trim().is_empty() && a.chars().count() <= 100)
                && next
                    .projects
                    .iter()
                    .all(|p| Path::new(p).is_absolute() && !p.contains('\u{0}')),
            "选择的项目或 Agent 无效"
        );
        tx.execute("INSERT INTO item_meta(section,id,document) VALUES('library',?1,json_object('scope',json_object('projects',json(?2),'agents',json(?3))))
            ON CONFLICT(section,id) DO UPDATE SET document=json_set(item_meta.document,'$.scope',json_set(coalesce(json_extract(item_meta.document,'$.scope'),'{}'),'$.projects',json(?2),'$.agents',json(?3)))",
            params![id,serde_json::to_string(&next.projects)?,serde_json::to_string(&next.agents)?])?;
        super::refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Evidence {
    pub event: String,
    pub ok: bool,
    pub at: i64,
    pub detail: String,
    pub client: String,
    pub project: String,
    pub count: i64,
}
pub(crate) fn record_evidence(
    db: &Connection,
    id: &str,
    client: &str,
    project: &str,
    event: &str,
    ok: bool,
    detail: &str,
) -> Result<i64> {
    ensure!(
        matches!(
            event,
            "configured" | "connected" | "invoked" | "delivered" | "loaded" | "offered"
        ),
        "未知资源事件"
    );
    let at = chrono::Utc::now().timestamp_millis();
    Ok(db.query_row("INSERT INTO resource_evidence(resource_id,client,project,event,ok,at,detail,count,success_count,success_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,1,?5,CASE WHEN ?5 THEN ?6 END)
        ON CONFLICT(resource_id,client,project,event) DO UPDATE SET
        success_count=coalesce(success_count,CASE WHEN ok THEN count ELSE 0 END)+excluded.ok,
        success_at=CASE WHEN excluded.ok THEN max(excluded.at,coalesce(success_at,CASE WHEN ok THEN at END,excluded.at))
                   ELSE coalesce(success_at,CASE WHEN ok THEN at END) END,
        ok=excluded.ok,at=excluded.at,detail=excluded.detail,count=resource_evidence.count+1 RETURNING count",
        params![id,client,project,event,ok,at,detail],|r|r.get(0))?)
}
impl Store {
    pub(crate) fn evidence(&self, id: &str) -> Result<Vec<Evidence>> {
        let mut q=self.db.prepare_cached("SELECT event,ok,at,detail,client,project,count FROM resource_evidence WHERE resource_id=? ORDER BY at DESC,client,project,event")?;
        Ok(q.query_map([id], |r| {
            Ok(Evidence {
                event: r.get(0)?,
                ok: r.get(1)?,
                at: r.get(2)?,
                detail: r.get(3)?,
                client: r.get(4)?,
                project: r.get(5)?,
                count: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn resource_scopes(&self, id: Option<&str>, dim: &str) -> Result<Vec<String>> {
        let mut q=self.db.prepare_cached("SELECT value FROM resource_scope_labels WHERE dimension=?1 AND (?2 IS NULL OR id=?2)
            UNION SELECT project FROM resource_evidence WHERE ?1='project' AND project<>'' AND (?2 IS NULL OR resource_id=?2)
            UNION SELECT client FROM resource_evidence WHERE ?1='agent' AND client<>'' AND (?2 IS NULL OR resource_id=?2) ORDER BY 1")?;
        Ok(q.query_map(params![dim, id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
pub(crate) fn groups(db: &Connection) -> Result<BTreeMap<String, Vec<Rule>>> {
    let mut groups = BTreeMap::new();
    let mut q = db.prepare_cached("SELECT id,rules FROM trigger_groups")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        groups.insert(
            row.get(0)?,
            serde_json::from_str(row.get_ref(1)?.as_str()?)?,
        );
    }
    Ok(groups)
}

/// Flutter normalizes the stored alias using Unicode scalar values after trimming.
pub(crate) fn session_name(input: &str) -> String {
    input.trim().chars().take(7).collect()
}
