#[cfg(test)]
use super::Item;
use super::{Store, refresh_search};
use crate::templates::{Template, Variable};
use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

pub struct PromptState {
    pub template: Template,
    pub activation: String,
    pub revision: u64,
}

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute(
        "CREATE TABLE IF NOT EXISTS prompt_versions(
            section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),
            id TEXT NOT NULL,
            number INTEGER NOT NULL CHECK(number>0),
            body TEXT NOT NULL,
            manual INTEGER NOT NULL,
            variables TEXT NOT NULL,
            PRIMARY KEY(id,number),
            FOREIGN KEY(section,id) REFERENCES items(section,id) ON DELETE CASCADE
        )",
        (),
    )?;
    Ok(())
}

fn vars_json(vars: &[Variable]) -> String {
    json!(
        vars.iter()
            .map(|v| {
                json!({
                    "name": v.name,
                    "required": v.required,
                    "defaultValue": v.default_value
                })
            })
            .collect::<Vec<Value>>()
    )
    .to_string()
}

fn read_vars(value: &Value) -> Result<Vec<Variable>> {
    if value.is_null() {
        return Ok(Vec::new());
    }

    let array = value.as_array().context("变量定义无效")?;
    let mut vars = Vec::new();

    for entry in array {
        let name = entry["name"].as_str().context("变量名称无效")?;

        let required = match entry.get("required") {
            None => true,
            Some(v) => v.as_bool().context("变量的必填标记无效")?,
        };

        let default_value = match entry.get("defaultValue") {
            None => None,
            Some(v) if v.is_null() => None,
            Some(v) => Some(v.as_str().context("默认值不是文本")?.to_owned()),
        };

        vars.push(Variable {
            name: name.to_owned(),
            required,
            default_value,
        });
    }

    Ok(vars)
}
pub(crate) fn read_state(db: &Connection, id: &str) -> Result<Option<PromptState>> {
    let row = db.query_row(
        "SELECT i.body,i.pinned,COALESCE(json_remove(m.document,'$.content'),'{}'),COALESCE((SELECT MAX(number) FROM prompt_versions WHERE id=i.id),0)
         FROM items i LEFT JOIN item_meta m USING(section,id)
         WHERE i.section='library' AND i.kind='prompt' AND i.id=?1",
        params![id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        },
    ).optional()?;

    let (body, pinned, doc_str, revision) = match row {
        Some(r) => r,
        None => return Ok(None),
    };

    let doc: Value = serde_json::from_str(&doc_str).context("failed to parse document")?;

    let activation = if doc.get("activation").and_then(|v| v.as_str()).is_some() {
        doc.get("activation")
            .and_then(|v| v.as_str())
            .unwrap()
            .to_string()
    } else {
        if pinned {
            "always".to_string()
        } else {
            "taskMatch".to_string()
        }
    };

    let template = Template {
        body,
        manual: doc
            .get("promptTemplateEnabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        variables: read_vars(&doc["promptVariables"])?,
    };

    Ok(Some(PromptState {
        template,
        activation,
        revision: u64::try_from(revision)?,
    }))
}

impl Store {
    pub(crate) fn is_manual_template(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT template FROM resource_policy WHERE id=?")?
            .query_row([id], |r| r.get(0))
            .optional()?
            .unwrap_or(false))
    }
    pub fn prompt_state(&self, id: &str) -> Result<Option<PromptState>> {
        read_state(&self.db, id)
    }
}

fn append(tx: &Connection, id: &str, number: u64, t: &Template) -> Result<()> {
    tx.execute(
        "INSERT INTO prompt_versions (id, number, body, manual, variables) VALUES (?, ?, ?, ?, ?)",
        params![
            id,
            i64::try_from(number)?,
            t.body,
            t.manual,
            vars_json(&t.variables)
        ],
    )?;
    Ok(())
}

