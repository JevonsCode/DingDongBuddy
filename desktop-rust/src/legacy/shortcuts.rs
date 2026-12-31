use super::Imported;
use crate::shortcuts::model::{
    Chord, Config, GLOBAL_KEY, WORKSPACE_KEY, parse_global, parse_workspaces,
};
use crate::skill_packages::open_selected_child;
use anyhow::Result;
use rusqlite::{OptionalExtension, Transaction};
use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use std::collections::BTreeMap;
use std::io::{BufReader, Read};
use std::path::Path;

#[path = "native_preferences.rs"]
mod native_preferences;

const MAX_FILE_SIZE: u64 = 8 * 1024 * 1024;
const SHORTCUT_SECTION: &str = "shortcut-settings";

type Values = BTreeMap<String, serde_json::Value>;
struct Prefs<const UPGRADE: bool>(Values);

struct PrefsVisitor<const UPGRADE: bool>;

impl<'de, const UPGRADE: bool> Visitor<'de> for PrefsVisitor<UPGRADE> {
    type Value = Prefs<UPGRADE>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a preferences dictionary")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut values = Values::new();
        while let Some(raw) = map.next_key::<String>()? {
            let key = if UPGRADE {
                raw.strip_prefix("flutter.").unwrap_or(&raw)
            } else {
                &raw
            };
            let allowed = matches!(key, GLOBAL_KEY | WORKSPACE_KEY)
                || super::reminder_profiles::EXTRA_KEYS.contains(&key)
                || if UPGRADE {
                    super::presentation::UPGRADE_KEYS.contains(&key)
                } else {
                    super::presentation::KEYS.contains(&key)
                        || crate::selection_plugin::config::KEYS.contains(&key)
                        || crate::manager_companion::LEGACY_KEYS.contains(&key)
                };
            // SharedPreferencesAsync's bare keys win over older aliases in either order.
            if allowed && (raw == key || !values.contains_key(key)) {
                values.insert(key.to_owned(), map.next_value()?);
            } else {
                map.next_value::<de::IgnoredAny>()?;
            }
        }
        Ok(Prefs(values))
    }
}

impl<'de, const UPGRADE: bool> Deserialize<'de> for Prefs<UPGRADE> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(PrefsVisitor::<UPGRADE>)
    }
}

fn current(tx: &Transaction, key: &str) -> Result<Option<String>> {
    let value: Option<String> = tx
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(value)
}

fn marked(tx: &Transaction, key: &str) -> Result<bool> {
    let exists: bool = tx
        .query_row(
            "SELECT 1 FROM imported WHERE section = ?1 AND id = ?2",
            [SHORTCUT_SECTION, key],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    Ok(exists)
}

fn mark(tx: &Transaction, key: &str) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO imported(section, id) VALUES(?1, ?2)",
        [SHORTCUT_SECTION, key],
    )?;
    Ok(())
}

const FILENAME: &str = "shared_preferences.json";
pub(super) fn present(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir.join(FILENAME)).is_ok()
}
fn load<const UPGRADE: bool>(dir: &Path) -> Result<Values> {
    let file = open_selected_child(dir, FILENAME)?;
    anyhow::ensure!(file.metadata()?.len() <= MAX_FILE_SIZE, "文件过大");
    let mut input = file.take(MAX_FILE_SIZE + 1);
    let Prefs::<UPGRADE>(prefs) = serde_json::from_reader(BufReader::new(&mut input))?;
    anyhow::ensure!(input.limit() != 0, "文件过大");
    Ok(prefs)
}
fn pending<T>(
    raw: Option<&serde_json::Value>,
    parse: impl Fn(&str) -> Result<T>,
    name: &str,
    report: &mut Imported,
) -> Option<T> {
    let raw = raw?;
    match raw.as_str().and_then(|v| parse(v).ok()) {
        Some(value) => Some(value),
        None => {
            report
                .shortcut_warnings
                .push(format!("{} 格式无效，已跳过。", name));
            None
        }
    }
}
pub(super) fn read(
    tx: &Transaction,
    dir: &Path,
    native: &Path,
    report: &mut Imported,
) -> Result<()> {
    if !present(dir) {
        return Ok(());
    }
    let prefs = match load::<false>(dir) {
        Ok(p) => p,
        Err(_) => {
            report
                .shortcut_warnings
                .push("无法读取旧版偏好设置，可修复文件后再导入。".into());
            return Ok(());
        }
    };
    super::presentation::import(tx, &prefs, report)?;
    match crate::manager_tokens::import_inclusion(
        tx,
        prefs.get(crate::manager_companion::LEGACY_KEYS[0]),
    ) {
        Ok(count) => report.presentation_count += count,
        Err(_) => report
            .presentation_warnings
            .push("旧版 Token 用量显示偏好格式无效，可修复后重试。".into()),
    }
    tx.execute_batch("SAVEPOINT companion_import;")?;
    match crate::manager_companion::import_legacy(tx, &prefs) {
        Ok(count) => report.presentation_count += count,
        Err(error) => {
            tx.execute_batch("ROLLBACK TO companion_import;")?;
            report
                .presentation_warnings
                .push(format!("旧版 AI+ 设置导入失败：{error}"));
        }
    }
    tx.execute_batch("RELEASE companion_import;")?;
    super::reminder_profiles::import(tx, dir, native, &prefs, false, report)?;
    import_shortcuts(tx, &prefs, report)
}

