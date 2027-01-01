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
    let (w, mut binds) = query(filter);
    // Count matches and marked matches in the same snapshot, without running
    // the text search a second time. Preserve the cheap unmarked count.
    let selected = if marked.is_empty() {
        "0"
    } else {
        // The SELECT placeholder precedes all of the WHERE parameters.
        binds.insert(0, serde_json::to_string(marked)?.into());
        "count(*) FILTER (WHERE c.id IN (SELECT value FROM json_each(?)))"
    };
    let sql = format!("SELECT count(*), {selected} FROM list_cards c WHERE {w}");
    let (total, selected): (i64, i64) =
        db.query_row(&sql, rusqlite::params_from_iter(binds), |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    Ok((total.try_into()?, selected.try_into()?))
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
use anyhow::{Result, anyhow};
use rusqlite::{Connection, TransactionBehavior};

pub(super) fn remove_selected(
    store: &crate::store::Store,
    review: &super::Removal,
) -> Result<usize> {
    let ids = review.managed_ids().map(String::as_str).collect::<Vec<_>>();
    crate::bridge::library_api::remove_reviewed(
        store,
        review.includes_skills(),
        &ids,
        || review.verify(store),
        || delete_checked(&store.db, &review.ids, Some(review)),
    )?
    .ok_or_else(|| anyhow!("{}", crate::bridge::library_api::RETAINED))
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
        "DELETE FROM items WHERE section='library' AND id=?1 AND kind IN ('prompt','skill','mcp','knowledge')",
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
