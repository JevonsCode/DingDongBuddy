use serde_json::Value;

use super::model::{Day, Totals};

const MAX_SAFE_INTEGER: i64 = 9007199254740991;

fn count(value: Option<&Value>) -> Option<i64> {
    value?
        .as_i64()
        .filter(|n| (0..=MAX_SAFE_INTEGER).contains(n))
}
fn detail(usage: &Value, key: &str, field: &str) -> Option<i64> {
    count(usage.get(key)?.get(field))
}
pub(super) fn parsed(anthropic: bool, usage: &Value) -> Option<Totals> {
    if !usage.is_object() {
        return None;
    }

    let fresh = count(usage.get(if anthropic {
        "input_tokens"
    } else {
        "prompt_tokens"
    }));
    let output = count(usage.get(if anthropic {
        "output_tokens"
    } else {
        "completion_tokens"
    }));

    let cached = if anthropic {
        count(usage.get("cache_read_input_tokens"))
    } else {
        detail(usage, "prompt_tokens_details", "cached_tokens")
    };

    let write = if anthropic {
        count(usage.get("cache_creation_input_tokens"))
    } else {
        Some(0)
    };

    let input = if anthropic {
        fresh
            .zip(cached)
            .zip(write)
            .map(|((fresh, read), write)| fresh + read + write)
    } else {
        fresh
    };

    let explicit = count(usage.get("total_tokens"));
    let exact = explicit.is_some() || (input.is_some() && output.is_some());

    let total = explicit.unwrap_or_else(|| {
        (input.unwrap_or_else(|| {
            if anthropic {
                fresh.unwrap_or(0) + cached.unwrap_or(0) + write.unwrap_or(0)
            } else {
                0
            }
        })) + output.unwrap_or(0)
    });

    let reasoning = if anthropic {
        None
    } else {
        detail(usage, "completion_tokens_details", "reasoning_tokens")
    };

    if [explicit, fresh, output, cached, reasoning]
        .into_iter()
        .all(|n| n.is_none())
        && (!anthropic || write.is_none())
    {
        return None;
    }

    Some(Totals {
        total,
        input,
        output,
        cached,
        write,
        reasoning,
        exact,
        attribution: true,
        reported_breakdown: true,
    })
}

pub(super) fn merge(target: &mut Day, added: &Day) {
    let complete = target.totals.complete();
    target.totals.add(&added.totals);
    target.totals.reported_breakdown &= complete;
    target.events = target.events.saturating_add(added.events);
    target.partial = target.partial.saturating_add(added.partial);
}

/// Accepts the provider's usage object, discarding every field other than numeric counters.
pub(crate) fn record_internal(
    profile: &std::path::Path,
    purpose: &str,
    anthropic: bool,
    usage: &serde_json::Value,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(purpose, "connectionTest" | "resourceSelection"),
        "不支持的计量用途"
    );
    if let Some(totals) = parsed(anthropic, usage) {
        record_on(profile, chrono::Local::now().date_naive(), purpose, totals)?;
    }
    Ok(())
}

pub(super) fn record_on(
    profile: &std::path::Path,
    day: chrono::NaiveDate,
    purpose: &str,
    totals: Totals,
) -> anyhow::Result<()> {
    use rusqlite::{OptionalExtension, TransactionBehavior, params};
    let mut db = super::data::writer(profile)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(super::data::SCHEMA)?;
    let prior: Option<String> = tx
        .query_row(
            "SELECT document FROM native_internal_days WHERE day=?1 AND purpose=?2",
            params![day.to_string(), purpose],
            |r| r.get(0),
        )
        .optional()?;
    let next = Day {
        day,
        source: super::model::Source::DingDong,
        purpose: Some(purpose.into()),
        events: 1,
        partial: i64::from(!totals.complete()),
        totals,
    };
    let combined = if let Some(prior) = prior {
        let mut prior: Day = serde_json::from_str(&prior)?;
        merge(&mut prior, &next);
        prior
    } else {
        next
    };
    tx.execute(
        "INSERT INTO native_internal_days(day,purpose,document) VALUES(?1,?2,?3)
        ON CONFLICT(day,purpose) DO UPDATE SET document=excluded.document",
        params![day.to_string(), purpose, serde_json::to_string(&combined)?],
    )?;
    tx.commit()?;
    Ok(())
}

