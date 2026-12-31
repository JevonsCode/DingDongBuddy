//! Only follow an exact open Codex thread with a pending ordinary question.
//! Parse envelope metadata, never the prompt or a path supplied by an HTTP caller.
use super::{Store, Utc, json};
use crate::platform::Event;
use anyhow::Result;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Deserialize, Default)]
struct Envelope {
    #[serde(rename = "type")]
    kind: String,
    timestamp: String,
    payload: Payload,
    metadata: Option<Metadata>,
}
#[derive(Deserialize, Default)]
struct Payload {
    #[serde(rename = "type")]
    kind: String,
    role: Option<String>,
    turn_id: Option<String>,
}
#[derive(Deserialize)]
struct Metadata {
    user_input_order: Option<u64>,
}

fn locate(home: &Path, thread: &str) -> Option<PathBuf> {
    if thread.len() != 36
        || !thread.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    db.busy_timeout(Duration::from_millis(40)).ok()?;
    let name = db
        .query_row(
            "SELECT rollout_path FROM threads WHERE id=?",
            [thread],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()??;
    let sessions = home.join("sessions").canonicalize().ok()?;
    let file = Path::new(&name).canonicalize().ok()?;
    if !file.starts_with(sessions)
        || !file
            .file_name()?
            .to_str()?
            .ends_with(&format!("-{thread}.jsonl"))
    {
        return None;
    }
    Some(file)
}

#[derive(Default)]
struct Cursor {
    path: Option<PathBuf>,
    attempted: Option<Instant>,
    offset: u64,
    turn: String,
    skip_line: bool,
    latest: Option<(i64, String)>,
}
impl Cursor {
    fn refresh(&mut self, home: &Path, thread: &str) -> Result<()> {
        if self.path.is_none() {
            if self
                .attempted
                .is_some_and(|t| t.elapsed() < Duration::from_secs(20))
            {
                return Ok(());
            }
            self.attempted = Some(Instant::now());
            self.path = locate(home, thread);
        }
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let Ok(mut f) = File::open(path) else {
            self.path = None;
            return Ok(());
        };
        let len = f.metadata()?.len();
        if self.offset == len {
            return Ok(());
        }
        if self.offset > len {
            self.offset = 0;
            self.turn.clear();
            self.latest = None;
        }
        if self.offset == 0 && len > 2_097_152 {
            self.offset = len - 2_097_152;
            self.skip_line = true;
        }
        f.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(f);
        let mut line = Vec::new();
        let start = self.offset;
        while self.offset - start < 2_097_152 {
            line.clear();
            let read = std::io::Read::take(&mut reader, 2_097_152).read_until(b'\n', &mut line)?;
            if read == 0 {
                break;
            }
            if !line.ends_with(b"\n") {
                if read == 2_097_152 {
                    self.offset += read as u64;
                    self.skip_line = true;
                }
                break;
            }
            self.offset += read as u64;
            if std::mem::take(&mut self.skip_line) {
                continue;
            }
            let Ok(d) = serde_json::from_slice::<Envelope>(&line) else {
                continue;
            };
            if d.kind == "event_msg" && d.payload.kind == "task_started" {
                self.turn = d.payload.turn_id.unwrap_or_default();
            }
            if (d.kind == "event_msg" && d.payload.kind == "user_message")
                || (d.kind == "response_item"
                    && d.payload.kind == "message"
                    && d.payload.role.as_deref() == Some("user")
                    && d.metadata.and_then(|m| m.user_input_order).is_some())
            {
                let Ok(time) = chrono::DateTime::parse_from_rfc3339(&d.timestamp) else {
                    continue;
                };
                let stamp = time.timestamp_millis();
                if stamp <= Utc::now().timestamp_millis() + 1000
                    && self.latest.as_ref().is_none_or(|(t, _)| stamp > *t)
                {
                    self.latest = Some((stamp, self.turn.clone()));
                }
            }
        }
        Ok(())
    }
}

fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|p| PathBuf::from(p).join(".codex"))
        })
}

// The observer normally starts after delivery. Check the same trusted, bounded
// transcript tail first so a delayed question cannot sound before the next poll.
pub(super) fn answered(thread: &str, created: i64) -> bool {
    codex_home().is_some_and(|home| answered_in(&home, thread, created))
}

fn answered_in(home: &Path, thread: &str, created: i64) -> bool {
    let mut cursor = Cursor::default();
    cursor.refresh(home, thread).is_ok() && cursor.latest.is_some_and(|(time, _)| time > created)
}

