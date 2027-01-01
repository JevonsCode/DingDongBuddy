//! A bounded excerpt for local search results. Never replace the action's
//! underlying Item or put the excerpt in a persistent or remote index.
use super::{Item, Section, Store};
use anyhow::Result;
use std::collections::BTreeMap;

const MAX_BODY_BYTES: usize = 1024 * 1024;
#[cfg(test)]
use crate::store::match_context::MAX_LINE_BYTES;

impl Store {
    /// A cancelled page is discarded as a whole. SQLite interruption alone
    /// cannot stop the Rust work between two excerpt queries.
    pub(crate) fn result_context(
        &self,
        rows: &[Item],
        query: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Option<BTreeMap<usize, String>>> {
        if cancelled() {
            return Ok(None);
        }
        let needle = query.trim().to_lowercase();
        let mut found = BTreeMap::new();
        if needle.is_empty() || needle.len() > 256 {
            return Ok(Some(found));
        }
        let mut pending = Vec::new();
        let hit = |value: &str| value.to_lowercase().contains(&needle);
        for (index, item) in rows.iter().enumerate() {
            if cancelled() {
                return Ok(None);
            }
            if !matches!(
                item.kind.as_str(),
                "prompt"
                    | "skill"
                    | "text"
                    | "code"
                    | "json"
                    | "command"
                    | "email"
                    | "path"
                    | "url"
            ) {
                continue;
            }
            if hit(&item.title) {
                continue;
            }
            if let Some(label) = std::iter::once(&item.source)
                .chain(item.groups.iter())
                .find(|s| hit(s))
            {
                if let Some(text) = excerpt(label, &needle) {
                    found.insert(index, text);
                }
                continue;
            }
            // Skill descriptions can replace the body preview. The visible
            // prompt and clipboard projections already explain a prefix hit.
            if (item.section != Section::Library || item.kind == "prompt") && hit(&item.summary()) {
                continue;
            }
            pending.push((
                index,
                item.section.key(),
                &item.id,
                item.updated,
                &item.kind,
            ));
        }
        if pending.is_empty() {
            return Ok(Some(found));
        }
        // One indexed lookup per key in a single statement, streaming bodies
        // without retaining them. Preserve mixed history/archive keys, page
        // offsets, and reject records reclassified under the same id.
        let mut stmt = self.db.prepare_cached(
            "SELECT json_extract(k.value,'$[0]'),m.tags,i.body
             FROM json_each(?1) k
             CROSS JOIN items i ON i.section=json_extract(k.value,'$[1]') AND i.id=json_extract(k.value,'$[2]')
             JOIN list_cards c ON c.section=i.section AND c.id=i.id AND c.kind=i.kind
             LEFT JOIN item_meta m ON i.section=m.section AND i.id=m.id
             WHERE i.updated=json_extract(k.value,'$[3]') AND i.kind=json_extract(k.value,'$[4]')
               AND i.kind NOT IN ('mcp','sensitive','image','file')
               AND length(CAST(i.body AS BLOB))<=?2",
        )?;
        let mut matches = stmt.query((serde_json::to_string(&pending)?, MAX_BODY_BYTES as i64))?;
        while let Some(row) = matches.next()? {
            if cancelled() {
                return Ok(None);
            }
            let index = usize::try_from(row.get::<_, i64>(0)?)?;
            if let Some(raw) = row.get_ref(1)?.as_str_or_null()? {
                let Ok(tags) = serde_json::from_str::<Vec<String>>(raw) else {
                    continue;
                };
                if tags
                    .iter()
                    .any(|t| t.trim().eq_ignore_ascii_case("sensitive"))
                {
                    continue;
                }
                if let Some(tag) = tags.iter().find(|s| hit(s))
                    && let Some(text) = excerpt(tag, &needle)
                {
                    found.insert(index, text);
                    continue;
                }
            }
            let text = row.get_ref(2)?.as_str()?;
            if let Some(line) = excerpt(text, &needle) {
                found.insert(index, line);
            }
        }
        Ok(Some(found))
    }
}

fn excerpt(text: &str, lower_query: &str) -> Option<String> {
    if crate::classify::private_title(text).is_some() {
        return None;
    }
    crate::store::match_context::excerpt(text, lower_query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_excerpt_keeps_original_spelling_and_character_boundaries() {
        let long = format!(
            "{}👨‍👧‍👦 记录： Aurora-方案 \n{}",
            "İ".repeat(400),
            "🌈".repeat(200)
        );
        let line = excerpt(&long, "aurora-").unwrap();
        assert!(line.starts_with('…'));
        assert!(line.contains("👨‍👧‍👦"));
        assert!(line.contains("Aurora-方案"));
        assert!(!line.contains('\n'));
        assert!(line.len() <= MAX_LINE_BYTES + 6);
        assert_eq!(excerpt("短句查找", "查找").as_deref(), Some("短句查找"));
        assert_eq!(excerpt("找不到", "未命中"), None);
    }

    #[test]
    fn sparse_page_offsets_and_repeated_ids_survive_batched_context() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        for (section, kind) in [("clip", "text"), ("archive", "text"), ("library", "prompt")] {
            store.db.execute(
                "INSERT INTO items(section,id,kind,title,body,groups,source,updated)
                 VALUES(?1,'same',?2,'title',?3,'[]','local',9)",
                rusqlite::params![
                    section,
                    kind,
                    format!("{} Aurora-{section}", "前言".repeat(400))
                ],
            )?;
        }
        super::super::refresh(&store.db)?;
        let mut rows = Vec::new();
        for section in [Section::Library, Section::Archive, Section::Clipboard] {
            rows.extend(store.list(section, "", "", 50)?);
        }
        assert_eq!(rows.len(), 3);
        rows.insert(1, rows[0].clone());
        rows[1].updated += 1;
        rows.push(rows[0].clone());
        let results = store.result_context(&rows, "Aurora", || false)?.unwrap();
        assert_eq!(results.keys().copied().collect::<Vec<_>>(), [0, 2, 3, 4]);
        for (index, line) in results {
            assert!(line.contains(&format!("Aurora-{}", rows[index].section.key())));
        }
        let mut calls = 0;
        assert!(
            store
                .result_context(&rows, "Aurora", || {
                    calls += 1;
                    calls == rows.len() + 3
                })?
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn superseded_query_drops_partial_excerpts_and_releases_reader() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path(), false)?;
        for id in ["a", "b", "c"] {
            db.db.execute(
                "INSERT INTO items(section,id,kind,title,body,groups,source,updated)
                 VALUES('clip',?1,'text','title','body','[]','synthetic source',9)",
                [id],
            )?;
        }
        super::super::refresh(&db.db)?;
        let reader = Store::reader(dir.path())?;
        let rows = reader.list(Section::Clipboard, "", "", 50)?;
        assert_eq!(rows.len(), 3);
        let mut checks = 0;
        let cancelled = reader.result_context(&rows, "synthetic", || {
            checks += 1;
            checks == 3
        })?;
        assert!(cancelled.is_none());
        assert_eq!(checks, 3);
        let fresh = reader.result_context(&rows, "source", || false)?.unwrap();
        assert_eq!(fresh.len(), 3);
        Ok(())
    }

    #[test]
    fn snippets_are_ephemeral_bounded_and_only_for_public_content() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path(), false)?;
        let body = format!(
            "{}draft-north-23 内容仍在继续。{}",
            "这是长文。".repeat(165),
            "结尾".repeat(175)
        );
        for (section, id, kind) in [
            ("library", "p", "prompt"),
            ("library", "m", "mcp"),
            ("clip", "a", "text"),
            ("clip", "s", "sensitive"),
            ("clip", "t", "text"),
            ("clip", "u", "text"),
        ] {
            let text = if id == "u" {
                format!("password=masked-example-123\n{body}")
            } else {
                body.clone()
            };
            db.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES(?1,?2,?3,'临时',?4,'[]','测试',9)",
                rusqlite::params![section,id,kind,text])?;
        }
        db.db.execute("INSERT INTO item_meta(section,id,document,tags) VALUES('clip','t','{}','[\" Sensitive \"]')",[])?;
        super::super::refresh(&db.db)?;
        let reader = Store::reader(dir.path())?;
        let mut rows = reader.list(Section::Clipboard, "", "", 50)?;
        rows.extend(reader.list(Section::Library, "", "", 50)?);
        assert_eq!(rows.len(), 6);
        assert!(rows.iter().all(|v| !v.body.contains("draft-north")));
        let hits = reader
            .result_context(&rows, "draft-north", || false)?
            .unwrap();
        assert_eq!(hits.len(), 2);
        for (i, text) in hits {
            assert!(matches!(rows[i].id.as_str(), "p" | "a"));
            assert!(text.contains("draft-north-23"));
            assert!(text.len() <= MAX_LINE_BYTES + 6);
        }
        let index = rows.iter().position(|v| v.id == "a").unwrap();
        db.db.execute(
            "UPDATE items SET kind='sensitive' WHERE section='clip' AND id='a'",
            [],
        )?;
        assert!(
            !reader
                .result_context(&rows, "draft-north", || false)?
                .unwrap()
                .contains_key(&index)
        );
        assert!(
            reader
                .result_context(&rows, "   ", || false)?
                .unwrap()
                .is_empty()
        );
        Ok(())
    }
}