/// Separating native receipts from optional imported day snapshots makes repeating a migration safe.
pub(super) fn include(
    db: &rusqlite::Connection,
    snapshot: &mut super::model::Snapshot,
) -> anyhow::Result<()> {
    use super::model::{Coverage, Source};
    use std::collections::BTreeMap;
    if !super::data::real_table(db, "native_internal_days")? {
        return Ok(());
    }
    let mut q = db.prepare("SELECT document FROM native_internal_days ORDER BY day,purpose")?;
    let mut rows = q.query([])?;
    let mut pending = BTreeMap::new();
    while let Some(r) = rows.next()? {
        let day: Day = serde_json::from_str(r.get_ref(0)?.as_str()?)?;
        pending.insert((day.day, day.purpose.clone()), day);
    }
    if pending.is_empty() {
        return Ok(());
    }
    if !snapshot
        .coverage
        .iter()
        .any(|c| c.source == Source::DingDong)
    {
        snapshot.coverage.push(Coverage {
            source: Source::DingDong,
            availability: "available".into(),
            files: 0,
            malformed: 0,
            undated: 0,
            pending: 0,
        });
    }
    for day in snapshot
        .days
        .iter_mut()
        .filter(|r| r.source == Source::DingDong)
    {
        if let Some(live) = pending.remove(&(day.day, day.purpose.clone())) {
            merge(day, &live);
        }
    }
    snapshot.days.extend(pending.into_values());
    snapshot.days.sort_by(|a, b| {
        (a.day, a.source.key(), &a.purpose).cmp(&(b.day, b.source.key(), &b.purpose))
    });
    Ok(())
}

/// Import the single display switch independently of provider configuration and credentials.
pub(crate) fn import_inclusion(
    tx: &rusqlite::Transaction<'_>,
    value: Option<&serde_json::Value>,
) -> anyhow::Result<usize> {
    use rusqlite::params;
    use serde::Deserialize;
    const KEY: &str = "tokens.includeInternalInGlobal";
    let Some(value) = value else { return Ok(0) };
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM imported WHERE section='presentation' AND id=?1)",
        [KEY],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(0);
    }
    let exists = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)",
        [KEY],
        |r| r.get::<_, bool>(0),
    )?;
    if exists {
        tx.execute(
            "INSERT OR IGNORE INTO imported(section,id) VALUES('presentation',?1)",
            [KEY],
        )?;
        return Ok(0);
    }
    #[derive(Deserialize)]
    struct Field {
        #[serde(default, rename = "includeInternalInGlobal")]
        value: Option<bool>,
    }
    let enabled = if let Some(text) = value.as_str() {
        anyhow::ensure!(text.len() <= 65536, "旧版用量显示偏好格式无效");
        serde_json::from_str::<Field>(text)
            .map_err(|_| anyhow::anyhow!("旧版用量显示偏好格式无效"))?
            .value
    } else if let Some(fields) = value.as_object() {
        fields
            .get("includeInternalInGlobal")
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| anyhow::anyhow!("旧版用量显示偏好格式无效"))
            })
            .transpose()?
    } else {
        anyhow::bail!("旧版用量显示偏好格式无效")
    };
    let Some(enabled) = enabled else { return Ok(0) };
    let n = tx.execute(
        "INSERT OR IGNORE INTO settings(key,value) VALUES(?1,?2)",
        params![KEY, enabled.to_string()],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO imported(section,id) VALUES('presentation',?1)",
        [KEY],
    )?;
    Ok(n)
}
