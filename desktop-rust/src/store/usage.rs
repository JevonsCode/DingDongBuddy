//! Statistics never change a resource's document, version, search index or sort key.
use anyhow::Result;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn initialize(db: &Connection) -> Result<()> {
    // Existing rows have only a cumulative attempt count and the final outcome.
    // Keep the old visible baseline until the first new receipt for that key.
    let missing = || {
        db.query_row("SELECT NOT EXISTS(SELECT 1 FROM pragma_table_info('resource_evidence') WHERE name='success_count')",[],|r|r.get::<_,bool>(0))
    };
    if missing()? {
        let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
        if missing()? {
            tx.execute_batch(
                "ALTER TABLE resource_evidence ADD COLUMN success_count INTEGER;
                ALTER TABLE resource_evidence ADD COLUMN success_at INTEGER;",
            )?;
        }
        tx.commit()?;
    }
    Ok(())
}

/// Store only the resource ID and the aggregate. One delivery is counted
/// even for an unchanged client manifest, just like the Flutter bridge.
pub(crate) fn record_catalog(db: &Transaction<'_>, active: &Value) -> Result<bool> {
    let ids: Vec<_> = ["prompts", "skills", "mcps", "knowledge"]
        .iter()
        .flat_map(|key| active[*key].as_array().into_iter().flatten())
        .filter_map(|item| item["id"].as_str())
        .collect();
    if ids.is_empty() {
        return Ok(false);
    }
    let now = chrono::Utc::now().timestamp_millis();
    db.prepare_cached("INSERT INTO resource_offers(resource_id,count,at)
        SELECT DISTINCT value,1,?2 FROM json_each(?1) WHERE true
        ON CONFLICT(resource_id) DO UPDATE SET count=resource_offers.count+1,at=max(resource_offers.at,excluded.at)")?
        .execute(params![serde_json::to_string(&ids)?,now])?;
    Ok(true)
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Usage {
    pub offered: i64,
    pub loaded: i64,
    pub invoked: i64,
    pub last_offer: Option<i64>,
    pub last_load: Option<i64>,
    pub last_call: Option<i64>,
}

fn timestamp(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|t| t.timestamp_millis())
}

/// Drive both joins from a bounded, distinct set of IDs. Never scan all
/// receipts or deserialize resource content for a page or a single detail.
pub(crate) fn read(db: &Connection, ids: &str) -> Result<BTreeMap<String, Usage>> {
    let mut stmt=db.prepare_cached("WITH page AS (SELECT DISTINCT value AS id FROM json_each(?1)),
        receipts AS (
           SELECT e.resource_id,
             sum(coalesce(e.success_count,CASE WHEN e.ok THEN e.count END)) FILTER (WHERE e.event='offered') offers,
             sum(coalesce(e.success_count,CASE WHEN e.ok THEN e.count END)) FILTER (WHERE e.event='loaded') loads,
             sum(coalesce(e.success_count,CASE WHEN e.ok THEN e.count END)) FILTER (WHERE e.event='invoked') calls,
             max(coalesce(e.success_at,CASE WHEN e.ok THEN e.at END)) FILTER (WHERE e.event='offered') offer_at,
             max(coalesce(e.success_at,CASE WHEN e.ok THEN e.at END)) FILTER (WHERE e.event='loaded') load_at,
             max(coalesce(e.success_at,CASE WHEN e.ok THEN e.at END)) FILTER (WHERE e.event='invoked') call_at
           FROM page CROSS JOIN resource_evidence e WHERE e.resource_id=page.id
             AND e.event IN ('offered','loaded','invoked') GROUP BY e.resource_id
        )
        SELECT i.id,i.kind,coalesce(o.count,0)+coalesce(r.offers,0),coalesce(r.loads,0),coalesce(r.calls,0),
           o.at,r.offer_at,r.load_at,r.call_at,
           json_extract(m.document,'$.usageCount'),json_extract(m.document,'$.candidateCount'),json_extract(m.document,'$.invocationCount'),
           json_extract(m.document,'$.lastUsedAt'),json_extract(m.document,'$.lastCandidateAt'),json_extract(m.document,'$.lastInvokedAt')
        FROM page CROSS JOIN items i
        LEFT JOIN item_meta m ON m.section='library' AND m.id=i.id
        LEFT JOIN resource_offers o ON o.resource_id=i.id LEFT JOIN receipts r ON r.resource_id=i.id
        WHERE i.section='library' AND i.id=page.id")?;
    let rows = stmt.query_map([ids], |r| {
        let kind = r.get_ref(1)?.as_str()?;
        let count = |i: usize| r.get::<_, i64>(i).ok().filter(|n| *n >= 0);
        let time = |i: usize| r.get_ref(i).ok()?.as_str().ok().and_then(timestamp);
        let used = count(9).unwrap_or_default();
        let used_at = time(12);
        let (offered, last_offer) = match kind {
            "prompt" | "knowledge" => (used, used_at),
            "mcp" => (count(10).unwrap_or(used), time(13).or(used_at)),
            _ => (count(10).unwrap_or_default(), time(13)),
        };
        Ok((
            r.get(0)?,
            Usage {
                offered: offered.saturating_add(r.get(2)?),
                loaded: used.saturating_add(r.get(3)?),
                invoked: count(11).unwrap_or_default().saturating_add(r.get(4)?),
                last_offer: last_offer.max(r.get(5)?).max(r.get(6)?),
                last_load: used_at.max(r.get(7)?),
                last_call: time(14).max(r.get(8)?),
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn one(db: &Connection, id: &str) -> Result<Option<Usage>> {
    Ok(read(db, &serde_json::to_string(&[id])?)?.remove(id))
}

impl Usage {
    /// Overlay only on response copies. Persisting the combined fields
    /// would count the same bridge receipts again after every edit.
    pub(crate) fn apply(self, item: &mut Value) {
        let kind = item["type"].as_str().unwrap_or_default().to_owned();
        let mut set = |key: &str, date: &str, n: i64, at: Option<i64>| {
            item[key] = json!(n);
            if let Some(t) = at.and_then(chrono::DateTime::from_timestamp_millis) {
                item[date] = json!(t.to_rfc3339());
            }
        };
        match kind.as_str() {
            "prompt" | "knowledge" => {
                set("usageCount", "lastUsedAt", self.offered, self.last_offer)
            }
            "skill" => {
                set(
                    "candidateCount",
                    "lastCandidateAt",
                    self.offered,
                    self.last_offer,
                );
                set("usageCount", "lastUsedAt", self.loaded, self.last_load);
            }
            "mcp" => {
                set(
                    "candidateCount",
                    "lastCandidateAt",
                    self.offered,
                    self.last_offer,
                );
                set(
                    "invocationCount",
                    "lastInvokedAt",
                    self.invoked,
                    self.last_call,
                );
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Store, resources::record_evidence};
    #[test]
    fn failed_receipts_keep_the_previous_success_count_and_time() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path(), false)?;
        store.db.execute_batch(r#"INSERT INTO items(section,id,kind,title,body,groups,source,updated)
            VALUES('library','m','mcp','Test','{}','[]','demo',1);
            INSERT INTO item_meta(section,id,document) VALUES('library','m','{"usageCount":5,"lastUsedAt":"2026-01-04T03:00:00+03:00","invocationCount":1}');
            INSERT INTO resource_evidence(resource_id,client,project,event,ok,at,detail,count)
            VALUES('m','qa','','invoked',1,321,'',2),('m','other','','invoked',0,998,'',5);"#)?;
        let stats = || -> Result<_> { Ok(one(&store.db, "m")?.unwrap()) };
        let previous = stats()?;
        assert_eq!(previous.offered, 5);
        assert_eq!(previous.last_offer, timestamp("2026-01-04T00:00:00Z"));
        assert_eq!((previous.invoked, previous.last_call), (3, Some(321)));
        record_evidence(&store.db, "m", "qa", "", "invoked", false, "failed")?;
        assert_eq!(stats()?, previous);
        assert!(!store.evidence("m")?[0].ok);
        record_evidence(&store.db, "m", "qa", "", "invoked", true, "ok")?;
        record_evidence(&store.db, "m", "other", "", "invoked", true, "ok")?;
        let next = stats()?;
        assert_eq!(next.invoked, 5);
        assert!(next.last_call > previous.last_call);
        record_evidence(&store.db, "m", "other", "", "invoked", false, "failed")?;
        assert_eq!(stats()?, next);
        Ok(())
    }
    #[test]
    fn old_receipt_schema_is_upgraded_once_without_resetting_history() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE resource_evidence(ok INTEGER,count INTEGER,at INTEGER);
          INSERT INTO resource_evidence VALUES(1,35,123);",
        )?;
        initialize(&db)?;
        initialize(&db)?;
        assert_eq!(
            db.query_row(
                "SELECT count,at,success_count,success_at FROM resource_evidence",
                [],
                |r| Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?
                ))
            )?,
            (35, 123, None, None)
        );
        Ok(())
    }
}
