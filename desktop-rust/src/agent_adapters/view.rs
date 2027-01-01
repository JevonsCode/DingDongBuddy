use super::{
    DIRECTORY, HISTORY, Repository, diff,
    repository::{Entry, Revision, normalized},
};
use crate::design::*;
use anyhow::Result;
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};

type Key = (String, Option<String>);
fn key(row: &Entry) -> Key {
    (row.id.clone(), row.file.clone())
}

#[derive(Default)]
struct Snapshot {
    rows: Vec<Entry>,
    history: BTreeMap<String, Vec<Arc<Revision>>>,
}
impl Snapshot {
    fn read(repo: &Repository) -> Result<Self> {
        let rows = repo.entries(true)?;
        let mut history = BTreeMap::new();
        for entry in &rows {
            if !history.contains_key(&entry.id) {
                let versions = repo.history(&entry.id)?.into_iter().map(Arc::new).collect();
                history.insert(entry.id.clone(), versions);
            }
        }
        Ok(Self { rows, history })
    }
    fn find(&self, target: &Key) -> Option<&Entry> {
        self.rows
            .iter()
            .find(|row| row.id == target.0 && row.file == target.1)
            .or_else(|| self.rows.iter().find(|row| row.id == target.0))
    }
}

type Fingerprint = Vec<(String, u64, Option<SystemTime>)>;
fn fingerprint(repo: &Repository) -> Result<Fingerprint> {
    let mut files = Vec::new();
    for dir in [DIRECTORY, HISTORY] {
        let folder = repo.profile.join(dir);
        if !folder.try_exists()? {
            continue;
        }
        let _guards = crate::skill_packages::pin_selected_directory(&folder)?;
        for file in fs::read_dir(folder)? {
            let file = file?;
            if !matches!(
                file.path().extension().and_then(|e| e.to_str()),
                Some("yaml" | "yml" | "json")
            ) {
                continue;
            }
            let meta = fs::symlink_metadata(file.path())?;
            files.push((
                format!("{dir}/{}", file.file_name().to_string_lossy()),
                meta.len(),
                meta.modified().ok(),
            ));
        }
    }
    files.sort();
    Ok(files)
}

#[derive(Clone)]
enum Action {
    Select(Key),
    New,
    Remove,
    TakeDisk,
    Restore(Arc<Revision>),
    Trust(super::hook::Receipt),
    Status,
    Close,
}

enum Change {
    Save(String),
    Restore(Arc<Revision>),
    Remove,
}

