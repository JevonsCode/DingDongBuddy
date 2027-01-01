mod context;
mod startup;
pub(super) use startup::IndexWorker;
#[cfg(test)]
mod startup_tests;
use super::{Item, Section, Store};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, types::Value};
use std::{
    collections::HashSet,
    fmt::Write,
    sync::atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
pub struct IndexProgress {
    pub total: AtomicUsize,
    pub indexed: AtomicUsize,
}

pub(super) fn initialize(db: &mut Connection, progress: Option<&IndexProgress>) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS search_text_pending(rid INTEGER PRIMARY KEY REFERENCES list_cards(rid) ON DELETE CASCADE)")?;
    let (initialized, private_mcp, private_clip, private_tags): (bool, bool, bool, bool) = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key='search-v1'),
                EXISTS(SELECT 1 FROM settings WHERE key='search-mcp-public-fields-v1'),
                EXISTS(SELECT 1 FROM settings WHERE key='search-clipboard-private-v1'),
                EXISTS(SELECT 1 FROM settings WHERE key='search-clipboard-private-tags-v2')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
    if !initialized
        || !private_mcp
        || !private_clip
        || !private_tags
        || db.query_row("SELECT EXISTS(SELECT 1 FROM list_pending)", [], |row| {
            row.get::<_, bool>(0)
        })?
    {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let fresh = tx.execute("INSERT OR IGNORE INTO settings VALUES('search-v1','1')", [])? != 0;
        if fresh {
            tx.execute_batch(include_str!("search_schema.sql"))?;
        }
        if tx.execute(
            "INSERT OR IGNORE INTO settings VALUES('search-mcp-public-fields-v1','1')",
            [],
        )? != 0
            && !fresh
        {
            tx.execute("INSERT OR IGNORE INTO list_pending SELECT section,id,1 FROM items WHERE section='library' AND kind='mcp'", [])?;
        }
        if tx.execute(
            "INSERT OR IGNORE INTO settings VALUES('search-clipboard-private-v1','1')",
            [],
        )? != 0
        {
            tx.create_scalar_function(
                "private_clip_title",
                1,
                rusqlite::functions::FunctionFlags::SQLITE_UTF8
                    | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                |c| Ok(crate::classify::private_title(c.get_raw(0).as_str()?)),
            )?;
            // Reclassify earlier previews, keeping the original body available for deliberate paste.
            tx.execute_batch("UPDATE items AS i SET kind='sensitive', title=coalesce(private_clip_title(body),'敏感内容')
                WHERE section IN ('clip','archive') AND (kind='sensitive' OR private_clip_title(body) IS NOT NULL
                  OR EXISTS(SELECT 1 FROM item_meta m,json_each(m.tags) tag WHERE m.section=i.section AND m.id=i.id AND tag.type='text' AND clip_sensitive_tag(tag.value)));
                INSERT OR IGNORE INTO list_pending SELECT section,id,1 FROM items WHERE section IN ('clip','archive') AND kind='sensitive';")?;
        }
        let upgraded_tags = tx.execute(
            "INSERT OR IGNORE INTO settings VALUES('search-clipboard-private-tags-v2','1')",
            [],
        )? != 0;
        if fresh || upgraded_tags {
            // Previous projections trimmed tags for the Agent API. Apply the same rule to the card and FTS before either can be queried.
            tx.execute_batch("UPDATE items SET kind='sensitive' WHERE section IN ('clip','archive') AND kind<>'sensitive' AND (lower(kind)='sensitive' OR (section,id) IN (
                SELECT m.section,m.id FROM item_meta m WHERE m.section IN ('clip','archive')
                  AND EXISTS(SELECT 1 FROM json_each(m.tags) t WHERE t.type='text' AND clip_sensitive_tag(t.value))))")?;
        }
        let bulk = fresh && progress.is_some() && tx.query_row("SELECT EXISTS(SELECT 1 FROM items LIMIT 1 OFFSET 191) AND NOT EXISTS(SELECT 1 FROM list_cards)", [], |r| r.get::<_,bool>(0))?;
        if bulk {
            startup::prepare(&tx)?;
        } else {
            refresh_reporting(&tx, progress)?;
        }
        tx.commit()?;
    }
    super::clip_computers::backfill(db)?;
    // Cover status totals and exact group lookups without indexing clipboard rows.
    db.execute_batch("CREATE INDEX IF NOT EXISTS library_flags ON list_cards(section,kind,enabled,pin_key) WHERE section='library';
CREATE INDEX IF NOT EXISTS library_group ON list_labels(trim(label),rid) WHERE section='library' AND category='group';
CREATE INDEX IF NOT EXISTS cards_manual_order ON list_cards(section,pin_key,CASE WHEN pin_key=0 AND sort_key=9223372036854775807 THEN -9223372036854775808 ELSE sort_key END,time_key,id);
CREATE INDEX IF NOT EXISTS cards_manual_type ON list_cards(section,kind,pin_key,CASE WHEN pin_key=0 AND sort_key=9223372036854775807 THEN -9223372036854775808 ELSE sort_key END,time_key,id);")?;
    Ok(())
}

