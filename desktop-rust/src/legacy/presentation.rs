use super::Imported;
use crate::startup_preferences::LAUNCH_AT_LOGIN;
use crate::store::activity_policy as activity;
use crate::store::reminder_timing::{MINIMUM_CHOICES, QuietHours, ReminderTiming};
use crate::store::reminders::sources::{SUBAGENTS, VOICE};
use crate::store::retention::{DAYS, ITEMS};
use anyhow::{Context, Result, ensure};
use rusqlite::{Transaction, params};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const THEME: &str = "dingdong.panel.themeMode";
const WORKSPACE: &str = "dingdong.panel.defaultTab";
const NOTIFICATIONS: &str = "dingdong.agentActivity.notificationRules";
const SYMBOLS: &str = "dingdong.agentApi.conversationFooterSymbols";
const TOKENS: &str = "dingdong.agentApi.showConversationTokenUsage";
const MIGRATED_TOKENS: &str = "dingdong.migrations.conversationTokenUsageDefaultOn.v1";
// Reading these keys grants no access. Retention is applied only to a new, empty profile.
pub(super) const UPGRADE_KEYS: &[&str] = &[
    crate::locale::KEY,
    THEME,
    WORKSPACE,
    crate::design::OPACITY_KEY,
    NOTIFICATIONS,
    VOICE,
    SUBAGENTS,
    activity::REMEMBER,
    activity::ITEMS,
    ITEMS,
    DAYS,
    activity::GROUP,
    activity::HOURS,
];

pub(super) const KEYS: &[&str] = &[
    crate::agent_setup::ACCESS_SEEN,
    crate::agent_setup::ACKNOWLEDGED_REVISION,
    crate::locale::KEY,
    crate::screenshot_plugin::KEY,
    THEME,
    WORKSPACE,
    NOTIFICATIONS,
    VOICE,
    SUBAGENTS,
    SYMBOLS,
    TOKENS,
    MIGRATED_TOKENS,
    crate::releases::CONSENT,
    crate::releases::BETA,
    crate::design::OPACITY_KEY,
    activity::REMEMBER,
    activity::GROUP,
    activity::HOURS,
    activity::ITEMS,
    crate::api_port::KEY,
    LAUNCH_AT_LOGIN,
    crate::clipboard_mode::KEY,
    ITEMS,
    DAYS,
];

