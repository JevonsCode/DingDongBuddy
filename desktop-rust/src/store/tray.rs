//! A tray receipt hides a notification, never an unresolved approval or a feed entry.
use super::Store;
use anyhow::Result;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrayState {
    pub pending: usize,
    pub badges: Vec<Badge>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Badge {
    pub id: String,
    pub name: String,
    pub count: usize,
    pub rgb: u32,
    pub pulse: bool,
}

pub(crate) fn default_appearance(id: &str) -> (&'static str, &'static str) {
    if id == "completion" {
        ("orange", "staticMarker")
    } else {
        ("amber", "softPulse")
    }
}

pub(crate) fn color(name: &str) -> u32 {
    match name {
        "pink" => 0xe85991,
        "blue" => 0x3b7ddd,
        "green" => 0x2f9d68,
        "purple" => 0x8c5bd6,
        "amber" => 0x966500,
        _ => 0xdb7333,
    }
}

// Only events actually delivered to this desktop light up the tray. In particular,
// imported activity, muted-by-policy events and merged completions are not new alerts.
// A user-selected silent sound still has an on-screen notification.
const ELIGIBLE: &str = "FROM activity a
    JOIN reminder_events r USING(id) JOIN activity_context c USING(id)
    LEFT JOIN attention_state l USING(id) LEFT JOIN tray_acknowledged t USING(id)
    WHERE a.seen=0 AND t.id IS NULL AND coalesce(l.resolved,0)=0
    AND coalesce(l.wake,0)=0 AND coalesce(l.hold_until,0)=0
    AND json_extract(c.document,'$.silent')=0";

impl Store {
    pub(crate) fn tray_state(&self) -> Result<(BTreeSet<i64>, TrayState)> {
        let tx = self.db.unchecked_transaction()?;
        if crate::clipboard_mode::read(&tx)? {
            return Ok(Default::default());
        }
        let active = self.active_attention()?;
        let pending = self.pending_count(&active)?;
        // The latest event carries the immutable appearance even for one-shot
        // profiles that have already been removed from reminder_profiles.
        let sql = format!("WITH groups AS (
            SELECT r.reminder_id AS rid,count(*) AS n,max(a.id) AS latest {ELIGIBLE}
            GROUP BY r.reminder_id
        ), ordered AS (
            SELECT value AS rid,min(key) AS pos FROM json_each(coalesce(
                (SELECT value FROM settings WHERE key='reminderProfileOrder' AND json_valid(value)),'[]'))
            WHERE type='text' GROUP BY value
        )
        SELECT g.rid,g.n,coalesce(json_extract(c.document,'$.reminder.name'),g.rid),
            json_extract(c.document,'$.reminder.color'),
            json_extract(c.document,'$.reminder.style')
        FROM groups g JOIN activity_context c ON c.id=g.latest LEFT JOIN ordered o USING(rid)
        ORDER BY o.pos IS NULL,o.pos,CASE g.rid WHEN 'completion' THEN 0 WHEN 'attention' THEN 1 ELSE 2 END,g.rid");
        let badges = tx
            .prepare_cached(&sql)?
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let (hue, style) = default_appearance(&id);
                Ok(Badge {
                    id,
                    count: row.get::<_, u32>(1)? as usize,
                    name: row.get(2)?,
                    rgb: color(row.get_ref(3)?.as_str_or_null()?.unwrap_or(hue)),
                    pulse: row.get_ref(4)?.as_str_or_null()?.unwrap_or(style) == "softPulse",
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        tx.commit()?;
        Ok((active, TrayState { pending, badges }))
    }

    // Capture exact ids before opening the panel. Snoozed or delayed reminders
    // with older ids may reappear before the 500 ms visibility check.
    pub(crate) fn tray_snapshot(&self) -> Result<Vec<i64>> {
        Ok(self
            .db
            .prepare_cached(&format!("SELECT a.id {ELIGIBLE}"))?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn acknowledge_tray(&self, ids: &[i64]) -> Result<()> {
        if !ids.is_empty() {
            self.db
                .prepare_cached(&format!(
                    "INSERT OR IGNORE INTO tray_acknowledged SELECT a.id {ELIGIBLE}
                 AND a.id IN (SELECT value FROM json_each(?1))"
                ))?
                .execute([serde_json::to_string(ids)?])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn send(s: &Store, preset: &str, session: &str, key: &str) -> Result<i64> {
        Ok(s.notify(&json!({"source":"Codex","conversationId":session,
            "reminderId":preset,"deliveryId":key,"message":key,"requestKind":"approval"}))?
            .unwrap()
            .id)
    }

    #[test]
    fn two_completions_survive_restart_and_read_one_at_a_time() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let count = |s: &Store| -> Result<usize> {
            let (active, tray) = s.tray_state()?;
            assert!(active.is_empty());
            assert_eq!(tray.pending, 0);
            Ok(tray.badges.iter().map(|b| b.count).sum())
        };
        send(&s, "completion", "quiet", "focus")?;
        assert_eq!(count(&s)?, 0);
        s.set_attention_only(false)?;
        let a = send(&s, "completion", "alpha", "one")?;
        assert_eq!(count(&s)?, 1);
        let b = send(&s, "completion", "beta", "two")?;
        assert_eq!(count(&s)?, 2);
        drop(s);
        let s = Store::open(dir.path(), false)?;
        assert_eq!(count(&s)?, 2);
        s.seen(a)?;
        assert_eq!(count(&s)?, 1);
        assert_eq!(s.tray_snapshot()?, [b]);
        s.notification_seen(b)?;
        assert_eq!(count(&s)?, 0);
        Ok(())
    }

    #[test]
    fn incomplete_legacy_appearance_follows_the_same_defaults_as_the_editor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        s.set_attention_only(false)?;
        send(&s, "attention", "alpha", "ask")?;
        send(&s, "completion", "beta", "finished")?;
        s.db.execute(
            "UPDATE activity_context SET document=json_remove(document,'$.reminder.color','$.reminder.style')",
            [],
        )?;
        let badges = s.tray_state()?.1.badges;
        assert_eq!(badges.len(), 2);
        assert_eq!((badges[0].rgb, badges[0].pulse), (color("orange"), false));
        assert_eq!((badges[1].rgb, badges[1].pulse), (color("amber"), true));
        Ok(())
    }

    #[test]
    fn tray_receipts_never_consume_new_arrivals_or_resolve_pending_requests() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        s.set_attention_only(false)?;
        let ask = send(&s, "attention", "alpha", "approve")?;
        let first = send(&s, "completion", "alpha", "done")?;
        let snapshot = s.tray_snapshot()?;
        assert_eq!(snapshot.len(), 2);
        let (_, tray) = s.tray_state()?;
        assert_eq!(tray.pending, 1);
        assert_eq!(tray.badges.len(), 2);
        assert_eq!(tray.badges[0].id, "completion");
        assert_eq!(tray.badges[1].id, "attention");
        let later = send(&s, "completion", "beta", "next")?;
        s.acknowledge_tray(&snapshot)?;
        assert!(s.can_deliver(first));
        assert_eq!(s.tray_snapshot()?, [later]);
        assert_eq!(s.tray_state()?.1.pending, 1);
        assert!(s.snooze(ask, false)?);
        assert_eq!(s.tray_state()?.1.pending, 0);
        assert!(s.snooze(ask, true)?);
        assert_eq!(s.tray_state()?.1.badges.len(), 2);
        s.set_setting(crate::clipboard_mode::KEY, "true")?;
        assert_eq!(s.tray_state()?, Default::default());
        s.set_setting(crate::clipboard_mode::KEY, "false")?;
        assert_eq!(s.tray_state()?.1.badges.len(), 2);
        s.db.execute("DELETE FROM activity", [])?;
        assert_eq!(s.tray_state()?, Default::default());
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM tray_acknowledged", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }

    #[test]
    fn reminder_drag_commits_only_order_and_reorders_pending_badges() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        s.set_attention_only(false)?;
        s.change_reminder(
            &json!({"id":"review","name":"Review","color":"purple","sound":"muted"}),
        )?;
        send(&s, "completion", "a", "done")?;
        send(&s, "review", "b", "check")?;
        send(&s, "attention", "c", "waiting")?;
        let ids = ["completion", "attention", "review"].map(String::from);
        s.move_reminder(&ids, 1, 1)?;
        assert_eq!(s.setting("reminderProfileOrder"), None);
        let other = Store::open(dir.path(), false)?;
        other.change_reminder(
            &json!({"id":"review","name":"Revised","color":"blue","enabled":false}),
        )?;
        s.move_reminder(&ids, 2, 0)?;
        let (_, tray) = other.tray_state()?;
        assert_eq!(
            tray.badges
                .iter()
                .map(|b| b.id.as_str())
                .collect::<Vec<_>>(),
            ["review", "completion", "attention"]
        );
        assert_eq!(tray.badges[0].rgb, 0x8c5bd6);
        let moved = ["review", "completion", "attention"].map(String::from);
        assert!(other.move_reminder(&ids, 0, 1).is_err());
        let entry = &other.reminder_profiles()?[0];
        assert_eq!(entry["name"], "Revised");
        assert_eq!(entry["enabled"], false);
        assert_eq!(entry["color"], "blue");
        s.move_reminder(&moved, 0, 1)?;
        drop(other);
        drop(s);
        let reopened = Store::open(dir.path(), false)?;
        let profiles = reopened.reminder_profiles()?;
        assert_eq!(
            profiles
                .iter()
                .map(|d| d["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["completion", "review", "attention"]
        );
        Ok(())
    }

    #[test]
    fn reminder_drag_rejects_stale_or_invalid_targets_after_a_consumption() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let ids = ["completion", "attention"].map(String::from);
        s.change_reminder(
            &json!({"id":"once","name":"One-shot","temporary":true,"sound":"muted"}),
        )?;
        assert!(s.move_reminder(&ids, 1, 0).is_err());
        let before = ["completion", "attention", "once"].map(String::from);
        send(&s, "once", "test", "once")?;
        assert!(s.move_reminder(&before, 1, 0).is_err());
        assert!(s.move_reminder(&ids, 1, 2).is_err());
        assert!(s.move_reminder(&ids, usize::MAX, 0).is_err());
        assert_eq!(s.setting("reminderProfileOrder"), None);
        assert_eq!(s.reminder_profiles()?.len(), 2);
        Ok(())
    }

    #[test]
    fn badges_use_profile_order_and_the_delivered_color_after_consumption() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        s.set_attention_only(false)?;
        s.change_reminder(
            &json!({"id":"review","name":"Review","style":"staticMarker",
            "color":"purple","temporary":true,"kind":"completion","sound":"muted"}),
        )?;
        s.set_setting("reminderProfileOrder", r#"["attention","completion"]"#)?;
        send(&s, "review", "a", "once")?;
        send(&s, "completion", "b", "done")?;
        send(&s, "completion", "b", "merged")?;
        send(&s, "attention", "c", "check")?;
        let (_, tray) = s.tray_state()?;
        assert_eq!(
            tray.badges
                .iter()
                .map(|b| (&*b.id, b.count))
                .collect::<Vec<_>>(),
            [("attention", 1), ("completion", 1), ("review", 1)]
        );
        assert_eq!(tray.badges[2].rgb, 0x8c5bd6);
        assert!(!tray.badges[2].pulse);
        assert_eq!(tray.badges[2].name, "Review");
        assert!(tray.badges[0].pulse);
        Ok(())
    }
}