const CARD_SELECT: &str = "INSERT INTO list_cards(section,id,kind,title,preview,groups_text,source,updated,pinned,enabled,copies,fingerprint,sort_key,pin_key,copies_key,time_key)
        SELECT i.section,i.id,i.kind,CASE WHEN i.kind='sensitive' THEN clip_public_title(i.title) ELSE i.title END,CASE WHEN (i.section='library' AND i.kind='mcp') OR i.kind='sensitive' THEN '' ELSE substr(i.body,1,180) END,i.groups,i.source,i.updated,i.pinned,i.enabled,i.copies,
               CASE WHEN i.section='clip' THEN clip_fingerprint(i.body) END,
               CASE WHEN json_type(m.document,'$.sortOrder')='integer' THEN json_extract(m.document,'$.sortOrder') WHEN i.section IN ('clip','archive') AND json_type(m.document,'$.ZSORTORDER')='integer' THEN json_extract(m.document,'$.ZSORTORDER') ELSE 9223372036854775807 END,-i.pinned,-i.copies,-i.updated
        FROM items i LEFT JOIN item_meta m USING(section,id)";

// Library MCP configuration can contain credentials in any field, including command arguments.
const SEARCH_TEXT: &str = "case_fold((CASE WHEN i.kind='sensitive' THEN '' ELSE i.title END)||char(10)||(CASE WHEN (i.section='library' AND i.kind='mcp') OR i.kind='sensitive' THEN '' ELSE i.body END)||char(10)||i.groups||char(10)||i.source||char(10)||coalesce(m.tags,''))";

pub(crate) fn short_key(a: char, b: Option<char>) -> u64 {
    match b {
        Some(b) => ((u64::from(a) + 1) << 21) | u64::from(b),
        None => u64::from(a),
    }
}
const PENDING_FROM: &str = "FROM search_text_pending p CROSS JOIN list_cards pc ON pc.rid=p.rid CROSS JOIN items i ON i.section=pc.section AND i.id=pc.id LEFT JOIN item_meta m ON m.section=i.section AND m.id=i.id";
fn text_token(text: &str) -> (&'static str, String) {
    let mut chars = text.chars();
    let first = chars.next().expect("nonempty search token");
    let second = chars.next();
    if chars.next().is_none() {
        ("search_short", format!("x{:x}", short_key(first, second)))
    } else {
        ("search_long", format!("\"{}\"", text.replace('"', "\"\"")))
    }
}
impl Store {
    pub(crate) fn resource_text_candidates(
        &self,
        terms: &std::collections::BTreeSet<String>,
    ) -> Result<HashSet<String>> {
        let mut result = HashSet::new();
        let mut short = Vec::new();
        let mut long = Vec::new();
        let needles: Vec<_> = terms
            .iter()
            .map(String::as_str)
            .filter(|v| !v.is_empty())
            .collect();
        if needles.is_empty() {
            return Ok(result);
        }
        // The index worker moves rows between the queue and FTS atomically.
        // Keep both reads in one snapshot, reusing the caller's transaction.
        let _snapshot = self
            .db
            .is_autocommit()
            .then(|| self.db.unchecked_transaction())
            .transpose()?;
        for term in &needles {
            let (table, token) = text_token(term);
            if table == "search_short" {
                short.push(token);
            } else {
                long.push(token);
            }
        }
        for (table, terms) in [("search_short", short), ("search_long", long)] {
            if terms.is_empty() {
                continue;
            }
            let sql = format!(
                "SELECT c.id FROM {table} JOIN list_cards c ON c.rid={table}.rowid WHERE {table} MATCH ?1 AND c.section='library' AND c.kind<>'mcp'"
            );
            let mut stmt = self.db.prepare_cached(&sql)?;
            for chunk in terms.chunks(64) {
                for item in stmt.query_map([chunk.join(" OR ")], |r| r.get::<_, String>(0))? {
                    result.insert(item?);
                }
            }
        }
        // Fold each pending document once across both token sizes and all chunks.
        // Borrow just the current SQLite row and build no matcher on a ready index.
        let mut stmt = self.db.prepare_cached(&format!(
            "SELECT i.id,{SEARCH_TEXT} {PENDING_FROM} WHERE pc.section='library' AND i.kind<>'mcp'"
        ))?;
        let mut rows = stmt.query([])?;
        let matcher = std::cell::LazyCell::new(|| {
            if needles.len() == 1 {
                return None;
            }
            let literals = needles.iter().map(|s| regex::escape(s)).collect::<Vec<_>>();
            regex::Regex::new(&literals.join("|")).ok()
        });
        while let Some(row) = rows.next()? {
            let text = row.get_ref(1)?.as_str()?;
            let matches = match &*matcher {
                Some(pattern) => pattern.is_match(text),
                // A single literal or a matcher exceeding the regex size limit.
                None => needles.iter().any(|s| text.contains(*s)),
            };
            if matches {
                result.insert(row.get(0)?);
            }
        }
        Ok(result)
    }
}
#[derive(Default)]
struct ShortTerms {
    grams: HashSet<u64>,
    encoded: String,
}

