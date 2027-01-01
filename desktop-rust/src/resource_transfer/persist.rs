use super::format::{Candidate, content_key};
use crate::store::{Store, refresh_search, resources};
use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    New,
    Duplicate,
    Conflict,
    Online,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Receipt {
    pub(super) at: String,
    #[serde(default)]
    pub(super) kind: String,
    #[serde(default)]
    pub(super) source: String,
    pub(super) imported: usize,
    #[serde(skip)]
    pub(super) inserted_ids: Vec<String>,
    #[serde(skip)]
    pub(super) history_unavailable: bool,
    pub(super) duplicates: Vec<String>,
    pub(super) conflicts: Vec<String>,
    pub(super) online: Vec<String>,
}
#[derive(Debug)]
pub(super) struct Prepared {
    pub(super) rows: Vec<(Candidate, Outcome)>,
    pub(super) new_count: usize,
    pub(super) duplicates: usize,
    pub(super) conflicts: usize,
}

#[derive(Default)]
struct Existing {
    by_id: HashMap<String, [u8; 32]>,
    content: HashSet<[u8; 32]>,
}
impl Existing {
    fn load(db: &Connection) -> Result<Self> {
        let mut existing = Self::default();
        let mut q = db.prepare("SELECT id,kind,body FROM items WHERE section='library'")?;
        let mut result = q.query([])?;
        while let Some(row) = result.next()? {
            let hash = content_key(row.get_ref(1)?.as_str()?, row.get_ref(2)?.as_str()?);
            existing.by_id.insert(row.get(0)?, hash);
            existing.content.insert(hash);
        }
        Ok(existing)
    }
    fn compare(&self, item: &Candidate, key: [u8; 32]) -> Outcome {
        if let Some(old) = self.by_id.get(item.id()) {
            return if *old == key {
                Outcome::Duplicate
            } else {
                Outcome::Conflict
            };
        }
        if !item.local_backup && self.content.contains(&key) {
            return Outcome::Duplicate;
        }
        Outcome::New
    }
    fn classify(&mut self, item: &Candidate) -> Outcome {
        let key = content_key(item.kind(), item.body());
        let outcome = self.compare(item, key);
        if outcome == Outcome::New {
            self.content.insert(key);
            self.by_id.insert(item.id().to_owned(), key);
        }
        outcome
    }
}
pub(super) fn inspect(store: &Store, items: &[Candidate]) -> Result<Vec<Outcome>> {
    // An unchecked row must not affect the preview of any other row.
    // Only the selected set participates in bundle-level deduplication.
    let existing = Existing::load(&store.db)?;
    Ok(items
        .iter()
        .map(|item| {
            if item.link.is_some() {
                Outcome::Online
            } else {
                existing.compare(item, content_key(item.kind(), item.body()))
            }
        })
        .collect())
}
pub(super) fn prepare(
    store: &Store,
    mut items: Vec<Candidate>,
    mut fetch: impl FnMut(&str) -> Result<String>,
) -> Result<Prepared> {
    let mut total = 0usize;
    for item in &mut items {
        if let Some(ref link) = item.link {
            let body = fetch(link)?;
            total = total.saturating_add(body.len());
            ensure!(
                total <= super::files::MAX_BYTES,
                "所选在线资源合计超过 32 MiB，请减少选择"
            );
            item.doc["content"] = Value::String(body);
        }
    }
    let mut existing = Existing::load(&store.db)?;
    // Classify and count once off the UI thread, even for very large bundles.
    let (mut new_count, mut duplicates, mut conflicts) = (0, 0, 0);
    let rows = items
        .into_iter()
        .map(|item| {
            let outcome = existing.classify(&item);
            match outcome {
                Outcome::New => new_count += 1,
                Outcome::Duplicate => duplicates += 1,
                Outcome::Conflict => conflicts += 1,
                Outcome::Online => anyhow::bail!("尚未复核在线资源"),
            }
            Ok((item, outcome))
        })
        .collect::<Result<_>>()?;
    Ok(Prepared {
        rows,
        new_count,
        duplicates,
        conflicts,
    })
}
type Conditions = BTreeSet<(String, String, String)>;
fn conditions(rules: &[Value]) -> Conditions {
    rules
        .iter()
        .map(|r| {
            (
                r["field"].as_str().unwrap_or_default().to_string(),
                r["operator"].as_str().unwrap_or_default().to_string(),
                r["value"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}
fn local_groups(db: &Connection) -> Result<BTreeMap<Conditions, String>> {
    let mut groups = BTreeMap::new();
    let mut q = db.prepare("SELECT id,rules FROM trigger_groups ORDER BY id")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let rules: Vec<Value> = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
        groups.entry(conditions(&rules)).or_insert(row.get(0)?);
    }
    Ok(groups)
}
fn insert(
    db: &Connection,
    item: &Candidate,
    groups: &mut BTreeMap<Conditions, String>,
) -> Result<()> {
    // The main text belongs to items.body. Avoid a second copy in item_meta.
    let mut doc = Value::Object(
        item.doc
            .as_object()
            .unwrap()
            .iter()
            .filter(|(key, _)| key.as_str() != "content")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    if item.review && !item.rules.is_empty() {
        let set = conditions(&item.rules);
        let group = if let Some(id) = groups.get(&set) {
            id.clone()
        } else {
            let id: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
            db.execute(
                "INSERT INTO trigger_groups(id,name,rules) VALUES(?1,?2,?3)",
                params![id, item.title(), serde_json::to_string(&item.rules)?],
            )?;
            groups.insert(set, id.clone());
            id
        };
        doc["triggerGroupIds"] = json!([group]);
        doc["enabled"] = json!(false);
    }
    let mut labels = Vec::new();
    for name in doc["group"].as_str().into_iter().chain(
        doc["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    ) {
        if !name.is_empty() && !labels.contains(&name) {
            labels.push(name);
        }
    }
    let stamp = DateTime::parse_from_rfc3339(doc["updatedAt"].as_str().unwrap_or_default())?
        .timestamp_millis();
    db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies) VALUES('library',?1,?2,?3,?4,?5,'本地',?6,?7,?8,1)",
        params![item.id(),item.kind(),item.title(),item.body(),serde_json::to_string(&labels)?,stamp,doc["pinned"].as_bool().unwrap_or(false),doc["enabled"].as_bool().unwrap_or(true)])?;
    db.execute(
        "INSERT INTO item_meta(section,id,document,tags) VALUES('library',?1,?2,?3)",
        params![
            item.id(),
            serde_json::to_string(&doc)?,
            serde_json::to_string(&doc["tags"])?
        ],
    )?;
    resources::project(db, item.id())?;
    Ok(())
}
pub(super) const HISTORY: &str = "resource_bundle_history_v2";
pub(super) const MAX_HISTORY: usize = 50;
pub(super) fn receipts(db: &Connection) -> Result<Vec<Receipt>> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM settings WHERE key=?", [HISTORY], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(serde_json::from_str(raw.as_deref().unwrap_or("[]"))?)
}
pub(super) fn save_receipts(db: &Connection, history: &[Receipt]) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)",
        params![HISTORY, serde_json::to_string(history)?],
    )?;
    Ok(())
}
pub(super) fn history(store: &Store) -> Result<Vec<Receipt>> {
    receipts(&store.db)
}
#[cfg(test)]
pub(super) fn commit(store: &Store, plan: &Prepared) -> Result<Receipt> {
    commit_from(store, plan, "file", "JSON 文件")
}
pub(super) fn commit_from(
    store: &Store,
    plan: &Prepared,
    kind: &str,
    source: &str,
) -> Result<Receipt> {
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let mut existing = Existing::load(&tx)?;
    let mut groups = if plan
        .rows
        .iter()
        .any(|(item, out)| item.review && !item.rules.is_empty() && *out == Outcome::New)
    {
        local_groups(&tx)?
    } else {
        BTreeMap::new()
    };
    let mut receipt = Receipt {
        at: Utc::now().to_rfc3339(),
        kind: kind.into(),
        source: source.into(),
        ..Default::default()
    };
    for (item, proposed) in &plan.rows {
        if item.link.is_some() {
            receipt.online.push(item.title().to_string())
        }
        // Only rows the user reviewed as new may be inserted. A concurrent
        // deletion must never turn a displayed skip into an unapproved write.
        let effective = if *proposed == Outcome::New {
            existing.classify(item)
        } else {
            *proposed
        };
        match effective {
            Outcome::New => {
                insert(&tx, item, &mut groups)?;
                if let Some(package) = &item.recovery {
                    super::recovery::restore(&tx, &store.dir, item, package)?;
                }
                receipt.imported += 1;
                receipt.inserted_ids.push(item.id().to_string());
            }
            Outcome::Duplicate => receipt.duplicates.push(item.id().to_owned()),
            Outcome::Conflict => receipt.conflicts.push(item.id().to_owned()),
            Outcome::Online => anyhow::bail!("尚未复核在线资源"),
        }
    }
    if receipt.imported > 0 {
        refresh_search(&tx)?;
    }
    match receipts(&tx) {
        Ok(mut history) => {
            history.insert(0, receipt.clone());
            history.truncate(MAX_HISTORY);
            save_receipts(&tx, &history)?;
        }
        // Keep unreadable history intact instead of overwriting it with a
        // single receipt. This does not invalidate a successful resource import.
        Err(e) if e.is::<serde_json::Error>() => receipt.history_unavailable = true,
        Err(e) => return Err(e),
    }
    tx.commit()?;
    Ok(receipt)
}
