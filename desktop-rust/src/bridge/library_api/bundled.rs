//! The first desktop launch consumes a one-time invitation created with the
//! items table. Emptying a library is never evidence of a new installation.
use super::{document, install, knowledge::display_path, scan::online_name};
use crate::{
    skill_packages::{Objects, PackageHistory},
    skill_store::{self, SkillRecord, WriteAction},
    store::Store,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::{Value, json};

pub(super) const MARKER: &str = "dingdong.builtin.reply-marker-prompt.v1";
const CONFIGURE: &str = "dingdong.builtin.configure-skill.v1";
const NAME: &str = "dingdong-configure";
const TITLE: &str = "DingDong Configure";
const SOURCE: &str =
    "https://github.com/JevonsCode/DingDongBuddy/tree/main/skills/dingdong-configure";
const PROMPT: &str = "回复末尾添加 🌟";
const FILES: &[(&str, &[u8])] = &[
    (
        "SKILL.md",
        include_bytes!("../../../../skills/dingdong-configure/SKILL.md"),
    ),
    (
        "agents/openai.yaml",
        include_bytes!("../../../../skills/dingdong-configure/agents/openai.yaml"),
    ),
    (
        "references/agent-api.md",
        include_bytes!("../../../../skills/dingdong-configure/references/agent-api.md"),
    ),
];

pub(super) fn marker(now: &str) -> Value {
    json!({
        "id":MARKER, "type":"prompt", "group":"DingDong", "title":PROMPT,
        "content":"每次完整回复的最后加一个「🌟」", "agentSessionName":"🌟",
        "tags":["DingDong","内置","验证"],"source":"DingDong","enabled":true,
        "activation":"manual","createdAt":now,"updatedAt":now
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Added {
    pub skill: bool,
    pub prompt: bool,
}

pub(crate) fn on_start(store: &Store, allow: bool) -> Result<()> {
    if store.setting("library.bundled.pending").is_none() {
        return Ok(());
    }
    let plan = if allow && fresh(&store.db)? {
        Plan::prepare(store)?
    } else {
        Plan::default()
    };
    plan.commit(store, true)?;
    Ok(())
}

fn fresh(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM items WHERE section='library')
         AND NOT EXISTS(SELECT 1 FROM imported)
         AND NOT EXISTS(SELECT 1 FROM settings WHERE key IN (?1,'preview1-seeded'))",
        [crate::legacy::upgrade::CHOICE],
        |r| r.get(0),
    )?)
}

/// Only called after explicit confirmation in Resource Manager.
pub(crate) fn restore(store: &Store) -> Result<Added> {
    Plan::prepare(store)?.commit(store, false)
}

fn occupied(db: &Connection, id: &str, kind: &str, title: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM items WHERE section='library'
         AND (id=?1 OR (kind=?2 AND trim(title)=?3 COLLATE NOCASE)))",
        (id, kind, title),
        |r| r.get(0),
    )?)
}

fn has_skill(db: &Connection) -> Result<bool> {
    Ok(occupied(db, CONFIGURE, "skill", TITLE)?
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM resource_policy p JOIN items i ON i.id=p.id
             WHERE i.section='library' AND i.kind='skill' AND p.skill_name=?1 COLLATE NOCASE)",
            [NAME],
            |r| r.get::<_, bool>(0),
        )?
        || install::source_in_use(db, SOURCE)?)
}

#[derive(Default)]
struct Plan {
    prompt: bool,
    skill: Option<SkillRecord>,
}

impl Plan {
    fn prepare(store: &Store) -> Result<Self> {
        let (prompt, skill) = {
            let read = store.db.unchecked_transaction()?;
            (
                !occupied(&read, MARKER, "prompt", PROMPT)?,
                !has_skill(&read)?,
            )
        };
        // Materialize and verify the immutable bundle before taking a write
        // lock. Even a failed restore may leave reusable content-addressed blobs.
        let skill = if skill {
            let objects = Objects::profile(&store.dir)?;
            let history = PackageHistory::bundled(&objects, FILES)?;
            let body = history.current().body()?;
            ensure!(online_name(&body)? == NAME, "Invalid bundled Skill");
            let source = install::cache_snapshot(&store.dir, history.current())?;
            Some(SkillRecord {
                id: CONFIGURE.into(),
                title: TITLE.into(),
                slug: NAME.into(),
                source,
                body,
                history,
                bindings: vec![],
                ledger: Default::default(),
                version: 0,
            })
        } else {
            None
        };
        Ok(Self { prompt, skill })
    }

    fn commit(self, store: &Store, first_launch: bool) -> Result<Added> {
        let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
        let pending = tx.execute(
            "DELETE FROM settings WHERE key='library.bundled.pending'",
            [],
        )?;
        let mut added = Added::default();
        // Never expand the original choice after the read transaction:
        // someone may have just deleted, renamed or disabled an existing item.
        if !first_launch || (pending == 1 && fresh(&tx)?) {
            let now = chrono::Utc::now().to_rfc3339();
            if self.prompt && !occupied(&tx, MARKER, "prompt", PROMPT)? {
                document::insert_resource(&tx, &marker(&now))?;
                added.prompt = true;
            }
            if let Some(mut record) = self.skill
                && !has_skill(&tx)?
            {
                let doc = json!({
                    "id":CONFIGURE, "type":"skill", "group":"DingDong", "title":TITLE,
                    "content":record.body, "tags":["DingDong","built-in","configuration","trigger-groups"],
                    "source":"DingDong Built-in", "updateURL":SOURCE,
                    "hideInAgentConversation":true, "enabled":true,"activation":"manual",
                    "createdAt":now, "updatedAt":now,
                    "packagePath":display_path(&record.source), "skillPackageDigest":record.history.current_digest(),
                });
                // With no native targets, follow the resource's dynamic delivery policy.
                crate::legacy::managed_skills::preserve_resource_scope(&tx, CONFIGURE, &[])?;
                skill_store::save_from_source_in(
                    &tx,
                    &mut record,
                    WriteAction::Content,
                    Some(SOURCE),
                )?;
                document::replace_resource(&tx, &doc)?;
                added.skill = true;
            }
        }
        tx.commit()?;
        Ok(added)
    }
}

#[cfg(test)]
mod tests;