impl ShortTerms {
    fn encode(&mut self, text: &str) -> &str {
        // Discard unusually large scratch buffers when returning to ordinary clipboard entries.
        if self.grams.capacity() > 16_384 && text.len() < 8_192 {
            *self = Self::default();
        }
        self.grams.clear();
        self.encoded.clear();
        let mut previous = None;
        for ch in text.chars() {
            self.add(short_key(ch, None));
            if let Some(p) = previous {
                self.add(short_key(p, Some(ch)));
            }
            previous = Some(ch);
        }
        &self.encoded
    }
    fn add(&mut self, key: u64) {
        if self.grams.insert(key) {
            write!(&mut self.encoded, "x{key:x} ").expect("format into String");
        }
    }
}
// The pending set coalesces a record and its metadata written in the same transaction.
pub(crate) fn refresh(db: &Connection) -> Result<()> {
    refresh_reporting(db, None)
}
fn refresh_reporting(db: &Connection, progress: Option<&IndexProgress>) -> Result<()> {
    if let Some(p) = progress {
        let total: i64 = db.query_row("SELECT count(*) FROM list_pending", [], |r| r.get(0))?;
        let total = usize::try_from(total)?;
        p.total.store(total, Ordering::Relaxed);
    }
    let mut stored_clip_matcher = None;
    let mut pending =
        db.prepare_cached("SELECT section,id FROM list_pending ORDER BY section,id LIMIT 192")?;
    let mut card=db.prepare_cached(&format!("{CARD_SELECT} WHERE i.section=?1 AND i.id=?2
        ON CONFLICT(section,id) DO UPDATE SET kind=excluded.kind,title=excluded.title,preview=excluded.preview,
          groups_text=excluded.groups_text,source=excluded.source,updated=excluded.updated,pinned=excluded.pinned,
          enabled=excluded.enabled,copies=excluded.copies,fingerprint=excluded.fingerprint,sort_key=excluded.sort_key,pin_key=excluded.pin_key,copies_key=excluded.copies_key,time_key=excluded.time_key
        RETURNING rid"))?;
    let mut index_text=db.prepare_cached(&format!("SELECT {SEARCH_TEXT} FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section=?1 AND i.id=?2"))?;
    let mut insert_groups=db.prepare_cached("INSERT OR IGNORE INTO list_labels(rid,section,category,label)
        SELECT ?3,?1,'group',g.value FROM items i,json_each(i.groups) g WHERE i.section=?1 AND i.id=?2 AND g.type='text' AND g.value!=''")?;
    let mut insert_sources=db.prepare_cached("INSERT OR IGNORE INTO list_labels(rid,section,category,label)
        SELECT ?3,?1,'source',s.value FROM items i LEFT JOIN item_meta m USING(section,id),
         json_each(CASE WHEN coalesce(json_array_length(m.sources),0)>0 THEN m.sources ELSE json_array(i.source) END) s
         WHERE i.section=?1 AND i.id=?2 AND s.type='text' AND s.value!=''")?;
    let mut origins = db.prepare_cached(&super::clip_computers::project_one())?;
    let mut terms = ShortTerms::default();
    let mut ins_index =
        db.prepare_cached("INSERT OR REPLACE INTO search_long(rowid,body) VALUES(?1,?2)")?;
    let mut ins_short =
        db.prepare_cached("INSERT OR REPLACE INTO search_short(rowid,terms) VALUES(?1,?2)")?;
    let mut clear_deferred = db.prepare_cached("DELETE FROM search_text_pending WHERE rid=?")?;
    let mut del_labels = db.prepare_cached("DELETE FROM list_labels WHERE rid=?")?;
    let mut done = db.prepare_cached("DELETE FROM list_pending WHERE section=?1 AND id=?2")?;
    loop {
        let keys = pending
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if keys.is_empty() {
            break;
        }
        let count = keys.len();
        for (section, id) in keys {
            if matches!(section.as_str(), "clip" | "archive") {
                super::clipboard_api::protect_tagged(db, &section, &id)?;
            }
            if let Some(rid) = card
                .query_row(params![section, id], |r| r.get::<_, i64>(0))
                .optional()?
            {
                let value =
                    index_text.query_row(params![section, id], |r| r.get::<_, String>(0))?;
                ins_index.execute(params![rid, value])?;
                ins_short.execute(params![rid, terms.encode(&value)])?;
                clear_deferred.execute([rid])?;
                del_labels.execute([rid])?;
                insert_groups.execute(params![section, id, rid])?;
                insert_sources.execute(params![section, id, rid])?;
                if section == "clip" || section == "archive" {
                    origins.execute(params![section, id])?;
                    super::clipboard_api::project(db, &section, &id, rid)?;
                    if stored_clip_matcher.is_none() {
                        stored_clip_matcher = Some(super::clip_rules::current_matcher(db)?);
                    }
                    if let Some(Some(rules)) = &stored_clip_matcher {
                        super::clip_rules::update_one(db, rules, &section, &id, rid)?;
                    }
                }
                if section == "library" {
                    super::resources::project(db, &id)?;
                }
            }
            done.execute(params![section, id])?;
        }
        if let Some(p) = progress {
            p.indexed.fetch_add(count, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct ListCursor {
    section: Section,
    sort: i64,
    pin: i64,
    copies: i64,
    time: i64,
    id: String,
}
impl ListCursor {
    pub(crate) fn new(
        section: Section,
        id: String,
        sort: i64,
        pinned: bool,
        copies: u32,
        updated: i64,
    ) -> Self {
        Self {
            section,
            id,
            sort,
            pin: -i64::from(pinned),
            copies: -i64::from(copies),
            time: updated.saturating_neg(),
        }
    }
}

pub struct ListPage {
    pub rows: Vec<Item>,
    pub next: Option<ListCursor>,
}
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Filters {
    pub text: String,
    pub category: String,
    /// Orthogonal to group / pinned / archive in the compact clipboard view.
    pub clip_kind: String,
    pub computer: String,
    pub source: String,
    pub sources: Vec<String>,
    pub rule_id: String,
    pub copies_first: bool,
    pub project: String,
    pub agent: String,
    pub issues_only: bool,
    pub inspected_issue_ids: Vec<String>,
}

impl Filters {
    pub(crate) fn append_issues(&self, sql: &mut String, binds: &mut Vec<Value>) {
        if self.issues_only {
            sql.push_str(" AND c.id IN (SELECT resource_id FROM resource_evidence WHERE ok=0 UNION ALL SELECT value FROM json_each(?))");
            binds.push(
                serde_json::json!(self.inspected_issue_ids)
                    .to_string()
                    .into(),
            );
        }
    }

    pub(crate) fn append_text(&self, sql: &mut String, binds: &mut Vec<Value>, scope: &str) {
        let text = self.text.trim().to_lowercase();
        if !text.is_empty() {
            if text.contains('\0') {
                sql.push_str(&format!(" AND EXISTS(SELECT 1 FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section=c.section AND i.id=c.id AND instr({SEARCH_TEXT},?)>0)"));
                binds.push(text.into());
            } else {
                let (table, token) = text_token(&text);
                sql.push_str(&format!(" AND c.rid IN (SELECT rowid FROM {table} WHERE {table} MATCH ? UNION ALL SELECT p.rid {PENDING_FROM} WHERE {scope} AND instr({SEARCH_TEXT},?)>0)"));
                binds.push(token.into());
                binds.push(text.into());
            }
        }
    }
}

impl Store {
    pub(crate) const CLIP_PROJECTION_READY: &str =
        "NOT EXISTS (SELECT 1 FROM list_pending p WHERE p.section=c.section AND p.id=c.id)";

    /// Predicate for a clipboard or archive card aliased as c. Apply before
    /// LIMIT so a skipped card does not consume a page slot or cursor.
    /// Normal writes rebuild projections in the same transaction. An external
    /// writer can leave a pending row, or a mismatched kind / private tag
    /// under an unchanged timestamp. Never fetch the body to check a card.
    pub(crate) const CURRENT_CLIP_CARD: &str = "
        EXISTS (
            SELECT 1 FROM items raw
            LEFT JOIN item_meta meta USING(section,id)
            WHERE raw.section=c.section AND raw.id=c.id AND raw.kind=c.kind AND raw.updated=c.updated
            AND CASE
                WHEN c.kind='sensitive' THEN c.preview='' AND c.title=clip_public_title(raw.title)
                WHEN lower(c.kind)='sensitive' OR c.title<>raw.title THEN 0
                WHEN meta.tags IS NULL OR meta.tags='[]' THEN 1
                WHEN json_valid(meta.tags) THEN json_type(meta.tags)='array' AND NOT EXISTS (
                    SELECT 1 FROM json_each(meta.tags) t WHERE t.type='text' AND clip_sensitive_tag(t.value))
                ELSE 0
            END
        )";

    // An ordered section walk is efficient for common terms, but will read
    // every card to prove there is no match. Probe at most 257 FTS rowids
    // (never the text) to choose the cheaper plan. The probe is only a hint:
    // the page statement rechecks the entire search in its own snapshot.
    fn sparse_matches(&self, query: &str) -> Result<bool> {
        let text = query.trim();
        if text.is_empty() || text.contains('\0') {
            return Ok(false);
        }
        let (table, token) = text_token(&text.to_lowercase());
        let sql = format!(
            "SELECT NOT EXISTS (SELECT 1 FROM search_text_pending LIMIT 1 OFFSET 256)
             AND NOT EXISTS (SELECT 1 FROM {table} WHERE {table} MATCH ? LIMIT 1 OFFSET 256)"
        );
        Ok(self
            .db
            .prepare_cached(&sql)?
            .query_row([token], |r| r.get(0))?)
    }

    pub(crate) fn page_query(
        &self,
        section: Section,
        filters: &Filters,
        after: Option<&ListCursor>,
        limit: usize,
    ) -> Result<(String, Vec<Value>)> {
        let group = filters.category.strip_prefix(":group:");
        let history_group = section == Section::Clipboard && group.is_some();
        let scoped = if section == Section::Clipboard && filters.category == ":archive" {
            Section::Archive
        } else {
            section
        };
        let library = scoped == Section::Library;
        let counts = filters.copies_first && !library;
        let mut binds = Vec::<Value>::new();
        let mut sql=String::from("SELECT c.id,c.kind,c.title,c.preview,c.groups_text,c.source,c.updated,c.pinned,c.enabled,c.copies,c.sort_key,c.section
            FROM list_cards c ");
        if self.sparse_matches(&filters.text)? {
            // NOT INDEXED still permits exact INTEGER PRIMARY KEY (rid) lookups.
            sql.push_str("NOT INDEXED ");
        }
        sql.push_str("WHERE ");
        if history_group {
            sql.push_str("(c.section='archive' OR (c.section='clip' AND NOT EXISTS(SELECT 1 FROM item_meta a WHERE a.section='archive' AND a.origin=c.id)))");
        } else {
            sql.push_str("c.section=?");
            binds.push(scoped.key().to_owned().into());
        }
        let scope = match (history_group, scoped) {
            (true, _) => "i.section IN ('clip','archive')",
            (_, Section::Library) => "i.section='library'",
            (_, Section::Clipboard) => "i.section='clip'",
            (_, Section::Archive) => "i.section='archive'",
        };
        filters.append_text(&mut sql, &mut binds, scope);
        if let Some(label) = group {
            if library {
                sql.push_str(" AND c.kind IN ('prompt','skill','mcp') AND c.rid IN (SELECT rid FROM list_labels WHERE section='library' AND category='group' AND trim(label)=?)");
            } else if history_group {
                sql.push_str(" AND c.rid IN (SELECT rid FROM list_labels WHERE section IN ('clip','archive') AND category='group' AND label=?)");
            } else {
                sql.push_str(" AND c.rid IN (SELECT rid FROM list_labels WHERE section=? AND category='group' AND label=?)");
                binds.push(scoped.key().to_owned().into());
            }
            binds.push(label.to_owned().into());
        } else {
            match filters.category.as_str() {
                "" | ":archive" => {}
                ":configurable" if library => {
                    sql.push_str(" AND c.kind IN ('prompt','skill','mcp')")
                }
                ":configurable-enabled" if library => {
                    sql.push_str(" AND c.enabled=1 AND c.kind IN ('prompt','skill','mcp')")
                }
                ":configurable-pinned" if library => {
                    sql.push_str(" AND c.pin_key=-1 AND c.kind IN ('prompt','skill','mcp')")
                }
                ":pinned" => sql.push_str(" AND c.pin_key=-1"),
                kind => {
                    sql.push_str(" AND c.kind=?");
                    binds.push(kind.to_owned().into());
                }
            }
        }
        if !library && !filters.computer.is_empty() {
            sql.push_str(" AND c.rid IN (SELECT rid FROM list_labels WHERE section IN ('clip','archive') AND category IN ('origin-computer','origin-device') AND label=?)");
            binds.push(filters.computer.clone().into());
        }
        if !library && !filters.clip_kind.is_empty() {
            sql.push_str(" AND c.kind=?");
            binds.push(filters.clip_kind.clone().into());
        }
        if !library && !filters.rule_id.is_empty() {
            super::clip_rules::filter(&self.db, &mut sql, &mut binds, &filters.rule_id)?;
        }
        if !filters.source.is_empty() || !filters.sources.is_empty() {
            sql.push_str(" AND c.rid IN (SELECT rid FROM list_labels WHERE ");
            if history_group {
                sql.push_str("section IN ('clip','archive')");
            } else {
                sql.push_str("section=?");
                binds.push(scoped.key().to_owned().into());
            }
            if filters.sources.is_empty() {
                sql.push_str(" AND category='source' AND label=?)");
                binds.push(filters.source.clone().into());
            } else {
                let sources = filters
                    .sources
                    .iter()
                    .chain(std::iter::once(&filters.source))
                    .filter(|v| !v.is_empty())
                    .collect::<Vec<_>>();
                sql.push_str(
                    " AND category='source' AND label IN (SELECT value FROM json_each(?)))",
                );
                binds.push(serde_json::to_string(&sources)?.into());
            }
        }
        if library {
            for (dim, value, column) in [
                ("project", &filters.project, "project"),
                ("agent", &filters.agent, "client"),
            ] {
                if !value.is_empty() {
                    sql.push_str(&format!(" AND (c.id IN (SELECT id FROM resource_scope_labels WHERE dimension=? AND value=?) OR c.id IN (SELECT resource_id FROM resource_evidence WHERE {column}=?))"));
                    binds.push(dim.to_owned().into());
                    binds.push(value.clone().into());
                    binds.push(value.clone().into());
                }
            }
            filters.append_issues(&mut sql, &mut binds);
        }
        let clip_order = "c.pin_key,CASE WHEN c.pin_key=0 AND c.sort_key=9223372036854775807 THEN -9223372036854775808 ELSE c.sort_key END,c.time_key,c.id";
        let order = if library {
            "c.sort_key,c.pin_key,c.time_key,c.id"
        } else if counts {
            if history_group {
                "c.pin_key,c.copies_key,c.time_key,c.id,c.section"
            } else {
                "c.pin_key,c.copies_key,c.time_key,c.id"
            }
        } else {
            if history_group {
                "c.pin_key,CASE WHEN c.pin_key=0 AND c.sort_key=9223372036854775807 THEN -9223372036854775808 ELSE c.sort_key END,c.time_key,c.id,c.section"
            } else {
                clip_order
            }
        };
        if let Some(cursor) = after {
            sql.push_str(" AND (");
            sql.push_str(order);
            let places = if history_group {
                ")>(?,?,?,?,?)"
            } else {
                ")>(?,?,?,?)"
            };
            sql.push_str(places);
            if library {
                binds.push(cursor.sort.into());
            }
            binds.push(cursor.pin.into());
            if counts {
                binds.push(cursor.copies.into());
            } else if !library {
                let order = if cursor.pin == 0 && cursor.sort == i64::MAX {
                    i64::MIN
                } else {
                    cursor.sort
                };
                binds.push(order.into());
            }
            binds.push(cursor.time.into());
            binds.push(cursor.id.clone().into());
            if history_group {
                binds.push(cursor.section.key().to_owned().into());
            }
        }
        if !library {
            sql.push_str(" AND ");
            sql.push_str(Self::CLIP_PROJECTION_READY);
            sql.push_str(" AND ");
            sql.push_str(Self::CURRENT_CLIP_CARD);
        }
        sql.push_str(" ORDER BY ");
        sql.push_str(order);
        sql.push_str(" LIMIT ?");
        binds.push((limit.saturating_add(1).min(i64::MAX as usize) as i64).into());
        Ok((sql, binds))
    }
    pub fn page(
        &self,
        section: Section,
        filters: &Filters,
        after: Option<&ListCursor>,
        limit: usize,
    ) -> Result<ListPage> {
        let (sql, binds) = self.page_query(section, filters, after, limit)?;
        let mut stmt = self.db.prepare_cached(&sql)?;
        let mut cursor = None;
        let mut result = Vec::with_capacity(limit.min(128));
        let mut rows = stmt.query(rusqlite::params_from_iter(binds.iter()))?;
        while let Some(r) = rows.next()? {
            if result.len() == limit {
                return Ok(ListPage {
                    rows: result,
                    next: cursor,
                });
            }
            let item = Item {
                section: match r.get_ref(11)?.as_str()? {
                    "clip" => Section::Clipboard,
                    "archive" => Section::Archive,
                    "library" => Section::Library,
                    _ => anyhow::bail!("无法识别的列表分类"),
                },
                id: r.get(0)?,
                kind: r.get(1)?,
                title: r.get(2)?,
                body: r.get(3)?,
                groups: serde_json::from_str(r.get_ref(4)?.as_str()?)?,
                source: r.get(5)?,
                updated: r.get(6)?,
                pinned: r.get(7)?,
                enabled: r.get(8)?,
                copies: r.get(9)?,
            };
            cursor = Some(ListCursor::new(
                item.section,
                item.id.clone(),
                r.get(10)?,
                item.pinned,
                item.copies,
                item.updated,
            ));
            result.push(item);
        }
        Ok(ListPage {
            rows: result,
            next: None,
        })
    }
    #[cfg(test)]
    pub fn list(
        &self,
        section: Section,
        query: &str,
        filter: &str,
        limit: usize,
    ) -> Result<Vec<Item>> {
        self.filtered_list(section, query, filter, "", false, limit)
    }
    #[cfg(test)]
    pub fn filtered_list(
        &self,
        section: Section,
        query: &str,
        filter: &str,
        source: &str,
        sort_copies: bool,
        limit: usize,
    ) -> Result<Vec<Item>> {
        let filter = Filters {
            text: query.to_owned(),
            category: filter.to_owned(),
            source: source.to_owned(),
            copies_first: sort_copies,
            ..Default::default()
        };
        Ok(self.page(section, &filter, None, limit)?.rows)
    }
    pub fn groups(&self, section: Section) -> Result<Vec<String>> {
        if section == Section::Clipboard {
            return super::clip_groups::ordered(&self.db);
        }
        self.labels(section, "group")
    }
    pub(crate) fn history_sources(&self, scope: &str) -> Result<Vec<String>> {
        if scope == ":archive" {
            return self.labels(Section::Archive, "source");
        }
        let mut values = self.sources()?;
        if scope.starts_with(":group:") {
            values.extend(self.labels(Section::Archive, "source")?);
            values.sort();
            values.dedup();
        }
        Ok(values)
    }
    pub fn sources(&self) -> Result<Vec<String>> {
        self.labels(Section::Clipboard, "source")
    }
    fn labels(&self, section: Section, category: &str) -> Result<Vec<String>> {
        let mut stmt=self.db.prepare_cached("SELECT DISTINCT label FROM list_labels WHERE section=?1 AND category=?2 ORDER BY label")?;
        Ok(stmt
            .query_map(params![section.key(), category], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