pub(crate) struct AdapterView {
    list_scroll: ScrollHandle,
    entry_focus: Vec<FocusHandle>,
    detail_scroll: ScrollHandle,
    repo: Option<Repository>,
    appearance: Appearance,
    snapshot: Snapshot,
    selected: Option<Entry>,
    editor: Entity<InputState>,
    baseline: String,
    editing: bool,
    creating: bool,
    external: bool,
    busy: bool,
    epoch: u64,
    message: String,
    confirm: Option<Action>,
    comparison: Option<Arc<Revision>>,
    hook: super::hook::Status,
    checking_hook: bool,
}
impl AdapterView {
    pub(crate) fn new(
        profile: &Path,
        appearance: Appearance,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Self {
        let repo = Repository::for_profile(profile);
        let message = repo
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_default();
        let editor = c.new(|c| InputState::new(w, c).multi_line(true));
        c.subscribe(&editor, |_, _, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                c.notify();
            }
        })
        .detach();
        let mut view = Self {
            list_scroll: Default::default(),
            entry_focus: Vec::new(),
            detail_scroll: Default::default(),
            repo: repo.ok(),
            appearance,
            snapshot: Snapshot::default(),
            selected: None,
            editor,
            baseline: String::new(),
            editing: false,
            creating: false,
            external: false,
            busy: false,
            epoch: 0,
            message,
            confirm: None,
            comparison: None,
            hook: Default::default(),
            checking_hook: false,
        };
        let weak = c.weak_entity();
        w.on_window_should_close(c, move |w, c| {
            let _ = weak.update(c, |v, c| v.close(w, c));
            false
        });
        if let Some(repo) = view.repo.clone() {
            view.reload(None, true, w, c);
            let executor = c.background_executor().clone();
            c.spawn_in(w, async move |weak, win| {
                let mut previous = None;
                while weak.upgrade().is_some() {
                    let repo = repo.clone();
                    let next = executor.spawn(async move { fingerprint(&repo) }).await;
                    if let Ok(next) = next {
                        if previous.as_ref().is_some_and(|old| old != &next) {
                            let _ = weak.update_in(win, |s, w, c| {
                                if !s.busy {
                                    s.reload(None, false, w, c);
                                }
                            });
                        }
                        previous = Some(next);
                    }
                    executor.timer(Duration::from_millis(1050)).await;
                }
            })
            .detach();
        }
        view
    }
    fn dirty(&self, c: &App) -> bool {
        self.editing
            && normalized(self.editor.read(c).value().as_ref()) != normalized(&self.baseline)
    }
    fn show(&mut self, entry: Option<Entry>, w: &mut Window, c: &mut Context<Self>) {
        self.detail_scroll.set_offset(Point::default());
        self.selected = entry;
        self.creating = false;
        self.external = false;
        self.comparison = None;
        self.confirm = None;
        self.baseline = self
            .selected
            .as_ref()
            .map(|v| v.document.clone())
            .unwrap_or_default();
        self.editor
            .update(c, |f, c| f.set_value(self.baseline.clone(), w, c));
    }
    fn reload(&mut self, prefer: Option<Key>, take: bool, w: &mut Window, c: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        if self.busy && !take {
            return;
        }
        self.busy |= take;
        self.epoch += 1;
        let epoch = self.epoch;
        let read = c
            .background_executor()
            .spawn(async move { Snapshot::read(&repo) });
        c.spawn_in(w, async move |weak, w| {
            let result = read.await;
            let _ = weak.update_in(w, |s, w, c| {
                if epoch != s.epoch {
                    return;
                }
                s.busy = false;
                match result {
                    Err(e) => s.message = format!("{e:#}"),
                    Ok(snapshot) => {
                        let target = prefer.or_else(|| s.selected.as_ref().map(key));
                        let fresh = target.as_ref().and_then(|key| snapshot.find(key)).cloned();
                        let changed = match (&s.selected, &fresh) {
                            (Some(a), Some(b)) => {
                                key(a) != key(b)
                                    || normalized(&a.document) != normalized(&b.document)
                            }
                            (None, None) => false,
                            _ => true,
                        };
                        let catalog_changed = s.snapshot.rows.len() != snapshot.rows.len()
                            || s.snapshot.rows.iter().zip(&snapshot.rows).any(|(a, b)| {
                                a.id != b.id
                                    || a.file != b.file
                                    || a.document != b.document
                                    || a.installed != b.installed
                                    || a.error != b.error
                            });
                        s.snapshot = snapshot;
                        // A refresh can evict the oldest entry without changing
                        // the current YAML. Never follow a slot to a new version.
                        let expired = matches!(&s.confirm, Some(Action::Restore(rev))
                            if changed || !s.revisions().contains(rev));
                        if expired {
                            s.confirm = None;
                        }
                        if expired
                            || !take
                                && s.comparison
                                    .as_ref()
                                    .is_some_and(|rev| !s.revisions().contains(rev))
                        {
                            s.comparison = None;
                            s.message =
                                crate::locale::ui(super::repository::REVISION_CHANGED).into();
                        }
                        if take || (!s.creating && !s.dirty(c) && (changed || s.selected.is_none()))
                        {
                            let first = fresh.or_else(|| s.snapshot.rows.first().cloned());
                            if let Some(entry) = &first
                                && let Some(index) =
                                    s.snapshot.rows.iter().position(|row| {
                                        row.id == entry.id && row.file == entry.file
                                    })
                            {
                                s.list_scroll.scroll_to_item(index);
                            }
                            s.show(first, w, c);
                        } else if !s.creating && changed {
                            s.external = true;
                        } else if let Some(row) = fresh {
                            // Keep the editor content and cursor when a different adapter changes.
                            s.selected = Some(row);
                            s.external = false;
                        }
                        if !take && catalog_changed {
                            super::changed();
                            c.refresh_windows();
                        }
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
    fn request(&mut self, action: Action, w: &mut Window, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if matches!(
            action,
            Action::Remove | Action::Restore(_) | Action::Trust(_)
        ) || self.dirty(c)
        {
            self.confirm = Some(action);
            c.notify();
        } else {
            self.apply(action, w, c);
        }
    }
    pub(crate) fn navigate(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> bool {
        if self.confirm.is_some() || self.busy || self.editing || e.keystroke.modifiers.modified() {
            return false;
        }
        let key_name = e.keystroke.key.as_str();
        if matches!(key_name, "pageup" | "pagedown") && scroll_page(&self.detail_scroll, e) {
            c.notify();
            return true;
        }
        let Some(last) = self.snapshot.rows.len().checked_sub(1) else {
            return false;
        };
        let selected = self.selected.as_ref().map(key);
        // Tab can focus a row without opening it. Continue from that
        // row so arrow keys and the next Enter act on the same entry.
        let current = self
            .entry_focus
            .iter()
            .position(|handle| handle.is_focused(w))
            .filter(|&index| index <= last)
            .or_else(|| {
                self.snapshot
                    .rows
                    .iter()
                    .position(|r| Some(key(r)) == selected)
            })
            .unwrap_or(0);
        let page = (f32::from(self.list_scroll.bounds().size.height) / render::ENTRY_STEP)
            .floor()
            .max(1.) as usize;
        let next = match key_name {
            "up" => current.saturating_sub(1),
            "down" => (current + 1).min(last),
            "home" => 0,
            "end" => last,
            "pageup" => current.saturating_sub(page),
            "pagedown" => (current + page).min(last),
            _ => return false,
        };
        if let Some(handle) = self.entry_focus.get(next) {
            w.focus(handle);
        }
        self.list_scroll.scroll_to_item(next);
        self.request(Action::Select(key(&self.snapshot.rows[next])), w, c);
        true
    }

    pub(crate) fn key(&mut self, save: bool, w: &mut Window, c: &mut Context<Self>) -> bool {
        if self.confirm.is_some() {
            if !save {
                self.confirm = None;
                c.notify();
            }
            return true;
        }
        if !self.editing {
            return false;
        }
        if !save {
            self.request(Action::Status, w, c);
        } else if !self.busy && (self.creating || self.dirty(c)) {
            let text = self.editor.read(c).value().to_string();
            self.write(Change::Save(text), w, c);
        }
        true
    }
    pub(crate) fn close(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.request(Action::Close, w, c);
    }
    fn apply(&mut self, action: Action, w: &mut Window, c: &mut Context<Self>) {
        self.confirm = None;
        self.message.clear();
        match action {
            Action::Select(target) => {
                self.editing = false;
                self.show(self.snapshot.find(&target).cloned(), w, c);
            }
            Action::Status => {
                self.editing = false;
                self.reload(None, true, w, c);
            }
            Action::TakeDisk => self.reload(None, true, w, c),
            Action::New => {
                let mut id = "new-agent".to_string();
                let mut number = 2;
                while self.snapshot.rows.iter().any(|row| row.id == id) {
                    id = format!("new-agent-{number}");
                    number += 1;
                }
                self.show(None, w, c);
                self.list_scroll.set_offset(Point::default());
                self.editing = true;
                self.creating = true;
                self.baseline = format!(
                    "schemaVersion: 1\nid: {id}\ndisplayName: New Agent\n\ndetect:\n  directory: ~/.{id}\n\nskills:\n  global: ~/.{id}/skills\n  project: .{id}/skills\n\nmcp:\n  file: ~/.{id}/mcp.json\n  format: mcpServers-json\n"
                );
                self.editor.update(c, |f, c| {
                    f.set_value(self.baseline.clone(), w, c);
                    f.focus(w, c);
                });
            }
            Action::Remove => self.write(Change::Remove, w, c),
            Action::Close => w.remove_window(),
            Action::Trust(receipt) => self.inspect_hook(Some(receipt), c),
            Action::Restore(rev) => self.write(Change::Restore(rev), w, c),
        }
        c.notify();
    }
    fn inspect_hook(&mut self, receipt: Option<super::hook::Receipt>, c: &mut Context<Self>) {
        if self.checking_hook {
            return;
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };
        self.checking_hook = true;
        let job = c
            .background_executor()
            .spawn(async move { super::hook::check(&repo, receipt) });
        c.spawn(async move |weak, c| {
            let status = job.await;
            let _ = weak.update(c, |s, c| {
                s.hook = status;
                s.checking_hook = false;
                c.notify();
            });
        })
        .detach();
        c.notify();
    }
    fn revisions(&self) -> &[Arc<Revision>] {
        self.selected
            .as_ref()
            .and_then(|v| self.snapshot.history.get(&v.id))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    fn write(&mut self, change: Change, w: &mut Window, c: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        let selected = self.selected.clone();
        self.busy = true;
        self.epoch += 1;
        let job = c.background_executor().spawn(async move {
            let current = || {
                selected
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!(crate::locale::ui("请先选择适配器")))
            };
            match change {
                Change::Save(text) => repo
                    .save(selected.as_ref(), &text)
                    .map(|id| Some((id, None))),
                Change::Restore(rev) => repo.restore(current()?, &rev).map(|id| Some((id, None))),
                Change::Remove => {
                    let entry = current()?;
                    repo.remove(entry, entry.builtin.is_some())?;
                    Ok(entry.builtin.is_some().then(|| (entry.id.clone(), None)))
                }
            }
        });
        c.spawn_in(w, async move |weak, w| {
            let result = job.await;
            let _ = weak.update_in(w, |s, w, c| {
                s.busy = false;
                match result {
                    Ok(target) => {
                        s.creating = false;
                        s.message = crate::locale::ui("已保存").into();
                        s.reload(target, true, w, c);
                        c.refresh_windows();
                    }
                    Err(e) => {
                        s.message = format!("{e:#}");
                        s.reload(None, false, w, c);
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
}
mod render;
