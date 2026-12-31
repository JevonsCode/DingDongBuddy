//! A reply, a permission decision, reading history, and snoozing are distinct.
//! Store only opaque identity and timestamps. No user prompt is required here.
use super::{Store, activity_policy, reminders::Delivered};
use anyhow::{Result, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod observer;
pub(crate) use observer::watch;
const HOLD_MS: i64 = 60_000;
const LATER_MS: i64 = 600_000;

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
    CREATE TABLE IF NOT EXISTS tray_acknowledged(
      id INTEGER PRIMARY KEY REFERENCES activity(id) ON DELETE CASCADE
    );
    CREATE INDEX IF NOT EXISTS activity_unread ON activity(id) WHERE seen=0;
    CREATE TABLE IF NOT EXISTS attention_state(
      id INTEGER PRIMARY KEY REFERENCES activity(id) ON DELETE CASCADE,
      category TEXT NOT NULL, turn TEXT NOT NULL, request TEXT NOT NULL,
      submission INTEGER NOT NULL DEFAULT 0, hold_until INTEGER NOT NULL DEFAULT 0,
      wake INTEGER NOT NULL DEFAULT 0, resolved INTEGER NOT NULL DEFAULT 0
    );
    CREATE TRIGGER IF NOT EXISTS tray_snoozed AFTER UPDATE OF wake ON attention_state
    WHEN NEW.wake>0 BEGIN DELETE FROM tray_acknowledged WHERE id=NEW.id; END;
    CREATE INDEX IF NOT EXISTS attention_request ON attention_state(request) WHERE request<>'';
    CREATE INDEX IF NOT EXISTS attention_wake ON attention_state(wake) WHERE wake>0;
    CREATE INDEX IF NOT EXISTS attention_holds ON attention_state(hold_until) WHERE hold_until>0;
    CREATE INDEX IF NOT EXISTS attention_closed ON attention_state(resolved DESC) WHERE resolved>0;
    CREATE TABLE IF NOT EXISTS attention_receipts(
      scope TEXT PRIMARY KEY, cutoff INTEGER NOT NULL, turn TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS attention_age ON attention_receipts(cutoff);
    ",
    )?;
    Ok(())
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
fn opaque(raw: &str) -> String {
    if raw.is_empty() {
        String::new()
    } else {
        crate::bridge::content_version(&raw)
    }
}

pub(super) struct Request {
    approval: bool,
    turn: String,
    request: String,
}
impl Request {
    pub(super) fn new(v: &Value) -> Self {
        let kind = field(v, "requestKind").to_ascii_lowercase();
        let key = field(v, "deliveryId").to_ascii_lowercase();
        let approval = [
            "requestKind",
            "notification_type",
            "notificationKind",
            "kind",
        ]
        .iter()
        .any(|k| {
            matches!(
                field(v, k)
                    .to_ascii_lowercase()
                    .replace(['-', ' '], "_")
                    .as_str(),
                "approval"
                    | "permission"
                    | "permission_prompt"
                    | "permission_request"
                    | "approval_request"
                    | "permissionrequest"
                    | "approvalrequest"
                    | "approval_required"
                    | "requires_approval"
                    | "awaiting_approval"
            )
        }) || [
            "approval:",
            "permissionrequest:",
            "approvalrequest:",
            "permission:",
        ]
        .iter()
        .any(|prefix| key.starts_with(prefix))
            || (kind != "question"
                && ["message", "detail"].iter().any(|k| {
                    let s = field(v, k).to_lowercase();
                    [
                        "授权",
                        "审批",
                        "权限",
                        "批准",
                        "permission",
                        "approval",
                        "approve",
                        "authorize",
                    ]
                    .iter()
                    .any(|needle| s.contains(needle))
                }));
        Self {
            approval,
            turn: opaque(field(v, "turnId")),
            request: opaque(field(v, "requestId")),
        }
    }
}
#[derive(PartialEq, Eq)]
pub(super) enum Repeat {
    New,
    Duplicate,
    QuietUpdate,
}

impl Request {
    pub(super) fn already_answered(&self, client: &str, conv: &str, created: Option<i64>) -> bool {
        !self.approval
            && client == "codex"
            && conv.len() == 36
            && created.is_some_and(|time| observer::answered(conv, time))
    }

    // When a tool call ID is reused in a later turn, an identical delivery
    // token must not hide the new decision. Transports may also redeliver
    // the same call with a different token or newer timestamp.
    pub(super) fn identity(&self, client: &str, conv: &str) -> Option<String> {
        (!self.request.is_empty() && !self.turn.is_empty()).then(|| {
            crate::bridge::content_version(&(
                "attention-v1",
                client,
                conv,
                &self.turn,
                self.approval,
                &self.request,
            ))
        })
    }

    pub(super) fn identified(&self) -> bool {
        !self.request.is_empty() || !self.turn.is_empty()
    }

    // Stable request IDs survive retries through different transports. Only
    // compare free-form prompts when neither side has a stronger request ID.
    pub(super) fn repeat(
        &self,
        db: &Connection,
        client: &str,
        conv: &str,
        message: &str,
        detail: &str,
        grouped: bool,
    ) -> Result<Repeat> {
        let now = Utc::now().timestamp_millis();
        if !self.request.is_empty() {
            let category = if self.approval {
                "approval"
            } else {
                "question"
            };
            let known: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM attention_state s JOIN reminder_events r USING(id)
                 WHERE s.request<>'' AND s.request=?1 AND s.category=?2
                 AND r.client=?3 AND r.conversation=?4 AND r.reminder_id='attention'
                 AND (s.turn=?5 OR s.turn='' OR ?5='')
                 AND (s.resolved=0 OR s.resolved>?6))",
                params![
                    self.request,
                    category,
                    client,
                    conv,
                    self.turn,
                    now - 86_400_000
                ],
                |row| row.get(0),
            )?;
            return Ok(if known {
                Repeat::Duplicate
            } else {
                Repeat::New
            });
        }
        if !grouped || self.approval {
            return Ok(Repeat::New);
        }
        // A second wording of the same pending question stays in history.
        // Only a known shared turn can silence a different message.
        let same: Option<bool> = db.query_row(
            "SELECT max(a.message=?4 AND r.detail=?5)
             FROM attention_state s JOIN reminder_events r USING(id) JOIN activity a USING(id)
             WHERE r.client=?1 AND r.conversation=?2 AND r.reminder_id='attention'
             AND s.category='question' AND s.request='' AND s.turn=?3
             AND a.seen=0 AND s.resolved=0 AND (?3<>'' OR a.stamp>=?6)",
            params![client, conv, self.turn, message, detail, now - 120_000],
            |row| row.get(0),
        )?;
        Ok(match same {
            Some(true) => Repeat::Duplicate,
            Some(false) if !self.turn.is_empty() => Repeat::QuietUpdate,
            _ => Repeat::New,
        })
    }
}

