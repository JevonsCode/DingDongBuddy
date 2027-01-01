pub(crate) mod pending;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

pub(crate) const ATTENTION_ONLY: &str = "dingdong.agentActivity.attentionOnly";

/// Keep the delivery preference independent of quiet hours, minimum duration
/// and per-profile sounds. Switching back restores them unchanged.
pub(super) fn attention_only(db: &Connection) -> Result<bool> {
    let saved: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE key=?",
            [ATTENTION_ONLY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(saved.as_deref() != Some("false"))
}

pub(crate) const MINIMUM_CHOICES: [u16; 6] = [0, 1, 3, 5, 10, 30];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct QuietHours {
    pub enabled: bool,
    pub start_minute: u16,
    pub end_minute: u16,
    pub allow_attention: bool,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            start_minute: 22 * 60,
            end_minute: 8 * 60,
            allow_attention: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ReminderTiming {
    pub quiet_hours: QuietHours,
    pub completion_minimum_minutes: u16,
}

impl ReminderTiming {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.quiet_hours.start_minute < 1440 && self.quiet_hours.end_minute < 1440,
            "提醒时段超出当天时间"
        );
        ensure!(
            MINIMUM_CHOICES.contains(&self.completion_minimum_minutes),
            "请选择有效的最短任务时长"
        );
        Ok(())
    }

    pub(crate) fn suppress(
        &self,
        kind: &str,
        local_minute: u16,
        observed_duration_ms: Option<i64>,
    ) -> bool {
        let quiet = &self.quiet_hours;
        let within = match quiet.start_minute.cmp(&quiet.end_minute) {
            std::cmp::Ordering::Equal => true,
            std::cmp::Ordering::Less => {
                (quiet.start_minute..quiet.end_minute).contains(&local_minute)
            }
            std::cmp::Ordering::Greater => {
                local_minute >= quiet.start_minute || local_minute < quiet.end_minute
            }
        };
        if quiet.enabled && within && !(kind == "attention" && quiet.allow_attention) {
            return true;
        }
        kind == "completion"
            && observed_duration_ms.is_some_and(|ms| {
                (0..i64::from(self.completion_minimum_minutes) * 60_000).contains(&ms)
            })
    }
}