#[derive(Default)]
struct Observer {
    cursors: HashMap<String, Cursor>,
}
impl Observer {
    fn poll(&mut self, store: &Store, home: &Path, now: i64) -> Result<bool> {
        let sessions=store.db.prepare_cached("SELECT r.conversation,min(coalesce(r.created,a.stamp)) FROM attention_state l
            JOIN reminder_events r USING(id) JOIN activity a USING(id)
            WHERE r.client='codex' AND length(r.conversation)=36 AND l.category='question'
            AND l.resolved=0 AND a.seen=0 AND a.stamp>=? GROUP BY r.conversation ORDER BY max(a.id) DESC LIMIT 32")?
            .query_map([now-86_400_000],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut live = HashSet::new();
        let mut changed = false;
        for (conv, since) in sessions {
            live.insert(conv.clone());
            let cursor = self.cursors.entry(conv.clone()).or_default();
            if cursor.refresh(home, &conv).is_err() {
                continue;
            }
            if let Some((at, turn)) = &cursor.latest
                && *at > since
                && *at > now - 86_400_000
            {
                let body = json!({"source":"Codex","conversationId":conv,"turnId":turn,
                     "phase":"continued","createdAt":chrono::DateTime::from_timestamp_millis(*at)});
                changed |= store.conversation_progress(&body)?.1;
            }
        }
        self.cursors.retain(|c, _| live.contains(c));
        Ok(changed)
    }
}

pub(crate) fn watch(
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    events: async_channel::Sender<Event>,
) -> Result<()> {
    std::thread::Builder::new()
        .name("DingDong pending requests".into())
        .spawn(move || {
            let Ok(store) = Store::open(&dir, false) else {
                return;
            };
            let home = codex_home();
            let mut observer = Observer::default();
            while !stop.load(Ordering::Acquire) && !events.is_closed() {
                let now = Utc::now().timestamp_millis();
                let mut changed = false;
                if let Some(home) = &home
                    && !crate::clipboard_mode::enabled(&store)
                {
                    changed = observer.poll(&store, home, now).unwrap_or(false);
                }
                if let Ok((woke, deliveries)) = store.wake_attention(now) {
                    changed |= woke;
                    for d in deliveries {
                        let _ = events.try_send(Event::Reminder(d));
                    }
                }
                if changed {
                    let _ = events.try_send(Event::ConversationOpened);
                }
                std::thread::sleep(Duration::from_millis(800));
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn late_question_uses_origin_time_and_leaves_new_question_alone() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let thread = "018a1111-2222-3333-4444-abcdef123456";
        let home = temp.path();
        let sessions = home.join("sessions");
        std::fs::create_dir(&sessions)?;
        let file = sessions.join(format!("rollout-test-{thread}.jsonl"));
        let now = Utc::now().timestamp_millis();
        let at = |ms| chrono::DateTime::from_timestamp_millis(now - ms).unwrap();
        let v = json!({"type":"event_msg","payload":{"type":"user_message"},"timestamp":at(25000)});
        writeln!(File::create(&file)?, "{v}")?;
        let db = Connection::open(home.join("state_5.sqlite"))?;
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT)")?;
        db.execute(
            "INSERT INTO threads VALUES(?,?)",
            (thread, file.to_string_lossy()),
        )?;
        let store = Store::open(&home.join("demo"), false)?;
        let send = |kind: &str, age: i64| -> Result<i64> {
            let input = json!({"source":"Codex","conversationId":thread,"kind":"attention",
                "requestKind":kind,"deliveryId":format!("{kind}-{age}"),
                "requestId":format!("{kind}-{age}"),"createdAt":at(age)});
            Ok(store.notify(&input)?.unwrap().id)
        };
        assert!(answered_in(home, thread, now - 50000));
        assert!(!answered_in(home, thread, now - 10000));
        assert!(!answered_in(home, "missing", now - 50000));
        let late = send("question", 50000)?;
        let fresh = send("question", 10000)?;
        let approval = send("approval", 50000)?;
        let mut obs = Observer::default();
        assert!(obs.poll(&store, home, now)?);
        assert!(!store.can_deliver(late));
        assert!(store.can_deliver(fresh));
        assert!(store.can_deliver(approval));
        assert!(!obs.poll(&store, home, now)?);
        Ok(())
    }

    #[test]
    fn real_input_only_exact_path_with_partial_records() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let thread = "018a1111-2222-3333-4444-abcdef123456";
        let home = temp.path();
        let sessions = home.join("sessions");
        std::fs::create_dir(&sessions)?;
        let file = sessions.join(format!("rollout-test-{thread}.jsonl"));
        let mut f = File::create(&file)?;
        let db = Connection::open(home.join("state_5.sqlite"))?;
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT)")?;
        db.execute(
            "INSERT INTO threads VALUES(?,?)",
            (thread, file.to_string_lossy()),
        )?;
        let store = Store::open(&home.join("demo"), false)?;
        let id=store.notify(&json!({"source":"Codex","conversationId":thread,"kind":"attention","message":"pick a folder"}))?.unwrap().id;
        let now = Utc::now().timestamp_millis();
        store
            .db
            .execute("UPDATE activity SET stamp=? WHERE id=?", (now - 5000, id))?;
        let mut obs = Observer::default();
        let mut v = json!({"timestamp":Utc::now(),"type":"response_item","payload":{"type":"message","role":"user"}});
        writeln!(f, "{v}")?;
        assert!(!obs.poll(&store, home, now)?);
        v["metadata"] = json!({"user_input_order":1});
        write!(f, "{v}")?;
        assert!(!obs.poll(&store, home, now)?);
        writeln!(f)?;
        assert!(obs.poll(&store, home, now)?);
        assert!(!store.can_deliver(id));
        assert!(!obs.poll(&store, home, now)?);
        assert!(locate(home, "../../bad").is_none());
        Ok(())
    }
}
