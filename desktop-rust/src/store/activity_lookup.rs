//! Read-only history search. A match is a single recorded notification, even
//! when the inbox normally folds all messages in the conversation into one card.
use super::{Activity, Store};
use anyhow::Result;
use rusqlite::params;

impl Store {
    pub(crate) fn find_activity(
        &self,
        query: &str,
        before: Option<(i64, i64)>,
        limit: usize,
    ) -> Result<Vec<Activity>> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let (stamp, id) = before.unwrap_or((i64::MAX, i64::MAX));
        // Keep the query literal. Only search fields shown on collapsed cards.
        // No prompts, workspace paths, raw session IDs or private detail text.
        let mut statement = self.db.prepare_cached(
            "SELECT a.id, a.source, a.stamp, a.seen, coalesce(r.kind='attention',0),
                coalesce(x.repeats, 1),
                a.message
             FROM activity a
             LEFT JOIN reminder_events r ON r.id=a.id
             LEFT JOIN activity_context x ON x.id=a.id
             WHERE (a.stamp,a.id)<(?2,?3)
               AND (instr(case_fold(a.source),?1)>0 OR instr(case_fold(a.message),?1)>0)
             ORDER BY a.stamp DESC, a.id DESC LIMIT ?4",
        )?;
        Ok(statement
            .query_map(params![needle, stamp, id, i64::try_from(limit)?], |row| {
                let attention = row.get::<_, bool>(4)?;
                let seen = row.get::<_, bool>(3)?;
                // SQLite instr() counts code points in the folded string. It is
                // not a valid offset in the original, for instance after İ.
                // Extract only from matched rows and never use private detail.
                let message = row.get_ref(6)?.as_str()?;
                let summary = if message.chars().nth(220).is_none() {
                    message.to_owned()
                } else {
                    super::match_context::excerpt(message, &needle)
                        .unwrap_or_else(|| message.chars().take(220).collect())
                };
                Ok(Activity {
                    id: row.get(0)?,
                    source: row.get(1)?,
                    stamp: row.get(2)?,
                    seen,
                    attention,
                    repeats: row.get(5)?,
                    summary,
                    entries: 1,
                    unread_request: !seen && attention,
                    request_preview: None,
                    topic: String::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::Store;
    use anyhow::Result;
    use serde_json::json;

    #[test]
    fn lookup_finds_older_events_without_opening_the_current_request() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path(), false)?;
        let record = |message: &str, kind: &str| {
            store.notify(&json!({
                "source":"Codex",
                "conversationId":"hidden-conversation",
                "deliveryId":message,
                "detail":"private detail",
                "kind":kind,"message":message
            }))
        };
        let first = record("完成 15%_Alpha", "completion")?.unwrap();
        record("等待你选择 Beta", "attention")?;
        let last = record("完成 Gamma", "completion")?.unwrap();
        store.db.execute("UPDATE activity SET stamp=55", [])?;
        let reader = Store::reader(temp.path())?;
        assert_eq!(reader.inbox_counts()?, (1, 1));
        assert_eq!(reader.activity_page(None, 20)?.len(), 1);
        assert_eq!(reader.find_activity(" coDEx ", None, 20)?.len(), 3);
        let hit = reader.find_activity("%_alpha", None, 20)?;
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].id, first.id);
        assert_eq!(hit[0].entries, 1);
        assert!(
            reader
                .history_entry(hit[0].id, Some(0))?
                .text
                .contains("Alpha")
        );
        assert_eq!(reader.find_activity("完成", None, 1)?[0].id, last.id);
        assert_eq!(
            reader.find_activity("完成", Some((55, last.id)), 2)?[0].id,
            first.id
        );
        for word in [
            "   ",
            "_Beta",
            "private detail",
            "hidden-conversation",
            "unknown",
        ] {
            assert!(reader.find_activity(word, None, 20)?.is_empty());
        }
        assert_eq!(reader.inbox_counts()?, (1, 1));
        assert!(reader.activity_page(None, 1)?[0].unread_request);
        Ok(())
    }

    #[test]
    fn lookup_preserves_bounded_context_and_paginates_only_matched_rows() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path(), false)?;
        for i in 0..116 {
            let message = if i % 2 == 0 {
                format!("{}深处命中{i} {}", "前".repeat(264), "后".repeat(291))
            } else {
                format!("其他消息 {i}")
            };
            store.db.execute(
                "INSERT INTO activity(source,message,stamp,seen) VALUES('Example',?1,?2,1)",
                (&message, i / 6),
            )?;
        }
        let first = store.find_activity("深处", None, 50)?;
        assert_eq!(first.len(), 50);
        let tail = first.last().unwrap();
        let next = store.find_activity("深处", Some((tail.stamp, tail.id)), 50)?;
        assert_eq!(next.len(), 8);
        for row in first.iter().chain(&next) {
            assert!(row.summary.contains("深处命中"));
            assert!(row.summary.chars().count() <= 221);
        }
        assert!(next[0].id < tail.id);
        Ok(())
    }
    #[test]
    fn lookup_preserves_original_offsets_when_lowercase_expands() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        for repeat in [45, 300] {
            let message = format!("{}👩‍💻目标{}", "İ".repeat(repeat), "远".repeat(300));
            store.db.execute(
                "INSERT INTO activity(source,message,stamp,seen) VALUES('Test',?1,?2,0)",
                (&message, repeat as i64),
            )?;
        }
        let found = store.find_activity("目标", None, 20)?;
        assert_eq!(found.len(), 2);
        for hit in found {
            assert!(hit.summary.contains("👩‍💻目标"), "{}", hit.summary);
            assert!(!hit.seen);
        }
        Ok(())
    }
}
