mod audio;
mod decode;
#[cfg(test)]
mod tests;
use super::Imported;
use anyhow::{Context, Result};
pub(super) use decode::EXTRA_KEYS;
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
pub(super) fn import(
    tx: &Transaction<'_>,
    selected: &Path,
    native: &Path,
    prefs: &BTreeMap<String, Value>,
    report: &mut Imported,
) -> Result<()> {
    let raw = prefs.get(decode::RULES);
    let decoded = raw
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(Value::is_object);

    if raw.is_some() && decoded.is_none() {
        report
            .reminder_warnings
            .push("旧版提醒规则格式无效，修复后可重试。".to_owned());
        return Ok(());
    }

    let relevant = decode::EXTRA_KEYS.iter().any(|k| prefs.contains_key(*k));
    if decoded.is_none() && !relevant {
        return Ok(());
    }

    let rules = decoded.as_ref().unwrap_or(&Value::Null);
    let mut mapped = catalog(tx, selected, native, rules, report);
    let mut known = vec!["completion".to_owned(), "attention".to_owned()];

    for (i, doc) in decode::builtins(rules, prefs).into_iter().enumerate() {
        if decoded.is_none()
            && !(if i == 0 {
                decode::EXTRA_KEYS[..4]
                    .iter()
                    .any(|k| prefs.contains_key(*k))
            } else {
                prefs.contains_key(decode::EXTRA_KEYS[4])
            })
        {
            continue;
        }
        let label = if i == 0 {
            "完成提醒"
        } else {
            "需要处理提醒"
        };
        if !decode::builtin_sound_valid(known[i].as_str(), rules, prefs) && !occupied(tx, &doc)? {
            report
                .reminder_warnings
                .push(format!("{label}的声音类型无效，修复设置后可重试。"));
            continue;
        }
        save_profile(tx, selected, native, doc, label, &mut mapped, report)?;
    }

    for (i, item) in rules["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .take(32)
    {
        if item["id"]
            .as_str()
            .is_some_and(|id| matches!(id.trim(), "completion" | "attention"))
        {
            continue;
        }

        let label = format!("自定义提醒第 {} 项", i + 1);
        let Some(doc) = decode::profile(item) else {
            report
                .reminder_warnings
                .push(format!("{label}格式无效，修复后可重试。"));
            continue;
        };

        let id = doc["id"].as_str().unwrap().to_owned();
        if known.contains(&id) {
            continue;
        }
        known.push(id);
        save_profile(tx, selected, native, doc, &label, &mut mapped, report)?;
    }

    if decoded.is_some()
        && (rules["profiles"].as_array().is_some() || rules["profileOrder"].as_array().is_some())
    {
        store_order(tx, rules, &known)?;
    }

    Ok(())
}
fn occupied(tx: &Transaction<'_>, doc: &Value) -> Result<bool> {
    let id = doc["id"].as_str().expect("id must be a string");
    let marked = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM imported WHERE id=? AND section IN ('legacy-reminder','native-reminder'))",
        [id],
        |r| r.get::<_, bool>(0),
    )?;
    if marked {
        return Ok(true);
    }
    let current = tx
        .query_row(
            "SELECT document FROM reminder_profiles WHERE id=?",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    if let Some(existing) = &current
        && crate::store::reminders::seed_profile(id).as_ref()
            != Some(&serde_json::from_str::<Value>(existing)?)
    {
        return Ok(true);
    }
    let name = doc["name"].as_str().unwrap_or("");
    let name_taken = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM reminder_profiles p WHERE p.id<>?1 AND trim(json_extract(p.document,'$.name'))=?2 AND (NOT EXISTS(SELECT 1 FROM imported i WHERE i.id=p.id AND i.section='legacy-reminder') OR EXISTS(SELECT 1 FROM imported i WHERE i.id=p.id AND i.section='native-reminder')))",
        [id, name],
        |r| r.get::<_, bool>(0),
    )?;
    Ok(name_taken)
}

