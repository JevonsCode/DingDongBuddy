//! Restrict the activity itself, before any desktop, sound or companion effect.
use crate::session_launch::{ThreadFlags, notification_flags};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::Value;

pub(crate) const VOICE: &str = "dingdong.agentActivity.notifyCodexVoice";
pub(crate) const SUBAGENTS: &str = "dingdong.agentActivity.notifySubagents";

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Sources {
    pub(crate) voice: bool,
    pub(crate) subagents: bool,
}

impl Sources {
    pub(crate) fn read(db: &Connection) -> Result<Self> {
        Ok(db
            .prepare_cached(
                "SELECT
            EXISTS(SELECT 1 FROM settings WHERE key=?1 AND value='true'),
            EXISTS(SELECT 1 FROM settings WHERE key=?2 AND value='true')",
            )?
            .query_row([VOICE, SUBAGENTS], |row| {
                Ok(Self {
                    voice: row.get(0)?,
                    subagents: row.get(1)?,
                })
            })?)
    }

    pub(super) fn excludes(self, flags: ThreadFlags) -> bool {
        (flags.voice && !self.voice) || (flags.background && !self.subagents)
    }
}

// Caller already resolved any explicit target ahead of source aliases.
// Never look up an unrelated client's coincidentally identical identifier.
pub(in crate::store) fn classify(
    db: &Connection,
    client: &str,
    id: &str,
    target: Option<&Value>,
) -> Result<ThreadFlags> {
    if !matches!(client, "codex" | "codex-cli") {
        return Ok(ThreadFlags::default());
    }
    let explicit = target.map(ThreadFlags::from_target).unwrap_or_default();
    if id.is_empty() || !crate::clipboard_mode::Modules::read(db)?.notifications {
        return Ok(explicit);
    }
    let prefs = Sources::read(db)?;
    // Only notification delivery has a target. A task start never needs
    // voice detection, so enabling background runs avoids a client launch.
    if prefs.excludes(explicit) || (prefs.subagents && (prefs.voice || target.is_none())) {
        return Ok(explicit);
    }
    let meta = notification_flags(id);
    Ok(ThreadFlags {
        voice: explicit.voice || meta.voice,
        background: explicit.background || meta.background,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use serde_json::json;

    #[test]
    fn filters_precede_history_receipts_and_one_shot_consumption() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        assert_eq!(Sources::read(&s.db)?, Sources::default());
        s.change_reminder(&json!({"id":"once","name":"Once","temporary":true,"sound":"muted"}))?;
        let input = json!({"source":"Codex","conversationTarget":{"client":"codex-desktop","conversationId":"qa","isSubagent":true,"isRealtimeVoice":true},"reminderId":"once","deliveryId":"one"});
        assert!(s.notify(&input)?.is_none());
        s.set_setting(SUBAGENTS, "true")?;
        assert!(s.notify(&input)?.is_none());
        s.set_setting(SUBAGENTS, "false")?;
        s.set_setting(VOICE, "true")?;
        assert!(s.notify(&input)?.is_none());
        for table in [
            "activity",
            "activity_delivery_keys",
            "activity_context",
            "reminder_events",
        ] {
            assert_eq!(
                s.db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
        }
        assert!(s.tray_snapshot()?.is_empty());
        assert_eq!(s.reminder_profiles()?.len(), 3);
        s.set_setting(SUBAGENTS, "true")?;
        assert!(s.notify(&input)?.unwrap().consumed);
        assert_eq!(s.reminder_profiles()?.len(), 2);
        Ok(())
    }

    #[test]
    fn explicit_target_discards_only_the_right_client_even_with_colliding_ids() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        for client in ["Codex", "Codex CLI", "Claude Code"] {
            s.observe_task(client, "shared", "QA", "Demo", false)?;
        }
        let input = json!({"source":"Claude Code","conversationTarget":{"client":"codex-desktop","conversationId":"shared","isRealtimeVoice":true}});
        assert!(s.notify(&input)?.is_none());
        let tx = s.db.unchecked_transaction()?;
        for client in ["Codex", "Codex CLI", "Claude Code"] {
            let run = crate::store::reminder_timing::take_start(&tx, client, "shared", "")?;
            assert_eq!(run.is_some(), client != "Codex", "{client}");
        }
        Ok(())
    }

    #[test]
    fn suppressed_hooks_discard_only_the_matching_active_run() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        for id in ["a", "b"] {
            s.observe_task("Codex", id, "QA", "QA task", false)?;
        }
        let count = || {
            s.db.query_row("SELECT count(*) FROM agent_task_runs", [], |r| {
                r.get::<_, i64>(0)
            })
        };
        let mut hook = json!({"source":"Codex","fallback":true,"createdAt":"2000-01-01T00:00:00Z","conversationTarget":{"client":"codex-desktop","conversationId":"a","ephemeral":true}});
        assert!(s.notify(&hook)?.is_none());
        assert_eq!(count()?, 2);
        hook["createdAt"] = Value::Null;
        let mut changed = false;
        assert!(s.notify_tracking(&hook, || changed = true)?.is_none());
        assert!(changed);
        assert_eq!(count()?, 1);
        assert!(s.notify(&hook)?.is_none());
        assert_eq!(count()?, 1);
        hook["conversationTarget"]["client"] = json!("claude-code");
        assert!(s.notify(&hook)?.is_some());
        assert_eq!(count()?, 1);
        assert!(
            s.notify(
                &json!({"source":"Codex","conversationId":"b","message":"<realtime_delegation>"})
            )?
            .is_some()
        );
        assert_eq!(count()?, 0);
        Ok(())
    }
}
