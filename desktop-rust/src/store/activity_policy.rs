use anyhow::Result;
use rusqlite::{Connection, TransactionBehavior, params};

pub(crate) const REMEMBER: &str = "dingdong.agentActivity.remember";
pub(crate) const GROUP: &str = "dingdong.agentActivity.groupRepeatedSessions";
pub(crate) const ITEMS: &str = "dingdong.agentActivity.maxItems";
pub(crate) const HOURS: &str = "dingdong.agentActivity.countHours";
pub(crate) const MAX_HOURS: i64 = 24 * 365;

pub(crate) struct Policy {
    pub remember: bool,
    pub group: bool,
    pub items: i64,
    pub hours: i64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            remember: true,
            group: true,
            items: 500,
            hours: 24,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    pub items: i64,
    pub hours: i64,
}
impl Default for Limits {
    fn default() -> Self {
        Self::from(Policy::default())
    }
}
impl From<Policy> for Limits {
    fn from(p: Policy) -> Self {
        Self {
            items: p.items,
            hours: p.hours,
        }
    }
}
impl Limits {
    pub(crate) fn checked(items: Option<i64>, hours: Option<i64>) -> Result<Self, &'static str> {
        Ok(Self {
            items: items
                .filter(|n| (1..=5000).contains(n))
                .ok_or("详细记录上限可设为 1 到 5000")?,
            hours: hours
                .filter(|n| (1..=MAX_HOURS).contains(n))
                .ok_or("计数时间范围可设为 1 到 8760 小时")?,
        })
    }
    pub(crate) fn read(db: &Connection) -> Result<Self> {
        Ok(Policy::read(db)?.into())
    }
    pub(crate) fn save(
        self,
        db: &Connection,
        expected: Self,
        confirmed: Option<usize>,
    ) -> Result<super::retention::Update> {
        use super::retention::Update;
        Self::checked(Some(self.items), Some(self.hours)).map_err(anyhow::Error::msg)?;
        let tx = rusqlite::Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
        anyhow::ensure!(
            Self::read(&tx)? == expected,
            "保留设置已更改，请重新打开设置"
        );
        let mut affected = 0;
        if self.items != expected.items {
            affected = usize::try_from(tx.query_row(
                "SELECT max(0,count(*)-?1) FROM activity",
                [self.items],
                |r| r.get::<_, i64>(0),
            )?)?;
            if affected > 0 && confirmed != Some(affected) {
                return Ok(Update::Review(affected));
            }
            if affected > 0 {
                trim(&tx, self.items, chrono::Utc::now().timestamp_millis())?;
            }
        }
        for (key, value, prior) in [
            (ITEMS, self.items, expected.items),
            (HOURS, self.hours, expected.hours),
        ] {
            if prior != value {
                tx.execute("INSERT INTO settings VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value.to_string()])?;
            }
        }
        tx.commit()?;
        Ok(Update::Saved(affected))
    }
}

impl Policy {
    pub fn read(db: &Connection) -> Result<Self> {
        let mut policy = Self::default();
        let mut q =
            db.prepare_cached("SELECT key,value FROM settings WHERE key IN (?1,?2,?3,?4)")?;
        let mut rows = q.query(params![REMEMBER, GROUP, ITEMS, HOURS])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let value: String = row.get(1)?;
            match key.as_str() {
                REMEMBER => policy.remember = value != "false",
                GROUP => policy.group = value != "false",
                ITEMS => policy.items = value.parse::<i64>().unwrap_or(500).clamp(1, 5000),
                HOURS => policy.hours = value.parse::<i64>().unwrap_or(24).clamp(1, MAX_HOURS),
                _ => (),
            }
        }
        Ok(policy)
    }
}

