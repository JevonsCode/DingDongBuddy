//! Flutter kept the last 50 imports beside the resource library. Only merge
//! confirmed upgrades, and never evict a receipt already in the destination.
use super::persist::{self, MAX_HISTORY, Receipt};
use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use rusqlite::Transaction;
use serde::Deserialize;
use std::{io::Read, path::Path};

pub(crate) const HISTORY_FILE: &str = "library-import-history.json";
const LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldReceipt {
    created_at: DateTime<Utc>,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    imported_count: usize,
    #[serde(default)]
    duplicate_ids: Vec<String>,
    #[serde(default)]
    conflict_ids: Vec<String>,
    #[serde(default)]
    online_titles: Vec<String>,
}

impl From<OldReceipt> for Receipt {
    fn from(old: OldReceipt) -> Self {
        // Match the current history policy. Never retain paths, URL query
        // parameters or userinfo from old bundle sources.
        let (kind, source) = match old.kind.as_str() {
            "link" => (
                "link",
                url::Url::parse(&old.source)
                    .ok()
                    .filter(|u| matches!(u.scheme(), "https" | "http"))
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_default(),
            ),
            "device" => ("device", old.source),
            _ => (
                "file",
                old.source
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
            ),
        };
        Self {
            at: old.created_at.to_rfc3339(),
            kind: kind.to_owned(),
            source: source
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect(),
            imported: old.imported_count,
            duplicates: old.duplicate_ids,
            conflicts: old.conflict_ids,
            online: old.online_titles,
            ..Default::default()
        }
    }
}

fn read_legacy(folder: &Path) -> Result<Vec<OldReceipt>> {
    if !folder.join(HISTORY_FILE).try_exists()? {
        return Ok(Vec::new());
    }
    let input = crate::skill_packages::open_selected_child(folder, HISTORY_FILE)?;
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT as usize, "导入历史文件过大");
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

pub(crate) fn import_history(
    tx: &Transaction<'_>,
    folder: &Path,
) -> Result<(usize, Option<&'static str>)> {
    // A damaged optional input can be retried. A database failure must
    // propagate to the outer migration transaction and roll it back.
    let Ok(mut legacy) = read_legacy(folder) else {
        return Ok((0, Some("旧版资源导入历史无法读取，修复后可补导。")));
    };
    if legacy.is_empty() {
        return Ok((0, None));
    }
    legacy.sort_by_key(|r| std::cmp::Reverse(r.created_at));
    let mut current = match persist::receipts(tx) {
        Ok(rows) => rows,
        Err(e) if e.is::<serde_json::Error>() => {
            return Ok((0, Some("当前资源导入历史格式异常，已保留原记录。")));
        }
        Err(e) => return Err(e),
    };
    let mut added = 0;
    let mut full = false;
    for row in legacy {
        let entry = Receipt::from(row);
        if current.iter().any(|v| {
            v.at == entry.at
                && v.kind == entry.kind
                && v.source == entry.source
                && v.imported == entry.imported
                && v.duplicates == entry.duplicates
                && v.conflicts == entry.conflicts
                && v.online == entry.online
        }) {
            continue;
        }
        if current.len() >= MAX_HISTORY {
            full = true;
            break;
        }
        current.push(entry);
        added += 1;
    }
    if added > 0 {
        current.sort_by_cached_key(|v| std::cmp::Reverse(DateTime::parse_from_rfc3339(&v.at).ok()));
        persist::save_receipts(tx, &current)?;
    }
    Ok((
        added,
        full.then_some("资源导入历史已达 50 条，已保留现有记录。"),
    ))
}
