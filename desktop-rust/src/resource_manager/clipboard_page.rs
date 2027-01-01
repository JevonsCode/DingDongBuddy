mod data;
pub(crate) use data::ClipRecord;
mod fields;
mod ordering;
mod records;
use super::*;
use crate::paged_list::ClipboardKey;
use crate::store::{clip_groups::GroupView, clip_rules::CategoryRule, clipboard_edit::EditField};
use data::{Action, Marked};
use std::collections::BTreeSet;
enum Dialog {
    Delete,
    Archive,
}
pub(super) struct ClipboardWorkspace {
    language: &'static str,
    store: Rc<Store>,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    list: Entity<PagedList>,
    input: Entity<InputState>,
    scroll: UniformListScrollHandle,
    sources_scroll: ScrollHandle,
    groups_scroll: ScrollHandle,
    focus: FocusHandle,
    active: Option<(usize, ClipboardKey)>,
    row_hints: widgets::RowHints,
    search: String,
    category: String,
    rule_id: String,
    picked: BTreeSet<String>,
    computer: crate::workspace::computer_filter::ComputerFilter,
    sources: Vec<String>,
    source_input: Entity<InputState>,
    source_open: bool,
    source_query: String,
    groups: Vec<String>,
    pub(super) rules: Vec<CategoryRule>,
    custom_rules: bool,
    copies_first: bool,
    pub(super) allow_save_prompt: bool,
    marked: Marked,
    epoch: u64,
    sel_task: Option<Task<()>>,
    selection_revision: u64,
    busy: bool,
    dialog: Option<Dialog>,
    group_picks: BTreeSet<String>,
    group_input: Entity<InputState>,
    notice: String,
}
impl ClipboardWorkspace {
    pub(super) fn new(
        store: Rc<Store>,
        owner: WeakEntity<Workspace>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let list = cx.new(|_| PagedList::clipboard_manager(store.dir.clone()));
        let input = cx.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("搜索剪贴板")));
        let groups_input =
            cx.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("新分组名称")));
        let sources_input =
            cx.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("搜索来源")));
        cx.subscribe(&sources_input, |s, i, e: &InputEvent, c| {
            if matches!(e, InputEvent::Change) {
                s.source_query = i.read(c).value().to_string();
                s.sources_scroll.set_offset(Default::default());
                c.notify();
            }
        })
        .detach();
        cx.subscribe(&input, |s, i, e: &InputEvent, c| {
            if matches!(e, InputEvent::Change) {
                s.search = i.read(c).value().to_string();
                s.reload_from_top(true, c);
            }
        })
        .detach();
        cx.observe(&list, |s, l, c| {
            let list = l.read(c);
            if !list.loading && s.selection_revision != list.revision() {
                s.selection_revision = list.revision();
                s.sel_task = None;
                if let Some((_, key)) = s.active.take()
                    && let Some(index) = list
                        .clipboard_pages()
                        .and_then(|pages| pages.position(&key))
                {
                    s.active = Some((index, key));
                }
                let before = s.marked.len();
                s.marked.retain(|key, stamp| {
                    list.clipboard_pages().and_then(|pages| pages.stamp(key)) == Some(*stamp)
                });
                if s.marked.len() != before && !s.busy && s.dialog.is_some() {
                    s.cancel_stale();
                }
            }
            c.notify();
        })
        .detach();
        let mut s = Self {
            language: "",
            category: GroupView::Manager.load(&store),
            store,
            owner,
            appearance,
            list,
            input,
            scroll: Default::default(),
            sources_scroll: Default::default(),
            groups_scroll: Default::default(),
            focus: cx.focus_handle(),
            active: None,
            row_hints: Default::default(),
            search: String::new(),
            rule_id: String::new(),
            picked: BTreeSet::new(),
            computer: Default::default(),
            sources: vec![],
            source_input: sources_input,
            source_open: false,
            source_query: String::new(),
            groups: vec![],
            rules: vec![],
            custom_rules: false,
            copies_first: false,
            allow_save_prompt: true,
            marked: Marked::new(),
            epoch: 0,
            sel_task: None,
            selection_revision: 0,
            busy: false,
            dialog: None,
            group_picks: BTreeSet::new(),
            group_input: groups_input,
            notice: String::new(),
        };
        // The manager can be created from inside a Workspace update.
        // Resolve its shared devices after that borrow is released.
        cx.defer_in(w, |s, _, c| {
            let Some(owner) = s.owner.upgrade() else {
                return;
            };
            let devices = owner.read(c).status.devices.clone();
            if s.computer.sync(devices.read(c)) {
                s.reload(false, c);
            }
            c.observe(&devices, |s, m, c| {
                if s.computer.sync(m.read(c)) {
                    s.reload(false, c);
                }
            })
            .detach();
        });
        s.reload(false, cx);
        s
    }
    fn filters(&self) -> Filters {
        Filters {
            text: self.search.clone(),
            category: self.category.clone(),
            sources: self.picked.iter().cloned().collect(),
            computer: self.computer.selected.clone(),
            copies_first: self.copies_first,
            rule_id: self.rule_id.clone(),
            ..Default::default()
        }
    }
    fn reload_from_top(&mut self, typing: bool, c: &mut Context<Self>) {
        self.active = None;
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.reload(typing, c);
    }
    pub(super) fn reload(&mut self, typing: bool, c: &mut Context<Self>) {
        if !typing {
            let modules = Modules::load(&self.store);
            if !modules.clipboard {
                return;
            }
            self.allow_save_prompt = modules.library;
            match self.store.clip_rules() {
                Ok(rules) => {
                    if !rules
                        .iter()
                        .any(|rule| rule.enabled && rule.id == self.rule_id)
                    {
                        self.rule_id.clear();
                    }
                    self.rules = rules;
                }
                Err(e) => self.notice = e.to_string(),
            }
            self.custom_rules = self.store.setting(crate::store::clip_rules::KEY).is_some();
            match self.store.groups(Section::Clipboard) {
                Ok(groups) => {
                    GroupView::Manager.reconcile(&self.store, &mut self.category, &groups);
                    if !self.busy
                        && matches!(self.dialog, Some(Dialog::Archive))
                        && self.group_picks.iter().any(|name| !groups.contains(name))
                    {
                        self.cancel_stale();
                    }
                    self.group_picks.retain(|name| groups.contains(name));
                    self.groups = groups;
                }
                Err(e) => self.notice = e.to_string(),
            }
            if let Err(error) = self.computer.refresh(&self.store, &self.category) {
                self.notice = error.to_string();
            }
            let mut source_names = self.store.sources().unwrap_or_default();
            if !self.category.is_empty() {
                let extra=self.store.db.prepare_cached("SELECT DISTINCT label FROM list_labels WHERE section='archive' AND category='source' ORDER BY label").and_then(|mut s|s.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>());
                if let Ok(extra) = extra {
                    source_names.extend(extra);
                }
            }
            source_names.sort_by_key(|n| n.to_lowercase());
            source_names.dedup();
            self.sources = source_names;
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.sel_task = None;
        let filter = self.filters();
        self.list
            .update(c, |s, c| s.reset(Section::Clipboard, filter, typing, c));
        c.notify();
    }
    fn open(&self, page: Page, w: &mut Window, c: &mut Context<Self>) {
        let _ = self.owner.update(c, |s, c| s.present(page, w, c));
    }
    fn selection_ready(&self, c: &App) -> bool {
        let list = self.list.read(c);
        !self.busy && self.selection_revision == list.revision() && list.clipboard_pages().is_some()
    }
    fn cancel_stale(&mut self) {
        self.dialog = None;
        self.marked.clear();
        self.notice = data::CHANGED.into();
    }
    fn toggle(&mut self, key: &ClipboardKey, c: &mut Context<Self>) {
        if !self.selection_ready(c) {
            return;
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.sel_task = None;
        if self.notice == data::CHANGED {
            self.notice.clear();
        }
        if self.marked.remove(key).is_none()
            && let Some(stamp) = self
                .list
                .read(c)
                .clipboard_pages()
                .and_then(|pages| pages.stamp(key))
        {
            self.marked.insert(key.clone(), stamp);
        }
        c.notify();
    }
    fn select_loaded(&mut self, c: &mut Context<Self>) {
        if !self.selection_ready(c) {
            return;
        }
        let list = self.list.read(c);
        if self.marked.len() == list.len {
            self.clear_selection(c);
            return;
        }
        let Some(pages) = list.clipboard_pages().cloned() else {
            return;
        };
        let revision = self.selection_revision;
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        // Never run a second "first N" query: a newer copy can have taken the
        // place of the last displayed record between rendering and this click.
        self.sel_task = Some(c.spawn(async move |view, c| {
            let keys = c
                .background_executor()
                .spawn(async move {
                    pages
                        .entries()
                        .map(|(key, stamp)| (key.clone(), *stamp))
                        .collect::<Marked>()
                })
                .await;
            let _ = view.update(c, |s, c| {
                if s.epoch == epoch {
                    s.sel_task = None;
                    if s.selection_revision == revision
                        && s.selection_ready(c)
                        && s.dialog.is_none()
                    {
                        if s.notice == data::CHANGED {
                            s.notice.clear();
                        }
                        s.marked = keys;
                    }
                    c.notify();
                }
            });
        }));
    }
    fn modal(&mut self, dialog: Dialog, w: &mut Window, c: &mut Context<Self>) {
        if !self.selection_ready(c) || self.sel_task.is_some() || self.marked.is_empty() {
            return;
        }
        self.notice.clear();
        self.groups_scroll.set_offset(Default::default());
        self.dialog = Some(dialog);
        // The toolbar button disappears while the confirmation is open. Keep
        // keyboard routing on the focus handle shared by both views.
        w.focus(&self.focus);
        self.group_picks.clear();
        self.group_input.update(c, |s, c| s.set_value("", w, c));
        c.notify();
    }
    fn mutate(&mut self, c: &mut Context<Self>) {
        if !self.selection_ready(c)
            || self.sel_task.is_some()
            || self.dialog.is_none()
            || self.marked.is_empty()
        {
            return;
        }
        let groups = if matches!(self.dialog, Some(Dialog::Archive)) {
            let value = self.group_input.read(c).value().trim().to_owned();
            if value.is_empty() && self.group_picks.is_empty() {
                self.notice = "请选择归档分组".into();
                c.notify();
                return;
            }
            Some((self.group_picks.clone(), value))
        } else {
            None
        };
        let dir = self.store.dir.clone();
        let keys = self.marked.clone();
        self.busy = true;
        self.notice.clear();
        c.notify();
        c.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    let store = Store::open(&dir, false)?;
                    data::apply(
                        &store,
                        &keys,
                        groups
                            .as_ref()
                            .map_or(Action::Delete, |(existing, new_name)| Action::ArchiveTo {
                                existing,
                                new_name,
                            }),
                    )
                })
                .await;
            let _ = view.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(()) => {
                        s.dialog = None;
                        s.marked.clear();
                        s.reload(false, c);
                        let _ = s.owner.update(c, |o, c| o.reload(c));
                    }
                    Err(e) if e.is::<data::Changed>() => {
                        s.cancel_stale();
                        s.reload(false, c);
                        let _ = s.owner.update(c, |o, c| o.reload(c));
                    }
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }
    fn clear_selection(&mut self, c: &mut Context<Self>) {
        if !self.busy {
            self.marked.clear();
            self.epoch = self.epoch.wrapping_add(1);
            self.sel_task = None;
            c.notify();
        }
    }

    pub(super) fn can_open_categories(&self) -> bool {
        self.dialog.is_none() && !self.busy
    }

    pub(super) fn handle_escape(&mut self, c: &mut Context<Self>) -> bool {
        if self.dialog.is_some() {
            if !self.busy {
                self.dialog = None;
                self.notice.clear();
            }
        } else if self.source_open {
            self.source_open = false;
        } else if !self.marked.is_empty() || self.sel_task.is_some() {
            self.clear_selection(c);
            return true;
        } else {
            return false;
        }
        c.notify();
        true
    }
    pub(super) fn paging(&self, e: &KeyDownEvent) -> bool {
        match self.dialog {
            Some(Dialog::Delete) => false,
            Some(Dialog::Archive) => scroll_page(&self.groups_scroll, e),
            None if self.source_open => scroll_page(&self.sources_scroll, e),
            None => scroll_page(&self.scroll.0.borrow().base_handle, e),
        }
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, c: &mut Context<Self>) {
        let list = self.list.read(c);
        let n = list.len;
        let Some(pages) = list.clipboard_pages() else {
            return;
        };
        if self.dialog.is_some() || n == 0 || list.revision() != self.selection_revision {
            return;
        }
        let key = e.keystroke.key.as_str();
        if e.keystroke.modifiers.control && key == "a" {
            self.select_loaded(c);
            c.stop_propagation();
            return;
        }
        let active = self.active.as_ref().map(|(i, _)| *i);
        let current = active.unwrap_or(0);
        match key {
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                let Some(next) = widgets::list_target(&self.scroll, key, active, n) else {
                    return;
                };
                self.active = pages.key_at(next).cloned().map(|key| (next, key));
                self.scroll.scroll_to_item(next, ScrollStrategy::Center);
            }
            // A focused child button owns its own Enter and Space activation.
            "enter" | "space" | " " if self.focus.is_focused(w) => {
                if let Some(item) = self.list.read(c).get(current).cloned() {
                    self.open(Page::ClipRecord(item), w, c);
                }
            }
            _ => return,
        }
        c.stop_propagation();
        c.notify();
    }
}