pub(super) fn initialize(db: &Connection, desktop: bool) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS activity_completion_times(stamp INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS completion_times_stamp ON activity_completion_times(stamp);
        CREATE TABLE IF NOT EXISTS activity_count_imported(stamp INTEGER PRIMARY KEY, total INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS activity_legacy_counts(stamp INTEGER PRIMARY KEY, total INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS activity_delivery_keys(key TEXT PRIMARY KEY, stamp INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS delivery_keys_age ON activity_delivery_keys(stamp);
        CREATE INDEX IF NOT EXISTS activity_conversation ON reminder_events(conversation,client);
        CREATE INDEX IF NOT EXISTS activity_order ON activity(stamp DESC,id DESC);
        CREATE VIEW IF NOT EXISTS activity_session_events AS
          SELECT id, client, conversation FROM reminder_events
          WHERE reminder_id IN ('completion','attention') AND conversation<>''
          AND client NOT IN ('','unknown');")?;
    // Unlike a plain INTEGER PRIMARY KEY this high-water mark survives a
    // history clear. Disconnected phones may still send an old acknowledgement.
    // Start above legacy IDs even if that database was cleared before upgrade.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS activity_sequence(
        slot INTEGER PRIMARY KEY CHECK(slot=1),last_id INTEGER NOT NULL);",
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO activity_sequence VALUES(1,max(?,coalesce((SELECT max(id) FROM activity),0)))",
        [chrono::Utc::now().timestamp_millis()],
    )?;
    if tx.execute(
        "INSERT OR IGNORE INTO settings VALUES('activity-counters-v1','true')",
        [],
    )? == 1
    {
        tx.execute("INSERT INTO activity_completion_times SELECT a.stamp FROM activity a LEFT JOIN reminder_events r USING(id) LEFT JOIN activity_context x USING(id) WHERE coalesce(r.kind,'completion')='completion' AND json_extract(x.document,'$.id') IS NULL",[])?;
        tx.execute("INSERT INTO activity_legacy_counts SELECT a.stamp,count(*) FROM activity a JOIN activity_context x USING(id) WHERE json_extract(x.document,'$.id') IS NOT NULL GROUP BY a.stamp",[])?;
        tx.execute(
            "INSERT OR IGNORE INTO activity_count_imported SELECT * FROM activity_legacy_counts",
            [],
        )?;
        tx.execute("INSERT OR IGNORE INTO activity_delivery_keys SELECT r.delivery_key,a.stamp FROM activity a JOIN reminder_events r USING(id) WHERE r.delivery_key IS NOT NULL",[])?;
    }
    if desktop {
        let policy = Policy::read(&tx)?;
        if !policy.remember {
            tx.execute_batch("DELETE FROM activity; DELETE FROM activity_completion_times; DELETE FROM activity_legacy_counts; DELETE FROM activity_delivery_keys; DELETE FROM agent_task_runs;")?;
        } else {
            trim(&tx, policy.items, chrono::Utc::now().timestamp_millis())?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn next_id(tx: &rusqlite::Transaction<'_>) -> Result<i64> {
    Ok(tx.query_row(
        "UPDATE activity_sequence SET last_id=max(last_id,coalesce((SELECT max(id) FROM activity),0))+1
         WHERE slot=1 RETURNING last_id",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn trim(db: &Connection, limit: i64, now: i64) -> Result<()> {
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM activity LIMIT 1 OFFSET ?)",
        [limit],
        |r| r.get::<_, bool>(0),
    )? {
        db.execute("DELETE FROM activity WHERE id IN (SELECT a.id FROM activity a LEFT JOIN activity_context x USING(id)
            ORDER BY coalesce(json_extract(x.document,'$.pinned'),0) DESC, a.stamp DESC,a.id DESC LIMIT -1 OFFSET ?)",[limit])?;
    }
    let oldest = now - MAX_HOURS * 3_600_000;
    db.execute(
        "DELETE FROM activity_completion_times WHERE stamp<?",
        [oldest],
    )?;
    db.execute("DELETE FROM activity_delivery_keys WHERE stamp<?", [oldest])?;
    db.execute("DELETE FROM activity_legacy_counts WHERE stamp<?", [oldest])?;
    Ok(())
}

pub(crate) fn save(db: &Connection, key: &'static str, value: &str) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO settings VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        (key, value),
    )?;
    if key == ITEMS {
        trim(
            &tx,
            Policy::read(&tx)?.items,
            chrono::Utc::now().timestamp_millis(),
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn client(explicit: &str, source: &str) -> &'static str {
    let name = if explicit.is_empty() {
        source
    } else {
        explicit
    }
    .to_ascii_lowercase();
    let terminal = name.contains("cli") || name.contains("terminal");
    match name.as_str() {
        n if n.contains("claude") => {
            if n.contains("desktop") {
                "claude-desktop"
            } else {
                "claude-code"
            }
        }
        n if n.contains("opencode") || n.contains("open code") => {
            if n.contains("desktop") {
                "opencode-desktop"
            } else if terminal {
                "opencode-cli"
            } else {
                "opencode"
            }
        }
        n if n.contains("antigravity") || n == "agy" => {
            if n == "agy" || terminal {
                "antigravity-cli"
            } else if n.contains("ide") {
                "antigravity-ide"
            } else if n.contains("desktop") || n.contains("app") {
                "antigravity-app"
            } else {
                "antigravity"
            }
        }
        n if n.contains("copilot") => {
            if terminal {
                "copilot-cli"
            } else if n.contains("ide") || n.contains("code") {
                "copilot-ide"
            } else {
                "copilot"
            }
        }
        "pi" | "pi-coding-agent" | "pi coding agent" => "pi",
        "grok-build" | "grok build" | "grok build cli" | "grok-build-cli" => "grok-build",
        n if n.contains("windsurf") => "windsurf",
        n if n.contains("cursor") => "cursor",
        n if n.contains("gemini") => "gemini-cli",
        n if n.contains("kiro") => "kiro",
        n if n.contains("codex") && terminal => "codex-cli",
        n if n.contains("codex") => "codex",
        _ => "unknown",
    }
}

pub(super) enum Receipt {
    ReadEntry(i64),
    Phone,
}

/// A click acknowledges only the visible head and its history. A new event
/// arriving between rendering a card and opening it must remain unread.
pub(super) fn mark_seen(
    db: &Connection,
    id: i64,
    grouped: bool,
    receipt: Receipt,
) -> Result<usize> {
    // A delayed request can have a stamp before the delivered notification
    // but a larger local id. A phone receipt for that notification cannot
    // cover it. Old completion events still fold into the same session.
    let remote = matches!(receipt, Receipt::Phone);
    let selected = match receipt {
        Receipt::ReadEntry(entry) => Some(entry),
        Receipt::Phone => None,
    };
    Ok(db
        .prepare_cached(
            "UPDATE activity SET seen=1 WHERE seen=0 AND (
            id=?1 OR (?2 AND (stamp,id) < ((SELECT stamp FROM activity WHERE id=?1),?1)
                AND (NOT ?3 OR id < ?1 OR NOT EXISTS (
                    SELECT 1 FROM reminder_events r WHERE r.id=activity.id AND r.kind='attention'))
                AND id IN (
                    SELECT older.id FROM activity_session_events h
                    JOIN activity_session_events older USING(client,conversation)
                    WHERE h.id=?1)))
                AND (?4 IS NULL OR id=?4 OR NOT EXISTS (
                    SELECT 1 FROM reminder_events r WHERE r.id=activity.id AND r.kind='attention'))",
        )?
        .execute((id, grouped, remote, selected))?)
}

pub(crate) struct HistoryEntry {
    pub id: i64,
    pub offset: usize,
    pub stamp: i64,
    pub attention: bool,
    pub text: String,
    pub pending: Option<PendingRequest>,
}

pub(crate) struct PendingRequest {
    pub id: i64,
    pub stamp: i64,
    pub preview: String,
    pub count: usize,
}

impl super::Store {
    /// Read the visible entry in one transaction. Routine updates collapse
    /// with the session, but another question stays pending until displayed.
    pub(crate) fn open_activity_card(
        &self,
        head: i64,
        offset: Option<usize>,
    ) -> Result<HistoryEntry> {
        use rusqlite::OptionalExtension;
        let tx = self.db.unchecked_transaction()?;
        let mut entry = self.history_entry(head, offset)?;
        let grouped = Policy::read(&tx)?.group;
        mark_seen(&tx, head, grouped, Receipt::ReadEntry(entry.id))?;
        if grouped {
            entry.pending = tx
                .prepare_cached(
                    "SELECT a.id,a.stamp,substr(a.message,1,220),count(*) OVER ()
                 FROM activity_session_events h
                 JOIN activity_session_events older USING(client,conversation)
                 JOIN activity a ON a.id=older.id
                 JOIN reminder_events r ON r.id=a.id
                 WHERE h.id=?1 AND (a.stamp,a.id)<=((SELECT stamp FROM activity WHERE id=?1),?1)
                     AND a.seen=0 AND r.kind='attention'
                 ORDER BY a.stamp DESC,a.id DESC LIMIT 1",
                )?
                .query_row([head], |r| {
                    Ok(PendingRequest {
                        id: r.get(0)?,
                        stamp: r.get(1)?,
                        preview: r.get(2)?,
                        count: r.get::<_, u32>(3)? as usize,
                    })
                })
                .optional()?;
        }
        tx.commit()?;
        Ok(entry)
    }

    /// Opening a card surfaces the most recent unread request, even if a
    /// silent completion followed it. Paging explicitly picks an occurrence.
    /// Rank only IDs and metadata, then fetch a single message body.
    pub(crate) fn history_entry(&self, head: i64, offset: Option<usize>) -> Result<HistoryEntry> {
        let grouped = Policy::read(&self.db)?.group;
        let offset = offset.map(i64::try_from).transpose()?;
        Ok(self.db.prepare_cached(
            "WITH entries AS (
                 SELECT a.id, a.stamp, a.seen, coalesce(r.kind='attention',0) AS attention,
                        row_number() OVER (ORDER BY a.stamp DESC, a.id DESC)-1 AS pos
                 FROM activity a LEFT JOIN reminder_events r USING(id)
                 WHERE a.id=?1 OR (?2 AND (a.stamp,a.id)<((SELECT stamp FROM activity WHERE id=?1),?1)
                     AND a.id IN (
                         SELECT older.id FROM activity_session_events h
                         JOIN activity_session_events older USING(client,conversation)
                         WHERE h.id=?1))
             ), chosen AS (
                 SELECT * FROM entries WHERE ?3 IS NULL OR pos=?3
                 ORDER BY (attention AND NOT seen) DESC, pos LIMIT 1
             )
             SELECT e.id,e.pos,e.stamp,e.attention,
                    CASE WHEN coalesce(r.detail,'') IN ('',a.message) THEN a.message
                         ELSE a.message || char(10) || char(10) || r.detail END
             FROM chosen e JOIN activity a USING(id) LEFT JOIN reminder_events r USING(id)"
        )?.query_row((head, grouped, offset), |row| {
            Ok(HistoryEntry {
                id:row.get(0)?,offset:row.get::<_,u32>(1)? as usize,
                stamp:row.get(2)?,attention:row.get(3)?,text:row.get(4)?,pending:None,
            })
        })?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{IndexProgress, Store};
    use serde_json::json;
    #[test]
    fn sessions_are_lossless_paginated_and_reversible() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        assert!(Policy::read(&s.db)?.group);
        let input = |message: &str, conv: &str| {
            json!({
                "source":"Codex","conversationId":conv, "message":message,
                "detail": format!("detail {message}"), "deliveryId": message,
                "kind":"completion"
            })
        };
        let a = s.notify(&input("one", "a"))?.unwrap();
        let b = s.notify(&input("two", "b"))?.unwrap();
        let c = s.notify(&input("three", "a"))?.unwrap();
        assert_ne!(a.id, c.id);
        assert!(!a.alert_desktop && !c.alert_desktop);
        // Force a timestamp tie to exercise the full (stamp,id) keyset.
        s.db.execute("UPDATE activity SET stamp=42", [])?;
        let read = Store::reader(folder.path())?;
        let head = read.activity_page(None, 1)?.remove(0);
        assert_eq!((head.id, head.entries, head.repeats), (c.id, 2, 2));
        assert_eq!(head.summary, "three");
        let page = read.activity_page(Some((head.stamp, head.id)), 50)?;
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, b.id);
        assert_eq!(
            s.history_entry(c.id, Some(0))?.text,
            "three\n\ndetail three"
        );
        assert_eq!(s.history_entry(c.id, Some(1))?.text, "one\n\ndetail one");
        assert_eq!(s.activity_detail(a.id)?, "one\n\ndetail one");
        assert_eq!(s.activity_return(c.id)?.conversation, "a");

        s.seen(a.id)?;
        assert!(!s.activity_page(None, 1)?[0].seen);
        s.seen(c.id)?;
        assert!(s.activity_page(None, 1)?[0].seen);
        save(&s.db, GROUP, "false")?;
        let all = s.activity_page(None, 9)?;
        assert_eq!(all.len(), 3);
        assert_eq!(
            all.iter().map(|r| r.seen).collect::<Vec<_>>(),
            [true, false, true]
        );
        assert!(s.history_entry(c.id, Some(1)).is_err());
        drop(s);
        let s = Store::open(folder.path(), false)?;
        assert!(!Policy::read(&s.db)?.group);
        save(&s.db, GROUP, "true")?;
        assert_eq!(s.activity_page(None, 9)?.len(), 2);
        Ok(())
    }

    #[test]
    fn separate_clients_missing_ids_and_custom_reminders_do_not_coalesce() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        s.change_reminder(&json!({"id":"timer","name":"Timer","sound":"muted"}))?;
        let send = |v| s.notify(&v).map(|r| r.unwrap().id);
        send(
            json!({"source":"Codex","conversationTarget":{"client":"codex-cli","conversationId":"s"},"deliveryId":"turn"}),
        )?;
        send(
            json!({"source":"Codex","conversationTarget":{"client":"codex-desktop","conversationId":"s"},"deliveryId":"turn"}),
        )?;
        for _ in 0..2 {
            send(json!({"source":"Codex","conversationId":"s","reminderId":"timer"}))?;
            send(
                json!({"source":"Codex","workspacePath":"C:/demo","kind":"attention","message":"approve"}),
            )?;
            send(json!({"source":"Unknown tool","conversationId":"s"}))?;
        }
        assert_eq!(s.activity_page(None, 20)?.len(), 8);
        assert_eq!(s.inbox_counts()?.0, 8);
        let data = s.phone_activity_snapshot()?;
        let keys: Vec<_> = data["completed"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["sessionKey"].as_str().filter(|s| !s.is_empty()))
            .collect();
        assert_eq!(keys.len(), 2);
        assert_ne!(keys[0], keys[1]);
        assert_eq!(
            s.conversation_opened(&json!({"source":"Codex","conversationId":"s"}))?
                .0["acknowledgedCount"],
            1
        );
        assert_eq!(
            s.activity_page(None, 20)?
                .iter()
                .filter(|a| !a.seen)
                .count(),
            7
        );
        Ok(())
    }

    #[test]
    fn inbox_scopes_are_applied_after_grouping_and_before_pagination() -> Result<()> {
        use crate::store::ActivityScope::{Requests, Unread};
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        s.set_attention_only(false)?;
        let event = |num, kind| {
            s.notify(&json!({
                "source":"Codex", "conversationId":format!("thread-{num}"),
                "message":format!("{kind} {num}"), "kind":kind, "deliveryId":format!("{num}-{kind}")
            }))
            .map(|v| v.unwrap().id)
        };
        let mut heads = vec![];
        for i in 0..55 {
            event(i, "attention")?;
            heads.push(event(i, "completion")?);
        }
        for i in 55..110 {
            event(i, "completion")?;
        }
        assert_eq!(s.inbox_counts()?, (110, 55));
        let first = s.activity_inbox(None, 50, Requests)?;
        assert_eq!(first.len(), 50);
        let last = first.last().unwrap();
        let next = s.activity_inbox(Some((last.stamp, last.id)), 50, Requests)?;
        assert_eq!(next.len(), 5);
        assert!(
            first
                .iter()
                .chain(&next)
                .map(|a| a.id)
                .eq(heads.iter().rev().copied())
        );
        assert_eq!(first[0].request_preview.as_ref().unwrap().0, "attention 54");
        s.seen(heads[2])?;
        assert_eq!(s.inbox_counts()?, (109, 54));
        assert_eq!(s.activity_inbox(None, 200, Unread)?.len(), 109);
        save(&s.db, GROUP, "false")?;
        assert_eq!(s.inbox_counts()?, (163, 54));
        assert!(
            s.activity_inbox(None, 200, Requests)?
                .iter()
                .all(|a| a.attention && a.request_preview.is_none())
        );
        Ok(())
    }

    #[test]
    fn requests_come_first_even_when_buried_beneath_two_pages_of_completions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let send = |conversation: &str, kind: &str| {
            s.notify(&json!({"source":"Codex", "conversationId":conversation, "kind":kind,
                "message":format!("{conversation}/{kind}"), "deliveryId":format!("{conversation}/{kind}")}))
                .map(|record| record.unwrap().id)
        };
        let a = send("a", "attention")?;
        let b = send("b", "attention")?;
        let head = send("a", "completion")?;
        let mut rest = Vec::new();
        for i in 0..103 {
            rest.push(send(&format!("thread-{i}"), "completion")?);
        }
        s.db.execute("UPDATE activity SET stamp=42", [])?;
        let first = s.activity_page(None, 2)?;
        assert_eq!([first[0].id, first[1].id], [head, b]);
        assert_eq!(first[0].request_preview.as_ref().unwrap().0, "a/attention");
        assert_eq!(s.history_entry(head, None)?.id, a);
        let mut order = s.inbox_order(crate::store::ActivityScope::All)?;
        s.seen(head)?;
        order.acknowledge(0, head, None);
        let still = order.page(&s, None, 2)?;
        assert!(still[0].seen && !still[0].unread_request && still[0].request_preview.is_none());
        assert_eq!(still[0].id, head);
        let tail = order.page(&s, Some((42, b)), 200)?;
        assert!(tail.iter().map(|v| v.id).eq(rest.iter().rev().copied()));
        let next = s.activity_page(None, 2)?;
        assert_eq!([next[0].id, next[1].id], [b, *rest.last().unwrap()]);
        let mut all = vec![];
        let mut after = None;
        loop {
            let page = s.activity_page(after, 17)?;
            let Some(last) = page.last() else { break };
            after = Some((last.stamp, last.id));
            all.extend(page.into_iter().map(|v| v.id));
        }
        assert!(
            all.into_iter().eq(std::iter::once(b)
                .chain(rest.into_iter().rev())
                .chain([head]))
        );
        Ok(())
    }

    #[test]
    fn grouped_delivery_is_quiet_until_acknowledged_but_new_decisions_still_alert() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        s.set_attention_only(false)?;
        let prefs = dingdong_device_link::agent::Preferences {
            sharing: true,
            ..Default::default()
        };
        let send = |uid: &str, kind: &str| {
            s.notify(&json!({
                "source":"Codex","conversationId":"thread","deliveryId":uid,
                "kind":kind,"message":if kind=="completion" {uid} else {"Approve action?"}
            }))
            .map(|r| r.unwrap())
        };
        let a = send("one", "completion")?;
        let b = send("two", "completion")?;
        assert!(a.alert_desktop);
        assert!(!b.alert_desktop && b.sound == "muted");
        let ea = s.phone_activity_event(a.id, prefs)?;
        let eb = s.phone_activity_event(b.id, prefs)?;
        assert_eq!(ea["summary"], "one");
        assert_eq!(eb["summary"], "two");
        assert_ne!(ea["activityId"], eb["activityId"]);
        assert!(!ea["sessionKey"].as_str().unwrap().is_empty());
        assert_eq!(ea["sessionKey"], eb["sessionKey"]);
        assert_eq!(ea["silent"], false);
        assert_eq!(eb["silent"], true);
        assert_eq!(eb["merged"], true);
        assert_eq!(
            s.phone_activity_snapshot()?["completed"][0]["sessionKey"],
            eb["sessionKey"]
        );
        let first = send("approval:first", "attention")?;
        let second = send("approval:second", "attention")?;
        assert!(first.alert_desktop && second.alert_desktop);
        let c = send("three", "completion")?;
        let rows = s.activity_page(None, 20)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].summary, "three");
        assert_eq!(rows[0].entries, 5);
        assert_eq!(s.inbox_counts()?, (1, 1));
        assert_eq!(
            rows[0].request_preview.as_ref().unwrap().0,
            "Approve action?"
        );
        let requests = s.activity_inbox(None, 2, crate::store::ActivityScope::Requests)?;
        assert_eq!(requests[0].id, c.id);
        let current = s.history_entry(c.id, None)?;
        assert_eq!((current.id, current.offset), (second.id, 1));
        assert_eq!(s.history_entry(c.id, Some(0))?.id, c.id);
        assert!(rows[0].unread_request);
        assert_eq!(s.phone_seen(&json!([eb["activityId"]]))?, 2);
        assert!(s.activity_page(None, 1)?[0].unread_request);
        assert_eq!(s.phone_seen(&json!([c.id.to_string()]))?, 3);
        assert!(s.activity_page(None, 1)?[0].seen);
        assert_eq!(s.inbox_counts()?, (0, 0));
        assert!(
            s.activity_inbox(None, 3, crate::store::ActivityScope::Requests)?
                .is_empty()
        );
        assert!(send("four", "completion")?.alert_desktop);
        save(&s.db, GROUP, "false")?;
        let e = send("five", "completion")?;
        assert!(e.alert_desktop);
        assert_eq!(s.phone_activity_event(e.id, prefs)?["sessionKey"], "");
        Ok(())
    }

    #[test]
    fn delayed_history_is_acknowledged_without_marking_future_requests_read() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let head = s
            .notify(&json!({"source":"Codex","conversationId":"thread","message":"current"}))?
            .unwrap();
        let old = s.notify(&json!({"source":"Codex","conversationId":"thread","message":"late","createdAt":"2020-06-10T12:00:00Z"}))?.unwrap();
        assert!(old.id > head.id);
        let latest = s.notify(&json!({"source":"Codex","conversationId":"thread","message":"next","kind":"attention"}))?.unwrap();
        assert_eq!(s.phone_seen(&json!([head.id.to_string()]))?, 2);
        let page = s.activity_page(None, 3)?;
        assert_eq!((page.len(), page[0].id, page[0].entries), (1, latest.id, 3));
        assert!(!page[0].seen);
        Ok(())
    }

    #[test]
    fn delayed_attention_waits_for_its_own_receipt_or_a_visible_desktop_card() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let head = store
            .notify(&json!({
                "source": "Codex", "conversationId": "one", "message": "complete"
            }))?
            .unwrap();
        let received = store.phone_activity_snapshot()?["completed"][0]["activityId"].clone();
        let delayed = store
            .notify(&json!({
                "source": "Codex", "conversationId": "one", "message": "confirm",
                "kind": "attention", "createdAt": "2020-06-10T12:00:00Z"
            }))?
            .unwrap();
        assert!(delayed.id > head.id);
        assert_eq!(store.phone_seen(&json!([received]))?, 1);
        assert_eq!(store.phone_seen(&json!([received]))?, 0);
        assert_eq!(store.inbox_counts()?, (1, 1));
        let cards = store.activity_page(None, 2)?;
        assert_eq!(cards[0].id, head.id);
        assert_eq!(store.history_entry(head.id, None)?.id, delayed.id);
        assert_eq!(store.open_activity_card(head.id, None)?.id, delayed.id);
        assert_eq!(store.inbox_counts()?, (0, 0));
        Ok(())
    }

    #[test]
    fn reading_one_decision_does_not_dismiss_another_in_the_same_card() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        let send = |room: &str, kind: &str, text: &str| {
            s.notify(&json!({
                "source":"Codex","conversationId":room,"kind":kind,"message":text,"deliveryId":text
            }))
            .map(|n| n.unwrap().id)
        };
        let a = send("a", "attention", "Confirm destination")?;
        let b = send("a", "attention", "Choose format")?;
        let other = send("b", "attention", "Permit local access")?;
        let c = send("a", "completion", "Preparing preview")?;
        let read = s.open_activity_card(c, None)?;
        assert_eq!(read.id, b);
        let next = read.pending.unwrap();
        assert_eq!(
            (next.count, next.id, next.preview.as_str()),
            (1, a, "Confirm destination")
        );
        assert_eq!(s.inbox_counts()?, (2, 2));
        let cards = s.activity_page(None, 10)?;
        assert_eq!(
            cards[0].request_preview.as_ref().unwrap().0,
            "Confirm destination"
        );
        let progress = s.open_activity_card(c, Some(0))?;
        assert_eq!(progress.id, c);
        assert_eq!(progress.pending.unwrap().id, a);
        let read = s.open_activity_card(c, None)?;
        assert_eq!(read.id, a);
        assert!(read.pending.is_none());
        assert_eq!(s.inbox_counts()?, (1, 1));
        assert_eq!(s.activity_page(None, 10)?[0].id, other);
        Ok(())
    }

    #[test]
    fn silencing_does_not_slide_forward_or_absorb_named_events() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        s.set_attention_only(false)?;
        let send = |message: &str| {
            s.notify(&json!({"source":"Codex","conversationId":"thread","kind":"completion","message":message})).map(|r|r.unwrap())
        };
        let a = send("a")?;
        assert!(a.alert_desktop);
        assert!(!send("b")?.alert_desktop);
        s.db.execute("UPDATE activity SET stamp=stamp-121000 WHERE id=?", [a.id])?;
        assert!(send("c")?.alert_desktop);
        s.change_reminder(
            &json!({"id":"release","name":"Release","sound":"success","temporary":true}),
        )?;
        let named = s
            .notify(&json!({"source":"Codex","conversationId":"thread","reminderId":"release"}))?
            .unwrap();
        assert!(named.consumed && named.alert_desktop);
        assert_eq!(s.activity_page(None, 12)?.len(), 2);
        Ok(())
    }

    #[test]
    fn rolling_counter_moves_one_timestamp_per_repeating_session() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        let input = |id: &str| json!({"source":"Codex","conversationId":id,"kind":"completion"});
        s.notify(&input("busy"))?;
        s.notify(&input("other"))?;
        let prior = chrono::Utc::now().timestamp_millis() - 25 * 3_600_000;
        s.db.execute("UPDATE activity SET stamp=?", [prior])?;
        s.db.execute("UPDATE activity_completion_times SET stamp=?", [prior])?;
        assert_eq!(s.recent_count()?, 0);
        s.notify(&input("busy"))?;
        assert_eq!(s.recent_count()?, 1);
        let counts: (i64, i64) = s.db.query_row(
            "SELECT count(*),sum(stamp=?) FROM activity_completion_times",
            [prior],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(counts, (2, 1));
        Ok(())
    }

    #[test]
    fn activity_limit_review_recounts_and_preserves_privacy_and_counts() -> Result<()> {
        use crate::store::retention::Update;
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        let base = Limits::read(&s.db)?;
        let next = Limits {
            items: 1,
            hours: 48,
        };
        let add = |uid: &str| {
            s.notify(&json!({"source":"Codex","conversationId":uid,"deliveryId":uid,"message":uid}))
        };
        add("one")?;
        add("two")?;
        assert_eq!(next.save(&s.db, base, None)?, Update::Review(1));
        assert_eq!(Limits::read(&s.db)?, base);
        add("three")?;
        save(&s.db, REMEMBER, "false")?;
        assert_eq!(next.save(&s.db, base, Some(1))?, Update::Review(2));
        assert_eq!(s.activity_page(None, 10)?.len(), 3);
        assert_eq!(next.save(&s.db, base, Some(2))?, Update::Saved(2));
        assert_eq!(s.activity_page(None, 10)?.len(), 1);
        assert_eq!(s.recent_count()?, 3);
        assert!(!Policy::read(&s.db)?.remember);
        assert!(base.save(&s.db, base, None).is_err());
        assert_eq!(Limits::read(&s.db)?, next);
        assert_eq!(base.save(&s.db, next, None)?, Update::Saved(0));
        Ok(())
    }

    #[test]
    fn retention_counts_duplicates_grouping_and_restart_are_independent() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let s = Store::open(folder.path(), false)?;
        save(&s.db, ITEMS, "2")?;
        save(&s.db, GROUP, "true")?;
        let notify = |client: &str, uid: &str| json!({"source":client,"conversationId":"same","deliveryId":uid,"message":uid});
        let a = notify("Codex", "a");
        let first = s.notify(&a)?.unwrap().id;
        assert_ne!(s.notify(&notify("Codex", "b"))?.unwrap().id, first);
        assert_eq!(s.activity_page(None, 3)?[0].repeats, 2);
        assert_eq!(s.recent_count()?, 1);
        save(&s.db, ITEMS, "1")?;
        assert_eq!(s.activity_page(None, 3)?[0].summary, "b");
        s.notify(&notify("Claude Code", "c"))?;
        assert_eq!(s.activity_page(None, 3)?.len(), 1);
        assert_eq!(s.recent_count()?, 2);
        assert!(s.notify(&a)?.is_none());
        s.notify(&json!({"source":"Codex","message":"input","kind":"attention"}))?;
        assert_eq!(s.recent_count()?, 2);
        save(&s.db, REMEMBER, "false")?;
        assert_eq!(Store::open(folder.path(), false)?.recent_count()?, 2);
        drop(s);
        let fresh = Store::open_desktop(folder.path(), false, &IndexProgress::default())?;
        assert!(fresh.activity_page(None, 3)?.is_empty());
        assert_eq!(fresh.recent_count()?, 0);
        Ok(())
    }
    #[test]
    fn legacy_counts_keep_duplicates_trimmed_details_and_import_tombstones() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let old = tempfile::tempdir()?;
        let mut s = Store::open(folder.path(), false)?;
        let now = chrono::Utc::now().to_rfc3339();
        std::fs::write(
            old.path().join("agent-activity.json"),
            json!({"version":2,"activities":[],"completionTimes":[now,now]}).to_string(),
        )?;
        crate::legacy::import(&mut s, old.path())?;
        crate::legacy::import(&mut s, old.path())?;
        assert_eq!(s.recent_count()?, 2);
        save(&s.db, REMEMBER, "false")?;
        drop(s);
        let mut fresh = Store::open_desktop(folder.path(), false, &IndexProgress::default())?;
        crate::legacy::import(&mut fresh, old.path())?;
        assert_eq!(fresh.recent_count()?, 0);
        Ok(())
    }
}