pub(crate) fn record_versions(
    db: &Connection,
    id: &str,
    old: Option<&PromptState>,
    t: &Template,
) -> Result<()> {
    let Some(s) = old else {
        return append(db, id, 1, t);
    };
    // Legacy prompts use a virtual first version until their definition changes.
    // A scope-only update must not invalidate an open editor's revision.
    if s.template.same_definition(t) {
        return Ok(());
    }
    if s.revision == 0 {
        append(db, id, 1, &s.template)?;
    }
    let next = s
        .revision
        .max(1)
        .checked_add(1)
        .context("版本编号已达上限")?;
    append(db, id, next, t)
}
fn one_version(db: &Connection, id: &str, number: u64) -> Result<Template> {
    let row = db
        .prepare_cached(
            "SELECT body,manual,variables FROM prompt_versions WHERE id=? AND number=?",
        )?
        .query_row(params![id, i64::try_from(number)?], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .optional()?;
    if let Some((body, manual, raw)) = row {
        return Ok(Template {
            body,
            manual,
            variables: read_vars(&serde_json::from_str(&raw)?)?,
        });
    }
    if number == 1
        && let Some(s) = read_state(db, id)?
        && s.revision == 0
    {
        return Ok(s.template);
    }
    Err(anyhow!("找不到所选历史版本"))
}

fn update_document(
    tx: &Transaction<'_>,
    id: &str,
    t: &Template,
    title: Option<&str>,
    activation: Option<&str>,
) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO item_meta (section, id, document) VALUES ('library', ?, '{}')",
        params![id],
    )?;

    let existing: Option<String> = tx
        .query_row(
            "SELECT document FROM item_meta WHERE section = 'library' AND id = ?",
            params![id],
            |row| row.get(0),
        )
        .optional()?;

    let mut doc: Value = match existing {
        Some(s) => serde_json::from_str(&s)?,
        None => json!({}),
    };

    if !doc.is_object() {
        return Err(anyhow!("document for {} is not an object", id));
    }

    let obj = doc.as_object_mut().unwrap();
    obj.insert("id".to_string(), json!(id));
    obj.insert("type".to_string(), json!("prompt"));
    obj.insert("content".to_string(), json!(t.body));
    obj.insert("promptTemplateEnabled".to_string(), json!(t.manual));
    obj.insert(
        "promptVariables".to_string(),
        serde_json::from_str::<Value>(&vars_json(&t.variables))?,
    );

    if let Some(t) = title {
        obj.insert("title".to_string(), json!(t));
    }
    if let Some(a) = activation {
        obj.insert("activation".to_string(), json!(a));
    }

    tx.execute(
        "UPDATE item_meta SET document = ? WHERE section = 'library' AND id = ?",
        params![serde_json::to_string(&doc)?, id],
    )?;

    Ok(())
}

impl Store {
    pub fn prompt_version(&self, id: &str, number: u64) -> Result<Template> {
        one_version(&self.db, id, number)
    }