pub(super) fn old_activity_disabled(folder: &Path, native: Option<&Path>) -> bool {
    let prefs = native_preferences::merged(folder, native, &mut Imported::default());
    prefs
        .get(crate::store::activity_policy::REMEMBER)
        .is_some_and(|v| v == false || v == "false")
}

pub(super) fn read_upgrade(
    tx: &Transaction,
    folder: &Path,
    profile: &Path,
    native: Option<&Path>,
    fresh: bool,
    report: &mut Imported,
) -> Result<()> {
    let mut prefs = native_preferences::merged(folder, native, report);
    use crate::store::{activity_policy, retention};
    report.old_activity_disabled = prefs
        .get(activity_policy::REMEMBER)
        .is_some_and(|v| v == false || v == "false");
    if !fresh {
        for key in [
            activity_policy::REMEMBER,
            activity_policy::ITEMS,
            retention::ITEMS,
            retention::DAYS,
        ] {
            prefs.remove(key);
        }
    } else if report.old_activity_disabled {
        prefs.insert(
            activity_policy::REMEMBER.into(),
            serde_json::Value::Bool(false),
        );
    }
    super::presentation::import(tx, &prefs, report)?;
    super::reminder_profiles::import(tx, folder, profile, &prefs, true, report)?;
    import_shortcuts(tx, &prefs, report)
}

fn import_shortcuts(tx: &Transaction, prefs: &Values, report: &mut Imported) -> Result<()> {
    let existing_global = current(tx, GLOBAL_KEY)?;
    let existing_ws = current(tx, WORKSPACE_KEY)?;
    let global_marked = marked(tx, GLOBAL_KEY)?;
    let ws_marked = marked(tx, WORKSPACE_KEY)?;

    let g = prefs.get(GLOBAL_KEY);
    let w = prefs.get(WORKSPACE_KEY);
    if g.is_some() && existing_global.is_some() {
        mark(tx, GLOBAL_KEY)?;
    }
    if w.is_some() && existing_ws.is_some() {
        mark(tx, WORKSPACE_KEY)?;
    }
    let pg = if global_marked || existing_global.is_some() {
        None
    } else {
        pending(g, parse_global, "全局快捷键", report)
    };
    let pw = if ws_marked || existing_ws.is_some() {
        None
    } else {
        pending(w, parse_workspaces, "工作区快捷键", report)
    };
    if pg.is_none() && pw.is_none() {
        return Ok(());
    }
    let old_global = existing_global
        .as_deref()
        .and_then(|s| parse_global(s).ok())
        .unwrap_or_else(Chord::global_default);
    let old_ws = existing_ws
        .as_deref()
        .and_then(|s| parse_workspaces(s).ok())
        .unwrap_or_else(|| Config::default().workspaces);
    let effective_global = pg.as_ref().unwrap_or(&old_global);
    let effective_ws = pw.as_ref().unwrap_or(&old_ws);
    if effective_ws.iter().any(|c| c.matches(effective_global)) {
        report
            .shortcut_warnings
            .push("旧版快捷键与其他工作区或全局快捷键冲突，已保留当前设置。".into());
        return Ok(());
    }
    if let Some(chord) = pg {
        let value = chord.global_json()?;
        tx.execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2)",
            (GLOBAL_KEY, &value),
        )?;
        mark(tx, GLOBAL_KEY)?;
        report.shortcut_count += 1;
        report.shortcut_global_written = true;
    }

    if let Some(workspaces) = pw {
        let config = Config {
            global: old_global,
            workspaces,
        };
        let value = config.workspace_json()?;
        tx.execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2)",
            (WORKSPACE_KEY, &value),
        )?;
        mark(tx, WORKSPACE_KEY)?;
        report.shortcut_count += 1;
        report.shortcut_workspaces_written = true;
    }

    Ok(())
}
