use super::{Store, activity_policy};
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use dingdong_device_link::agent::Preferences;
use rusqlite::{Connection, Row, Transaction, params};
use serde_json::{Value, json};

const EVENT_SELECT: &str = "SELECT a.id,substr(a.source,1,96),substr(a.message,1,480),a.stamp,a.seen,
  coalesce(r.kind,'completion'),substr(coalesce(nullif(r.detail,''),a.message),1,1200),
  substr(coalesce(r.workspace,''),1,320),substr(coalesce(r.conversation,''),1,160),
  substr(coalesce(json_extract(c.document,'$.task'),''),1,480),json_extract(c.document,'$.startedAt'),
  json_extract(c.document,'$.reminder.color'),coalesce(json_extract(c.document,'$.alertPhone'),0),
  s.client,s.conversation,coalesce(json_extract(c.document,'$.mergedPhone'),0)
  ,coalesce(l.resolved,0)>0,coalesce(l.wake,0)>0 OR coalesce(l.hold_until,0)>0, l.category
  FROM activity a LEFT JOIN attention_state l USING(id)
  LEFT JOIN reminder_events r USING(id) LEFT JOIN activity_context c USING(id)
  LEFT JOIN activity_session_events s ON s.id=a.id";

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS phone_running_context(
        scope_key TEXT PRIMARY KEY REFERENCES agent_task_runs(scope_key) ON DELETE CASCADE,
        source TEXT NOT NULL, task TEXT NOT NULL, workspace TEXT NOT NULL);",
    )?;
    Ok(())
}

