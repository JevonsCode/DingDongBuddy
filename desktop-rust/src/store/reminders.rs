pub(crate) mod decision;
pub(crate) mod sources;
use super::{Store, activity_policy, attention::Repeat};
use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

pub(super) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch(r#"
        CREATE TABLE IF NOT EXISTS agent_task_runs(scope_key TEXT PRIMARY KEY,started INTEGER NOT NULL,task_hash TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS active_run_age ON agent_task_runs(started DESC,scope_key);
        CREATE TABLE IF NOT EXISTS reminder_profiles(id TEXT PRIMARY KEY, document TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS reminder_events(id INTEGER PRIMARY KEY REFERENCES activity(id) ON DELETE CASCADE,delivery_key TEXT UNIQUE,
        kind TEXT NOT NULL,detail TEXT NOT NULL,reminder_id TEXT NOT NULL,conversation TEXT NOT NULL,workspace TEXT NOT NULL,client TEXT NOT NULL,created INTEGER);
        CREATE TABLE IF NOT EXISTS activity_context(id INTEGER PRIMARY KEY REFERENCES activity(id) ON DELETE CASCADE,
            document TEXT NOT NULL DEFAULT '{}', repeats INTEGER NOT NULL DEFAULT 1);
    "#)?;
    for id in ["completion", "attention"] {
        let document = seed_profile(id).expect("known reminder seed");
        let old = beta2_seed(id);
        // An explicit choice, even when identical to the factory value, leaves
        // a native-reminder marker. Imported profiles have their own provenance.
        db.execute(
            "INSERT INTO reminder_profiles VALUES(?1,?2)
             ON CONFLICT(id) DO UPDATE SET document=excluded.document
             WHERE reminder_profiles.document=?3 AND NOT EXISTS(
                SELECT 1 FROM imported WHERE id=?1 AND section IN ('legacy-reminder','native-reminder'))",
            params![id, document.to_string(), old.to_string()],
        )?;
    }
    Ok(())
}
fn beta2_seed(id: &str) -> Value {
    let (name, sound, color) = match id {
        "completion" => ("完成提醒", "dingBright", "blue"),
        "attention" => ("需要处理", "dingDeep", "amber"),
        _ => unreachable!("only the built-in reminders have defaults"),
    };
    json!({"id":id,"name":name,"kind":id,"enabled":true,"sound":sound,"style":"softPulse","color":color,"toPhone":true})
}
pub(crate) fn seed_profile(id: &str) -> Option<Value> {
    let (name, sound, style, color) = match id {
        "completion" => ("完成提醒", "default", "staticMarker", "orange"),
        "attention" => ("需要处理", "sameAsCompletion", "softPulse", "amber"),
        _ => return None,
    };
    Some(
        json!({"id":id,"name":name,"kind":id,"enabled":true,"sound":sound,"style":style,"color":color,"toPhone":true}),
    )
}
fn mark_native(tx: &rusqlite::Transaction, id: &str) -> anyhow::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO imported(section, id) VALUES('native-reminder', ?)",
        [id],
    )?;
    Ok(())
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
#[derive(Clone, Debug)]
pub(crate) struct Delivered {
    pub id: i64,
    pub source: String,
    pub message: String,
    pub sound: String,
    pub custom_sound: Option<std::path::PathBuf>,
    pub consumed: bool,
    pub alert_desktop: bool,
    pub attention: bool,
    pub conversation: String,
}
impl Store {
    /// Auditions and live delivery resolve the same managed files and inheritance.
    pub(crate) fn resolve_sound(
        &self,
        sound: &str,
        path: &str,
        requested: &str,
    ) -> Result<(String, Option<std::path::PathBuf>)> {
        let (mut sound, path) = if sound == "sameAsCompletion" {
            self.db.query_row(
                "SELECT json_extract(document,'$.sound'),coalesce(json_extract(document,'$.customSoundPath'),'')
                 FROM reminder_profiles WHERE id='completion'", [], |r| Ok((r.get(0)?, r.get(1)?)))?
        } else {
            (sound.to_owned(), path.to_owned())
        };
        if sound != "muted" && !matches!(requested, "" | "default") {
            sound = requested.to_owned();
        }
        let file = (sound == "custom")
            .then(|| self.managed_sound(&path))
            .transpose()?;
        Ok((sound, file))
    }
    pub(crate) fn reminder_profiles(&self) -> Result<Vec<Value>> {
        let sql = "WITH requested AS (
        SELECT j.value AS id, MIN(j.key) AS pos
        FROM json_each(COALESCE((SELECT CASE WHEN json_valid(value) THEN value ELSE '[]' END FROM settings WHERE key='reminderProfileOrder'),'[]')) j
        WHERE j.type='text' GROUP BY j.value)
        SELECT p.document FROM reminder_profiles p
        LEFT JOIN requested r ON p.id=r.id
        ORDER BY r.pos IS NULL, r.pos, CASE p.id WHEN 'completion' THEN 0 WHEN 'attention' THEN 1 ELSE 2 END,p.id";
        let mut q = self.db.prepare_cached(sql)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|v| Ok(serde_json::from_str(&v?)?)).collect()
    }
    // Only write the order. The profile bodies (including sounds and enabled
    // flags) may have changed since the pointer went down.
    pub(crate) fn move_reminder(&self, expected: &[String], from: usize, to: usize) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let current = self.reminder_profiles()?;
        ensure!(
            from < current.len()
                && to < current.len()
                && current
                    .iter()
                    .map(|v| v["id"].as_str())
                    .eq(expected.iter().map(|id| Some(id.as_str()))),
            "提醒列表已变化，请重新拖动"
        );
        if from != to {
            let mut order = expected.to_vec();
            let moved = order.remove(from);
            order.insert(to, moved);
            self.set_setting("reminderProfileOrder", &serde_json::to_string(&order)?)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn change_reminder(&self, v: &Value) -> Result<Value> {
        ensure!(v.is_object(), "提醒设置需要 JSON 对象");
        if text(v, "action") == "importSound" {
            return self.import_sound(std::path::Path::new(text(v, "path")), text(v, "name"));
        }
        let item = if v["reminder"].is_object() {
            &v["reminder"]
        } else {
            v
        };
        let id = text(item, "id");
        ensure!(
            valid_id(id),
            "提醒 ID 需要 1–64 个字母、数字、下划线或连字符"
        );
        let tx = self.db.unchecked_transaction()?;
        if let Some(expected) = v.get("expected") {
            let raw: Option<String> = tx
                .query_row(
                    "SELECT document FROM reminder_profiles WHERE id=?",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            let current = raw
                .as_deref()
                .map(serde_json::from_str::<Value>)
                .transpose()?
                .unwrap_or(Value::Null);
            ensure!(&current == expected, "这项提醒已有修改，请取消后重新打开");
        }
        if text(v, "action") == "delete" {
            ensure!(id != "completion" && id != "attention", "内置提醒需要保留");
            tx.execute("DELETE FROM reminder_profiles WHERE id=?", [id])?;
        } else {
            ensure!(
                matches!(text(v, "action"), "" | "upsert"),
                "未识别的提醒操作"
            );
            let old: Option<String> = tx
                .query_row(
                    "SELECT document FROM reminder_profiles WHERE id=?",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            let mut doc=old.map(|s|serde_json::from_str(&s)).transpose()?.unwrap_or_else(||json!({"id":id,"kind":"attention","sound":"default","style":"softPulse","enabled":true,"toPhone":true,"color":"amber"}));
            for key in [
                "name",
                "description",
                "kind",
                "enabled",
                "sound",
                "style",
                "color",
                "toPhone",
                "temporary",
                "customSoundPath",
            ] {
                if let Some(value) = item.get(key) {
                    doc[key] = value.clone();
                }
            }
            let name = text(&doc, "name");
            ensure!(
                !name.is_empty() && name.chars().count() <= 64,
                "提醒名称需要 1–64 个字符"
            );
            ensure!(
                text(&doc, "description").chars().count() <= 160,
                "提醒说明过长"
            );
            ensure!(
                matches!(text(&doc, "kind"), "completion" | "attention")
                    && doc["enabled"].is_boolean()
                    && doc["toPhone"].is_boolean(),
                "提醒类型或开关无效"
            );
            ensure!(
                crate::sound_bank::valid(text(&doc, "sound"))
                    || (id == "attention" && text(&doc, "sound") == "sameAsCompletion"),
                "提醒声音无效"
            );
            ensure!(
                doc.get("temporary").is_none_or(Value::is_boolean),
                "一次性提醒开关无效"
            );
            if matches!(id, "attention" | "completion") {
                ensure!(
                    text(&doc, "kind") == id && doc["temporary"] != true,
                    "内置提醒的类型固定且长期有效"
                );
            }
            ensure!(
                matches!(text(&doc, "style"), "softPulse" | "staticMarker")
                    && matches!(
                        text(&doc, "color"),
                        "orange" | "pink" | "blue" | "green" | "purple" | "amber"
                    ),
                "提醒外观无效"
            );
            if text(&doc, "sound") == "custom" {
                self.managed_sound(text(&doc, "customSoundPath"))?;
            }
            tx.execute("INSERT INTO reminder_profiles VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET document=excluded.document",params![id,doc.to_string()])?;
        }
        mark_native(&tx, id)?;
        tx.commit()?;
        Ok(json!({"status":"ok","reminders":self.reminder_profiles()?}))
    }
    pub(crate) fn set_reminder_sounds(&self, v: &Value) -> Result<Value> {
        let tx = self.db.unchecked_transaction()?;
        let mut changed = false;
        for (key, id) in [
            ("completionSound", "completion"),
            ("attentionSound", "attention"),
        ] {
            if v.get(key).is_none() {
                continue;
            }
            let sound = text(v, key);
            ensure!(
                crate::sound_bank::valid(sound)
                    || (id == "attention" && sound == "sameAsCompletion"),
                "声音无效"
            );
            if sound == "custom" {
                let path:String=tx.query_row("SELECT coalesce(json_extract(document,'$.customSoundPath'),'') FROM reminder_profiles WHERE id=?",[id],|r|r.get(0))?;
                self.managed_sound(&path)?;
            }
            tx.execute(
                "UPDATE reminder_profiles SET document=json_set(document,'$.sound',?2) WHERE id=?1",
                [id, sound],
            )?;
            mark_native(&tx, id)?;
            changed = true;
        }
        ensure!(changed, "请选择一种声音");
        tx.commit()?;
        Ok(json!({"status":"ok","reminders":self.reminder_profiles()?}))
    }
    pub(crate) fn conversation_opened(&self, input: &Value) -> Result<(Value, bool)> {
        let first = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| {
                    input
                        .get(*k)?
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or("")
        };
        let source = first(&["client", "source"]);
        let client = super::activity_policy::client("", source);
        let conversation = first(&[
            "conversationId",
            "conversation_id",
            "sessionId",
            "session_id",
            "threadId",
            "thread_id",
        ]);
        ensure!(
            client != "unknown" && !conversation.is_empty(),
            "需要已知客户端和对话 ID"
        );
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if crate::clipboard_mode::read(&tx)? {
            return Ok((json!({"status":"unchanged","acknowledgedCount":0}), false));
        }
        let removed = super::reminder_timing::take_start(
            &tx,
            source,
            conversation,
            first(&["workspacePath", "workspace_path", "cwd"]),
        )?
        .is_some();
        let count = if activity_policy::Policy::read(&tx)?.group {
            tx.execute("UPDATE activity SET seen=1 WHERE seen=0 AND id IN (SELECT id FROM activity_session_events WHERE conversation=?1 AND client=?2 AND id IN (SELECT id FROM reminder_events WHERE kind='completion'))",(conversation,client))?
        } else {
            0
        };
        tx.commit()?;
        Ok((
            json!({"status":if count>0{"acknowledged"}else{"unchanged"},"conversationId":conversation,"acknowledgedCount":count}),
            removed || count > 0,
        ))
    }
    pub(crate) fn notify(&self, v: &Value) -> Result<Option<Delivered>> {
        self.notify_tracking(v, || {})
    }
    pub(crate) fn notify_tracking(
        &self,
        v: &Value,
        discarded: impl FnOnce(),
    ) -> Result<Option<Delivered>> {
        ensure!(v.is_object(), "提醒需要 JSON 对象");
        let source = match text(v, "source") {
            "" => "Agent",
            name => name,
        };
        let preset = match text(v, "reminderId") {
            "" => decision::automatic_preset(v),
            id => id,
        };
        ensure!(valid_id(preset), "提醒 ID 无效");
        let nested = &v["conversationTarget"];
        let conv = [
            text(nested, "conversationId"),
            text(v, "conversationId"),
            text(v, "sessionId"),
            text(v, "threadId"),
            text(v, "conversation_id"),
            text(v, "session_id"),
            text(v, "thread_id"),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
        let workspace = [
            text(nested, "workspacePath"),
            text(v, "workspacePath"),
            text(v, "workspace_path"),
            text(v, "cwd"),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
        let now = chrono::Utc::now().timestamp_millis();
        let created = chrono::DateTime::parse_from_rfc3339(text(v, "createdAt"))
            .ok()
            .map(|v| v.timestamp_millis());
        let uid = text(v, "deliveryId");
        let client = activity_policy::client(text(nested, "client"), source);
        let action = super::attention::Request::new(v);
        // Keep both client lookups outside the writer lock. Recheck source
        // preferences in the transaction before discarding a filtered start.
        let flags = sources::classify(&self.db, client, conv, Some(nested))?;
        let answered = preset == "attention"
            && client == "codex"
            && created.is_some()
            && !crate::clipboard_mode::read(&self.db)?
            && action.already_answered(client, conv, created);
        let tx = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if crate::clipboard_mode::read(&tx)? {
            return Ok(None);
        }
        // Resolve starts the same way on both the delivered and the
        // filtered path. Do not collapse unrelated unknown senders.
        let run_source = if client == "unknown" || activity_policy::client("", source) == client {
            source
        } else {
            client
        };
        let cutoff = created.unwrap_or(now).min(now);
        if (flags.background || flags.voice) && sources::Sources::read(&tx)?.excludes(flags) {
            if !conv.is_empty()
                && super::reminder_timing::discard_filtered_start(
                    &self.pending_runs,
                    &tx,
                    run_source,
                    conv,
                    cutoff,
                )?
            {
                tx.commit()?;
                discarded();
            }
            return Ok(None);
        }
        if answered {
            return Ok(None);
        }
        let identified = !conv.is_empty() && client != "unknown";
        let key = if identified
            && preset == "attention"
            && let Some(id) = action.identity(client, conv)
        {
            Some(id)
        } else if !uid.is_empty() {
            // Keep old keys for normal deliveries. An explicit different
            // client must not consume a request from another application.
            Some(if client == activity_policy::client("", source) {
                crate::bridge::content_version(&(source, conv, uid))
            } else {
                crate::bridge::content_version(&(source, client, conv, uid))
            })
        } else if created.is_some() {
            Some(crate::bridge::content_version(v))
        } else {
            None
        };
        if let Some(key) = &key
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM activity_delivery_keys WHERE key=?)",
                [key],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(None);
        }
        let definition: Option<String> = tx
            .query_row(
                "SELECT document FROM reminder_profiles WHERE id=?",
                [preset],
                |r| r.get(0),
            )
            .optional()?;
        let Some(definition) = definition else {
            bail!("找不到提醒配置")
        };
        let definition: Value = serde_json::from_str(&definition)?;
        if definition["enabled"] == false {
            return Ok(None);
        }
        let actual_kind = text(&definition, "kind");
        let message = match text(v, "message") {
            "" if actual_kind == "attention" => "需要你处理",
            "" => "任务已完成",
            t => t,
        };
        let policy = activity_policy::Policy::read(&tx)?;
        let late = created.is_some_and(|t| now.saturating_sub(t) > 600_000);
        let stamp = if late { created.unwrap_or(now) } else { now };
        // A hook may follow an explicit notification with a longer summary. Otherwise
        // match the actual question, never just "same Agent within two minutes".
        let following = v["fallback"] == true && v["followsAttention"] == true && !conv.is_empty();
        // Delivery retries are different from new events in the same session.
        // Never infer identity from just a project path, or from an unknown client.
        let attention = actual_kind == "attention";
        if identified
            && preset == "attention"
            && super::attention::obsolete(&tx, client, conv, &action, created)?
        {
            return Ok(None);
        }
        let repeat = if identified && preset == "attention" {
            action.repeat(&tx, client, conv, message, text(v, "detail"), policy.group)?
        } else {
            Repeat::New
        };
        let scoped_request = (!uid.is_empty() && !uid.starts_with("stop:"))
            || (preset == "attention" && action.identified() && !following);
        if repeat == Repeat::Duplicate
            || !late
                && identified
                && !scoped_request
                && (preset == "attention" || (preset == "completion" && v["fallback"] == true))
                && tx.query_row(
                    "SELECT EXISTS(
                    SELECT 1 FROM activity a JOIN reminder_events r USING(id)
                    JOIN activity_context c USING(id)
                    WHERE r.reminder_id=?1 AND r.conversation=?2 AND r.client=?3
                    AND a.stamp>=?4 AND (a.seen=0 OR ?7)
                    AND coalesce(json_extract(c.document,'$.silent'),0)=0
                    AND ((a.message=?5 AND r.detail=?6) OR ?7))",
                    params![
                        preset,
                        conv,
                        client,
                        now - 120_000,
                        message,
                        text(v, "detail"),
                        following
                    ],
                    |r| r.get::<_, bool>(0),
                )?
        {
            if let Some(key) = &key {
                tx.execute(
                    "INSERT OR IGNORE INTO activity_delivery_keys VALUES(?,?)",
                    (key, now),
                )?;
            }
            tx.commit()?;
            return Ok(None);
        }
        let started = if late {
            None
        } else {
            super::reminder_timing::take_start_through(&tx, run_source, conv, workspace, cutoff)?
        };
        let duration = started
            .filter(|time| (0..=172_800_000).contains(&(now - time)))
            .map(|time| now - time);
        let local = chrono::DateTime::from_timestamp_millis(now)
            .expect("current UTC timestamp")
            .with_timezone(&chrono::Local);
        use chrono::Timelike;
        let minute = (local.hour() * 60 + local.minute()) as u16;
        let silent = decision::decide(&tx, preset, actual_kind, minute, duration, late)?
            != decision::Decision::Notify;
        // Count completed sessions independently of retained detail rows.
        // Throttle only routine completions, measured from the last actual
        // alert. Explicit reminders and fresh approval requests always stand alone.
        let grouped_completion = policy.group && identified && preset == "completion";
        let (previous_time, recent_alert, recent_phone) = if grouped_completion {
            tx.query_row(
                "SELECT
                     max(CASE WHEN json_extract(c.document,'$.id') IS NULL THEN a.stamp END),
                     coalesce(max(a.stamp>=?3 AND NOT a.seen AND json_extract(c.document,'$.silent')=0),0),
                     coalesce(max(a.stamp>=?3 AND NOT a.seen AND json_extract(c.document,'$.alertPhone')=1),0)
                 FROM reminder_events r JOIN activity a USING(id)
                 LEFT JOIN activity_context c USING(id)
                 WHERE r.client=?1 AND r.conversation=?2 AND r.reminder_id='completion'",
                params![client,conv,now-120_000],
                |row| Ok((row.get::<_,Option<i64>>(0)?,row.get::<_,bool>(1)?,row.get::<_,bool>(2)?))
            )?
        } else {
            (None, false, false)
        };
        let send_phone = !silent
            && repeat != Repeat::QuietUpdate
            && definition["toPhone"] != false
            && v["alertPhone"] != false;
        let silent = silent || recent_alert || repeat == Repeat::QuietUpdate;
        // Keep each event and its target immutable. A queued desktop or phone
        // notification must always refer to the message that triggered it.
        let id = super::activity_policy::next_id(&tx)?;
        tx.execute(
            "INSERT INTO activity(id,source,message,stamp) VALUES(?,?,?,?)",
            (id, source, message, stamp),
        )?;
        if actual_kind == "completion" {
            // The time-only counter is a multiset. Move one occurrence to the
            // latest completion, even when unrelated tasks share its timestamp.
            // This keeps active sessions inside a rolling count window.
            let updated = if let Some(previous) = previous_time {
                tx.execute(
                    "UPDATE activity_completion_times SET stamp=max(stamp,?1)
                     WHERE rowid=(SELECT rowid FROM activity_completion_times WHERE stamp=?2 LIMIT 1)",
                    (stamp,previous),
                )? != 0
            } else {
                false
            };
            if !updated {
                tx.execute("INSERT INTO activity_completion_times VALUES(?)", [stamp])?;
            }
        }
        if let Some(key) = &key {
            tx.execute("INSERT INTO activity_delivery_keys VALUES(?,?)", (key, now))?;
        }
        tx.execute("INSERT INTO reminder_events(id,delivery_key,kind,detail,reminder_id,conversation,workspace,client,created)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![id,key,actual_kind,text(v,"detail"),preset,conv,workspace,client,created])?;
        let context = json!({"reminder":{"id":preset,"name":definition["name"],"color":definition["color"],"style":definition["style"]},
            "alertPhone":send_phone && !recent_phone,"mergedPhone":send_phone && recent_phone,
            "task":v["task"],"startedAt":started.and_then(chrono::DateTime::from_timestamp_millis),"silent":silent,"conversationTarget":v["conversationTarget"],"tokenUsage":v["tokenUsage"]});
        tx.execute(
            "INSERT INTO activity_context(id,document) VALUES(?1,?2)",
            params![id, context.to_string()],
        )?;
        if attention {
            super::attention::record(&tx, id, preset, &action)?;
        }
        super::activity_policy::trim(&tx, policy.items, now)?;
        let requested = text(v, "sound");
        ensure!(
            requested.is_empty() || crate::sound_bank::valid(requested),
            "提醒声音无效"
        );
        let (sound, custom_sound) = if silent {
            ("muted".to_owned(), None)
        } else {
            self.resolve_sound(
                text(&definition, "sound"),
                text(&definition, "customSoundPath"),
                requested,
            )?
        };
        let consumed = definition["temporary"] == true && !silent;
        if consumed {
            tx.execute("DELETE FROM reminder_profiles WHERE id=?", [preset])?;
            mark_native(&tx, preset)?;
        }
        // Match take_start_through even for clients that only report a
        // workspace. Routing may still be pending without a conversation ID.
        if !late && let Some(run_key) = super::reminder_timing::run_key(run_source, conv, workspace)
        {
            self.pending_runs.finish(&run_key, cutoff);
        }
        tx.commit()?;
        Ok(Some(Delivered {
            id,
            source: source.into(),
            message: message.into(),
            sound,
            custom_sound,
            consumed,
            alert_desktop: !silent,
            attention,
            conversation: if identified && preset == "attention" && policy.group {
                crate::bridge::content_version(&(client, conv))
            } else {
                String::new()
            },
        }))
    }
}

#[cfg(test)]
mod seed_tests {
    use super::*;

    #[test]
    fn reopening_replaces_only_unclaimed_factory_profiles() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        for id in ["completion", "attention"] {
            store.db.execute(
                "UPDATE reminder_profiles SET document=?2 WHERE id=?1",
                params![id, beta2_seed(id).to_string()],
            )?;
        }
        drop(store);
        let store = Store::open(dir.path(), false)?;
        let profiles = store.reminder_profiles()?;
        assert_eq!(profiles[0]["sound"], "default");
        assert_eq!(profiles[0]["style"], "staticMarker");
        assert_eq!(profiles[0]["color"], "orange");
        assert_eq!(profiles[1]["sound"], "sameAsCompletion");
        assert_eq!(profiles[1]["style"], "softPulse");
        assert_eq!(profiles[1]["color"], "amber");

        store.change_reminder(&beta2_seed("completion"))?;
        store.db.execute(
            "UPDATE reminder_profiles SET document=? WHERE id='attention'",
            [beta2_seed("attention").to_string()],
        )?;
        store.db.execute(
            "INSERT INTO imported(section,id) VALUES('legacy-reminder','attention')",
            [],
        )?;
        drop(store);
        let store = Store::open(dir.path(), false)?;
        assert_eq!(
            store.reminder_profiles()?,
            [beta2_seed("completion"), beta2_seed("attention")]
        );
        Ok(())
    }
}
