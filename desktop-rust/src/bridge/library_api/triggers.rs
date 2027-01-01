use super::{
    crud::{bad_request, error},
    document,
};
use crate::store::{
    Store,
    resources::{self, Rule},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};
const GROUPS: &str = "SELECT g.id,g.name,g.rules,coalesce(t.created,'1970-01-01T00:00:00Z'),coalesce(t.updated,'1970-01-01T00:00:00Z') FROM trigger_groups g LEFT JOIN trigger_group_times t USING(id)";
fn row(r: &rusqlite::Row<'_>) -> Result<Value> {
    let raw = r.get_ref(2)?.as_str()?;
    Ok(
        json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"rules":serde_json::from_str::<Value>(raw)?,"createdAt":r.get::<_,String>(3)?,"updatedAt":r.get::<_,String>(4)?}),
    )
}
fn get(db: &Connection, id: &str) -> Result<Option<Value>> {
    let mut q = db.prepare_cached(&format!("{GROUPS} WHERE g.id=?1"))?;
    let mut rows = q.query([id])?;
    rows.next()?.map(row).transpose()
}
pub(super) fn validate_ids(db: &Connection, value: &Value) -> Result<Vec<String>> {
    let values: Vec<String> = if value.is_null() {
        Vec::new()
    } else {
        serde_json::from_value(value.clone())?
    };
    let mut ids = Vec::new();
    let mut known = db.prepare_cached("SELECT 1 FROM trigger_groups WHERE id=?1")?;
    for v in values {
        let id = v.trim();
        if !id.is_empty() && !ids.iter().any(|x| x == id) {
            ensure!(known.exists([id])?, "Unknown trigger group IDs");
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}
pub(crate) fn strict_paths(db: &Connection, ids: &[String]) -> Result<Vec<String>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut paths = BTreeSet::new();
    for id in ids {
        let group = get(db, id)?.context("Unknown trigger group")?;
        let rules: Vec<Rule> = serde_json::from_value(group["rules"].clone())?;
        ensure!(
            !rules.is_empty(),
            "strict project Skill scope accepts only exact absolute projectPath rules"
        );
        for r in rules {
            let path = Path::new(&r.value);
            ensure!(
                r.field == "projectPath"
                    && r.operator == "equals"
                    && path.is_absolute()
                    && path.parent().is_some()
                    && path.is_dir(),
                "strict project Skill scope accepts only exact existing absolute projectPath rules"
            );
            paths.insert(super::knowledge::display_path(&path.canonicalize()?));
        }
    }
    Ok(paths.into_iter().collect())
}
fn rules(p: &Value, upsert: bool) -> Result<Vec<Rule>> {
    let rules = if upsert {
        let mut list = Vec::new();
        for key in ["projectPath", "repositoryUrl", "source"] {
            if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
                let v = v.as_str().context("invalid rule value")?.trim();
                if !v.is_empty() {
                    list.push(Rule {
                        field: key.into(),
                        operator: "equals".into(),
                        value: v.into(),
                    });
                }
            }
        }
        list
    } else {
        serde_json::from_value::<Vec<Rule>>(p["rules"].clone())?
    };
    ensure!(
        !rules.is_empty()
            && rules.iter().all(|r| matches!(
                r.field.as_str(),
                "projectPath" | "repositoryUrl" | "source"
            ) && matches!(r.operator.as_str(), "equals" | "contains")
                && !r.value.trim().is_empty()),
        "At least one complete rule is required"
    );
    Ok(rules
        .into_iter()
        .map(|mut r| {
            r.value = r.value.trim().into();
            r
        })
        .collect())
}
pub(super) fn insert_group(
    db: &Connection,
    name: &str,
    rules: &[Rule],
    stamp: &str,
) -> Result<String> {
    let id: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    db.execute(
        "INSERT INTO trigger_groups(id,name,rules) VALUES(?1,?2,?3)",
        params![id, name, serde_json::to_string(rules)?],
    )?;
    db.execute(
        "INSERT INTO trigger_group_times(id,created,updated) VALUES(?1,?2,?2)",
        params![id, stamp],
    )?;
    Ok(id)
}
fn touch(db: &Connection, id: &str, created: &str, stamp: &str) -> Result<()> {
    db.execute("INSERT INTO trigger_group_times(id,created,updated) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET updated=excluded.updated",params![id,created,stamp])?;
    Ok(())
}
fn propagate(db: &Connection, id: &str, deleted: bool, stamp: &str) -> Result<Vec<String>> {
    let affected = db
        .prepare_cached(
            "SELECT id FROM resource_scope_labels WHERE dimension='group' AND value=?1 ORDER BY id",
        )?
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for key in &affected {
        let Some(mut d) = document::get(db, key)? else {
            continue;
        };
        let mut ids: Vec<String> = serde_json::from_value(d["triggerGroupIds"].clone())?;
        if deleted {
            ids.retain(|s| s != id);
            if ids.is_empty() {
                d["enabled"] = json!(false);
            }
            d["triggerGroupIds"] = json!(ids);
        }
        if d["type"] == "skill" && d["strictProjectSkill"] == true {
            match strict_paths(db, &ids) {
                Ok(paths) => d["skillProjectPaths"] = json!(paths),
                Err(_) if deleted => {
                    d["skillProjectPaths"] = json!([]);
                    d["enabled"] = json!(false);
                }
                Err(e) => return Err(e),
            }
        } else if !deleted {
            resources::project(db, key)?;
            continue;
        }
        d["updatedAt"] = json!(stamp);
        document::replace_resource(db, &d)?;
    }
    Ok(affected)
}
pub(super) fn route(
    s: &Store,
    verb: &str,
    id: Option<&str>,
    upsert: bool,
    input: &Value,
) -> Result<(u16, Value)> {
    route_checked(s, verb, id, upsert, input, None, false)
}
pub(crate) fn editor_groups(
    store: &Store,
    verb: &str,
    id: Option<&str>,
    input: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    let (code, result) = route_checked(store, verb, id, false, input, expected, true)?;
    ensure!(
        code < 300,
        "{}",
        result["message"].as_str().unwrap_or("触发分组操作失败")
    );
    Ok(result)
}
fn route_checked(
    s: &Store,
    verb: &str,
    id: Option<&str>,
    upsert: bool,
    input: &Value,
    expected: Option<&str>,
    editor: bool,
) -> Result<(u16, Value)> {
    if verb == "GET" {
        let mut q = s.db.prepare_cached(&format!("{GROUPS} ORDER BY g.rowid"))?;
        let mut rows = q.query([])?;
        let mut list = Vec::new();
        while let Some(r) = rows.next()? {
            list.push(row(r)?);
        }
        return Ok((200, json!({"status":"ok","groups":list})));
    }
    let tx = Transaction::new_unchecked(&s.db, TransactionBehavior::Immediate)?;
    let stamp = chrono::Utc::now().to_rfc3339();
    let mut id = id.map(str::to_owned);
    if upsert {
        let name = input["name"].as_str().unwrap_or("").trim();
        let ids = tx
            .prepare_cached(
                "SELECT id FROM trigger_groups WHERE case_fold(name)=?1 ORDER BY id LIMIT 2",
            )?
            .query_map([name.to_lowercase()], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if ids.len() > 1 {
            return error(409, "Multiple trigger groups use this name");
        }
        id = ids.into_iter().next();
    }
    let old = if let Some(id) = id.as_deref() {
        let Some(d) = get(&tx, id)? else {
            return error(404, "Trigger group not found");
        };
        Some(d)
    } else {
        None
    };
    if let Some(expected) = expected
        && !old.as_ref().is_some_and(|d| d["updatedAt"] == expected)
    {
        return error(409, "该分组已被更改，请重新选择后再编辑");
    }
    if verb == "DELETE" {
        let id = id.context("Missing group id")?;
        tx.execute("DELETE FROM trigger_groups WHERE id=?1", [&id])?;
        let affected = propagate(&tx, &id, true, &stamp)?;
        let count = affected.len();
        tx.commit()?;
        return finish(
            s,
            &affected,
            editor,
            200,
            json!({"status":"deleted","id":id,"detachedResourceCount":count}),
        );
    }
    let name = input
        .get("name")
        .or_else(|| old.as_ref().map(|d| &d["name"]))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if name.is_empty() {
        return bad_request("name is required");
    }
    let rules = if !upsert
        && !input["rules"].is_array()
        && input.get("rules").is_none()
        && let Some(old) = &old
    {
        serde_json::from_value(old["rules"].clone())?
    } else {
        match rules(input, upsert) {
            Ok(r) => r,
            Err(_) => return bad_request("At least one complete rule is required"),
        }
    };
    let created = old.is_none();
    let mut affected = Vec::new();
    let id = if let Some(old) = &old {
        let id = old["id"].as_str().context("Missing group id")?;
        tx.execute(
            "UPDATE trigger_groups SET name=?2,rules=?3 WHERE id=?1",
            params![id, name, serde_json::to_string(&rules)?],
        )?;
        touch(&tx, id, old["createdAt"].as_str().unwrap_or(&stamp), &stamp)?;
        affected = match propagate(&tx, id, false, &stamp) {
            Ok(ids) => ids,
            Err(e) => return bad_request(&e.to_string()),
        };
        id.to_owned()
    } else {
        insert_group(&tx, name, &rules, &stamp)?
    };
    // Check the final set of scopes before committing any rule or touching
    // a previously installed directory. Only materialize native Skills.
    if !affected.is_empty() {
        let mut q=tx.prepare_cached(
            "SELECT p.id FROM json_each(?1) a JOIN resource_policy p ON p.id=a.value
             WHERE EXISTS(SELECT 1 FROM json_each(p.policy,'$.modes') m WHERE m.value='nativeProject')")?;
        for row in q.query_map([serde_json::to_string(&affected)?], |r| {
            r.get::<_, String>(0)
        })? {
            if let Some(doc) = document::get(&tx, &row?)?
                && super::native_delivery::occupied(s, &doc)?
            {
                if editor {
                    return error(409, super::native_delivery::COLLISION);
                }
                return Ok(super::native_delivery::collision());
            }
        }
    }
    let group = get(&tx, &id)?.context("Missing group")?;
    tx.commit()?;
    finish(
        s,
        &affected,
        editor,
        if created { 201 } else { 200 },
        json!({"status":if created{"created"}else{"updated"},"group":group}),
    )
}
fn finish(
    store: &Store,
    affected: &[String],
    editor: bool,
    code: u16,
    mut result: Value,
) -> Result<(u16, Value)> {
    if let Err(e) = super::native_delivery::sync_affected(store, affected) {
        if !editor {
            return Err(e);
        }
        result["deliveryWarning"] = json!(format!("触发分组已保存，原生 Skill 投递需重试：{e}"));
    }
    Ok((code, result))
}
pub(super) fn bind(s: &Store, id: &str, p: &Value) -> Result<(u16, Value)> {
    let tx = Transaction::new_unchecked(&s.db, TransactionBehavior::Immediate)?;
    let Some(mut d) = document::get(&tx, id)? else {
        return error(404, "Resource not found");
    };
    let ids = validate_ids(&tx, &p["triggerGroupIds"])?;
    let is_skill = d["type"] == "skill";
    let strict = match p.get("strictProjectSkill").filter(|v| !v.is_null()) {
        Some(v) => v.as_bool().context("Invalid strictProjectSkill")?,
        None => is_skill,
    };
    d["triggerGroupIds"] = json!(ids);
    d["strictProjectSkill"] = json!(is_skill && strict);
    if is_skill {
        d["skillProjectPaths"] = json!(if strict {
            strict_paths(&tx, &ids)?
        } else {
            vec![]
        });
        d["enabled"] = json!(!ids.is_empty());
        if !ids.is_empty() {
            d["activation"] = json!("always");
        }
    }
    d["updatedAt"] = json!(chrono::Utc::now().to_rfc3339());
    if super::native_delivery::occupied(s, &d)? {
        return Ok(super::native_delivery::collision());
    }
    document::replace_resource(&tx, &d)?;
    tx.commit()?;
    if is_skill {
        super::native_delivery::sync(s, &d)?;
    }
    Ok((
        200,
        json!({"status":"updated","item":document::with_usage(&s.db,&d,true)?}),
    ))
}