fn mark(tx: &Transaction<'_>, id: &str) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO imported(section,id) VALUES('legacy-reminder',?)",
        [id],
    )?;
    Ok(())
}

fn store_order(tx: &Transaction<'_>, rules: &Value, known: &[String]) -> Result<()> {
    let mut result: Vec<&str> = Vec::new();
    for id in rules["profileOrder"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(34)
    {
        if known.iter().any(|x| x == id) && !result.contains(&id) {
            result.push(id);
        }
    }
    for id in known {
        if !result.contains(&id.as_str()) {
            result.push(id.as_str());
        }
    }
    tx.execute(
        "INSERT OR IGNORE INTO settings(key,value) VALUES('reminderProfileOrder',?)",
        [serde_json::to_string(&result)?],
    )?;
    Ok(())
}
fn catalog(
    tx: &Transaction<'_>,
    selected: &Path,
    native: &Path,
    rules: &Value,
    report: &mut Imported,
) -> BTreeMap<String, Option<String>> {
    let mut mapping = BTreeMap::new();
    for (i, item) in rules["audioLibrary"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .enumerate()
    {
        let old = item["path"].as_str().unwrap_or("");
        let name = item["name"].as_str().unwrap_or("").trim();
        let pinned = item.get("audioSha256").filter(|v| !v.is_null());
        let declared = pinned.and_then(Value::as_str);
        let outcome = if !old.is_empty()
            && old.encode_utf16().count() <= 4096
            && !name.is_empty()
            && name.encode_utf16().count() <= 64
            && (pinned.is_none() || declared.is_some())
        {
            audio::migrate_entry(tx, selected, native, old, name, declared, Some(item)).ok()
        } else {
            None
        };
        match outcome {
            Some((path, added)) => {
                report.reminder_audio_count += added;
                mapping.entry(old.to_owned()).or_insert(Some(path));
            }
            None => {
                mapping.insert(old.to_owned(), None);
                report.reminder_warnings.push(format!(
                    "铃声库第 {} 项未导入；请修复旧目录中的托管 WAV 后重试。",
                    i + 1
                ));
            }
        }
    }
    mapping
}
fn save_profile(
    tx: &Transaction<'_>,
    selected: &Path,
    native: &Path,
    mut doc: Value,
    label: &str,
    mapped: &mut BTreeMap<String, Option<String>>,
    report: &mut Imported,
) -> Result<()> {
    let id = doc["id"].as_str().context("提醒 ID 无效")?.to_owned();
    if occupied(tx, &doc)? {
        // Keep untouched R6 rows distinguishable from items written by this import.
        tx.execute("INSERT OR IGNORE INTO imported(section,id) SELECT 'native-reminder',?1 WHERE NOT EXISTS (SELECT 1 FROM imported WHERE section='legacy-reminder' AND id=?1)", [&id])?;
        return Ok(());
    }
    if doc["sound"] == "custom" {
        let old = doc["customSoundPath"].as_str().unwrap_or("").to_owned();
        if !mapped.contains_key(&old) {
            let path = audio::migrate(tx, selected, native, &old, "旧版提醒铃声", None)
                .ok()
                .map(|(path, added)| {
                    report.reminder_audio_count += added;
                    path
                });
            mapped.insert(old.clone(), path);
        }
        if let Some(Some(path)) = mapped.get(&old) {
            doc["customSoundPath"] = json!(path);
        } else {
            report
                .reminder_warnings
                .push(format!("{label}的铃声未导入，请修复托管 WAV 后重试。"));
            return Ok(());
        }
    } else {
        doc.as_object_mut().unwrap().remove("customSoundPath");
    }
    tx.execute(
        "INSERT INTO reminder_profiles(id,document) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET document=excluded.document",
        params![id, doc.to_string()],
    )?;
    mark(tx, &id)?;
    report.reminder_count += 1;
    Ok(())
}
