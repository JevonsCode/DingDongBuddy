fn query(filter: &crate::store::Filters) -> (String, Vec<rusqlite::types::Value>) {
    let mut sql = String::from("c.section='library' AND c.kind IN ('prompt','skill','mcp')");
    let mut binds = Vec::<rusqlite::types::Value>::new();
    if filter.category == ":configurable-pinned" {
        sql.push_str(" AND c.pin_key=-1");
    } else if matches!(filter.category.as_str(), "prompt" | "skill" | "mcp") {
        sql.push_str(" AND c.kind=?");
        binds.push(filter.category.clone().into());
    }
    filter.append_text(&mut sql, &mut binds, "i.section='library'");
    for (dim, value, column) in [
        ("project", &filter.project, "project"),
        ("agent", &filter.agent, "client"),
    ] {
        if !value.is_empty() {
            sql.push_str(&format!(" AND (c.id IN (SELECT id FROM resource_scope_labels WHERE dimension=? AND value=?) OR c.id IN (SELECT resource_id FROM resource_evidence WHERE {column}=?))"));
            binds.push(dim.to_owned().into());
            binds.push(value.clone().into());
            binds.push(value.clone().into());
        }
    }
    filter.append_issues(&mut sql, &mut binds);

    (sql, binds)
}
pub(super) fn matched_summary(
    db: &rusqlite::Connection,
    filter: &crate::store::Filters,
    marked: &[String],
) -> anyhow::Result<(usize, usize)> {
    let (w, b) = query(filter);
    let tx = db.unchecked_transaction()?;
    let total: i64 = tx.query_row(
        &format!("SELECT count(*) FROM list_cards c WHERE {w}"),
        rusqlite::params_from_iter(b.iter()),
        |r| r.get(0),
    )?;
    let marked_count = if marked.is_empty() {
        0
    } else {
        let json = serde_json::to_string(marked)?;
        let marked_sql = format!(
            "SELECT count(*) FROM list_cards c WHERE {w} AND c.id IN (SELECT value FROM json_each(?))"
        );
        let mut args = b;
        args.push(json.into());
        tx.query_row(&marked_sql, rusqlite::params_from_iter(args), |r| {
            r.get::<_, i64>(0)
        })?
    };

    tx.commit()?;
    Ok((usize::try_from(total)?, usize::try_from(marked_count)?))
}

