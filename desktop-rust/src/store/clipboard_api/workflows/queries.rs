use super::*;
use std::collections::{BTreeMap, HashMap};
pub(super) struct Row {
    pub rid: i64,
    pub pinned: bool,
    pub sensitive: bool,
    pub class: String,
    pub groups: Vec<String>,
    pub tags: Vec<String>,
    pub updated: i64,
}
pub(super) fn visit(
    db: &Connection,
    a: Access,
    tokens: &[String],
    ids: &[String],
    mut f: impl FnMut(Row) -> Result<bool>,
) -> Result<()> {
    let mut sql = format!(
        "SELECT c.rid,c.pinned,m.sensitive,m.classification,c.groups_text,m.tags,c.updated FROM {} b CROSS JOIN list_cards c ON c.rid=b.rid JOIN clip_api_meta m ON m.rid=c.rid",
        bounded_history()
    );
    let mut filters = Vec::new();
    let mut binds = Vec::new();
    if !ids.is_empty() {
        filters.push("c.id IN (SELECT value FROM json_each(?))".to_owned());
        binds.push(serde_json::to_string(ids)?);
    }
    if !tokens.is_empty() {
        let groups = "coalesce((SELECT group_concat(value,' ') FROM json_each(c.groups_text)),'')";
        let tags = "coalesce((SELECT group_concat(value,' ') FROM json_each(m.tags)),'')";
        let metadata = format!("{groups}||' '||{tags}");
        let haystack = if a.allowed {
            let private = a.private_text() as u8;
            format!(
                "CASE WHEN m.sensitive=0 OR {private}=1 THEN (SELECT i.title||' '||{groups}||' '||i.body||' '||{tags} FROM items i WHERE i.section=c.section AND i.id=c.id) ELSE {metadata} END"
            )
        } else {
            metadata
        };
        filters.push(format!(
            "EXISTS(SELECT 1 FROM json_each(?) token WHERE clip_contains({haystack},token.value))"
        ));
        binds.push(serde_json::to_string(tokens)?);
    }
    sql.push_str(" WHERE ");
    sql.push_str(&query::guard(a.allowed));
    if !filters.is_empty() {
        sql.push_str(" AND (");
        sql.push_str(&filters.join(" OR "));
        sql.push(')');
    }
    sql.push_str(" ORDER BY ");
    sql.push_str(super::super::ORDER);
    let mut stmt = db.prepare_cached(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(binds))?;
    while let Some(r) = rows.next()? {
        let row = Row {
            rid: r.get(0)?,
            pinned: r.get(1)?,
            sensitive: r.get(2)?,
            class: r.get(3)?,
            groups: super::super::list(r.get_ref(4)?.as_str()?),
            tags: super::super::list(r.get_ref(5)?.as_str()?),
            updated: r.get(6)?,
        };
        if !f(row)? {
            break;
        }
    }
    Ok(())
}
#[derive(Default)]
struct Group {
    name: String,
    count: usize,
    pinned: usize,
    classes: BTreeMap<String, usize>,
}
pub(super) fn read(store: &Store, which: &str, v: &Value) -> Result<Reply> {
    let db = store.db.unchecked_transaction()?;
    let mut access = Access::read(&db)?;
    if access.disabled {
        return Ok(disabled());
    }
    if which == "insights" {
        access.sensitive = match query::flag(v, "includeSensitiveClipboard") {
            Ok(v) => v,
            Err(_) => return Ok(err(400, "includeSensitiveClipboard must be true or false")),
        };
        return insights(&db, access, v);
    }
    if access.only && query::flag(v, "includeContent").unwrap_or(false) {
        return Ok(forbidden(true));
    }
    access = match access.flags(v) {
        Ok(a) => a,
        Err(e) => return Ok(e),
    };
    if which == "snippets" {
        return snippets(&db, access, v);
    }
    digest(&db, access, v)
}
fn snippets(db: &Connection, a: Access, v: &Value) -> Result<Reply> {
    let alias = if let Some(raw) = v.get("alias") {
        match terms::normalized_alias(raw.as_str().unwrap_or("")) {
            Some(s) => Some(s),
            None => return Ok(err(400, "alias cannot be empty")),
        }
    } else {
        None
    };
    let maximum = limit(v, 20, 50);
    let term = field(v, "q").trim().to_lowercase();
    let tokens: Vec<_> = (!term.is_empty()).then_some(term).into_iter().collect();
    let mut matched = 0;
    let mut visible = 0;
    let mut aliases: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut items = Vec::new();
    visit(db, a, &tokens, &[], |row| {
        let names = terms::record_aliases(&row.tags);
        if names.is_empty()
            || alias
                .as_ref()
                .is_some_and(|selected| !names.contains(selected))
        {
            return Ok(true);
        }
        matched += 1;
        if row.sensitive && !a.sensitive {
            return Ok(true);
        }
        visible += 1;
        for name in &names {
            let bucket = aliases.entry(name.clone()).or_default();
            bucket.0 += 1;
            bucket.1 += usize::from(row.pinned);
        }
        if items.len() < maximum {
            let mut item = record(db, row.rid, a)?;
            item["aliases"] = json!(names);
            items.push(item);
        }
        Ok(true)
    })?;
    let aliases: Vec<_> = aliases
        .into_iter()
        .map(|(alias, (count, pinned))| json!({"alias":alias,"count":count,"pinnedCount":pinned}))
        .collect();
    Ok((
        200,
        json!({"status":"ok","filter":{"alias":alias.as_deref().unwrap_or("all"),"q":field(v,"q"),"limit":maximum,"includeContent":a.content,"includeSensitiveClipboard":a.sensitive},
        "counts":{"snippetRecords":matched,"matched":matched,"visible":visible,"returned":items.len(),"hiddenSensitive":matched-visible},
        "aliases":aliases,"privacy":{"contentIncluded":a.content,"sensitiveClipboardIncluded":a.sensitive,"default":"clipboard snippets return metadata only; pass includeContent=true to read content"},"items":items}),
    ))
}
fn excerpt(body: &str) -> String {
    let mut chars = body.chars();
    let mut used = 0;
    let mut text = String::new();
    for ch in chars.by_ref() {
        used += ch.len_utf16();
        if used > 420 {
            text.push_str("\n[truncated]");
            break;
        }
        text.push(ch);
    }
    text
}
fn digest(db: &Connection, a: Access, v: &Value) -> Result<Reply> {
    let task = v
        .get("q")
        .or_else(|| v.get("task"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if task.is_empty() {
        return Ok(err(400, "q or task is required"));
    }
    let tokens = terms::digest_tokens(task);
    let maximum = limit(v, 8, 30);
    let mut matched = 0;
    let mut visible = 0;
    let mut candidates = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut group_ids = HashMap::new();
    let mut classes = BTreeMap::<String, usize>::new();
    visit(db, a, &tokens, &[], |row| {
        matched += 1;
        if row.sensitive && !a.sensitive {
            return Ok(true);
        }
        visible += 1;
        *classes.entry(row.class.clone()).or_default() += 1;
        for name in row.groups {
            let index = *group_ids.entry(name.clone()).or_insert_with(|| {
                groups.push(Group {
                    name,
                    ..Group::default()
                });
                groups.len() - 1
            });
            let g = &mut groups[index];
            g.count += 1;
            g.pinned += usize::from(row.pinned);
            *g.classes.entry(row.class.clone()).or_default() += 1;
        }
        if candidates.len() < maximum {
            let mut item = record(db, row.rid, a)?;
            item["aliases"] = json!(terms::record_aliases(&row.tags));
            if let Some(body) = item["content"].as_str() {
                item["contentExcerpt"] = json!(excerpt(body));
            }
            candidates.push(item);
        }
        Ok(true)
    })?;
    let total: i64 = db
        .prepare_cached("SELECT count(*) FROM items WHERE section='clip'")?
        .query_row([], |r| r.get(0))?;
    let groups:Vec<_>=groups.into_iter().map(|g|json!({"group":g.name,"count":g.count,"pinned":g.pinned,"classifications":g.classes})).collect();
    let link = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", task)
        .finish();
    Ok((
        200,
        json!({"status":"ok","service":"DingDong","generatedAt":now(),"purpose":"Task-scoped clipboard digest for local AI agents, with content hidden by default.","task":task,
        "privacy":{"contentIncluded":a.content,"sensitiveClipboardIncluded":a.sensitive,"hiddenSensitiveItems":matched-visible},
        "counts":{"totalClipboard":total,"matched":matched,"visible":visible,"returned":candidates.len(),"hiddenSensitive":matched-visible},"byGroup":groups,"byClassification":classes,"candidates":candidates,
        "agentActions":[format!("GET /clipboard/history?{link}&limit=20"),"GET /clipboard/groups"]}),
    ))
}
fn now() -> String {
    super::super::stamp(chrono::Utc::now().timestamp_millis())
}
fn insights(db: &Connection, a: Access, v: &Value) -> Result<Reply> {
    let maximum = limit(v, 8, 20);
    let mut total = 0;
    let mut visible = 0;
    let mut pinned = 0;
    let mut commands = 0;
    let mut ns = 0;
    let mut np = 0;
    let mut snippets = Vec::new();
    let mut promoted = Vec::new();
    visit(db, a, &[], &[], |row| {
        total += 1;
        if row.sensitive && !a.sensitive {
            return Ok(true);
        }
        visible += 1;
        pinned += usize::from(row.pinned);
        commands += usize::from(row.tags.iter().any(|t| t == "command"));
        let aliases = terms::record_aliases(&row.tags);
        let snippet = !aliases.is_empty();
        let promote = !a.only
            && !row.pinned
            && row.tags.iter().any(|t| {
                matches!(
                    t.as_str(),
                    "command" | "code" | "json" | "url" | "path" | "text"
                )
            });
        ns += usize::from(snippet);
        np += usize::from(promote);
        if (snippet && snippets.len() < maximum) || (promote && promoted.len() < maximum) {
            let mut item = record(db, row.rid, a)?;
            item["aliases"] = json!(aliases);
            item["suggestedActions"] = if a.only {
                json!(["PATCH /clipboard/{id}"])
            } else {
                json!(["PATCH /clipboard/{id}", "POST /clipboard/promote/{id}"])
            };
            if snippet && snippets.len() < maximum {
                snippets.push(item.clone());
            }
            if promote && promoted.len() < maximum {
                promoted.push(item);
            }
        }
        Ok(true)
    })?;
    let rec:Vec<_>=(commands>0).then(||json!({"id":"alias-frequent-commands","title":"Create aliases for repeat commands","reason":format!("{commands} command clipboard records can become snippets."),"action":"PATCH /clipboard/{id} with tags including alias:name"})).into_iter().collect();
    Ok((
        200,
        json!({"status":"ok","service":"DingDong","generatedAt":now(),"counts":{"total":total,"visible":visible,"pinned":pinned,"snippetCandidates":ns,"promoteCandidates":np},"recommendations":rec,"snippetCandidates":snippets,"promoteCandidates":promoted}),
    ))
}