    #[cfg(test)]
    pub fn save_prompt(
        &self,
        item: &Item,
        t: &Template,
        activation: &str,
        expected: Option<u64>,
    ) -> Result<()> {
        ensure!(
            !item.id.is_empty() && !item.title.is_empty() && !item.body.is_empty(),
            "empty id/title/body"
        );
        ensure!(item.kind == "prompt", "kind must be prompt");
        ensure!(item.body == t.body, "item body mismatch");
        ensure!(
            activation == "always" || activation == "taskMatch" || activation == "manual",
            "illegal activation"
        );

        let tx = Transaction::new_unchecked(&self.db, rusqlite::TransactionBehavior::Immediate)?;

        let old = read_state(&tx, &item.id)?;
        ensure!(
            !t.manual
                || activation == "manual"
                || old
                    .as_ref()
                    .is_some_and(|s| s.template.manual && s.activation == activation),
            "仅手动激活的模板可保存"
        );
        ensure!(
            old.as_ref().map(|s| s.revision) == expected,
            "检测到版本冲突，请重新打开"
        );

        let now = chrono::Local::now().timestamp_millis();

        tx.execute(
            "INSERT INTO items (section, id, kind, title, body, groups, source, updated, pinned, enabled, copies)
             VALUES ('library', ?, 'prompt', ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(section, id) DO UPDATE SET kind=excluded.kind, title=excluded.title, body=excluded.body, groups=excluded.groups, updated=excluded.updated",
            params![item.id, item.title, item.body, serde_json::to_string(&item.groups)?, item.source, now, item.pinned, item.enabled, item.copies],
        )?;

        let id = item.id.as_str();
        record_versions(&tx, id, old.as_ref(), t)?;
        update_document(&tx, &item.id, t, Some(&item.title), Some(activation))?;
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn restore_prompt(&self, id: &str, number: u64, expected: u64) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.db, rusqlite::TransactionBehavior::Immediate)?;

        let current = read_state(&tx, id)?;
        ensure!(current.is_some(), "prompt not found");
        ensure!(
            current.as_ref().map(|s| s.revision) == Some(expected),
            "检测到版本冲突，请重新打开"
        );

        let current = current.context("提示词不存在")?;
        let selected = one_version(&tx, id, number)?;
        let new_rev = current
            .revision
            .max(1)
            .checked_add(1)
            .context("版本编号已达上限")?;
        if current.revision == 0 {
            append(&tx, id, 1, &current.template)?;
        }
        append(&tx, id, new_rev, &selected)?;
        let now = chrono::Local::now().timestamp_millis();
        tx.execute(
            "UPDATE items SET body=?, updated=? WHERE section='library' AND id=?",
            params![selected.body, now, id],
        )?;

        update_document(&tx, id, &selected, None, None)?;
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Section;

    fn item(id: &str, body: &str) -> Item {
        Item {
            section: Section::Library,
            id: id.to_string(),
            kind: "prompt".to_string(),
            title: "Title".to_string(),
            body: body.to_string(),
            groups: vec!["group".to_string()],
            source: "test".to_string(),
            updated: 0,
            pinned: false,
            enabled: true,
            copies: 0,
        }
    }

    fn template(body: &str, manual: bool, vars: Vec<Variable>) -> Template {
        Template {
            body: body.to_string(),
            manual,
            variables: vars,
        }
    }

    fn var(name: &str, default: &str, required: bool) -> Variable {
        Variable {
            name: name.to_string(),
            default_value: Some(default.to_string()),
            required,
        }
    }

    #[test]
    fn test_legacy_prompt_preserved_across_revisions() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let id = "legacy1";

        // Persist plain prompt
        let it = item(id, "给 {{读者}}");
        store.put(Section::Library, &it).unwrap();

        // Insert legacy JSON metadata
        let legacy_json = r#"{"activation":"manual","triggerGroupIds":["project-A"],"scope":{"path":"X"},"agentTargets":["Codex"],"unknown":true}"#;
        store
            .db
            .execute(
                "INSERT INTO item_meta (section, id, document) VALUES (?1, ?2, ?3)",
                rusqlite::params!["library", id, legacy_json],
            )
            .unwrap();

        // Initial read
        let state = store.prompt_state(id).unwrap().unwrap();
        assert!(!state.template.manual);
        assert_eq!(state.template.body, "给 {{读者}}");
        assert_eq!(state.activation, "manual");
        assert_eq!(state.revision, 0);

        // Edit to manual with named default
        let mut tpl = state.template.clone();
        tpl.manual = true;
        tpl.variables.push(var("读者", "默认读者", false));
        store.save_prompt(&it, &tpl, "manual", Some(0)).unwrap();

        // Durable versions [1 plain, 2 manual]
        assert_eq!(store.prompt_state(id).unwrap().unwrap().revision, 2);
        assert_eq!(store.prompt_version(id, 1).unwrap().body, "给 {{读者}}");
        let second = store.prompt_version(id, 2).unwrap();
        assert!(second.manual);
        assert_eq!(second.variables.len(), 1);

        // Metadata-only activation change to "always" via SQL json_set, preserve scopes
        store.db
            .execute(
                "UPDATE item_meta SET document = json_set(document, '$.activation', ?2) WHERE section = ?1 AND id = ?3",
                rusqlite::params!["library", "always", id],
            )
            .unwrap();

        // Verify scopes preserved
        let state2 = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(state2.activation, "always");
        assert_eq!(state2.revision, 2);

        // Drop and reopen store
        drop(store);
        let store = Store::open(dir.path(), false).unwrap();

        // Restore version 1 with expected revision 2 -> new v3 plain, activation remains always
        store.restore_prompt(id, 1, 2).unwrap();
        let state3 = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(state3.revision, 3);
        assert_eq!(state3.template.body, "给 {{读者}}");
        assert_eq!(state3.activation, "always");

        // JSON preserved keys incl triggerGroupIds/scope/agentTargets
        let doc: String = store
            .db
            .query_row(
                "SELECT document FROM item_meta WHERE section = ?1 AND id = ?2",
                rusqlite::params!["library", id],
                |row| row.get(0),
            )
            .unwrap();
        let saved: Value = serde_json::from_str(&doc).unwrap();
        assert_eq!(saved["triggerGroupIds"], json!(["project-A"]));
        assert_eq!(saved["scope"], json!({"path": "X"}));
        assert_eq!(saved["agentTargets"], json!(["Codex"]));
        assert_eq!(saved["unknown"], json!(true));
        assert_eq!(saved["activation"], json!("always"));
        // Redo restore v2 -> v4 manual but activation still always preserved
        store.restore_prompt(id, 2, 3).unwrap();
        let state4 = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(state4.revision, 4);
        assert!(state4.template.manual);
        assert_eq!(state4.activation, "always");
        assert!(state4.template.automatic_body().is_none());

        // Missing restore returns error
        assert!(store.restore_prompt(id, 99, 4).is_err());

        // Stale restore returns error and no changes
        let before = store.prompt_state(id).unwrap().unwrap();
        assert!(store.restore_prompt(id, 1, 1).is_err());
        let after = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(after.revision, before.revision);
    }

