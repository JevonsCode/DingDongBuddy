use regex::Regex;
use rusqlite::{functions::FunctionFlags, params};
use std::sync::LazyLock;

static CASE_IGNORABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\p{Case_Ignorable}").unwrap());

static CASED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Cased}").unwrap());

fn final_sigma(text: &str, at: usize) -> bool {
    let mut buf = [0u8; 4];
    let prev_first = text[..at]
        .chars()
        .rev()
        .find(|&c| !CASE_IGNORABLE.is_match(c.encode_utf8(&mut buf)));
    let next_first = text[at + 'Σ'.len_utf8()..]
        .chars()
        .find(|&c| !CASE_IGNORABLE.is_match(c.encode_utf8(&mut buf)));

    prev_first.is_some_and(|c| CASED.is_match(c.encode_utf8(&mut buf)))
        && next_first.is_none_or(|c| !CASED.is_match(c.encode_utf8(&mut buf)))
}
struct Pattern {
    needle: Vec<char>,
    prefix: Vec<usize>,
}

impl Pattern {
    fn new(s: &str) -> Self {
        let needle: Vec<char> = s.chars().collect();
        let n = needle.len();
        let mut prefix = vec![0usize; n];
        let mut j = 0usize;
        for i in 1..n {
            while j > 0 && needle[i] != needle[j] {
                j = prefix[j - 1];
            }
            if needle[i] == needle[j] {
                j += 1;
            }
            prefix[i] = j;
        }
        Self { needle, prefix }
    }

    fn contains(&self, haystack: &str) -> bool {
        if self.needle.is_empty() {
            return true;
        }
        let mut j = 0usize;
        // Unicode's only context-dependent default lowercase mapping is word-final sigma.
        for c in haystack.char_indices().flat_map(|(at, ch)| {
            (if ch == 'Σ' && final_sigma(haystack, at) {
                'ς'
            } else {
                ch
            })
            .to_lowercase()
        }) {
            while j > 0 && c != self.needle[j] {
                j = self.prefix[j - 1];
            }
            if c == self.needle[j] {
                j += 1;
            }
            if j == self.needle.len() {
                return true;
            }
        }
        false
    }
}
impl crate::store::Store {
    pub(in crate::store) fn register_clip_privacy(db: &rusqlite::Connection) -> anyhow::Result<()> {
        db.create_scalar_function(
            "clip_sensitive_tag",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                let rusqlite::types::ValueRef::Text(bytes) = ctx.get_raw(0) else {
                    return Ok(false);
                };
                Ok(std::str::from_utf8(bytes)
                    .is_ok_and(|tag| tag.trim().eq_ignore_ascii_case("sensitive")))
            },
        )?;
        db.create_scalar_function(
            "clip_public_title",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| Ok(crate::classify::private_card_label(ctx.get_raw(0).as_str()?).to_owned()),
        )?;
        Ok(())
    }
}

fn register(db: &rusqlite::Connection) -> anyhow::Result<()> {
    crate::store::Store::register_clip_privacy(db)?;
    db.create_scalar_function(
        "clip_utf16_len",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let s = ctx.get_raw(0).as_str()?;
            Ok(s.encode_utf16().count() as i64)
        },
    )?;

    db.create_scalar_function(
        "clip_contains",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let haystack = ctx.get_raw(0).as_str()?;
            let needle = ctx.get_or_create_aux(1, |v| v.as_str().map(Pattern::new))?;
            Ok(needle.contains(haystack))
        },
    )?;

    Ok(())
}
fn tags_for(kind: &str, raw: &str) -> Vec<String> {
    let mut tags = Vec::new();

    if let Ok(parsed) = serde_json::from_str::<Vec<String>>(raw) {
        for tag in parsed {
            let trimmed = tag.trim();
            if trimmed.is_empty() {
                continue;
            }
            if tags
                .iter()
                .any(|s: &String| s.eq_ignore_ascii_case(trimmed))
            {
                continue;
            }

            tags.push(trimmed.to_string());
        }
    }
    if tags.is_empty() {
        if kind == "sensitive" {
            tags.push("clipboard".to_string());
            tags.push("text".to_string());
            tags.push("sensitive".to_string());
        } else {
            tags.push("clipboard".to_string());
            tags.push(kind.to_string());
        }
    }
    if kind == "sensitive" && !tags.iter().any(|t| t.eq_ignore_ascii_case("sensitive")) {
        tags.push("sensitive".to_string());
    }
    tags
}

