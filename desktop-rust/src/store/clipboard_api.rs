mod history;
mod workflows;
pub(crate) use workflows::{DesktopCommand, route as workflow_route};
mod overview;
mod projection;
mod query;
#[cfg(test)]
mod tests;
use chrono::{DateTime, Utc};
pub(crate) use history::history;
pub(crate) use overview::summary;
pub(in crate::store) use projection::{initialize, project, project_fresh, protect_tagged};

pub(crate) const PERMISSION: &str = "dingdong.agentApi.allowClipboardContent";

fn list(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

fn stamp(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(super) const ORDER: &str = "c.pin_key,CASE WHEN c.pinned=1 THEN c.sort_key=9223372036854775807 ELSE c.sort_key<>9223372036854775807 END,c.sort_key,c.time_key,c.id";

pub(in crate::store) fn index_order(db: &rusqlite::Connection) -> anyhow::Result<()> {
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS clip_api_order ON list_cards(section,pin_key,CASE WHEN pinned=1 THEN sort_key=9223372036854775807 ELSE sort_key<>9223372036854775807 END,sort_key,time_key,id)",
    )?;
    Ok(())
}
fn base(section: &str) -> String {
    if section == "clip" {
        format!(
            "WITH base AS (SELECT c.rid FROM list_cards c WHERE c.section=?1 ORDER BY {ORDER} LIMIT 5000) "
        )
    } else {
        "WITH base AS (SELECT rid FROM list_cards WHERE section=?1) ".into()
    }
}