fn rules(value: &Value) -> Result<String> {
    let document: Value = serde_json::from_str(value.as_str().context("提醒设置格式无效")?)?;
    ensure!(document.is_object(), "提醒设置格式无效");
    let quiet = &document["quietHours"];
    let minute = |key: &str, default: u16| {
        quiet[key]
            .as_u64()
            .filter(|n| *n < 1440)
            .map(|n| n as u16)
            .unwrap_or(default)
    };
    let timing = ReminderTiming {
        quiet_hours: QuietHours {
            enabled: quiet["enabled"] == true,
            start_minute: minute("startMinute", 22 * 60),
            end_minute: minute("endMinute", 8 * 60),
            allow_attention: quiet["allowAttention"] != false,
        },
        completion_minimum_minutes: document["completionMinimumMinutes"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| MINIMUM_CHOICES.contains(n))
            .unwrap_or_default(),
    };
    Ok(serde_json::to_string(&timing)?)
}
fn symbols(value: &Value) -> Result<String> {
    let doc: Value = serde_json::from_str(value.as_str().context("会话标记格式无效")?)?;
    ensure!(doc.is_object(), "会话标记格式无效");
    let mut clean = Map::new();
    for (key, default) in [("prompt", "♥"), ("skill", "♦"), ("mcp", "♠")] {
        let symbol = doc[key]
            .as_str()
            .map(str::trim)
            .filter(|v| crate::bridge::valid_symbol(v))
            .unwrap_or(default);
        clean.insert(key.into(), Value::String(symbol.into()));
    }
    Ok(serde_json::to_string(&clean)?)
}
pub(super) fn import(
    tx: &Transaction<'_>,
    values: &BTreeMap<String, Value>,
    report: &mut Imported,
) -> Result<()> {
    for (source, destination, caption) in [
        (THEME, "theme", "外观"),
        (
            crate::agent_setup::ACCESS_SEEN,
            crate::agent_setup::ACCESS_SEEN,
            "Agent 接入记录",
        ),
        (
            crate::agent_setup::ACKNOWLEDGED_REVISION,
            crate::agent_setup::ACKNOWLEDGED_REVISION,
            "Agent 接入版本",
        ),
        (
            crate::screenshot_plugin::KEY,
            crate::screenshot_plugin::KEY,
            "截图快捷键",
        ),
        (
            crate::releases::CONSENT,
            crate::releases::CONSENT,
            "匿名安装与更新统计",
        ),
        (crate::releases::BETA, crate::releases::BETA, "测试版更新"),
        (
            crate::design::OPACITY_KEY,
            crate::design::OPACITY_KEY,
            "窗口透明度",
        ),
        (WORKSPACE, "default_tab", "默认工作区"),
        (NOTIFICATIONS, "reminderTiming", "提醒时段"),
        (VOICE, VOICE, "Codex 语音任务提醒"),
        (SUBAGENTS, SUBAGENTS, "子智能体提醒"),
        (SYMBOLS, SYMBOLS, "会话标记"),
        (
            crate::api_port::KEY,
            crate::api_port::KEY,
            "Agent API 本地端口",
        ),
        (TOKENS, TOKENS, "会话用量显示"),
        (activity::REMEMBER, activity::REMEMBER, "重启后保留记录"),
        (activity::GROUP, activity::GROUP, "合并同会话提醒"),
        (activity::HOURS, activity::HOURS, "计数时间范围"),
        (activity::ITEMS, activity::ITEMS, "详细记录上限"),
        (LAUNCH_AT_LOGIN, LAUNCH_AT_LOGIN, "开机自启"),
        (crate::locale::KEY, crate::locale::KEY, "语言"),
        (
            crate::clipboard_mode::KEY,
            crate::clipboard_mode::KEY,
            "仅剪贴板模式",
        ),
        (ITEMS, ITEMS, "剪贴板保留条数"),
        (DAYS, DAYS, "剪贴板保留天数"),
    ] {
        let Some(raw) = values.get(source) else {
            continue;
        };
        let done = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM imported WHERE section='presentation' AND id=?)",
            [source],
            |r| r.get::<_, bool>(0),
        )?;
        if done {
            continue;
        }
        let value: Result<String> = match source {
            crate::locale::KEY => raw
                .as_str()
                .filter(|v| matches!(*v, "zh" | "en" | "es"))
                .map(str::to_owned)
                .context("不支持的界面语言"),
            crate::screenshot_plugin::KEY => crate::screenshot_plugin::import_config(raw),
            THEME => raw
                .as_str()
                .filter(|v| matches!(*v, "system" | "light" | "dark"))
                .map(str::to_owned)
                .context("外观设置无效"),
            WORKSPACE => ["today", "library", "clipboard"]
                .iter()
                .position(|v| Some(*v) == raw.as_str())
                .map(|n| n.to_string())
                .context("默认工作区无效"),
            crate::design::OPACITY_KEY => raw
                .as_f64()
                .map(|n| n.clamp(0.82, 1.0).to_string())
                .context("透明度格式无效"),
            crate::releases::CONSENT => Ok(if raw.as_str() == Some("disabled") {
                "disabled"
            } else {
                "enabled"
            }
            .to_owned()),
            crate::releases::BETA => raw
                .as_bool()
                .map(|v| v.to_string())
                .context("测试版更新格式无效"),
            ITEMS => raw
                .as_i64()
                .map(|v| v.clamp(20, 5000).to_string())
                .context("保留条数格式无效"),
            DAYS => raw
                .as_i64()
                .map(|v| v.clamp(1, 730).to_string())
                .context("保留天数格式无效"),
            NOTIFICATIONS => rules(raw),
            SYMBOLS => symbols(raw),
            VOICE | SUBAGENTS | activity::REMEMBER | activity::GROUP => raw
                .as_bool()
                .map(|v| v.to_string())
                .context("最近通知开关格式无效"),
            activity::HOURS | activity::ITEMS => raw
                .as_i64()
                .map(|v| {
                    v.clamp(
                        1,
                        if source == activity::HOURS {
                            activity::MAX_HOURS
                        } else {
                            5000
                        },
                    )
                    .to_string()
                })
                .context("最近通知数值格式无效"),
            crate::agent_setup::ACKNOWLEDGED_REVISION => raw
                .as_i64()
                .map(|n| n.max(0).to_string())
                .context("接入版本无效"),
            LAUNCH_AT_LOGIN | crate::agent_setup::ACCESS_SEEN | crate::clipboard_mode::KEY => raw
                .as_bool()
                .map(|enabled| enabled.to_string())
                .with_context(|| format!("设置 {source} 需要布尔值")),
            crate::api_port::KEY => raw
                .as_u64()
                .map(|v| {
                    u16::try_from(v)
                        .ok()
                        .filter(|p| *p >= 1024)
                        .unwrap_or(crate::api_port::DEFAULT)
                        .to_string()
                })
                .context("本地端口格式无效"),
            TOKENS => raw
                .as_bool()
                .map(|v| {
                    (values.get(MIGRATED_TOKENS).and_then(Value::as_bool) != Some(true) || v)
                        .to_string()
                })
                .context("用量显示格式无效"),
            _ => unreachable!(),
        };
        match value {
            Ok(value) => {
                report.presentation_count += tx.execute(
                    "INSERT OR IGNORE INTO settings(key,value) VALUES(?,?)",
                    params![destination, value],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO imported VALUES('presentation',?)",
                    [source],
                )?;
            }
            Err(_) => report
                .presentation_warnings
                .push(format!("旧版{caption}格式无效，已跳过。")),
        }
    }
    match crate::selection_plugin::config::migrate(tx, values) {
        Ok(n) => report.presentation_count += n,
        Err(e) if e.downcast_ref::<rusqlite::Error>().is_some() => return Err(e),
        Err(_) => report
            .presentation_warnings
            .push("旧版系统划词设置格式无效，已跳过。".into()),
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use serde_json::json;
    #[test]
    fn only_selected_preferences_are_translated_and_later_local_choices_survive() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path(), false)?;
        let filename = fixture.path().join("shared_preferences.json");
        let mut data = json!({THEME:"dark",WORKSPACE:"library",TOKENS:false,MIGRATED_TOKENS:true,
            SYMBOLS:"{\"prompt\":\"🌟\",\"skill\":\"未匹配\",\"extra\":\"ignore\"}",
            NOTIFICATIONS:json!({"completionMinimumMinutes":5,"quietHours":{"enabled":true,"startMinute":1410,"endMinute":360,"allowAttention":false}}).to_string(),
            "dingdong.foreign":"private-unrelated","dingdong.clipboard.monitoring":true});
        std::fs::write(&filename, serde_json::to_vec(&data)?)?;
        let report = crate::legacy::import(&mut store, fixture.path())?;
        assert_eq!(report.presentation_count, 5);
        assert_eq!(store.setting("default_tab").as_deref(), Some("1"));
        assert_eq!(store.setting("theme").as_deref(), Some("dark"));
        assert_eq!(store.setting(TOKENS).as_deref(), Some("false"));
        let mark: Value = serde_json::from_str(&store.setting(SYMBOLS).unwrap())?;
        assert_eq!(mark, json!({"prompt":"🌟","skill":"♦","mcp":"♠"}));
        let timing = store.reminder_timing()?;
        assert!(timing.quiet_hours.enabled && !timing.quiet_hours.allow_attention);
        assert_eq!(
            (
                timing.quiet_hours.start_minute,
                timing.quiet_hours.end_minute,
                timing.completion_minimum_minutes
            ),
            (1410, 360, 5)
        );
        assert!(
            store.setting("dingdong.foreign").is_none() && store.setting("monitoring").is_none()
        );
        store.set_setting("theme", "light")?;
        data[THEME] = json!("system");
        std::fs::write(&filename, serde_json::to_vec(&data)?)?;
        assert_eq!(
            crate::legacy::import(&mut store, fixture.path())?.presentation_count,
            0
        );
        assert_eq!(store.setting("theme").as_deref(), Some("light"));
        Ok(())
    }
}
