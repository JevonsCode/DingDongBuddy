use crate::{
    design::*,
    panel::Page,
    store::{Activity, ActivityScope, InboxOrder, Section, Store, activity_policy::HistoryEntry},
    workspace::Workspace,
};
use chrono::TimeZone;
use gpui::{prelude::*, *};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

const PAGE: usize = 50;
const CACHE_PAGES: usize = 8;

struct Expanded {
    head: i64,
    entry: HistoryEntry,
    can_open: bool,
    pending: bool,
}

mod scroll;
mod search;
mod view;

#[derive(Clone, Copy, Default)]
pub(crate) struct FeedCounts {
    pub library: i64,
    pub clipboard: i64,
    pub completed: i64,
    pub hours: i64,
    unread: u32,
    requests: u32,
}
impl FeedCounts {
    fn read(s: &Store) -> anyhow::Result<Self> {
        let (unread, requests) = s.inbox_counts()?;
        Ok(Self {
            library: s.configurable_count()?,
            clipboard: s.count(Section::Clipboard)?,
            completed: s.recent_count()?,
            hours: crate::store::activity_policy::Policy::read(&s.db)?.hours,
            unread,
            requests,
        })
    }
}

pub(crate) struct ActivityFeed {
    reader: Arc<Mutex<Option<Store>>>,
    dir: PathBuf,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    state: ListState,
    list_focus: Option<FocusHandle>,
    back_to_top: BackToTop,
    epoch: u64,
    order: Option<InboxOrder>,
    priority_changed: bool,
    anchors: Vec<Option<(i64, i64)>>,
    pages: BTreeMap<usize, Vec<Activity>>,
    pending: BTreeSet<usize>,
    len: usize,
    more: bool,
    refreshing: bool,
    expanded: Option<Expanded>,
    error: Option<String>,
    pub counts: Option<FeedCounts>,
    scope: ActivityScope,
    lookup: Option<search::Lookup>,
}
impl ActivityFeed {
    pub(crate) fn filter(&mut self, scope: ActivityScope, cx: &mut Context<Self>) {
        // Search reads individual history entries independently of the inbox.
        // Choosing any scope, including the previously selected one, leaves
        // that preview and reloads the chosen inbox once.
        if self.lookup.is_some() {
            self.scope = scope;
            self.end_find(cx);
            return;
        }
        if self.scope == scope && self.expanded.is_none() {
            return;
        }
        self.scope = scope;
        self.expanded = None;
        self.pages.clear();
        self.len = 0;
        self.state.reset(0);
        self.refresh(cx);
        cx.notify();
    }
    pub(crate) fn new(dir: PathBuf, owner: WeakEntity<Workspace>, appearance: Appearance) -> Self {
        Self {
            dir,
            reader: Default::default(),
            owner,
            appearance,
            state: ListState::new(0, ListAlignment::Top, px(160.)),
            list_focus: None,
            back_to_top: Default::default(),
            epoch: 0,
            order: None,
            priority_changed: false,
            anchors: vec![None],
            pages: Default::default(),
            pending: Default::default(),
            len: 0,
            more: true,
            refreshing: false,
            expanded: None,
            error: None,
            counts: None,
            scope: ActivityScope::All,
            lookup: None,
        }
    }
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.back_to_top.cancel();
        self.epoch = self.epoch.wrapping_add(1);
        self.refreshing = true;
        self.order = None;
        self.priority_changed = false;
        self.anchors = vec![None];
        self.pending.clear();
        self.error = None;
        self.fetch(0, cx);
    }
    fn fetch(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(before) = self.anchors.get(page).copied() else {
            return;
        };
        if !self.pending.insert(page) {
            return;
        }
        let dir = self.dir.clone();
        let reader = self.reader.clone();
        let epoch = self.epoch;
        let first = self.refreshing && page == 0;
        let scope = self.scope;
        let mut order = self.order.clone();
        let query = self.lookup.as_ref().map(|q| q.text.clone());
        cx.spawn(async move |this, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    let mut guard = reader
                        .lock()
                        .map_err(|_| anyhow::anyhow!("动态查询连接不可用"))?;
                    if guard.is_none() {
                        *guard = Some(Store::reader(&dir)?);
                    }
                    let s = guard.as_ref().expect("reader initialized");
                    // Keep the badge counts and visible head on the same snapshot
                    // when another client updates the conversation during a refresh.
                    let tx = s.db.unchecked_transaction()?;
                    let counts = first.then(|| FeedCounts::read(s)).transpose()?;
                    let rows = match query {
                        Some(text) => s.find_activity(&text, before, PAGE + 1)?,
                        None => {
                            let snapshot = match order {
                                Some(ref data) => data,
                                None => order.insert(s.inbox_order(scope)?),
                            };
                            snapshot.page(s, before, PAGE)?
                        }
                    };
                    tx.commit()?;
                    Ok::<_, anyhow::Error>((counts, rows, order))
                })
                .await;
            let _ = this.update(c, |s, c| {
                if s.epoch != epoch {
                    return;
                }
                s.pending.remove(&page);
                match result {
                    Err(e) => {
                        s.error = Some(e.to_string());
                        s.refreshing = false;
                    }
                    Ok((counts, mut rows, order)) => {
                        if let Some(counts) = counts {
                            s.counts = Some(counts);
                        }
                        if first {
                            s.order = order;
                            // A newer event gets a fresh head. Never show cached
                            // history as the content of a newly arrived request.
                            if let Some(selected) = &s.expanded
                                && !rows.iter().any(|r| {
                                    r.id == selected.head && selected.entry.offset < r.entries
                                })
                            {
                                s.expanded = None;
                            }
                            s.pages.clear();
                            s.refreshing = false;
                            s.len = 0;
                        }
                        if let Some(snapshot) = &s.order {
                            if first {
                                s.anchors = snapshot.page_anchors(PAGE);
                                s.len = snapshot.len();
                                s.more = false;
                                s.state.reset(s.len);
                            }
                        } else if page + 1 == s.anchors.len() {
                            s.more = rows.len() > PAGE;
                            rows.truncate(PAGE);
                            if s.more {
                                let last = rows.last().expect("nonempty page");
                                s.anchors.push(Some((last.stamp, last.id)));
                            }
                            let loaded = page * PAGE + rows.len();
                            if first {
                                s.state.reset(loaded);
                                if let Some(lookup) = &mut s.lookup {
                                    lookup.index = lookup.index.min(loaded.saturating_sub(1));
                                }
                            } else if loaded > s.len {
                                s.state.splice(s.len..s.len, loaded - s.len);
                            }
                            s.len = loaded;
                        } else {
                            rows.truncate(PAGE);
                        }
                        s.pages.insert(page, rows);
                        if s.pages.len() > CACHE_PAGES
                            && let Some(farthest) =
                                s.pages.keys().max_by_key(|k| k.abs_diff(page)).copied()
                        {
                            s.pages.remove(&farthest);
                        }
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
    fn toggle(&mut self, id: i64, ix: usize, cx: &mut Context<Self>) {
        // A delayed mouse/keyboard action must not modify a replacement
        // row that arrived at the same index in a different page.
        if self.refreshing
            || !self
                .pages
                .get(&(ix / PAGE))
                .and_then(|rows| rows.get(ix % PAGE))
                .is_some_and(|r| r.id == id)
        {
            return;
        }
        if let Some(lookup) = &mut self.lookup {
            lookup.index = ix;
        }
        let selected = self.expanded.take();
        if let Some(previous) = &selected {
            for (page, rows) in &self.pages {
                if let Some(offset) = rows.iter().position(|r| r.id == previous.head) {
                    let index = page * PAGE + offset;
                    self.state.splice(index..index + 1, 1);
                    break;
                }
            }
        }
        if selected.as_ref().is_some_and(|v| v.head == id) {
            if self.lookup.is_none() && (self.scope != ActivityScope::All || self.priority_changed)
            {
                self.refresh(cx);
            }
            cx.notify();
            return;
        }
        self.browse(id, ix, None, cx);
    }
    fn browse(&mut self, id: i64, ix: usize, offset: Option<usize>, cx: &mut Context<Self>) {
        if self
            .pages
            .get(&(ix / PAGE))
            .and_then(|rows| rows.get(ix % PAGE))
            .is_none_or(|r| r.id != id)
        {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let store = owner.read(cx).store.clone();
        let browsing_history = self.lookup.is_some();
        let preview = store.history_entry(
            id,
            if browsing_history {
                Some(offset.unwrap_or(0))
            } else {
                offset
            },
        );
        let keep_pending = !browsing_history
            && preview
                .as_ref()
                .is_ok_and(|v| v.attention && store.can_deliver(v.id));
        let result = if browsing_history || keep_pending {
            preview
        } else if offset.is_some() {
            store.open_activity_card(id, offset)
        } else {
            store.seen(id)
        };
        match result {
            Ok(entry) => {
                if !browsing_history && !keep_pending {
                    owner.update(cx, |workspace, c| workspace.phone_activity(None, c));
                }
                if !browsing_history
                    && !keep_pending
                    && let Some(row) = self
                        .pages
                        .get_mut(&(ix / PAGE))
                        .and_then(|p| p.get_mut(ix % PAGE))
                {
                    if entry.pending.is_none()
                        && let Some(counts) = self.counts.as_mut()
                    {
                        if !row.seen {
                            counts.unread = counts.unread.saturating_sub(1);
                        }
                        if row.unread_request {
                            counts.requests = counts.requests.saturating_sub(1);
                        }
                    }
                    self.priority_changed |= row.unread_request;
                    if let Some(order) = self.order.as_mut() {
                        order.acknowledge(ix, id, entry.pending.as_ref().map(|r| r.id));
                    }
                    row.request_preview =
                        entry.pending.as_ref().map(|v| (v.preview.clone(), v.stamp));
                    row.seen = entry.pending.is_none();
                    row.unread_request = !row.seen;
                }
                let event = entry.id;
                self.expanded = Some(Expanded {
                    head: id,
                    entry,
                    can_open: false,
                    pending: keep_pending,
                });
                self.state.splice(ix..ix + 1, 1);
                // Never scan PATH or test project directories while painting rows.
                // Resolve only this specific entry. A late result cannot enable a
                // different event after paging, a second request or a refresh.
                if let Ok(target) = store.activity_return(event) {
                    cx.spawn(async move |this, c| {
                        let can_open = c
                            .background_executor()
                            .spawn(async move {
                                crate::session_launch::local_options(&target)
                                    .target
                                    .is_some()
                            })
                            .await;
                        if can_open {
                            let _ = this.update(c, |s, c| {
                                if let Some(selected) = &mut s.expanded
                                    && selected.head == id
                                    && selected.entry.id == event
                                    && s.pages
                                        .get(&(ix / PAGE))
                                        .and_then(|rows| rows.get(ix % PAGE))
                                        .is_some_and(|r| r.id == id)
                                {
                                    selected.can_open = true;
                                    s.state.splice(ix..ix + 1, 1);
                                    c.notify();
                                }
                            });
                        }
                    })
                    .detach();
                }
            }
            Err(e)
                if matches!(
                    e.downcast_ref::<rusqlite::Error>(),
                    Some(rusqlite::Error::QueryReturnedNoRows)
                ) =>
            {
                // Retention or a settings change removed the selected record.
                self.expanded = None;
                self.refresh(cx);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }
}
