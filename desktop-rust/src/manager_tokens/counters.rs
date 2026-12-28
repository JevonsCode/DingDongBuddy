use anyhow::Result;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::model::{Day, Source, Totals};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Counts {
    pub sums: [i64; 6],
    pub missing: [i64; 5],
    pub inexact: i64,
    pub gaps: i64,
    pub partial: i64,
    pub events: i64,
}

impl Counts {
    pub(super) fn adjust(&mut self, t: &Totals, sign: i64) -> Result<()> {
        if t.total <= 0 {
            return Ok(());
        }

        let add = |n: &mut i64, value: i64| -> Result<()> {
            *n = value
                .checked_mul(sign)
                .and_then(|v| n.checked_add(v))
                .ok_or_else(|| anyhow::anyhow!("计量计数超出范围"))?;
            Ok(())
        };
        add(&mut self.sums[0], t.total)?;
        for (i, v) in [t.input, t.output, t.cached, t.write, t.reasoning]
            .into_iter()
            .enumerate()
        {
            if let Some(n) = v {
                add(&mut self.sums[i + 1], n)?
            } else {
                add(&mut self.missing[i], 1)?
            }
        }
        add(&mut self.inexact, i64::from(!t.exact))?;
        add(&mut self.gaps, i64::from(!t.attribution))?;
        add(&mut self.partial, i64::from(!t.complete()))?;
        add(&mut self.events, 1)?;
        Ok(())
    }

    pub(super) fn into_day(self, day: NaiveDate, source: Source) -> Option<Day> {
        if self.events == 0 {
            return None;
        }

        Some(Day {
            day,
            source,
            purpose: None,
            totals: Totals {
                total: self.sums[0],
                input: if self.missing[0] > 0 {
                    None
                } else {
                    Some(self.sums[1])
                },
                output: if self.missing[1] > 0 {
                    None
                } else {
                    Some(self.sums[2])
                },
                cached: if self.missing[2] > 0 {
                    None
                } else {
                    Some(self.sums[3])
                },
                write: if self.missing[3] > 0 {
                    None
                } else {
                    Some(self.sums[4])
                },
                reasoning: if self.missing[4] > 0 {
                    None
                } else {
                    Some(self.sums[5])
                },
                exact: self.inexact == 0,
                attribution: self.gaps == 0,
                reported_breakdown: self.partial == 0,
            },
            events: self.events,
            partial: self.partial,
        })
    }
}

pub(super) fn merge(a: &Totals, b: &Totals) -> Totals {
    let total = a.total.max(b.total);

    let maximum = |x: Option<i64>, y: Option<i64>| -> Option<i64> {
        match (x, y) {
            (Some(x), Some(y)) => Some(x.max(y)),
            (Some(x), None) => Some(x),
            (None, Some(y)) => Some(y),
            (None, None) => None,
        }
    };

    Totals {
        total,
        input: maximum(a.input, b.input),
        output: maximum(a.output, b.output),
        cached: maximum(a.cached, b.cached),
        write: maximum(a.write, b.write),
        reasoning: maximum(a.reasoning, b.reasoning),
        exact: (a.total == total && a.exact) || (b.total == total && b.exact),
        attribution: true,
        reported_breakdown: true,
    }
}

pub(super) fn delta(current: &Totals, previous: Option<&Totals>) -> Totals {
    let previous = match previous {
        Some(p) => p,
        None => return current.clone(),
    };

    if current.total < previous.total {
        return current.clone();
    }

    let difference = |value: Option<i64>, old: Option<i64>| -> Option<i64> {
        match (value, old) {
            (Some(v), Some(o)) if v >= o => Some(v - o),
            _ => None,
        }
    };

    Totals {
        total: current.total - previous.total,
        input: difference(current.input, previous.input),
        output: difference(current.output, previous.output),
        cached: difference(current.cached, previous.cached),
        write: difference(current.write, previous.write),
        reasoning: difference(current.reasoning, previous.reasoning),
        exact: current.exact && previous.exact,
        attribution: true,
        reported_breakdown: true,
    }
}