pub(super) fn record(db: &Connection, id: i64, preset: &str, r: &Request) -> Result<()> {
    let category = if preset != "attention" {
        "named"
    } else if r.approval {
        "approval"
    } else {
        "question"
    };
    db.execute(
        "INSERT INTO attention_state(id,category,turn,request) VALUES(?,?,?,?)",
        params![id, category, r.turn, r.request],
    )?;
    Ok(())
}
fn scope(client: &str, conv: &str) -> String {
    crate::bridge::content_version(&(client, conv))
}

fn request_scope(client: &str, conv: &str, request: &str) -> String {
    crate::bridge::content_version(&("request", client, conv, request))
}

pub(super) fn obsolete(
    db: &Connection,
    client: &str,
    conv: &str,
    r: &Request,
    created: Option<i64>,
) -> Result<bool> {
    // An exact decision may arrive before its original notification, even
    // if that notification did not carry a timestamp. Never guess by topic.
    if !r.request.is_empty()
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM attention_receipts WHERE scope=?1
         AND cutoff>=coalesce(?2,cutoff) AND cutoff>?3)",
            params![
                request_scope(client, conv, &r.request),
                created,
                Utc::now().timestamp_millis() - 86_400_000
            ],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(true);
    }
    if r.approval || created.is_none() {
        return Ok(false);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM attention_receipts
        WHERE scope=?1 AND cutoff>=?2 AND (turn='' OR turn<>?3 OR cutoff>?2))",
        params![scope(client, conv), created, r.turn],
        |r| r.get(0),
    )?)
}

