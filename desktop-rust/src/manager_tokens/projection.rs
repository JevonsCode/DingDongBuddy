use super::{
    counters::Counts,
    data,
    ledger::{self, Batch},
    model::{Coverage, Day, Snapshot, Source, Totals},
    parser::{Event, binary},
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;

pub(super) fn import(
    old: &Connection,
    native: &Connection,
    snapshot: &Snapshot,
    stamp: i64,
) -> Result<()> {
    native.execute_batch(ledger::SCHEMA)?;
    let stored = data::real_table(old, "token_usage_events")?
        && data::has_column(old, "token_usage_events", "raw_exact")?;
    let mut covered = BTreeMap::new();
    if stored {
        let prior = if data::has_column(old, "token_usage_events", "preceding_counter")? {
            "preceding_counter"
        } else {
            "NULL"
        };
        let ambiguous = if data::has_column(old, "token_usage_events", "ambiguous_epoch")? {
            "ambiguous_epoch"
        } else {
            "0"
        };
        let sql = format!(
            "SELECT source,session_hash,event_hash,occurred_at,day,cumulative,raw_total,raw_input,raw_output,raw_cached,raw_write,raw_reasoning,raw_exact,{prior},{ambiguous},delta_total FROM token_usage_events WHERE source IN ('codex','claude-code','pi') ORDER BY source,session_hash,occurred_at"
        );
        let mut q = old.prepare(&sql)?;
        let mut rows = q.query([])?;
        let mut batch = Batch::new(native);
        let mut size = 0;
        while let Some(r) = rows.next()? {
            let source = Source::parse(r.get_ref(0)?.as_str()?).context("旧版计量来源无效")?;
            let session = r.get_ref(1)?.as_str()?;
            let id = r.get_ref(2)?.as_str()?;
            ensure!(
                binary(session).is_some() && binary(id).is_some(),
                "旧版计量事件标识无效"
            );
            let ts: i64 = r.get(3)?;
            ensure!(
                DateTime::from_timestamp_micros(ts).is_some(),
                "旧版计量时间无效"
            );
            let day = data::date(r.get_ref(4)?.as_str()?)?;
            ensure!(
                r.get::<_, i64>(5)? == i64::from(source == Source::Codex),
                "旧版计量模式无效"
            );
            let delta = data::nonnegative(r, 15)?;
            if delta > 0 {
                let entry = covered.entry((day, source)).or_insert((0i64, 0i64));
                entry.0 = entry.0.checked_add(1).context("计量计数超出范围")?;
                entry.1 = entry.1.checked_add(delta).context("计量计数超出范围")?;
            }
            let previous: Option<&str> = match r.get_ref(13)? {
                rusqlite::types::ValueRef::Null => None,
                v => Some(v.as_str()?),
            };
            if let Some(v) = previous {
                ensure!(binary(v).is_some(), "旧版计量前序标识无效");
            }
            batch.observe(
                &Event {
                    source,
                    session: session.to_owned(),
                    id: id.to_owned(),
                    at: ts,
                    previous: previous.map(str::to_owned),
                    totals: Totals {
                        total: data::nonnegative(r, 6)?,
                        input: data::maybe_count(r, 7)?,
                        output: data::maybe_count(r, 8)?,
                        cached: data::maybe_count(r, 9)?,
                        write: data::maybe_count(r, 10)?,
                        reasoning: data::maybe_count(r, 11)?,
                        exact: r.get::<_, i64>(12)? == 1,
                        attribution: true,
                        reported_breakdown: true,
                    },
                },
                Some(day),
                r.get::<_, i64>(14)? == 1,
            )?;
            size += 1;
            if size == 256 {
                batch.finish()?;
                batch = Batch::new(native);
                size = 0;
            }
        }
        batch.finish()?;
    }
    for day in snapshot
        .days
        .iter()
        .filter(|d| d.source != Source::DingDong)
    {
        let complete = covered.get(&(day.day, day.source)) == Some(&(day.events, day.totals.total));
        native.execute("INSERT INTO scan_base_days(day,source,complete,stamp) VALUES(?1,?2,?3,?4) ON CONFLICT(day,source) DO UPDATE SET complete=excluded.complete,stamp=excluded.stamp WHERE scan_base_days.stamp<=excluded.stamp",
            params![day.day.to_string(),day.source.key(),complete,stamp])?;
    }
    Ok(())
}
pub(super) fn include(db: &Connection, result: &mut Snapshot) -> Result<()> {
    if !data::real_table(db, "scan_state")? {
        return Ok(());
    }
    let state: Option<(Option<String>, Option<String>)> = db
        .query_row(
            "SELECT refreshed,coverage FROM scan_state WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((refreshed, coverage)) = state else {
        return Ok(());
    };
    if let Some(at) = refreshed {
        result.refreshed = Some(at)
    }
    if let Some(doc) = coverage {
        let current: Vec<Coverage> = serde_json::from_str(&doc)?;
        result
            .coverage
            .retain(|c| !current.iter().any(|n| n.source == c.source));
        result.coverage.extend(current);
    }
    let mut imported: BTreeMap<(NaiveDate, Source, Option<String>), Day> =
        std::mem::take(&mut result.days)
            .into_iter()
            .map(|v| ((v.day, v.source, v.purpose.clone()), v))
            .collect();
    let mut q=db.prepare("SELECT d.day,d.source,d.counts,b.complete FROM scan_days d LEFT JOIN scan_base_days b ON b.day=d.day AND b.source=d.source ORDER BY d.day,d.source")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let day = data::date(r.get_ref(0)?.as_str()?)?;
        let source = Source::parse(r.get_ref(1)?.as_str()?).context("计量来源无效")?;
        let counts: Counts = serde_json::from_str(r.get_ref(2)?.as_str()?)?;
        let row = counts.into_day(day, source);
        let key = (day, source, None);
        let complete = r.get::<_, Option<bool>>(3)?;
        if complete == Some(false)
            && let Some(old) = imported.get_mut(&key)
        {
            if let Some(live) = row {
                // An aggregate-only backup cannot identify overlap with a replayed transcript.
                // Both totals are evidence. Their larger lower bound avoids counting either twice.
                if live.totals.total > old.totals.total {
                    *old = live;
                }
                old.totals.exact = false;
                old.totals.reported_breakdown = false;
                result.warnings.insert("unverified_legacy_overlap".into());
            }
        } else if let Some(row) = row {
            imported.insert(key, row);
        } else {
            imported.remove(&key);
        }
    }
    result.days = imported.into_values().collect();
    if result.days.iter().any(|r| !r.totals.attribution) {
        result.warnings.insert("daily_attribution_gap".into());
    }
    for (cond, label) in [
        ("source='codex' AND exact=0", "incomplete_cumulative_totals"),
        ("ambiguous=1", "ambiguous_counter_epoch"),
    ] {
        if db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM scan_events WHERE {cond})"),
            [],
            |r| r.get::<_, bool>(0),
        )? {
            result.warnings.insert(label.into());
        }
    }
    Ok(())
}
