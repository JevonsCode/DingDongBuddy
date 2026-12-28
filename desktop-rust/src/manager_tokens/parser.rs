use super::model::{Source, Totals};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn binary(value: &str) -> Option<Vec<u8>> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).ok())
        .collect()
}
pub(super) struct Event {
    pub source: Source,
    pub session: String,
    pub id: String,
    pub at: i64,
    pub totals: Totals,
    pub previous: Option<String>,
}
pub(super) struct Parser {
    pub session: String,
    pub previous: Option<String>,
    pub malformed: i64,
    pub undated: i64,
}
fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str().filter(|v| !v.is_empty())
}
fn usable_micros(us: i64) -> Option<i64> {
    let utc = DateTime::<Utc>::from_timestamp_micros(us)?;
    if !(0..=10000).contains(&utc.year()) {
        return None;
    }
    (0..=9999)
        .contains(&utc.with_timezone(&Local).year())
        .then_some(us)
}
fn at(value: &Value) -> Option<i64> {
    if let Some(s) = value.as_str() {
        if let Ok(t) = DateTime::parse_from_rfc3339(s) {
            return usable_micros(t.timestamp_micros());
        }
        let naive = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
            .iter()
            .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
            .or_else(|| {
                NaiveDate::parse_from_str(s, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)
            })?;
        return Local
            .from_local_datetime(&naive)
            .earliest()
            .and_then(|t| usable_micros(t.timestamp_micros()));
    }
    let n = value.as_f64().filter(|n| n.is_finite() && *n >= 0.)?;
    let us = if n >= 1e14 {
        n
    } else if n >= 1e11 {
        n * 1e3
    } else {
        n * 1e6
    };
    usable_micros(us as i64)
}
fn integer(value: &Value) -> Option<i64> {
    let n = value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .or_else(|| {
            let n = value.as_f64()?;
            (n.is_finite() && n.fract() == 0.).then_some(n as i64)
        })?;
    (0..=0x1fffffffffffff).contains(&n).then_some(n)
}
impl Parser {
    pub(super) fn parse(&mut self, source: Source, line: &[u8]) -> Option<Event> {
        let json: Value = match serde_json::from_slice(line) {
            Ok(v) if matches!(v, Value::Object(_)) => v,
            _ => {
                self.malformed += 1;
                return None;
            }
        };
        let ty = text(&json, "type").unwrap_or("null");
        let p = &json["payload"];
        let m = &json["message"];
        if source == Source::Codex && ty == "session_meta" {
            if let Some(id) = text(p, "id") {
                let next = hash(format!("codex:session:{id}").as_bytes());
                if next != self.session {
                    self.previous = None;
                }
                self.session = next;
            }
            return None;
        }
        if source == Source::Pi && ty == "session" {
            if let Some(id) = text(&json, "id") {
                self.session = hash(format!("pi:session:{id}").as_bytes());
            }
            return None;
        }
        if source == Source::Claude
            && let Some(id) = text(&json, "sessionId")
        {
            self.session = hash(
                format!(
                    "claude-code:session:{id}:agent:{}",
                    text(&json, "agentId").unwrap_or("")
                )
                .as_bytes(),
            );
        }
        let usage = match source {
            Source::Codex if ty == "event_msg" && p["type"] == "token_count" => {
                &p["info"]["total_token_usage"]
            }
            Source::Claude if ty == "assistant" => &m["usage"],
            Source::Pi
                if ty == "message"
                    && matches!(text(m, "role"), Some("assistant" | "toolResult")) =>
            {
                &m["usage"]
            }
            Source::Pi if matches!(ty, "compaction" | "branch_summary") => &json["usage"],
            _ => return None,
        };
        if !usage.is_object() {
            return None;
        }
        let Some(time) = at(&json["timestamp"])
            .or_else(|| at(&m["timestamp"]))
            .or_else(|| at(&p["timestamp"]))
        else {
            self.undated += 1;
            return None;
        };
        let Some(totals) = read_counts(source, usage) else {
            self.malformed += 1;
            return None;
        };
        let identity = if source == Source::Codex {
            format!("{}:{time}:{}", self.session, totals.total)
        } else {
            let id = if source == Source::Claude {
                text(&json, "requestId")
                    .or_else(|| text(m, "id"))
                    .or_else(|| text(&json, "uuid"))
            } else {
                text(&json, "id").or_else(|| text(m, "id"))
            };
            id.map(|v| format!("{}:response:{v}", self.session))
                .unwrap_or_else(|| {
                    let fields = [
                        totals.input,
                        totals.output,
                        totals.cached,
                        totals.write,
                        totals.reasoning,
                    ]
                    .map(|i| i.map_or_else(|| "null".into(), |n| n.to_string()))
                    .join(":");
                    format!(
                        "{}:{time}:{ty}:{}:{fields}:{}",
                        self.session, totals.total, totals.exact
                    )
                })
        };
        let id = hash(format!("{}:{identity}", source.key()).as_bytes());
        let previous = if source == Source::Codex {
            let prev = self.previous.replace(id.clone());
            prev.filter(|v| v != &id)
        } else {
            None
        };
        Some(Event {
            source,
            session: self.session.clone(),
            id,
            at: time,
            totals,
            previous,
        })
    }
}
fn read_counts(source: Source, usage: &Value) -> Option<Totals> {
    if !usage.is_object() {
        return None;
    }

    let get_int = |v: &Value, key: &str| integer(&v[key]);
    let codex = source == Source::Codex;
    let pi = source == Source::Pi;

    let fresh = get_int(usage, if pi { "input" } else { "input_tokens" });
    let output = get_int(usage, if pi { "output" } else { "output_tokens" });
    let cached = get_int(
        usage,
        if pi {
            "cacheRead"
        } else if codex {
            "cached_input_tokens"
        } else {
            "cache_read_input_tokens"
        },
    );

    let write = if codex {
        if usage.get("cache_write_input_tokens").is_some() {
            get_int(usage, "cache_write_input_tokens")
        } else {
            Some(0)
        }
    } else {
        get_int(
            usage,
            if pi {
                "cacheWrite"
            } else {
                "cache_creation_input_tokens"
            },
        )
    };

    let reasoning = get_int(
        usage,
        if pi {
            "reasoning"
        } else {
            "reasoning_output_tokens"
        },
    );

    let input = if codex {
        fresh
    } else {
        fresh
            .zip(cached)
            .zip(write)
            .map(|((fresh, cached), write)| fresh + cached + write)
    };

    let reported = get_int(usage, if pi { "totalTokens" } else { "total_tokens" });

    let components_complete = input.is_some() && output.is_some();
    let known_total = (fresh.unwrap_or(0))
        + (output.unwrap_or(0))
        + if codex {
            0
        } else {
            cached.unwrap_or(0) + write.unwrap_or(0)
        };

    let total = reported.unwrap_or(known_total);

    if reported.is_none()
        && fresh.is_none()
        && output.is_none()
        && cached.is_none()
        && write.is_none()
    {
        return None;
    }

    let exact = reported.is_some() || components_complete;
    let attribution = true;
    let reported_breakdown = true;

    let reasoning_out = reasoning.filter(|r| output.is_none_or(|out| *r <= out));

    Some(Totals {
        total,
        input,
        output,
        cached,
        write,
        reasoning: reasoning_out,
        exact,
        attribution,
        reported_breakdown,
    })
}