pub(super) fn visible_ids(
    db: &rusqlite::Connection,
    filter: &crate::store::Filters,
) -> anyhow::Result<Vec<String>> {
    let (w, b) = query(filter);
    let sql = format!(
        "SELECT c.id FROM list_cards c WHERE {w} ORDER BY c.sort_key, c.pin_key, c.time_key, c.id"
    );
    let mut stmt = db.prepare(&sql)?;
    let ids = stmt
        .query_map(rusqlite::params_from_iter(b), |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}
pub(super) fn get_facts(
    db: &rusqlite::Connection,
    id: &str,
    kind: &str,
) -> anyhow::Result<(String, String)> {
    let (activation,scoped,offered,loaded,invoked):(String,bool,i64,i64,i64)=db.prepare_cached(
        "SELECT p.activation,
            EXISTS(SELECT 1 FROM resource_scope_labels s WHERE s.id=p.id AND s.dimension='project')
                OR coalesce(json_array_length(p.policy,'$.groups'),0)>0,
            coalesce((SELECT sum(count) FROM resource_evidence e WHERE e.resource_id=p.id AND e.event='offered' AND e.ok),0)
              + coalesce(json_extract(m.document,CASE WHEN ?2='prompt' THEN '$.usageCount' ELSE '$.candidateCount' END),0),
            coalesce((SELECT sum(count) FROM resource_evidence e WHERE e.resource_id=p.id AND e.event='loaded' AND e.ok),0)
              + coalesce(json_extract(m.document,'$.usageCount'),0),
            coalesce((SELECT sum(count) FROM resource_evidence e WHERE e.resource_id=p.id AND e.event='invoked' AND e.ok),0)
              + coalesce(json_extract(m.document,'$.invocationCount'),0)
         FROM resource_policy p LEFT JOIN item_meta m ON m.section='library' AND m.id=p.id WHERE p.id=?1")?
        .query_row((id,kind), |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
    let scope = crate::locale::ui(if scoped && kind == "skill" {
        "触发组"
    } else {
        match activation.as_str() {
            "always" => "始终",
            "manual" => "手动",
            _ => "按任务",
        }
    })
    .to_owned();
    let template = match kind {
        "prompt" => "激活 {offered}",
        "skill" => "候选 {offered} · 加载 {loaded}",
        "mcp" => "候选 {offered} · 调用 {invoked}",
        _ => "候选 {offered} · 加载 {loaded} · 调用 {invoked}",
    };
    let usage = crate::locale::message(
        template,
        &[
            ("offered", &offered.to_string()),
            ("loaded", &loaded.to_string()),
            ("invoked", &invoked.to_string()),
        ],
    );

    Ok((scope, usage))
}
use anyhow::{Result, anyhow};
use rusqlite::{Connection, TransactionBehavior};

pub(super) fn remove_selected(
    store: &crate::store::Store,
    review: &super::Removal,
) -> Result<usize> {
    review.verify(store)?;
    let remove = (|| {
        for id in review.managed_ids() {
            let mut doc = crate::bridge::library_api::document::get(&store.db, id)?
                .ok_or_else(|| anyhow!("所选 Skill 已被移除"))?;
            doc["enabled"] = serde_json::Value::Bool(false);
            crate::bridge::library_api::sync_editor_delivery(store, &doc)?;
        }
        delete_checked(&store.db, &review.ids, Some(review))
    })();
    if remove.is_err() {
        for id in review.managed_ids() {
            if let Some(doc) = crate::bridge::library_api::document::get(&store.db, id)? {
                crate::bridge::library_api::sync_editor_delivery(store, &doc)?;
            }
        }
    }
    remove
}
#[cfg(test)]
pub(super) fn delete_marked(db: &Connection, ids: &[String]) -> Result<usize> {
    delete_checked(db, ids, None)
}
fn delete_checked(
    db: &Connection,
    ids: &[String],
    review: Option<&super::Removal>,
) -> Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }

    let tx = rusqlite::Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    if let Some(review) = review {
        review.verify_items(&tx)?;
    }
    let mut stmt = tx.prepare_cached(
        "DELETE FROM items WHERE section='library' AND id=?1 AND kind IN ('prompt','skill','mcp')",
    )?;

    let mut total = 0usize;
    for id in ids {
        let n = stmt.execute([id])?;
        if n == 0 {
            return Err(anyhow!("所选资源已发生变化，请重新选择"));
        }
        total += n;
    }

    drop(stmt);
    tx.commit()?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delete_marked_missing_id_rolls_back_then_succeeds() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE items(id TEXT,section TEXT,kind TEXT,PRIMARY KEY(section,id));",
        )?;
        // Insert 2 rows in library section (prompt, skill) and 1 row in other section.
        db.execute(
            "INSERT INTO items (id, section, kind) VALUES (?1, 'library', 'prompt')",
            ["id1"],
        )
        .unwrap();
        db.execute(
            "INSERT INTO items (id, section, kind) VALUES (?1, 'library', 'skill')",
            ["id2"],
        )
        .unwrap();
        db.execute(
            "INSERT INTO items (id, section, kind) VALUES (?1, 'other', 'prompt')",
            ["id3"],
        )
        .unwrap();

        // Try to delete ids including a missing one -> should fail and roll back.
        let ids_missing = vec!["id1".to_string(), "id4".to_string()];
        let result = delete_marked(&db, &ids_missing);
        assert!(result.is_err());

        // Verify rows are still intact (rollback happened).
        let count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM items WHERE section='library'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 2);

        // Now success with valid ids.
        let ids_ok = vec!["id1".to_string(), "id2".to_string()];
        let n = delete_marked(&db, &ids_ok).unwrap();
        assert_eq!(n, 2);

        // Verify library rows are gone.
        let count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM items WHERE section='library'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);

        // Other section row remains.
        let count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM items WHERE section='other'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);

        Ok(())
    }
}