impl Store {
    pub(crate) fn conversation_progress(&self, v: &Value) -> Result<(Value, bool)> {
        let client = activity_policy::client("", field(v, "source"));
        let conv = field(v, "conversationId");
        ensure!(
            client != "unknown" && !conv.is_empty() && conv.len() <= 512,
            "缺少可靠的会话标识"
        );
        let phase = field(v, "phase");
        ensure!(
            matches!(phase, "submitted" | "failed" | "continued" | "resolved"),
            "未知回执"
        );
        let now = Utc::now().timestamp_millis();
        let cutoff =
            chrono::DateTime::parse_from_rfc3339(field(v, "createdAt"))?.timestamp_millis();
        ensure!(
            cutoff <= now + 2000 && cutoff > now - 86_400_000,
            "回执时间无效"
        );
        let turn = opaque(field(v, "turnId"));
        let request = opaque(field(v, "requestId"));
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        // Clipboard-only can retire pre-existing questions, but must never
        // track submissions, store new receipts or start a delivery.
        let paused = crate::clipboard_mode::read(&tx)?;
        if paused && !matches!(phase, "continued" | "resolved") {
            return Ok((json!({"status":"unchanged"}), false));
        }
        let match_id = phase == "resolved";
        ensure!(!match_id || !request.is_empty(), "缺少请求标识");
        // Never use a program title or workspace as proof. The submission
        // cutoff, not the time of confirmation, protects a newer question.
        let ids = tx
            .prepare_cached(
                "SELECT l.id FROM attention_state l
               JOIN reminder_events r USING(id) JOIN activity a USING(id)
               WHERE r.client=?1 AND r.conversation=?2 AND l.resolved=0
                 AND (coalesce(r.created,a.stamp)<=?3 OR (?4 AND r.created IS NULL)) AND r.reminder_id='attention'
                 AND ((?4 AND l.request=?5) OR
                   (NOT ?4 AND l.category='question' AND (?6='' OR l.turn<>?6 OR coalesce(r.created,a.stamp)<?3)))",
            )?
            .query_map(
                params![client, conv, cutoff, match_id, request, turn],
                |row| row.get::<_, i64>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut count = 0usize;
        for id in ids {
            match phase {
                "submitted" if cutoff + HOLD_MS > now => {
                    count+=tx.execute("UPDATE attention_state SET hold_until=?2,submission=?3
                         WHERE id=?1 AND submission<?3 AND EXISTS(SELECT 1 FROM activity WHERE id=?1 AND seen=0)",
                         (id,cutoff+HOLD_MS,cutoff))?;
                }
                "failed" => {
                    count += tx.execute(
                        "UPDATE attention_state SET hold_until=?3
                            WHERE id=?1 AND submission=?2 AND hold_until>0",
                        (id, cutoff, now),
                    )?;
                }
                "continued" | "resolved" => {
                    count += tx.execute(
                        "UPDATE attention_state SET resolved=?,wake=0,hold_until=0 WHERE id=?",
                        (now, id),
                    )?;
                    tx.execute("UPDATE activity SET seen=1 WHERE id=?", [id])?;
                }
                _ => {}
            }
        }
        if !paused && (phase == "continued" || match_id) {
            let confirmed = if match_id {
                request_scope(client, conv, &request)
            } else {
                scope(client, conv)
            };
            tx.execute(
                "INSERT INTO attention_receipts(scope,cutoff,turn) VALUES(?,?,?)
               ON CONFLICT(scope) DO UPDATE SET cutoff=excluded.cutoff,turn=excluded.turn
               WHERE excluded.cutoff>attention_receipts.cutoff",
                params![confirmed, cutoff, turn],
            )?;
            tx.execute(
                "DELETE FROM attention_receipts WHERE cutoff<?",
                [now - 86_400_000],
            )?;
            tx.execute("DELETE FROM attention_receipts WHERE scope IN (SELECT scope FROM attention_receipts ORDER BY cutoff DESC LIMIT -1 OFFSET 2048)",[])?;
        }
        tx.commit()?;
        Ok((
            json!({"status":if count>0 {"updated"} else {"unchanged"},"affectedCount":count}),
            count > 0 && !paused,
        ))
    }

    pub(crate) fn active_attention(&self) -> Result<BTreeSet<i64>> {
        let mut q = self.db.prepare_cached(
            "SELECT l.id FROM attention_state l JOIN activity a USING(id)
              WHERE a.seen=0 AND l.resolved=0 AND l.wake=0 AND l.hold_until=0",
        )?;
        Ok(q.query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn pending_count(&self, active: &BTreeSet<i64>) -> Result<usize> {
        if active.len() < 2 || !activity_policy::Policy::read(&self.db)?.group {
            return Ok(active.len());
        }
        // Use the same membership as the phone and feed. Ungrouped events
        // (including named reminders) have no session row and count separately.
        Ok(self.db.query_row(
            "SELECT count(*) FROM (SELECT 1 FROM attention_state l JOIN activity a USING(id)
               LEFT JOIN activity_session_events s USING(id)
               WHERE a.seen=0 AND l.resolved=0 AND l.wake=0 AND l.hold_until=0
               GROUP BY s.client,s.conversation,CASE WHEN s.id IS NULL THEN l.id END)",
            [],
            |r| r.get::<_, u32>(0).map(|n| n as usize),
        )?)
    }
    pub(crate) fn is_snoozed(&self, id: i64) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM attention_state JOIN activity USING(id)
             WHERE id=? AND resolved=0 AND seen=0 AND wake>0 AND hold_until=0)",
            [id],
            |r| r.get(0),
        )?)
    }
    pub(crate) fn snooze(&self, id: i64, undo: bool) -> Result<bool> {
        let now = Utc::now().timestamp_millis();
        Ok(self.db.execute(
            "UPDATE attention_state SET wake=?2 WHERE id=?1 AND resolved=0 AND hold_until=0
             AND ((?3 AND wake>?4) OR (NOT ?3 AND wake=0))
             AND EXISTS (SELECT 1 FROM activity WHERE id=?1 AND seen=0)",
            (id, if undo { 0 } else { now + LATER_MS }, undo, now),
        )? == 1)
    }

    pub(crate) fn can_deliver(&self, id: i64) -> bool {
        self.db.query_row("SELECT EXISTS(SELECT 1 FROM activity a LEFT JOIN attention_state l USING(id)
            WHERE a.id=? AND a.seen=0 AND coalesce(l.resolved,0)=0 AND coalesce(l.wake,0)=0 AND coalesce(l.hold_until,0)=0)",[id],|r|r.get(0)).unwrap_or(false)
    }

    // Consume the deadline and check the original ID in the same transaction.
    // One quiet visual reminder, no duplicate sound, even after a restart.
    fn wake_attention(&self, now: i64) -> Result<(bool, Vec<Delivered>)> {
        if !self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM attention_state WHERE wake>0 AND wake<=?1)
             OR EXISTS(SELECT 1 FROM attention_state WHERE hold_until>0 AND hold_until<=?1)",
            [now],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok((false, vec![]));
        }
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let ids = tx
            .prepare_cached(
                "UPDATE attention_state SET
                 wake=CASE WHEN wake<=?1 THEN 0 ELSE wake END,
                 hold_until=CASE WHEN hold_until<=?1 THEN 0 ELSE hold_until END
              WHERE (wake>0 AND wake<=?1) OR (hold_until>0 AND hold_until<=?1) RETURNING id",
            )?
            .query_map([now], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut alerts = vec![];
        let local = chrono::Local::now();
        use chrono::Timelike;
        let minute = (local.hour() * 60 + local.minute()) as u16;
        let quiet = super::reminder_timing::read(&tx)?.suppress("attention", minute, None);
        if !quiet && !crate::clipboard_mode::read(&tx)? {
            for id in &ids {
                let info=tx.query_row("SELECT a.source,a.message,r.client,r.conversation
                   FROM activity a JOIN reminder_events r USING(id) JOIN attention_state l USING(id)
                   JOIN activity_context c USING(id) JOIN reminder_profiles p ON p.id=r.reminder_id
                   WHERE a.id=?1 AND l.resolved=0 AND l.wake=0 AND l.hold_until=0 AND a.seen=0
                   AND json_extract(p.document,'$.enabled') IS NOT 0 AND json_extract(c.document,'$.silent') IS NOT 1",
                   [id],|row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?))).optional()?;
                if let Some((source, message, client, conv)) = info {
                    alerts.push(Delivered {
                        id: *id,
                        source,
                        message,
                        conversation: if conv.is_empty() || client == "unknown" {
                            String::new()
                        } else {
                            scope(&client, &conv)
                        },
                        attention: true,
                        alert_desktop: true,
                        sound: "muted".into(),
                        custom_sound: None,
                        consumed: false,
                    });
                }
            }
        }
        tx.commit()?;
        Ok((!ids.is_empty(), alerts))
    }
}

