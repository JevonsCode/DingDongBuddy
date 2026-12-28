use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Write;

use anyhow::Result;
use chrono::NaiveDate;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) enum Source {
    Codex,
    Claude,
    Pi,
    DingDong,
}

impl Source {
    #[cfg(test)]
    pub(super) const ALL: [Source; 4] =
        [Source::Codex, Source::Claude, Source::Pi, Source::DingDong];

    pub(super) fn key(&self) -> &'static str {
        match self {
            Source::Codex => "codex",
            Source::Claude => "claude-code",
            Source::Pi => "pi",
            Source::DingDong => "dingdong",
        }
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Source::Codex => "Codex",
            Source::Claude => "Claude Code",
            Source::Pi => "Pi",
            Source::DingDong => "DingDong",
        }
    }

    pub(super) fn parse(s: &str) -> Option<Self> {
        match s {
            "codex" => Some(Source::Codex),
            "claude-code" => Some(Source::Claude),
            "pi" => Some(Source::Pi),
            "dingdong" => Some(Source::DingDong),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Totals {
    pub total: i64,
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub cached: Option<i64>,
    pub write: Option<i64>,
    pub reasoning: Option<i64>,
    pub exact: bool,
    pub attribution: bool,
    pub reported_breakdown: bool,
}

impl Totals {
    pub(super) fn complete(&self) -> bool {
        self.reported_breakdown
            && self.exact
            && self.input.is_some()
            && self.output.is_some()
            && self.cached.is_some()
            && self.write.is_some()
            && self.input.unwrap().checked_add(self.output.unwrap()) == Some(self.total)
            && self.cached.unwrap() <= self.input.unwrap()
            && self.write.unwrap() <= self.input.unwrap()
    }

    pub(super) fn non_cached(&self) -> Option<i64> {
        if !self.complete() {
            return None;
        }
        Some(self.input.unwrap() - self.cached.unwrap() + self.output.unwrap())
    }

    pub(super) fn add(&mut self, other: &Totals) {
        let overflow = self.total.checked_add(other.total).is_none();
        self.total = self.total.saturating_add(other.total);
        self.input = add_opt(self.input, other.input);
        self.output = add_opt(self.output, other.output);
        self.cached = add_opt(self.cached, other.cached);
        self.write = add_opt(self.write, other.write);
        self.reasoning = add_opt(self.reasoning, other.reasoning);
        self.exact = self.exact && other.exact && !overflow;
        self.attribution = self.attribution && other.attribution;
        self.reported_breakdown = self.reported_breakdown && other.complete();
    }

    pub(super) fn zero() -> Self {
        Self {
            total: 0,
            input: Some(0),
            output: Some(0),
            cached: Some(0),
            write: Some(0),
            reasoning: Some(0),
            exact: true,
            attribution: true,
            reported_breakdown: true,
        }
    }
    pub(super) fn amount(&self) -> String {
        let prefix = if !self.attribution {
            "≈ "
        } else if !self.exact {
            "≥ "
        } else {
            ""
        };
        format!("{prefix}{}", display_count(self.total))
    }
}

// UI only. The CSV and serialized model keep their original integer values.
pub(super) fn display_count(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut text = String::with_capacity(digits.len() + 8);
    if value < 0 {
        text.push('−');
    }
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push('\u{202f}');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod count_tests {
    use super::{Totals, display_count};
    #[test]
    fn grouping_preserves_counts_without_rounding_and_marks_estimates() {
        assert_eq!(display_count(12_345_678), "12\u{202f}345\u{202f}678");
        assert_eq!(display_count(999), "999");
        let mut sample = Totals::zero();
        sample.total = 127;
        sample.exact = false;
        assert_eq!(sample.amount(), "≥ 127");
        sample.attribution = false;
        assert_eq!(sample.amount(), "≈ 127");
    }
}

fn add_opt(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(x), Some(y)) => x.checked_add(y),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Day {
    pub day: NaiveDate,
    pub source: Source,
    pub purpose: Option<String>,
    pub totals: Totals,
    pub events: i64,
    pub partial: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Coverage {
    pub source: Source,
    pub availability: String,
    pub files: i64,
    pub malformed: i64,
    pub undated: i64,
    pub pending: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub days: Vec<Day>,
    pub coverage: Vec<Coverage>,
    pub warnings: BTreeSet<String>,
    pub refreshed: Option<String>,
    pub storage_available: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Filters {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub sources: BTreeSet<Source>,
    pub year: i32,
}

pub(super) fn write_csv(
    snapshot: &Snapshot,
    filter: &Filters,
    mut out: impl Write,
) -> Result<usize> {
    let mut selected: Vec<&Day> = snapshot
        .days
        .iter()
        .filter(|row| filter.accepts(row))
        .collect();
    selected.sort_by_key(|day| (day.day, day.source.key(), day.purpose.as_deref()));
    // Diagnostics
    let supported: BTreeSet<&str> = [
        "storage_unavailable",
        "repository_closed",
        "refresh_interrupted",
        "refresh_cancelled",
        "incomplete_cumulative_totals",
        "daily_attribution_gap",
        "ambiguous_counter_epoch",
        "unverified_legacy_overlap",
        "source_unreadable",
        "malformed_usage_rows",
        "missing_event_dates",
        "pending_transcript_tail",
    ]
    .into_iter()
    .collect();

    let mut warnings: BTreeSet<String> = BTreeSet::new();

    let only_internal = filter.sources.len() == 1 && filter.sources.contains(&Source::DingDong);
    for w in &snapshot.warnings {
        if supported.contains(w.as_str())
            && (!only_internal || matches!(w.as_str(), "storage_unavailable" | "repository_closed"))
        {
            warnings.insert(w.clone());
        }
    }

    if !snapshot.storage_available {
        warnings.insert("storage_unavailable".to_string());
    }

    if snapshot.refreshed.is_none() {
        warnings.insert("never_refreshed".to_string());
    }

    for selected_source in filter.sources.iter() {
        if *selected_source == Source::DingDong
            && !snapshot
                .coverage
                .iter()
                .any(|c| c.source == *selected_source)
        {
            continue;
        }

        let coverage: Vec<&Coverage> = snapshot
            .coverage
            .iter()
            .filter(|item| item.source == *selected_source)
            .collect();

        if coverage.is_empty() {
            warnings.insert("coverage_unknown".to_string());
            continue;
        }

        for item in coverage {
            if item.availability == "missing" {
                warnings.insert("source_missing".to_string());
            }
            if item.availability == "unreadable" {
                warnings.insert("source_unreadable".to_string());
            }
            if item.files == 0 && item.source != Source::DingDong {
                warnings.insert("no_importable_logs".to_string());
            }
            if item.malformed > 0 {
                warnings.insert("malformed_usage_rows".to_string());
            }
            if item.undated > 0 {
                warnings.insert("missing_event_dates".to_string());
            }
            if item.pending > 0 {
                warnings.insert("pending_transcript_tail".to_string());
            }
        }
    }

    let diagnostics: Vec<String> = warnings.into_iter().collect();

    // Header
    let header = [
        "date",
        "source",
        "total_tokens",
        "input_tokens",
        "output_tokens",
        "cached_input_tokens",
        "cache_write_input_tokens",
        "reasoning_output_tokens",
        "non_cached_tokens",
        "total_confidence",
        "date_attribution",
        "breakdown_complete",
        "event_count",
        "partial_event_count",
        "coverage_status",
        "coverage_diagnostics",
        "internal_function",
    ];

    let count = selected.len();

    // Write header
    let header_line = header
        .iter()
        .map(|s| cell(s))
        .collect::<Vec<String>>()
        .join(",");
    out.write_all(header_line.as_bytes())?;
    out.write_all(b"\r\n")?;

    // Write rows
    for day in &selected {
        let row = [
            day.day.format("%Y-%m-%d").to_string(),
            day.source.key().to_string(),
            day.totals.total.to_string(),
            day.totals.input.map(|x| x.to_string()).unwrap_or_default(),
            day.totals.output.map(|x| x.to_string()).unwrap_or_default(),
            day.totals.cached.map(|x| x.to_string()).unwrap_or_default(),
            day.totals.write.map(|x| x.to_string()).unwrap_or_default(),
            day.totals
                .reasoning
                .map(|x| x.to_string())
                .unwrap_or_default(),
            day.totals
                .non_cached()
                .map(|x| x.to_string())
                .unwrap_or_default(),
            if day.totals.exact {
                "exact".to_string()
            } else if day.totals.attribution {
                "lower_bound".to_string()
            } else {
                "estimate".to_string()
            },
            if day.totals.attribution {
                "exact".to_string()
            } else {
                "uncertain".to_string()
            },
            if day.totals.complete() {
                "true".to_string()
            } else {
                "false".to_string()
            },
            day.events.to_string(),
            day.partial.to_string(),
            if diagnostics.is_empty() {
                "complete_scan".to_string()
            } else {
                "partial_or_unavailable".to_string()
            },
            diagnostics.join(","),
            day.purpose.clone().unwrap_or_default(),
        ];

        let line = row
            .iter()
            .map(|s| cell(s))
            .collect::<Vec<String>>()
            .join(",");
        out.write_all(line.as_bytes())?;
        out.write_all(b"\r\n")?;
    }

    Ok(count)
}

fn cell(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\r') || value.contains('\n') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

impl Filters {
    pub(super) fn accepts(&self, row: &Day) -> bool {
        self.from <= row.day && row.day <= self.to && self.sources.contains(&row.source)
    }
}
impl Snapshot {
    pub(super) fn empty() -> Self {
        Self {
            days: Vec::new(),
            coverage: Vec::new(),
            warnings: BTreeSet::new(),
            refreshed: None,
            storage_available: true,
        }
    }
}
