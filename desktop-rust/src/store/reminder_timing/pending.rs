//! Catalog routing and completion hooks run on separate queues. A fast stop
//! can arrive while a start is still waiting for routing or client metadata.
//! Track only live requests for this service, never conversation contents.
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default, Clone)]
pub(crate) struct PendingRuns(Arc<Mutex<Vec<Weak<Start>>>>);

pub(crate) struct Start {
    pub(super) key: String,
    pub(super) stamp: i64,
    finished: AtomicBool,
}

impl Start {
    pub(super) fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
}

impl PendingRuns {
    pub(crate) fn begin(
        &self,
        source: &str,
        conversation: &str,
        workspace: &str,
    ) -> Option<Arc<Start>> {
        let key = super::run_key(source, conversation, workspace)?;
        let mut active = self.0.lock().unwrap_or_else(|err| err.into_inner());
        let start = Arc::new(Start {
            key,
            stamp: chrono::Utc::now().timestamp_millis(),
            finished: AtomicBool::new(false),
        });
        active.retain(|r| r.strong_count() > 0);
        active.push(Arc::downgrade(&start));
        Some(start)
    }

    // Called while holding the SQLite writer lock, also used by the final
    // check before inserting a start. No database access under this mutex.
    pub(in crate::store) fn finish(&self, key: &str, cutoff: i64) {
        let active = self.0.lock().unwrap_or_else(|err| err.into_inner());
        for run in active.iter().filter_map(Weak::upgrade) {
            if run.key == key && run.stamp <= cutoff {
                run.finished.store(true, Ordering::Release);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use serde_json::json;
    #[test]
    fn delivered_stop_matches_target_and_keeps_newer_starts() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let pending = store.pending_runs.begin("Codex", "qa", "").unwrap();
        let other = store.pending_runs.begin("Claude Code", "qa", "").unwrap();
        for source in ["Codex", "Claude Code"] {
            store.observe_task(source, "qa", "", "start", false)?;
        }
        let mut msg = json!({"source":"Claude Code","conversationTarget":{"client":"codex-desktop","conversationId":"qa"},"message":"ready"});
        msg["createdAt"] = json!((chrono::Utc::now() - chrono::Duration::seconds(10)).to_rfc3339());
        assert!(store.notify(&msg)?.is_some());
        assert!(!pending.finished());
        let count = || {
            store
                .db
                .query_row("SELECT count(*) FROM agent_task_runs", [], |r| {
                    r.get::<_, i64>(0)
                })
        };
        assert_eq!(count()?, 2);
        msg["createdAt"] = json!(null);
        msg["message"] = json!("newer");
        assert!(store.notify(&msg)?.is_some());
        assert!(pending.finished() && !other.finished());
        assert_eq!(count()?, 1);
        assert!(
            super::super::take_start(&store.db.unchecked_transaction()?, "Claude Code", "qa", "")?
                .is_some()
        );
        Ok(())
    }

    #[test]
    fn workspace_only_stop_before_routing_finishes_does_not_leave_a_run() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let queues = &store.pending_runs;
        let start = queues.begin("Codex", "", "/qa/first").unwrap();
        let other = queues.begin("Codex", "", "/qa/second").unwrap();
        let chat = queues.begin("Codex", "qa", "/qa/first").unwrap();
        let hook = json!({"source":"Codex","workspacePath":"/qa/first/","message":"ready"});
        assert!(store.notify(&hook)?.is_some());
        store.record_start(&start, "Codex", "", "/qa/first", "example", false)?;
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM agent_task_runs", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
        assert!(start.finished() && !other.finished() && !chat.finished());
        Ok(())
    }

    #[test]
    fn filtered_stop_retires_only_the_pending_start_in_its_service() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let queues = store.pending_runs.clone();
        let start = queues.begin("Codex", "qa", "").unwrap();
        let other = queues.begin("Claude Code", "qa", "").unwrap();
        let different = PendingRuns::default().begin("Codex", "qa", "").unwrap();
        queues.finish(&start.key, start.stamp - 1);
        assert!(!start.finished());
        let hook = json!({"source":"Codex","conversationTarget":{"client":"codex-desktop","conversationId":"qa","isRealtimeVoice":true}});
        assert!(store.notify(&hook)?.is_none());
        assert!(start.finished() && !different.finished() && !other.finished());
        store.record_start(&start, "Codex", "qa", "", "example", false)?;
        let runs = || {
            store
                .db
                .query_row("SELECT count(*) FROM agent_task_runs", [], |r| {
                    r.get::<_, i64>(0)
                })
        };
        assert_eq!(runs()?, 0);
        store.observe_task("Codex", "qa", "", "next", false)?;
        assert_eq!(runs()?, 1);
        Ok(())
    }
}
