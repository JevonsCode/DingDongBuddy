use super::{
    counters::{self, Counts},
    model::{Source, Totals},
    parser::{Event, binary},
};
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Local, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

pub(super) const SCHEMA: &str = include_str!("scan.sql");
// Compact numeric tuples keep per-observation storage proportional to the counters.
#[derive(Serialize, Deserialize)]
struct Packed(
    i64,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    bool,
    bool,
);
fn pack(t: &Totals) -> Result<String> {
    Ok(serde_json::to_string(&Packed(
        t.total,
        t.input,
        t.output,
        t.cached,
        t.write,
        t.reasoning,
        t.exact,
        t.attribution,
    ))?)
}
fn unpack(s: &str) -> Result<Totals> {
    let Packed(total, input, output, cached, write, reasoning, exact, attribution) =
        serde_json::from_str(s)?;
    Ok(Totals {
        total,
        input,
        output,
        cached,
        write,
        reasoning,
        exact,
        attribution,
        reported_breakdown: true,
    })
}
struct Existing {
    raw: String,
    ts: i64,
    day: String,
    prior: Option<Vec<u8>>,
    ambiguous: bool,
}
pub(super) struct Batch<'a> {
    db: &'a Connection,
    changed: BTreeSet<(Source, Vec<u8>, i64)>,
    sums: BTreeMap<(String, Source), Counts>,
}
impl<'a> Batch<'a> {
    pub(super) fn new(db: &'a Connection) -> Self {
        Self {
            db,
            changed: BTreeSet::new(),
            sums: BTreeMap::new(),
        }
    }
    fn counts(&mut self, day: &str, source: Source, t: &Totals, sign: i64) -> Result<()> {
        if t.total <= 0 {
            return Ok(());
        }
        let key = (day.to_owned(), source);
        let stored = match self.sums.entry(key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let doc: Option<String> = self
                    .db
                    .query_row(
                        "SELECT counts FROM scan_days WHERE day=?1 AND source=?2",
                        params![day, source.key()],
                        |r| r.get(0),
                    )
                    .optional()?;
                entry.insert(
                    doc.as_deref()
                        .map(serde_json::from_str)
                        .transpose()?
                        .unwrap_or_default(),
                )
            }
        };
        stored.adjust(t, sign)
    }
    fn set_delta(&mut self, source: Source, id: &[u8], day: &str, next: &Totals) -> Result<()> {
        let (old_day, stored): (Option<String>, Option<String>) = self.db.query_row(
            "SELECT delta_day,delta FROM scan_events WHERE source=?1 AND h=?2",
            params![source.key(), id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let doc = pack(next)?;
        if old_day.as_deref() == Some(day) && stored.as_deref() == Some(&doc) {
            return Ok(());
        }
        if let (Some(was), Some(old)) = (old_day, stored) {
            self.counts(&was, source, &unpack(&old)?, -1)?
        }
        self.counts(day, source, next, 1)?;
        self.db.execute(
            "UPDATE scan_events SET delta=?3,delta_day=?4 WHERE source=?1 AND h=?2",
            params![source.key(), id, doc, day],
        )?;
        Ok(())
    }
    pub(super) fn observe(
        &mut self,
        event: &Event,
        original_day: Option<NaiveDate>,
        ambiguous: bool,
    ) -> Result<bool> {
        let source = event.source;
        let id = binary(&event.id).context("计量事件标识无效")?;
        let session = binary(&event.session).context("计量会话标识无效")?;
        let prior = event
            .previous
            .as_deref()
            .map(|p| binary(p).context("计量前序标识无效"))
            .transpose()?;
        let old = self
            .db
            .query_row(
                "SELECT raw,ts,day,prior,ambiguous FROM scan_events WHERE source=?1 AND h=?2",
                params![source.key(), id],
                |r| {
                    Ok(Existing {
                        raw: r.get(0)?,
                        ts: r.get(1)?,
                        day: r.get(2)?,
                        prior: r.get(3)?,
                        ambiguous: r.get(4)?,
                    })
                },
            )
            .optional()?;
        let mut day = match original_day {
            Some(d) => d,
            None => DateTime::from_timestamp_micros(event.at)
                .context("计量时间无效")?
                .with_timezone(&Local)
                .date_naive(),
        }
        .to_string();
        let mut ts = event.at;
        let mut raw = event.totals.clone();
        let mut ambiguous = ambiguous;
        if let Some(old) = old {
            let existing = unpack(&old.raw)?;
            raw = counters::merge(&existing, &raw);
            if old.ts >= ts {
                day = old.day;
                ts = old.ts;
            }
            ambiguous |= old.ambiguous
                || (source == Source::Codex
                    && prior.is_some()
                    && old.prior.is_some()
                    && prior != old.prior);
            if raw == existing
                && ts == old.ts
                && (old.prior.is_some() || prior.is_none())
                && ambiguous == old.ambiguous
            {
                return Ok(false);
            }
            if source == Source::Codex && old.ts != ts {
                self.changed.insert((source, session.clone(), old.ts));
            }
            self.db.execute("UPDATE scan_events SET ts=?3,day=?4,prior=coalesce(prior,?5),ambiguous=?6,raw=?7,exact=?8 WHERE source=?1 AND h=?2",
                params![source.key(),id,ts,day,prior,ambiguous,pack(&raw)?,raw.exact])?;
        } else {
            self.db.execute("INSERT INTO scan_events(source,h,session,ts,day,prior,ambiguous,exact,raw) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",params![source.key(),id,session,ts,day,prior,ambiguous,raw.exact,pack(&raw)?])?;
        }
        if source == Source::Codex {
            self.changed.insert((source, session, ts));
        } else {
            self.set_delta(source, &id, &day, &raw)?
        }
        Ok(true)
    }
    fn recalc(&mut self, source: Source, session: &[u8], id: &[u8]) -> Result<()> {
        let (ts, ord, day, raw): (i64, i64, String, String) = self.db.query_row(
            "SELECT ts,ord,day,raw FROM scan_events WHERE source=?1 AND h=?2",
            params![source.key(), id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let now = unpack(&raw)?;
        if !now.exact {
            return self.set_delta(source, id, &day, &Totals::zero());
        }
        let prev:Option<(i64,String)>=self.db.query_row("SELECT ts,raw FROM scan_events WHERE source=?1 AND session=?2 AND exact=1 AND (ts,ord,h)<(?3,?4,?5) ORDER BY ts DESC,ord DESC,h DESC LIMIT 1",
            params![source.key(),session,ts,ord,id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let previous = prev.as_ref().map(|(_, raw)| unpack(raw)).transpose()?;
        let before = prev.as_ref().map_or(i64::MIN, |(time, _)| *time);
        let mut delta = counters::delta(&now, previous.as_ref());
        let (partial,ambiguous):(bool,bool)=self.db.query_row(
           "SELECT EXISTS(SELECT 1 FROM scan_events WHERE source=?1 AND session=?2 AND exact=0 AND ts<=?3 AND ts>?4),
                   EXISTS(SELECT 1 FROM scan_events WHERE source=?1 AND session=?2 AND ambiguous=1 AND ts<=?3 AND ts>=?4)",
           params![source.key(),session,ts,before],|r|Ok((r.get(0)?,r.get(1)?)))?;
        delta.attribution = !(partial || ambiguous);
        delta.exact &= !ambiguous;
        self.set_delta(source, id, &day, &delta)
    }
    fn repair(&mut self, source: Source, session: &[u8], ts: i64) -> Result<()> {
        let p = params![source.key(), session, ts];
        let tied:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM scan_events WHERE source=?1 AND session=?2 AND ts=?3 LIMIT 1 OFFSET 1)",p,|r|r.get(0))?;
        if tied {
            self.db.execute("WITH RECURSIVE sequence(h,ordinal) AS MATERIALIZED (
                SELECT e.h,0 FROM scan_events e LEFT JOIN scan_events p ON p.source=e.source AND p.h=e.prior
                WHERE e.source=?1 AND e.session=?2 AND e.ts=?3 AND (p.h IS NULL OR p.ts<>e.ts)
                UNION ALL SELECT c.h,s.ordinal+1 FROM sequence s JOIN scan_events c ON c.prior=s.h
                WHERE c.source=?1 AND c.session=?2 AND c.ts=?3 AND s.ordinal<256)
                UPDATE scan_events SET ord=coalesce((SELECT max(ordinal) FROM sequence WHERE h=scan_events.h),0)
                WHERE source=?1 AND session=?2 AND ts=?3",p)?;
        }
        let mut stmt = self.db.prepare(
            "SELECT h FROM scan_events WHERE source=?1 AND session=?2 AND ts=?3 ORDER BY ord,h",
        )?;
        let mut rows = stmt.query(p)?;
        while let Some(r) = rows.next()? {
            let id: Vec<u8> = r.get(0)?;
            self.recalc(source, session, &id)?;
        }
        let next:Option<Vec<u8>>=self.db.query_row("SELECT h FROM scan_events WHERE source=?1 AND session=?2 AND ts>?3 AND exact=1 ORDER BY ts,ord,h LIMIT 1",p,|r|r.get(0)).optional()?;
        if let Some(id) = next {
            self.recalc(source, session, &id)?;
        }
        Ok(())
    }
    pub(super) fn finish(mut self) -> Result<()> {
        for (source, session, ts) in std::mem::take(&mut self.changed) {
            self.repair(source, &session, ts)?;
        }
        for ((day, source), counts) in self.sums {
            if counts.events < 0 {
                return Err(anyhow!("计量索引需要重试"));
            }
            self.db.execute("INSERT INTO scan_days(day,source,counts) VALUES(?1,?2,?3) ON CONFLICT(day,source) DO UPDATE SET counts=excluded.counts",params![day,source.key(),serde_json::to_string(&counts)?])?;
        }
        Ok(())
    }
}
