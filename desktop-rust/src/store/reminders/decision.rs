//! One policy for automatic reminder delivery and the local settings preview.
//! The preview has no request ID or task duration. It must never reserve an
//! event number, consume a temporary profile, update a timer or contact a device.
use super::{Store, text};
use crate::store::reminder_timing;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Notify,
    Disabled,
    Focus,
    QuietHours,
    ShortTask,
    Late,
}

pub(super) fn automatic_preset(v: &Value) -> &'static str {
    if crate::agent_hooks::needs_attention(v) {
        "attention"
    } else {
        "completion"
    }
}

/// Applies only after the event's sender and profile have been validated.
/// Named reminders keep their own rules, even when their kind is completion.
pub(super) fn decide(
    db: &Connection,
    preset: &str,
    kind: &str,
    minute: u16,
    duration: Option<i64>,
    late: bool,
) -> Result<Decision> {
    if late {
        return Ok(Decision::Late);
    }
    if preset == "completion" && reminder_timing::attention_only(db)? {
        return Ok(Decision::Focus);
    }
    let timing = reminder_timing::read(db)?;
    if timing.suppress(kind, minute, None) {
        return Ok(Decision::QuietHours);
    }
    if preset == "completion" && timing.suppress(kind, minute, duration) {
        return Ok(Decision::ShortTask);
    }
    Ok(Decision::Notify)
}

impl Store {
    /// A standalone, newly completed turn with no structured event override.
    /// No sound, MCP request, IPC, database write, or network operation.
    pub(crate) fn preview_turn(&self, message: &str, minute: u16) -> Result<(bool, Decision)> {
        let preset = automatic_preset(&json!({"message":message}));
        let tx = self.db.unchecked_transaction()?;
        let definition: Option<String> = tx
            .prepare_cached("SELECT document FROM reminder_profiles WHERE id=?")?
            .query_row([preset], |r| r.get(0))
            .optional()?;
        let profile: Value = serde_json::from_str(&definition.context("找不到提醒配置")?)?;
        let decision = if profile["enabled"] == false || crate::clipboard_mode::read(&tx)? {
            Decision::Disabled
        } else {
            decide(&tx, preset, text(&profile, "kind"), minute, None, false)?
        };
        tx.commit()?;
        Ok((preset == "attention", decision))
    }
}

#[cfg(test)]
mod tests {
    use super::{Decision, Store, decide};
    use anyhow::Result;
    use serde_json::json;
    #[test]
    fn readonly_preview_and_delivery_agree_without_consuming_any_state() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let writer = Store::open(temp.path(), false)?;
        let db = Store::reader(temp.path())?;
        let before = db.db.total_changes();
        for (text, decision) in [
            ("请在手机上确认登录。", Decision::Notify),
            ("编译已完成。", Decision::Focus),
            ("CI 正在重试，请稍候。", Decision::Focus),
        ] {
            assert_eq!(db.preview_turn(text, 340)?.1, decision);
            assert!(db.activity_page(None, 10)?.is_empty());
        }
        assert_eq!(db.db.total_changes(), before);
        assert_eq!(
            writer
                .db
                .query_row("SELECT count(*) FROM activity_delivery_keys", [], |row| row
                    .get::<_, i64>(0))?,
            0
        );
        let request = "请在手机上确认登录。";
        let done = "任务已完成。";
        for body in [request, done] {
            let (asks, expected) = db.preview_turn(body, 0)?;
            let delivered = writer
                .notify(&json!({"message":body,"source":"fixture"}))?
                .unwrap();
            assert_eq!(delivered.alert_desktop, expected == Decision::Notify);
            assert_eq!(asks, body == request);
        }
        Ok(())
    }
    #[test]
    fn quiet_hours_duration_focus_and_explicit_events_stay_independent() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path(), false)?;
        let timing = store.reminder_timing()?;
        let mut next = timing.clone();
        next.quiet_hours.enabled = true;
        next.completion_minimum_minutes = 5;
        store.save_reminder_timing(&timing, &next)?;
        let request = "请批准发布。";
        assert_eq!(store.preview_turn(request, 0)?.1, Decision::Notify);
        assert_eq!(
            decide(&store.db, "explicit", "completion", 720, Some(0), false)?,
            Decision::Notify
        );
        assert_eq!(
            decide(&store.db, "attention", "attention", 0, None, true)?,
            Decision::Late
        );
        store.set_attention_only(false)?;
        assert_eq!(store.preview_turn("已完成", 0)?.1, Decision::QuietHours);
        assert_eq!(store.preview_turn("已完成", 720)?.1, Decision::Notify);
        assert_eq!(
            decide(
                &store.db,
                "completion",
                "completion",
                720,
                Some(4500),
                false
            )?,
            Decision::ShortTask
        );
        let mut strict = next.clone();
        strict.quiet_hours.allow_attention = false;
        store.save_reminder_timing(&next, &strict)?;
        assert_eq!(store.preview_turn(request, 0)?.1, Decision::QuietHours);
        store.change_reminder(&json!({"id":"attention","enabled":false}))?;
        assert_eq!(store.preview_turn(request, 720)?.1, Decision::Disabled);
        Ok(())
    }
}
