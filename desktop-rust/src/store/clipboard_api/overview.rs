use super::{base, stamp};
use rusqlite::params;
fn buckets(
    db: &rusqlite::Connection,
    base: &str,
    section: &str,
    kind: &str,
    limit: i64,
) -> anyhow::Result<Vec<serde_json::Value>> {
    let sql = match kind {
        "group" => format!(
            "{base} SELECT trim(l.label) name, COUNT(*) FROM base b JOIN list_labels l ON l.rid = b.rid WHERE l.category = 'group' AND trim(l.label) != '' GROUP BY name ORDER BY COUNT(*) DESC, case_fold(name), name LIMIT ?2"
        ),
        "tag" => format!(
            "{base} SELECT trim(l.label) name, COUNT(*) FROM base b JOIN clip_api_tags l ON l.rid = b.rid WHERE trim(l.label) != '' AND l.label != 'clipboard' GROUP BY name ORDER BY COUNT(*) DESC, case_fold(name), name LIMIT ?2"
        ),
        _ => anyhow::bail!("unsupported kind: {kind}"),
    };

    let mut stmt = db.prepare(&sql)?;
    let rows = stmt.query_map(params![section, limit], |row| {
        let name: String = row.get(0)?;
        let count: i64 = row.get(1)?;
        Ok(serde_json::json!({"name": name, "count": count}))
    })?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}
fn overview_data(db: &rusqlite::Connection, section: &str) -> anyhow::Result<serde_json::Value> {
    let base = base(section);

    let mut stmt = db.prepare(&format!(
        "{} SELECT count(*), coalesce(sum(c.pinned), 0) FROM base b JOIN list_cards c USING(rid)",
        base
    ))?;
    let (total, pinned): (i64, i64) =
        stmt.query_row([section], |row| Ok((row.get(0)?, row.get(1)?)))?;

    let labels = [
        "url",
        "command",
        "code",
        "json",
        "path",
        "email",
        "sensitive",
        "text",
    ];
    let mut classification_counts = serde_json::Map::new();
    for label in &labels {
        classification_counts.insert(label.to_string(), serde_json::Value::Number(0.into()));
    }
    let placeholders = labels.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "{} SELECT label, count(*) FROM base b JOIN clip_api_tags t USING(rid) WHERE label IN ({}) GROUP BY label",
        base, placeholders
    );
    let mut stmt = db.prepare(&sql)?;
    let rows = stmt.query_map(
        rusqlite::params_from_iter(std::iter::once(section).chain(labels)),
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    )?;
    for row in rows {
        let (label, count) = row?;
        classification_counts.insert(label, serde_json::Value::Number(count.into()));
    }

    let groups = buckets(db, &base, section, "group", 8)?;
    let top_tags = buckets(db, &base, section, "tag", 12)?;

    let agent_hints: Vec<String> = vec![
        "Use classification counts before deciding whether clipboard context is needed."
            .to_string(),
        "Use /clipboard/history with explicit flags for bounded content.".to_string(),
        "Sensitive clipboard content still requires includeSensitiveClipboard=true.".to_string(),
    ];

    let privacy = serde_json::json!({
        "contentIncluded": false,
        "sensitiveContentIncluded": false,
        "note": "Overview returns counts only; use /clipboard/history with explicit flags for clipboard content."
    });

    Ok(serde_json::json!({
        "total": total,
        "pinned": pinned,
        "classificationCounts": classification_counts,
        "groups": groups,
        "topTags": top_tags,
        "privacy": privacy,
        "agentHints": agent_hints
    }))
}
pub(crate) fn summary(
    store: &crate::store::Store,
    groups: bool,
) -> anyhow::Result<(u16, serde_json::Value)> {
    let tx = store.db.unchecked_transaction()?;
    if !crate::clipboard_mode::Modules::read(&tx)?.clipboard {
        return Ok(super::workflows::disabled());
    }
    let section = if groups { "archive" } else { "clip" };

    let overview = overview_data(&tx, section)?;

    if !groups {
        return Ok((
            200,
            serde_json::json!({
                "status": "ok",
                "service": "DingDong",
                "overview": overview,
            }),
        ));
    }

    let mut stmt = tx.prepare(
        "SELECT l.label, count(*), sum(c.pinned), max(c.updated) \
         FROM list_labels l \
         JOIN list_cards c USING(rid) \
         WHERE l.section = 'archive' AND l.category = 'group' AND trim(l.label) <> '' \
         GROUP BY l.label \
         ORDER BY sum(c.pinned) DESC, count(*) DESC, case_fold(l.label), l.label",
    )?;

    let mut entries = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let label: String = row.get(0)?;
        let count: i64 = row.get(1)?;
        let pinned: i64 = row.get(2)?;
        let latest: i64 = row.get(3)?;

        entries.push(serde_json::json!({
            "type": "clipboard",
            "group": label,
            "count": count,
            "pinnedCount": pinned,
            "latestUpdatedAt": stamp(latest),
        }));
    }

    drop(rows);
    drop(stmt);
    tx.commit()?;

    Ok((
        200,
        serde_json::json!({
            "status": "ok",
            "overview": overview,
            "groups": entries,
        }),
    ))
}