pub(crate) fn format_minute(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

pub(crate) fn parse_minute(value: &str) -> Result<u16> {
    let (hour, minute) = value
        .trim()
        .split_once(':')
        .ok_or_else(|| anyhow::anyhow!("请输入 24 小时时间，如 22:00"))?;
    ensure!(
        (1..=2).contains(&hour.len())
            && minute.len() == 2
            && [hour, minute]
                .iter()
                .all(|part| part.bytes().all(|b| b.is_ascii_digit())),
        "请输入 24 小时时间，如 22:00"
    );
    let (hour, minute) = (hour.parse::<u16>()?, minute.parse::<u16>()?);
    ensure!(hour < 24 && minute < 60, "时间须在 00:00 至 23:59 之间");
    Ok(hour * 60 + minute)
}

pub(super) fn read(db: &Connection) -> Result<ReminderTiming> {
    let raw: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE key='reminderTiming'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let value: ReminderTiming = raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    value.validate()?;
    Ok(value)
}

pub(super) fn run_key(source: &str, conversation: &str, workspace: &str) -> Option<String> {
    let source = crate::bridge::client_id(source);
    if !conversation.trim().is_empty() {
        Some(crate::bridge::content_version(&(
            source,
            "conversation",
            conversation.trim(),
        )))
    } else if !workspace.trim().is_empty() {
        let path = workspace
            .trim()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase();
        Some(crate::bridge::content_version(&(source, "workspace", path)))
    } else {
        None
    }
}

// Never clear an unrelated run by workspace, or a newer task in the same chat.
pub(super) fn discard_filtered_start(
    pending_runs: &pending::PendingRuns,
    tx: &Transaction<'_>,
    source: &str,
    conversation: &str,
    cutoff: i64,
) -> Result<bool> {
    let Some(key) = run_key(source, conversation, "") else {
        return Ok(false);
    };
    let removed = tx.execute(
        "DELETE FROM agent_task_runs WHERE scope_key=? AND started<=?",
        (&key, cutoff),
    )? != 0;
    pending_runs.finish(&key, cutoff);
    Ok(removed)
}

pub(super) fn take_start(
    tx: &Transaction<'_>,
    source: &str,
    conversation: &str,
    workspace: &str,
) -> Result<Option<i64>> {
    take_start_through(tx, source, conversation, workspace, i64::MAX)
}

pub(super) fn take_start_through(
    tx: &Transaction<'_>,
    source: &str,
    conversation: &str,
    workspace: &str,
    cutoff: i64,
) -> Result<Option<i64>> {
    let Some(key) = run_key(source, conversation, workspace) else {
        return Ok(None);
    };
    Ok(tx
        .query_row(
            "DELETE FROM agent_task_runs WHERE scope_key=? AND started<=? RETURNING started",
            (key, cutoff),
            |r| r.get(0),
        )
        .optional()?)
}
impl super::Store {
    #[cfg(test)]
    pub(crate) fn observe_task(
        &self,
        source: &str,
        conversation: &str,
        workspace: &str,
        task: &str,
        resumed: bool,
    ) -> Result<()> {
        let Some(start) = self.pending_runs.begin(source, conversation, workspace) else {
            return Ok(());
        };
        self.record_start(&start, source, conversation, workspace, task, resumed)
    }
    pub(crate) fn record_start(
        &self,
        start: &pending::Start,
        source: &str,
        conversation: &str,
        workspace: &str,
        task: &str,
        resumed: bool,
    ) -> Result<()> {
        let key = start.key.as_str();
        let task = task.trim();
        if task.is_empty() || start.finished() {
            return Ok(());
        }
        let stamp = start.stamp;
        let version = crate::bridge::content_version(&task);
        let client = super::activity_policy::client("", source);
        let flags = super::reminders::sources::classify(&self.db, client, conversation, None)?;
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        if start.finished() || !crate::clipboard_mode::Modules::read(&tx)?.notifications {
            return Ok(());
        }
        // The old client hides background runs at start. Voice tasks can
        // remain in progress, then finish without posting a notification.
        if flags.background && !super::reminders::sources::Sources::read(&tx)?.subagents {
            return Ok(());
        }
        tx.execute("INSERT INTO agent_task_runs(scope_key,started,task_hash) VALUES(?1,?2,?3)
            ON CONFLICT(scope_key) DO UPDATE SET started=excluded.started, task_hash=excluded.task_hash
            WHERE NOT ?4 OR agent_task_runs.task_hash<>excluded.task_hash",rusqlite::params![key,stamp,version,resumed])?;
        super::phone_activity::remember_run(&tx, key, source, task, workspace)?;
        tx.execute("DELETE FROM agent_task_runs WHERE started < ? OR scope_key IN
            (SELECT scope_key FROM agent_task_runs ORDER BY started DESC,scope_key LIMIT -1 OFFSET 50)",
            [stamp-172_800_000])?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn attention_only(&self) -> Result<bool> {
        attention_only(&self.db)
    }
    pub(crate) fn set_attention_only(&self, enabled: bool) -> Result<()> {
        self.set_setting(ATTENTION_ONLY, if enabled { "true" } else { "false" })
    }
    pub(crate) fn reminder_timing(&self) -> Result<ReminderTiming> {
        read(&self.db)
    }
    pub(crate) fn save_reminder_timing(
        &self,
        expected: &ReminderTiming,
        next: &ReminderTiming,
    ) -> Result<()> {
        next.validate()?;
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        ensure!(&read(&tx)? == expected, "提醒时段已有修改，请重新打开编辑");
        tx.execute("INSERT INTO settings(key,value) VALUES('reminderTiming',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [serde_json::to_string(next)?])?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quiet_window_and_observed_short_completions_apply_independently() {
        let mut rules = ReminderTiming {
            quiet_hours: QuietHours {
                enabled: true,
                ..Default::default()
            },
            completion_minimum_minutes: 5,
        };
        assert!(rules.suppress("completion", 1320, None));
        assert!(!rules.suppress("attention", 1320, Some(0)));
        assert!(!rules.suppress("completion", 480, None));
        assert!(rules.suppress("completion", 481, Some(299_999)));
        assert!(!rules.suppress("completion", 481, Some(300_000)));
        assert!(!rules.suppress("completion", 481, Some(-1)));
        rules.quiet_hours.allow_attention = false;
        rules.quiet_hours.start_minute = 480;
        assert!(rules.suppress("attention", 1320, None));
        rules.quiet_hours.end_minute = 600;
        assert!(rules.suppress("attention", 480, None));
        assert!(!rules.suppress("attention", 600, None));
    }
    #[test]
    fn clock_inputs_and_stale_edit_use_saved_rules() -> Result<()> {
        assert_eq!(parse_minute("9:05")?, 545);
        assert_eq!(format_minute(545), "09:05");
        for invalid in ["9:5", "+9:20", "09:+5", "９:05", "24:00", "12:60"] {
            assert!(parse_minute(invalid).is_err());
        }
        let temp = tempfile::tempdir()?;
        let store = super::super::Store::open(temp.path(), false)?;
        let base = store.reminder_timing()?;
        assert_eq!(base, serde_json::from_str("{}")?);
        let next = ReminderTiming {
            completion_minimum_minutes: 3,
            ..base.clone()
        };
        store.save_reminder_timing(&base, &next)?;
        assert!(store.save_reminder_timing(&base, &base).is_err());
        assert_eq!(store.reminder_timing()?, next);
        assert!(
            store
                .save_reminder_timing(
                    &next,
                    &ReminderTiming {
                        completion_minimum_minutes: 7,
                        ..next.clone()
                    }
                )
                .is_err()
        );
        Ok(())
    }
}