    #[test]
    fn test_create_new_plain_and_cascade_delete() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let id = "new1";

        // First save taskMatch expected None -> v1
        let it = item(id, "taskMatch");
        let tpl = template("taskMatch", false, vec![]);
        store.save_prompt(&it, &tpl, "taskMatch", None).unwrap();
        let state1 = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(state1.revision, 1);

        // Title/group-only save expected Some(1) -> no content version
        let it2 = Item {
            title: "NewTitle".to_string(),
            groups: vec!["group2".to_string()],
            ..it.clone()
        };
        store.save_prompt(&it2, &tpl, "taskMatch", Some(1)).unwrap();
        let state2 = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(state2.revision, 1); // no content version increment

        // Change body and metadata -> v2
        let it3 = Item {
            body: "ChangedBody".to_string(),
            ..it2.clone()
        };
        let tpl2 = template("ChangedBody", false, vec![]);
        store
            .save_prompt(&it3, &tpl2, "taskMatch", Some(1))
            .unwrap();
        let state3 = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(state3.revision, 2);

        // Stale save based on expected1 rejected with original active v2
        let stale_it = Item {
            title: "StaleTitle".to_string(),
            body: "StaleBody".into(),
            ..it3.clone()
        };
        let stale_tpl = template("StaleBody", false, vec![]);
        assert!(
            store
                .save_prompt(&stale_it, &stale_tpl, "taskMatch", Some(1))
                .is_err()
        );

        // Verify original active v2 preserved
        let active = store.prompt_state(id).unwrap().unwrap();
        assert_eq!(active.revision, 2);
        assert_eq!(active.template.body, "ChangedBody");
        assert_eq!(
            store
                .db
                .query_row(
                    "SELECT title FROM items WHERE section='library' AND id=?1",
                    [id],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "NewTitle"
        );

        // Foreign key delete both items/meta cascades snapshots
        store
            .db
            .execute(
                "DELETE FROM items WHERE section = ?1 AND id = ?2",
                rusqlite::params!["library", id],
            )
            .unwrap();
        store
            .db
            .execute(
                "DELETE FROM item_meta WHERE section = ?1 AND id = ?2",
                rusqlite::params!["library", id],
            )
            .unwrap();

        let count: i64 = store
            .db
            .query_row(
                "SELECT COUNT(*) FROM prompt_versions WHERE section = ?1 AND id = ?2",
                rusqlite::params!["library", id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }
}