/// Keep a valid UTF-8 string within the mobile client's per-field byte budget.
fn bounded(value: &str, bytes: usize) -> &str {
    let mut end = bytes.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

fn iso(millis: i64) -> Option<String> {
    DateTime::from_timestamp_millis(millis).map(|t| t.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn event(grouped: bool, row: &Row<'_>) -> rusqlite::Result<(Value, bool)> {
    let id = row.get::<_, i64>(0)?.to_string();
    let kind = row.get::<_, String>(5)?;
    let attention = kind == "attention";
    let color: Option<String> = row.get(11)?;
    let color = match color.as_deref() {
        Some("orange") => "#db7333",
        Some("pink") => "#e85991",
        Some("green") => "#2f9d68",
        Some("purple") => "#8c5bd6",
        Some("amber") => "#966500",
        Some("blue") => "#3b7ddd",
        _ if attention => "#966500",
        _ => "#3b7ddd",
    };
    let mut out = json!({"id":id,"activityId":id, "source":bounded(row.get_ref(1)?.as_str()?,96),
        "title":if attention{"Agent 需要你处理"}else{"Agent 已完成"},"summary":bounded(row.get_ref(2)?.as_str()?,480),
        "detail":bounded(row.get_ref(6)?.as_str()?,1200),"completedAt":iso(row.get(3)?),"unseen":!row.get::<_,bool>(4)?,
        "notificationKind":kind,"needsUserAttention":attention,"reminderColors":[color]});
    for (name, col, maximum) in [
        ("workspacePath", 7, 320),
        ("conversationId", 8, 160),
        ("task", 9, 480),
    ] {
        let text = bounded(row.get_ref(col)?.as_str()?, maximum);
        if !text.is_empty() {
            out[name] = json!(text);
        }
    }
    if let Some(start) = row.get::<_, Option<String>>(10)? {
        out["startedAt"] = json!(start);
    }
    // An explicit empty key keeps recipients from falling back to a guessed
    // identity for named reminders or for a user who opted out of grouping.
    let session_key = if grouped && let Some(client) = row.get::<_, Option<String>>(13)? {
        crate::bridge::content_version(&(client, row.get_ref(14)?.as_str()?))
    } else {
        String::new()
    };
    out["sessionKey"] = json!(session_key);
    // Offline catch-up must obey the per-event decision taken when the
    // reminder fired, including quiet hours and explicit phone opt-outs.
    let resolved: bool = row.get(16)?;
    let suspended: bool = row.get(17)?;
    if resolved {
        out["resolved"] = json!(true);
    }
    if suspended {
        out["suspended"] = json!(true);
    }
    if let Some(category) = row.get::<_, Option<String>>(18)? {
        out["requestKind"] = json!(category);
    }
    let allowed = row.get::<_, bool>(12)? && !row.get::<_, bool>(4)? && !resolved && !suspended;
    out["silent"] = json!(!allowed);
    if grouped && !resolved && !suspended && row.get::<_, bool>(15)? {
        out["merged"] = json!(true);
    }
    Ok((out, allowed))
}

pub(super) fn remember_run(
    tx: &Transaction<'_>,
    key: &str,
    source: &str,
    task: &str,
    workspace: &str,
) -> Result<()> {
    tx.execute("INSERT INTO phone_running_context(scope_key,source,task,workspace)
        SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM phone_agent_settings WHERE sharing=1)
        ON CONFLICT(scope_key) DO UPDATE SET source=excluded.source,task=excluded.task,workspace=excluded.workspace",
        params![key,bounded(source,96),bounded(task,480),bounded(workspace,320)])?;
    Ok(())
}

impl Store {
    pub fn phone_delivery(&self) -> Result<Value> {
        if crate::clipboard_mode::read(&self.db)? {
            return Ok(crate::clipboard_mode::silent_delivery());
        }
        let mut doc = json!({"completion":false,"attention":false});
        let mut sql=self.db.prepare_cached("SELECT id,coalesce(json_extract(document,'$.enabled'),1) AND coalesce(json_extract(document,'$.toPhone'),1)
            FROM reminder_profiles WHERE id IN ('completion','attention')")?;
        let rows = sql.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        })?;
        for row in rows {
            let (kind, enabled) = row?;
            doc[kind] = json!(enabled);
        }
        if self.attention_only()? {
            doc["completion"] = json!(false);
        }
        Ok(doc)
    }
    pub fn phone_activity_snapshot(&self) -> Result<Value> {
        let tx = self.db.unchecked_transaction()?;
        // Select in priority order before applying either wire budget. Recent
        // completions must not bury a decision in an offline session. Project
        // back to newest-first order after selection for existing clients.
        let grouped = activity_policy::Policy::read(&tx)?.group;
        let sql = format!(
            "WITH picked AS (
                SELECT a.id,
                  CASE WHEN a.seen=0 AND r.kind='attention' AND row_number() OVER (
                    PARTITION BY s.client, s.conversation, CASE WHEN s.id IS NULL THEN a.id END,
                                 coalesce(a.seen=0 AND r.kind='attention',0)
                    ORDER BY a.stamp DESC, a.id DESC)=1 THEN 0
                  WHEN row_number() OVER (
                    PARTITION BY s.client, s.conversation, CASE WHEN s.id IS NULL THEN a.id END
                    ORDER BY a.stamp DESC, a.id DESC)=1 THEN 1
                  ELSE 2 END AS priority
                FROM activity a
                LEFT JOIN activity_session_events s ON s.id=a.id AND ?1
                LEFT JOIN reminder_events r ON r.id=a.id
                ORDER BY priority, a.stamp DESC, a.id DESC LIMIT 40
            ) {EVENT_SELECT} JOIN picked ON picked.id=a.id
            ORDER BY picked.priority, a.stamp DESC, a.id DESC"
        );
        let mut events = Vec::new();
        let mut remaining = 105_000usize;
        for row in tx.prepare_cached(&sql)?.query_map([grouped], |row| {
            let stamp = row.get::<_, i64>(3)?;
            let id = row.get::<_, i64>(0)?;
            Ok((stamp, id, event(grouped, row)?.0))
        })? {
            let (stamp, id, item) = row?;
            let bytes = serde_json::to_vec(&item)?.len();
            if bytes > remaining {
                continue;
            }
            remaining -= bytes;
            events.push((stamp, id, item));
        }
        events.sort_unstable_by_key(|(stamp, id, _)| std::cmp::Reverse((*stamp, *id)));
        let completed: Vec<_> = events.into_iter().map(|(_, _, item)| item).collect();
        let mut running = Vec::new();
        if !crate::clipboard_mode::read(&tx)? {
            for item in tx.prepare_cached("SELECT r.scope_key,r.started,c.source,c.task,c.workspace FROM agent_task_runs r
            JOIN phone_running_context c USING(scope_key) WHERE r.started>=? ORDER BY r.started DESC,r.scope_key LIMIT 25")?
            .query_map([Utc::now().timestamp_millis()-172_800_000],|r| {
                let mut run=json!({"id":r.get_ref(0)?.as_str()?,"startedAt":iso(r.get(1)?),"source":r.get_ref(2)?.as_str()?,"task":r.get_ref(3)?.as_str()?});
                let workspace=r.get_ref(4)?.as_str()?;
                if !workspace.is_empty() { run["workspacePath"]=json!(workspace); }
                Ok(run)
            })? {
            let item=item?;
            let bytes=serde_json::to_vec(&item)?.len();
            if bytes > remaining { break; }
            remaining-=bytes;
            running.push(item);
        }
        }
        let (resolved, suspended) = super::attention::sync_ids(&tx)?;
        let state = json!({"type":"agent.state","resolvedActivityIds":resolved,"suspendedActivityIds":suspended,"generatedAt":Utc::now(),"running":running,
            "completed":completed,"agentDelivery":self.phone_delivery()?});
        tx.commit()?;
        Ok(state)
    }
    pub fn phone_activity_event(&self, id: i64, preferences: Preferences) -> Result<Value> {
        let sql = format!("{EVENT_SELECT} WHERE a.id=?");
        let grouped = activity_policy::Policy::read(&self.db)?.group;
        let (mut item, allowed) = self
            .db
            .prepare_cached(&sql)?
            .query_row([id], |row| event(grouped, row))?;
        let wanted = preferences.wants_alert(item["notificationKind"].as_str().unwrap_or_default());
        item["silent"] = json!(!allowed || !wanted);
        if !wanted {
            item.as_object_mut().unwrap().remove("merged");
        }
        item["sentAt"] = json!(Utc::now());
        item["type"] = json!("agent.completed");
        item["vibrate"] = json!(preferences.vibrate);
        Ok(item)
    }
    /// New companions send the actual events shown to the user. An older
    /// companion only reported a session head, so keep its historic meaning
    /// when (and only when) the scope field is absent.
    pub(crate) fn phone_receipt(&self, body: &Value) -> Result<usize> {
        match body.get("readScope") {
            None => self.phone_seen(&body["activityIds"]),
            Some(scope) if scope == "events" => {
                self.apply_phone_receipt(&body["activityIds"], true)
            }
            Some(_) => Ok(0),
        }
    }

    pub fn phone_seen(&self, incoming: &Value) -> Result<usize> {
        self.apply_phone_receipt(incoming, false)
    }

    fn apply_phone_receipt(&self, incoming: &Value, exact: bool) -> Result<usize> {
        let Some(ids) = incoming.as_array() else {
            return Ok(0);
        };
        let mut total = 0;
        let tx = self.db.unchecked_transaction()?;
        {
            let grouped = !exact && activity_policy::Policy::read(&tx)?.group;
            for id in ids
                .iter()
                .take(40)
                .filter_map(Value::as_str)
                .filter(|id| id.len() <= 19 && id.bytes().all(|b| b.is_ascii_digit()))
                .filter_map(|s| s.parse::<i64>().ok())
            {
                total +=
                    activity_policy::mark_seen(&tx, id, grouped, activity_policy::Receipt::Phone)?;
            }
        }
        tx.commit()?;
        Ok(total)
    }
}

pub(crate) fn purge_unshared_runs(db: &Connection) -> Result<()> {
    db.execute("DELETE FROM phone_running_context WHERE NOT EXISTS(SELECT 1 FROM phone_agent_settings WHERE sharing=1)",[])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_keeps_silent_events_quiet_and_ignores_acknowledgements_for_cleared_history()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        s.notify(
            &json!({"source":"Codex","kind":"attention","message":"quiet","alertPhone":false}),
        )?;
        let item = s.phone_activity_snapshot()?["completed"][0].clone();
        assert_eq!(item["silent"], true);
        s.db.execute("DELETE FROM activity", [])?;
        drop(s);
        let s = Store::open(dir.path(), false)?;
        s.notify(&json!({"source":"Codex","kind":"attention","message":"new"}))?;
        let latest = s.phone_activity_snapshot()?["completed"][0].clone();
        assert_eq!(latest["silent"], false);
        assert_ne!(item["activityId"], latest["activityId"]);
        assert_eq!(s.phone_seen(&json!([item["activityId"]]))?, 0);
        assert_eq!(s.phone_activity_snapshot()?["completed"][0]["unseen"], true);
        Ok(())
    }

    #[test]
    fn pending_requests_survive_a_newer_completion_and_a_full_mobile_snapshot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let send = |conversation: &str, kind: &str, message: &str| {
            s.notify(&json!({"source":"Codex", "conversationId":conversation,
                "kind":kind, "message":message,"deliveryId":message}))
                .map(|record| record.unwrap().id)
        };
        let first = send("a", "attention", "first request")?;
        let second = send("b", "attention", "second request")?;
        let latest = send("a", "completion", "automated checks finished")?;
        assert_eq!(s.inbox_counts()?, (2, 2));
        let feed = s.activity_page(None, 10)?;
        assert_eq!(feed[0].id, latest);
        assert_eq!(feed[0].request_preview.as_ref().unwrap().0, "first request");
        let snapshot = s.phone_activity_snapshot()?;
        let events = snapshot["completed"].as_array().unwrap();
        assert_eq!(events.len(), 3);
        for (idx, id) in [latest, second, first].iter().enumerate() {
            assert_eq!(events[idx]["activityId"], id.to_string());
        }
        for i in 0..55 {
            send(&format!("other-{i}"), "completion", &format!("extra {i}"))?;
        }
        let snapshot = s.phone_activity_snapshot()?;
        let events = snapshot["completed"].as_array().unwrap();
        assert_eq!(events.len(), 40);
        assert_eq!(events[0]["summary"], "extra 54");
        assert_eq!(events[38]["activityId"], second.to_string());
        assert_eq!(events[39]["activityId"], first.to_string());
        assert_eq!(s.phone_seen(&json!([latest.to_string()]))?, 2);
        assert_eq!(s.inbox_counts()?, (56, 1));
        let snapshot = s.phone_activity_snapshot()?;
        let events = snapshot["completed"].as_array().unwrap();
        assert_eq!(events[39]["activityId"], second.to_string());
        assert!(events[39]["unseen"].as_bool().unwrap());
        Ok(())
    }

    #[test]
    fn event_receipts_leave_other_requests_in_the_same_card_unread() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let send = |conversation: &str, kind: &str, message: &str| {
            s.notify(&json!({"source":"Codex","conversationId":conversation,"kind":kind,"message":message,"deliveryId":message}))
                .map(|entry|entry.unwrap().id.to_string())
        };
        let first = send("a", "attention", "choose a file")?;
        let b = send("b", "attention", "confirm the position")?;
        let other = send("a", "attention", "choose a format")?;
        let done = send("a", "completion", "checks passed")?;
        let receipt = |ids: Value| {
            s.phone_receipt(&json!({"type":"agent.seen","readScope":"events","activityIds":ids}))
        };
        assert_eq!(receipt(json!([other, done, done, "invalid", -5]))?, 2);
        assert_eq!(receipt(json!([other, done]))?, 0);
        assert_eq!(s.inbox_counts()?, (2, 2));
        let page = s.activity_page(None, 8)?;
        assert_eq!(
            page.iter()
                .find(|r| r.id.to_string() == done)
                .unwrap()
                .request_preview
                .as_ref()
                .unwrap()
                .0,
            "choose a file"
        );
        assert_eq!(
            s.phone_receipt(&json!({"readScope":null,"activityIds":[done]}))?,
            0
        );
        assert_eq!(
            s.phone_receipt(&json!({"readScope":"unknown","activityIds":[b]}))?,
            0
        );
        let late = send("a", "attention", "one more request")?;
        assert_eq!(receipt(json!([first]))?, 1);
        assert_eq!(s.inbox_counts()?, (2, 2));
        assert_eq!(receipt(json!([late]))?, 1);
        assert_eq!(s.inbox_counts()?, (1, 1));
        assert_eq!(receipt(json!([b]))?, 1);
        assert_eq!(s.inbox_counts()?, (0, 0));
        Ok(())
    }

    #[test]
    fn exact_receipts_only_cover_the_visible_subset_even_at_the_snapshot_limit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        for index in 0..46 {
            s.notify(&json!({"source":"Codex","conversationId":"one","kind":"attention","message":format!("confirm {index}"),"deliveryId":format!("receipt-{index}")}))?;
        }
        let received: Vec<_> = s.phone_activity_snapshot()?["completed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["activityId"].clone())
            .collect();
        assert_eq!(received.len(), 40);
        assert_eq!(
            s.phone_receipt(&json!({"readScope":"events","activityIds":received}))?,
            40
        );
        assert_eq!(s.inbox_counts()?, (1, 1));
        let next = s.phone_activity_snapshot()?;
        let unread = next["completed"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["unseen"] == true)
            .collect::<Vec<_>>();
        assert!(!unread.is_empty());
        assert!(
            unread
                .iter()
                .all(|event| !received.contains(&event["activityId"]))
        );
        Ok(())
    }

    #[test]
    fn phone_snapshot_reserves_space_for_other_sessions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        s.notify(&json!({"source":"Codex","conversationId":"quiet","kind":"attention","message":"approve"}))?;
        for i in 0..45 {
            s.notify(&json!({"source":"Codex","conversationId":"busy","message":i.to_string()}))?;
        }
        let state = s.phone_activity_snapshot()?;
        let list = state["completed"].as_array().unwrap();
        assert_eq!(list.len(), 40);
        assert_eq!(list[0]["summary"], "44");
        assert_eq!(list[39]["conversationId"], "quiet");
        assert_eq!(list[39]["unseen"], true);
        Ok(())
    }

    #[test]
    fn snapshot_limits_history_and_keeps_running_text_only_while_shared() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        store.observe_task("QA", "example", "C:/fixture", "task before sharing", false)?;
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM phone_running_context", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
        store.db.execute(
            "INSERT INTO phone_devices VALUES('phone','test','qa','room',X'00',0)",
            [],
        )?;
        let prefs = Preferences {
            sharing: true,
            ..Preferences::default()
        };
        prefs.save(&store.db, "phone")?;
        for index in 0..52 {
            store.notify(&json!({"source":"QA","deliveryId":index.to_string(),"message":format!("example {index}"),
                "detail":"汉".repeat(3000),"kind":"completion","task":"ordinary"}))?;
            store.observe_task(
                "QA",
                &format!("thread-{index}"),
                "C:/fixture",
                &format!("test running {index}"),
                false,
            )?;
        }
        let state = store.phone_activity_snapshot()?;
        assert_eq!(state["running"].as_array().unwrap().len(), 25);
        assert_eq!(state["completed"].as_array().unwrap().len(), 40);
        assert_eq!(state["completed"][0]["summary"], "example 51");
        assert!(state["completed"][0]["detail"].as_str().unwrap().len() <= 1200);
        assert_eq!(
            state["agentDelivery"],
            json!({"completion":false,"attention":true})
        );
        assert!(serde_json::to_vec(&state)?.len() < 128 * 1024);
        Preferences::default().save(&store.db, "phone")?;
        purge_unshared_runs(&store.db)?;
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM phone_running_context", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}