pub(super) fn sync_ids(db: &Connection) -> Result<(Vec<String>, Vec<String>)> {
    let list = |sql: &str| -> Result<Vec<String>> {
        Ok(db
            .prepare_cached(sql)?
            .query_map([], |r| r.get::<_, i64>(0).map(|id| id.to_string()))?
            .collect::<rusqlite::Result<_>>()?)
    };
    Ok((
        list(
            "SELECT id FROM attention_state WHERE resolved>0 ORDER BY resolved DESC,id DESC LIMIT 256",
        )?,
        list(
            "SELECT id FROM attention_state JOIN activity USING(id) WHERE resolved=0 AND seen=0 AND (wake>0 OR hold_until>0) ORDER BY id DESC LIMIT 256",
        )?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example(conv: &str, key: &str, kind: &str, time: i64) -> Value {
        json!({"source":"Codex","conversationId":conv,"kind":"attention","requestKind":kind,
        "deliveryId":key,"requestId":key,"turnId":key,"message":"Please choose","createdAt":chrono::DateTime::from_timestamp_millis(time)})
    }

    #[test]
    fn request_identity_outlives_delivery_retries_and_replies() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let t = Utc::now().timestamp_millis() - 1000;
        let s = Store::open(dir.path(), false)?;
        for kind in ["question", "approval"] {
            let first = example("alpha", kind, kind, t);
            assert!(s.notify(&first)?.unwrap().alert_desktop);
            let mut retry = first.clone();
            retry["deliveryId"] = json!(format!("hook-{kind}"));
            retry["message"] = json!("Updated prompt");
            assert!(s.notify(&retry)?.is_none());
            let phase = if kind == "question" {
                "continued"
            } else {
                "resolved"
            };
            let receipt = json!({"source":"Codex","conversationId":"alpha","phase":phase,
                "requestId":kind,"turnId":kind,"createdAt":chrono::DateTime::from_timestamp_millis(t+20)});
            assert_eq!(s.conversation_progress(&receipt)?.0["affectedCount"], 1);
            retry["createdAt"] = json!(Utc::now());
            retry["deliveryId"] = json!(format!("later-{kind}"));
            assert!(Store::open(dir.path(), false)?.notify(&retry)?.is_none());
            retry["conversationId"] = json!("beta");
            assert!(s.notify(&retry)?.unwrap().alert_desktop);
            retry["conversationId"] = json!("alpha");
            retry["turnId"] = json!("next-turn");
            assert!(s.notify(&retry)?.unwrap().alert_desktop);
        }
        Ok(())
    }

    #[test]
    fn grouped_question_retries_do_not_hide_independent_decisions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let mut v = json!({"source":"Codex","conversationId":"abc","kind":"attention",
            "requestKind":"question","message":"Choose folder","deliveryId":"mcp","turnId":"T"});
        assert!(s.notify(&v)?.unwrap().alert_desktop);
        v["deliveryId"] = json!("hook");
        assert!(s.notify(&v)?.is_none());
        v["deliveryId"] = json!("next");
        v["message"] = json!("Still waiting for a choice");
        assert!(!s.notify(&v)?.unwrap().alert_desktop);
        v["requestId"] = json!("new-request");
        v["deliveryId"] = json!("new-request");
        assert!(s.notify(&v)?.unwrap().alert_desktop);
        v["deliveryId"] = Value::Null;
        v["requestId"] = json!("grant");
        v["requestKind"] = json!("approval");
        assert!(s.notify(&v)?.unwrap().alert_desktop);
        v["requestId"] = json!("grant2");
        assert!(s.notify(&v)?.unwrap().alert_desktop);
        v["requestId"] = Value::Null;
        v["requestKind"] = json!("question");
        v["turnId"] = json!("T2");
        assert!(s.notify(&v)?.unwrap().alert_desktop);
        Ok(())
    }

    #[test]
    fn answer_closes_older_questions_but_not_other_clients_permissions_or_new_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let t = Utc::now().timestamp_millis() - 200;
        let send = |v| -> Result<i64> { Ok(s.notify(&v)?.unwrap().id) };
        let old = send(example("alpha", "old", "question", t - 10))?;
        let approval = send(example("alpha", "grant", "approval", t - 11))?;
        let other = send(example("beta", "old", "question", t - 10))?;
        let mut cli = example("alpha", "other", "question", t - 9);
        cli["source"] = json!("Codex CLI");
        let terminal = send(cli)?;
        let mut v = json!({"source":"Codex","conversationId":"alpha","turnId":"fresh","phase":"submitted","createdAt":chrono::DateTime::from_timestamp_millis(t)});
        assert_eq!(s.conversation_opened(&v)?.0["acknowledgedCount"], 0);
        assert_eq!(s.conversation_progress(&v)?.0["affectedCount"], 1);
        assert_eq!(
            s.phone_activity_snapshot()?["suspendedActivityIds"],
            json!([old.to_string()])
        );
        assert!(s.can_deliver(approval));
        let new = send(example("alpha", "fresh", "question", t))?;
        let later = send(example("alpha", "later", "question", t + 1))?;
        v["phase"] = json!("continued");
        assert_eq!(s.conversation_progress(&v)?.0["affectedCount"], 1);
        assert!(!s.conversation_progress(&v)?.1);
        assert!(
            s.notify(&example("alpha", "late", "question", t - 2))?
                .is_none()
        );
        for id in [other, terminal, new, later, approval] {
            assert!(s.can_deliver(id));
        }
        let after = Store::open(dir.path(), false)?;
        assert_eq!(
            after.phone_activity_snapshot()?["resolvedActivityIds"],
            json!([old.to_string()])
        );
        let pushed = after.phone_activity_event(old, Default::default())?;
        assert_eq!(pushed["silent"], true);
        assert_eq!(pushed["unseen"], false);
        assert_eq!(pushed["resolved"], true);
        assert!(!after.snooze(old, false)?);
        v["phase"] = json!("resolved");
        assert!(s.conversation_progress(&v).is_err());
        v["requestId"] = json!("grant");
        assert!(s.conversation_progress(&v)?.1);
        assert!(!s.can_deliver(approval));
        assert!(s.can_deliver(later));
        Ok(())
    }

    #[test]
    fn same_turn_steering_retires_only_the_earlier_questions_in_a_group() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let t = Utc::now().timestamp_millis() - 25;
        let first = s.notify(&example("a", "x", "question", t - 1))?.unwrap().id;
        let second = s.notify(&example("a", "y", "approval", t - 1))?.unwrap().id;
        assert_eq!(s.pending_count(&s.active_attention()?)?, 1);
        assert!(s.snooze(first, false)? && s.is_snoozed(first)?);
        let reply = json!({"source":"Codex","conversationId":"a","turnId":"x","phase":"continued","createdAt":chrono::DateTime::from_timestamp_millis(t)});
        assert_eq!(s.conversation_progress(&reply)?.0["affectedCount"], 1);
        assert!(!s.is_snoozed(first)? && s.can_deliver(second));
        Ok(())
    }
    #[test]
    fn timeout_failure_snooze_undo_and_reply_have_separate_deadlines() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let t = Utc::now().timestamp_millis();
        let id = s
            .notify(&example("thread", "before", "question", t - 10))?
            .unwrap()
            .id;
        let mut progress = json!({"source":"Codex","conversationId":"thread","phase":"submitted","createdAt":chrono::DateTime::from_timestamp_millis(t)});
        s.conversation_progress(&progress)?;
        assert!(!s.can_deliver(id));
        assert!(!s.wake_attention(t + HOLD_MS - 1)?.0);
        assert_eq!(s.wake_attention(t + HOLD_MS)?.1.len(), 1);
        assert!(s.can_deliver(id));
        progress["createdAt"] = json!(chrono::DateTime::from_timestamp_millis(t + 1));
        s.conversation_progress(&progress)?;
        progress["phase"] = json!("failed");
        s.conversation_progress(&progress)?;
        assert!(s.wake_attention(Utc::now().timestamp_millis() + 100)?.0);
        assert!(s.snooze(id, false)?);
        assert!(!s.can_deliver(id));
        assert!(s.snooze(id, true)?);
        assert!(s.can_deliver(id));
        assert!(s.snooze(id, false)?);
        assert!(!s.wake_attention(t + LATER_MS - 1)?.0);
        let alerts = s
            .wake_attention(Utc::now().timestamp_millis() + LATER_MS)?
            .1;
        assert_eq!(alerts[0].id, id);
        assert_eq!(alerts[0].sound, "muted");
        assert!(s.snooze(id, false)?);
        progress["phase"] = json!("continued");
        assert!(s.conversation_progress(&progress)?.1);
        assert!(!s.wake_attention(t + 2 * LATER_MS)?.0);
        assert!(s.active_attention()?.is_empty());
        Ok(())
    }

    #[test]
    fn clipboard_mode_only_retires_existing_rows_without_new_tracking_or_delivery() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let t = Utc::now().timestamp_millis() - 10;
        let id = s
            .notify(&example("thread", "older", "question", t))?
            .unwrap()
            .id;
        s.set_setting(crate::clipboard_mode::KEY, "true")?;
        let reply = json!({"source":"Codex","conversationId":"thread","phase":"continued","createdAt":Utc::now()});
        let (doc, send) = s.conversation_progress(&reply)?;
        assert_eq!(doc["affectedCount"], 1);
        assert!(!send && !s.can_deliver(id));
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM attention_receipts", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
    #[test]
    fn exact_decisions_win_over_late_untimed_delivery_without_hiding_new_questions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let t = Utc::now().timestamp_millis() - 10;
        for (key, message) in [("Approval:1", "OK?"), ("abc2", "Do you approve?")] {
            let mut v = example("thread", key, "", t - 5);
            v["message"] = json!(message);
            let id = s.notify(&v)?.unwrap().id;
            assert!(!s.conversation_progress(&json!({"source":"Codex","conversationId":"thread","phase":"continued","createdAt":Utc::now()}))?.1);
            assert!(s.can_deliver(id));
        }
        let done = json!({"source":"Codex","conversationId":"thread","phase":"resolved","requestId":"late","createdAt":Utc::now()});
        assert!(!s.conversation_progress(&done)?.1);
        let mut v = example("thread", "late", "approval", t);
        v["createdAt"] = Value::Null;
        assert!(s.notify(&v)?.is_none());
        v["requestId"] = json!("unrelated");
        assert!(s.notify(&v)?.is_some());
        Ok(())
    }
    #[test]
    fn plain_reply_cannot_consume_named_or_implicitly_protected_requests() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let t = Utc::now().timestamp_millis();
        let mut v = example("thread", "permission-id", "", t - 300);
        v["message"] = json!("请在原会话确认权限");
        let id = s.notify(&v)?.unwrap().id;
        s.change_reminder(&json!({"id":"test-signal","name":"Named","sound":"muted"}))?;
        let custom = s
            .notify(
                &json!({"source":"Codex","conversationId":"thread","reminderId":"test-signal"}),
            )?
            .unwrap()
            .id;
        let event = json!({"source":"Codex","conversationId":"thread","phase":"continued","createdAt":Utc::now()});
        assert!(!s.conversation_progress(&event)?.1);
        assert!(s.can_deliver(id) && s.can_deliver(custom));
        assert!(
            s.conversation_progress(
                &json!({"source":"Codex","phase":"continued","createdAt":Utc::now()})
            )
            .is_err()
        );
        Ok(())
    }
}