fn classification(kind: &str, tags: &[String]) -> String {
    let canonical = [
        "image", "file", "file-url", "url", "command", "code", "json", "path", "email",
    ];
    for &c in &canonical {
        if tags.iter().any(|t| t.eq_ignore_ascii_case(c)) {
            return if c == "file-url" { "file" } else { c }.to_string();
        }
    }
    if canonical.iter().any(|c| c.eq_ignore_ascii_case(kind)) {
        return if kind == "file-url" { "file" } else { kind }.to_string();
    }
    "text".to_string()
}
pub(in crate::store) fn project(
    db: &rusqlite::Connection,
    section: &str,
    id: &str,
    rid: i64,
) -> anyhow::Result<()> {
    let row = db.prepare_cached(
        "SELECT i.kind, coalesce(m.tags,'[]'), coalesce(m.sources,'[]'), i.source, clip_utf16_len(i.body),
         CASE WHEN json_type(m.document,'$.ZCREATEDAT') IN ('integer','real')
              THEN CAST(round((json_extract(m.document,'$.ZCREATEDAT')+978307200)*1000) AS INTEGER)
              ELSE coalesce(CAST(round(unixepoch(json_extract(m.document,'$.createdAt'),'subsec')*1000) AS INTEGER), old.created, i.updated)
         END,
         CASE WHEN old.pin_selected=1 THEN old.activation ELSE coalesce(json_extract(m.document,'$.activation'), json_extract(m.document,'$.ZACTIVATION'),CASE WHEN i.pinned<>0 THEN 'always' ELSE 'taskMatch' END) END
         FROM items i
         LEFT JOIN item_meta m USING(section, id)
         LEFT JOIN clip_api_meta old ON old.rid=?3
         WHERE i.section=?1 AND i.id=?2")?.query_row(
        params![section, id, rid],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
            ))
        },
    )?;

    let (kind, raw_tags, raw_sources, source, characters, created, activation) = row;

    let tags = tags_for(&kind, &raw_tags);
    let classification = classification(&kind, &tags);

    let mut sources: Vec<String> = serde_json::from_str(&raw_sources)?;
    if sources.is_empty() && !source.is_empty() {
        sources.push(source);
    }

    let sensitive = kind == "sensitive" || tags.iter().any(|t| t.eq_ignore_ascii_case("sensitive"));

    db.prepare_cached(
        "INSERT INTO clip_api_meta (rid, characters, created, activation, tags, sources, classification, sensitive)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(rid) DO UPDATE SET
             characters = excluded.characters,
             created = excluded.created,
             activation = excluded.activation,
             tags = excluded.tags,
             sources = excluded.sources,
             classification = excluded.classification,
             sensitive = excluded.sensitive")?.execute(
        params![
            rid,
            characters,
            created,
            activation,
            serde_json::to_string(&tags)?,
            serde_json::to_string(&sources)?,
            &classification,
            sensitive,
        ],
    )?;

    db.prepare_cached("DELETE FROM clip_api_tags WHERE rid=?1")?
        .execute([rid])?;

    let mut stmt =
        db.prepare_cached("INSERT OR IGNORE INTO clip_api_tags (rid, label) VALUES (?1, ?2)")?;

    for tag in &tags {
        stmt.execute(params![rid, tag])?;
    }

    group_labels(db, rid)?;
    Ok(())
}
// On the first projection, rows without legacy metadata all follow the default
// branch of project(). Populate those in one pass, preserving custom metadata below.
pub(in crate::store) fn project_fresh(db: &rusqlite::Connection) -> anyhow::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    db.create_scalar_function("clip_default_tags", 1, flags, |ctx| {
        let kind = ctx.get_raw(0).as_str()?;
        Ok(serde_json::to_string(&tags_for(kind, "[]")).expect("string list is JSON"))
    })?;
    db.create_scalar_function("clip_default_class", 1, flags, |ctx| {
        let kind = ctx.get_raw(0).as_str()?;
        Ok(classification(kind, &tags_for(kind, "[]")))
    })?;
    db.execute_batch("INSERT INTO clip_api_meta(rid,characters,created,activation,tags,sources,classification,sensitive)
        SELECT c.rid,clip_utf16_len(i.body),i.updated,CASE WHEN i.pinned<>0 THEN 'always' ELSE 'taskMatch' END,
            clip_default_tags(i.kind),CASE WHEN i.source='' THEN '[]' ELSE json_array(i.source) END,clip_default_class(i.kind),lower(i.kind)='sensitive'
        FROM items i JOIN list_cards c USING(section,id) LEFT JOIN item_meta m USING(section,id)
        WHERE i.section IN ('clip','archive') AND m.id IS NULL;
        INSERT OR IGNORE INTO clip_api_tags SELECT a.rid,t.value FROM clip_api_meta a,json_each(a.tags) t;
        INSERT OR IGNORE INTO clip_api_groups SELECT case_fold(label),rid FROM list_labels WHERE section IN ('clip','archive') AND category='group'")?;
    let mut legacy=db.prepare_cached("SELECT m.section,m.id,c.rid FROM item_meta m JOIN list_cards c USING(section,id) WHERE m.section IN ('clip','archive')")?;
    let mut rows = legacy.query([])?;
    while let Some(row) = rows.next()? {
        project(
            db,
            row.get_ref(0)?.as_str()?,
            row.get_ref(1)?.as_str()?,
            row.get(2)?,
        )?;
    }
    Ok(())
}
pub(in crate::store) fn initialize(db: &mut rusqlite::Connection) -> anyhow::Result<()> {
    register(db)?;

    if db
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type='table' AND name='clip_api_meta'")?
        .exists([])?
    {
        return Ok(());
    }

    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if tx
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type='table' AND name='clip_api_meta'")?
        .exists([])?
    {
        return Ok(());
    }

    tx.execute_batch(include_str!("schema.sql"))?;

    let has_list_cards = tx
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type='table' AND name='list_cards'")?
        .exists([])?;

    if has_list_cards {
        let mut stmt = tx.prepare_cached(
            "SELECT rid, section, id FROM list_cards WHERE section IN ('clip', 'archive')",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            project(
                &tx,
                &r.get::<_, String>(1)?,
                &r.get::<_, String>(2)?,
                r.get(0)?,
            )?;
        }
        // Refresh old private title postings and imported legacy manual sort keys.
        tx.execute("INSERT OR IGNORE INTO list_pending SELECT c.section,c.id,1 FROM list_cards c LEFT JOIN item_meta m USING(section,id) WHERE c.section IN ('clip','archive') AND (c.kind='sensitive' OR EXISTS(SELECT 1 FROM json_each(m.tags) t WHERE t.type='text' AND clip_sensitive_tag(t.value)) OR json_type(m.document,'$.ZSORTORDER')='integer')",[])?;
    }

    tx.commit()?;

    Ok(())
}

fn group_labels(db: &rusqlite::Connection, rid: i64) -> anyhow::Result<()> {
    db.prepare_cached("DELETE FROM clip_api_groups WHERE rid=?")?
        .execute([rid])?;
    db.prepare_cached(
        "INSERT OR IGNORE INTO clip_api_groups (folded, rid) SELECT case_fold(label), rid FROM list_labels WHERE rid = ?1 AND category = 'group'")?.execute([rid])?;
    Ok(())
}
pub(in crate::store) fn protect_tagged(
    db: &rusqlite::Connection,
    section: &str,
    id: &str,
) -> anyhow::Result<()> {
    let mut stmt = db.prepare_cached(
        "UPDATE items SET kind='sensitive' WHERE section=?1 AND id=?2 AND kind<>'sensitive' AND (lower(kind)='sensitive' OR EXISTS(SELECT 1 FROM item_meta m, json_each(m.tags) t WHERE m.section=?1 AND m.id=?2 AND t.type='text' AND clip_sensitive_tag(t.value)))",
    )?;
    stmt.execute((section, id))?;
    Ok(())
}
