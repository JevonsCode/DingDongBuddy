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
    upgrade: bool,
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
    let source = audio::Source {
        selected,
        native,
        upgrade,
    };
    let mut mapped = catalog(tx, source, rules, report);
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
        save_profile(tx, source, doc, label, &mut mapped, report)?;
    }

    // Flutter's explicit completion switch predates the focus-only gate.
    // The profile's default enabled=true is not evidence of user intent.
    // On a retry, require the imported profile to still be enabled and
    // untouched. Never override a saved focus preference, including true.
    if upgrade && prefs.get("dingdong.agentActivity.notifyCompletions") == Some(&Value::Bool(true))
    {
        report.presentation_count += tx.execute(
            "INSERT OR IGNORE INTO settings(key,value)
             SELECT ?1,'false' FROM reminder_profiles r
             WHERE r.id='completion' AND json_type(r.document,'$.enabled')='true'
             AND EXISTS (SELECT 1 FROM imported WHERE section='legacy-reminder' AND id=r.id)
             AND NOT EXISTS (SELECT 1 FROM imported WHERE section='native-reminder' AND id=r.id)",
            [crate::store::reminder_timing::ATTENTION_ONLY],
        )?;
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
        save_profile(tx, source, doc, &label, &mut mapped, report)?;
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
        "INSERT OR IGNORE INTO imported(section,id) VALUES('legacy-reminder',?1),('legacy-reminder-audio-v2',?1)",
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
    source: audio::Source<'_>,
    rules: &Value,
    report: &mut Imported,
) -> BTreeMap<String, Option<String>> {
    let mut mapping = BTreeMap::new();
    let mut items: Vec<_> = rules["audioLibrary"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .enumerate()
        .collect();
    if source.upgrade {
        // Deduplicate identical bytes while retaining the user's own local name.
        items.sort_by_key(|(_, item)| public_voice(item, "path", source.selected));
    }
    for (i, item) in items {
        let old = item["path"].as_str().unwrap_or("");
        let key = mapping_key(source, old);
        let name = item["name"].as_str().unwrap_or("").trim();
        let pinned = item.get("audioSha256").filter(|v| !v.is_null());
        let declared = pinned.and_then(Value::as_str);
        let outcome = if key.is_some()
            && !name.is_empty()
            && name.encode_utf16().count() <= 64
            && (pinned.is_none() || declared.is_some())
        {
            audio::migrate_entry(tx, source, old, name, declared, Some(item)).ok()
        } else {
            None
        };
        match (key, outcome) {
            (Some(key), Some((path, added))) => {
                report.reminder_audio_count += added;
                mapping.entry(key.to_owned()).or_insert(Some(path));
            }
            (key, _) => {
                if let Some(key) = key {
                    mapping.insert(key.to_owned(), None);
                }
                report.reminder_warnings.push(format!(
                    "铃声库第 {} 项未导入；请修复旧目录中的托管 WAV 后重试。",
                    i + 1
                ));
            }
        }
    }
    mapping
}

fn mapping_key<'a>(source: audio::Source<'_>, old: &'a str) -> Option<&'a str> {
    let (name, _) = audio::managed_name(old, source.selected).ok()?;
    // A public download may have both an absolute and a relocated reference.
    // Both must respect the catalog's pinned digest, even if validation failed.
    Some(if source.upgrade && name.starts_with("voice-") {
        name
    } else {
        old
    })
}

fn public_voice(item: &Value, key: &str, selected: &Path) -> bool {
    item[key]
        .as_str()
        .and_then(|old| audio::managed_name(old, selected).ok())
        .is_some_and(|(name, _)| name.starts_with("voice-"))
}

// Beta 2 removed the path and forced a default tone when it saw a public WAV.
// Reconstruct that exact document, never infer ownership from a tone alone.
fn is_beta2_fallback(
    tx: &Transaction<'_>,
    source: audio::Source<'_>,
    id: &str,
    doc: &Value,
) -> Result<bool> {
    if !source.upgrade
        || doc["sound"] != "custom"
        || !public_voice(doc, "customSoundPath", source.selected)
    {
        return Ok(false);
    }
    let previous = tx.query_row(
        "SELECT document FROM reminder_profiles WHERE id=?1
         AND EXISTS(SELECT 1 FROM imported WHERE id=?1 AND section='legacy-reminder')
         AND NOT EXISTS(SELECT 1 FROM imported WHERE id=?1 AND section IN ('native-reminder','legacy-reminder-audio-v2'))",
        [id],
        |row| row.get::<_,String>(0),
    ).optional()?;
    let Some(previous) = previous else {
        return Ok(false);
    };
    let mut fallback = doc.clone();
    fallback["sound"] = json!("default");
    fallback.as_object_mut().unwrap().remove("customSoundPath");
    Ok(serde_json::from_str::<Value>(&previous)? == fallback)
}

fn save_profile(
    tx: &Transaction<'_>,
    source: audio::Source<'_>,
    mut doc: Value,
    label: &str,
    mapped: &mut BTreeMap<String, Option<String>>,
    report: &mut Imported,
) -> Result<()> {
    let id = doc["id"].as_str().context("提醒 ID 无效")?.to_owned();
    if occupied(tx, &doc)? && !is_beta2_fallback(tx, source, &id, &doc)? {
        // Keep untouched R6 rows distinguishable from items written by this import.
        tx.execute("INSERT OR IGNORE INTO imported(section,id) SELECT 'native-reminder',?1 WHERE NOT EXISTS (SELECT 1 FROM imported WHERE section='legacy-reminder' AND id=?1)", [&id])?;
        return Ok(());
    }
    if doc["sound"] == "custom" {
        let old = doc["customSoundPath"].as_str().unwrap_or("");
        let path = mapping_key(source, old).and_then(|key| {
            mapped
                .entry(key.to_owned())
                .or_insert_with(|| {
                    audio::migrate_entry(tx, source, old, "旧版提醒铃声", None, None)
                        .ok()
                        .map(|(path, added)| {
                            report.reminder_audio_count += added;
                            path
                        })
                })
                .clone()
        });
        if let Some(path) = path {
            doc["customSoundPath"] = Value::String(path);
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
