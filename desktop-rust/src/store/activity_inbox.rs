use super::{Activity, ActivityScope, Store, activity_policy};
use anyhow::Result;
use rusqlite::params;
use std::sync::Arc;

/// At most 5,000 tiny headers, no message text. Keep the order fixed while
/// scrolling: marking a request read changes its rank on the *next* refresh.
/// Re-running the ranking on every page can duplicate an acknowledged head
/// and skip other requests, in addition to sorting the entire inbox again.
#[derive(Clone)]
pub(crate) struct InboxOrder(Arc<Vec<Head>>);

#[derive(Clone)]
struct Head {
    id: i64,
    stamp: i64,
    seen: bool,
    repeats: i64,
    entries: usize,
    request: Option<i64>,
}

impl Store {
    pub(crate) fn inbox_order(&self, scope: ActivityScope) -> Result<InboxOrder> {
        let grouped = activity_policy::Policy::read(&self.db)?.group;
        let mut query = self.db.prepare_cached(include_str!("activity_page.sql"))?;
        let heads = query
            .query_map(params![grouped, scope as u8], |r| {
                Ok(Head {
                    id: r.get(0)?,
                    stamp: r.get(1)?,
                    seen: r.get(2)?,
                    repeats: r.get(3)?,
                    entries: r.get::<_, u32>(4)? as usize,
                    request: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(InboxOrder(Arc::new(heads)))
    }

    #[cfg(test)]
    pub(crate) fn activity_inbox(
        &self,
        after: Option<(i64, i64)>,
        limit: usize,
        scope: ActivityScope,
    ) -> Result<Vec<Activity>> {
        self.inbox_order(scope)?.page(self, after, limit)
    }

    #[cfg(test)]
    pub(crate) fn activity_page(
        &self,
        after: Option<(i64, i64)>,
        limit: usize,
    ) -> Result<Vec<Activity>> {
        self.activity_inbox(after, limit, ActivityScope::All)
    }
}

impl InboxOrder {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
    pub(crate) fn page_anchors(&self, step: usize) -> Vec<Option<(i64, i64)>> {
        let mut anchors = vec![None];
        for ix in (step..self.len()).step_by(step) {
            let h = &self.0[ix - 1];
            anchors.push(Some((h.stamp, h.id)));
        }
        anchors
    }
    pub(crate) fn acknowledge(&mut self, index: usize, id: i64, pending: Option<i64>) {
        if self
            .0
            .get(index)
            .is_some_and(|head| head.id == id && !head.seen)
        {
            let head = &mut Arc::make_mut(&mut self.0)[index];
            head.seen = pending.is_none();
            head.request = pending;
        }
    }

    /// Only visible pages and a one-row lookahead touch message bodies.
    /// Join by immutable ids. A removed head cannot transfer its read state
    /// or actions to the next session at the same position.
    pub(crate) fn page(
        &self,
        store: &Store,
        after: Option<(i64, i64)>,
        limit: usize,
    ) -> Result<Vec<Activity>> {
        let start = if let Some(cursor) = after {
            let Some(index) = self
                .0
                .iter()
                .position(|head| (head.stamp, head.id) == cursor)
            else {
                return Ok(vec![]);
            };
            index + 1
        } else {
            0
        };
        let slice = &self.0[start..self.0.len().min(start.saturating_add(limit))];
        if slice.is_empty() {
            return Ok(vec![]);
        }
        let ids: Vec<_> = slice.iter().map(|head| (head.id, head.request)).collect();
        let mut q = store.db.prepare_cached(
            "SELECT k.key, a.source, substr(a.message,1,220),
                    coalesce(json_extract(x.document,'$.reminder.name'),json_extract(p.document,'$.name'),''),
                    coalesce(r.kind='attention',0), substr(pending.message,1,220), pending.stamp
             FROM json_each(?1) k
             JOIN activity a ON a.id=json_extract(k.value,'$[0]')
             LEFT JOIN activity pending ON pending.id=json_extract(k.value,'$[1]') AND pending.id<>a.id
             LEFT JOIN reminder_events r ON r.id=a.id
             LEFT JOIN reminder_profiles p ON p.id=r.reminder_id
             LEFT JOIN activity_context x ON x.id=a.id
             ORDER BY k.key")?;
        let rows = q
            .query_map([serde_json::to_string(&ids)?], |r| {
                let head = &slice[r.get::<_, u32>(0)? as usize];
                Ok(Activity {
                    id: head.id,
                    source: r.get(1)?,
                    summary: r.get(2)?,
                    stamp: head.stamp,
                    seen: head.seen,
                    topic: r.get(3)?,
                    attention: r.get(4)?,
                    repeats: head.repeats,
                    entries: head.entries,
                    unread_request: head.request.is_some(),
                    request_preview: r.get::<_, Option<String>>(5)?.zip(r.get(6)?),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        anyhow::ensure!(rows.len() == slice.len(), "通知记录已更新，请刷新");
        Ok(rows)
    }
}
