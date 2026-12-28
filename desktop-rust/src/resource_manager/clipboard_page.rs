mod data;
mod fields;
mod ordering;
mod records;
use super::*;
use crate::store::{clip_rules::CategoryRule, clipboard_edit::EditField};
use data::{Action, ClipboardKey};
use std::collections::{BTreeSet, VecDeque};
type ClipKeys = BTreeSet<ClipboardKey>;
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
    active: Option<usize>,
    search: String,
    category: String,
    rule_id: String,
    picked: BTreeSet<String>,
    sources: Vec<String>,
    source_input: Entity<InputState>,
    source_open: bool,
    source_query: String,
    groups: Vec<String>,
    rules: Vec<CategoryRule>,
    custom_rules: bool,
    copies_first: bool,
    allow_save_prompt: bool,
    marked: ClipKeys,
    epoch: u64,
    sel_task: Option<Task<()>>,
    prune: bool,
    busy: bool,
    dialog: Option<Dialog>,
    group_picks: BTreeSet<String>,
    group_input: Entity<InputState>,
    cache: VecDeque<(ClipboardKey, i64, String)>,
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
        let list = cx.new(|_| PagedList::new(store.dir.clone(), Section::Clipboard));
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
            if !l.read(c).loading && std::mem::take(&mut s.prune) && !s.marked.is_empty() {
                s.query_selection(true, c);
            }
            if s.active.is_some_and(|i| i >= l.read(c).len) {
                s.active = None;
            }
            c.notify();
        })
        .detach();
        let mut s = Self {
            language: "",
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
            search: String::new(),
            category: String::new(),
            rule_id: String::new(),
            picked: BTreeSet::new(),
            sources: vec![],
            source_input: sources_input,
            source_open: false,
            source_query: String::new(),
            groups: vec![],
            rules: vec![],
            custom_rules: false,
            copies_first: false,
            allow_save_prompt: true,
            marked: BTreeSet::new(),
            epoch: 0,
            sel_task: None,
            prune: false,
            busy: false,
            dialog: None,
            group_picks: BTreeSet::new(),
            group_input: groups_input,
            cache: VecDeque::new(),
            notice: String::new(),
        };
        s.reload(false, cx);
        s
    }
    fn filters(&self) -> Filters {
        Filters {
            text: self.search.clone(),
            category: self.category.clone(),
            sources: self.picked.iter().cloned().collect(),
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
            self.allow_save_prompt = !crate::clipboard_mode::enabled(&self.store);
            match self.store.clip_rules() {
                Ok(rules) => self.rules = rules,
                Err(e) => self.notice = e.to_string(),
            }
            self.custom_rules = self.store.setting(crate::store::clip_rules::KEY).is_some();
            match self.store.groups(Section::Clipboard) {
                Ok(groups) => self.groups = groups,
                Err(e) => self.notice = e.to_string(),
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
            self.cache.clear();
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.sel_task = None;
        self.prune = !self.marked.is_empty();
        let filter = self.filters();
        self.list
            .update(c, |s, c| s.reset(Section::Clipboard, filter, typing, c));
        c.notify();
    }
    fn open(&self, page: Page, w: &mut Window, c: &mut Context<Self>) {
        let _ = self.owner.update(c, |s, c| s.present(page, w, c));
    }
    fn toggle(&mut self, key: &ClipboardKey, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.sel_task = None;
        if !self.marked.insert(key.clone()) {
            self.marked.remove(key);
        }
        c.notify();
    }
    fn query_selection(&mut self, prune: bool, c: &mut Context<Self>) {
        if self.busy || self.list.read(c).loading {
            return;
        }
        let limit = self.list.read(c).len;
        if !prune && limit > 0 && self.marked.len() == limit {
            self.marked.clear();
            self.epoch += 1;
            self.sel_task = None;
            c.notify();
            return;
        }
        let selected = prune.then(|| self.marked.clone());
        let filter = self.filters();
        let dir = self.store.dir.clone();
        let epoch = self.epoch;
        self.sel_task = Some(c.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    data::loaded_keys(&Store::reader(&dir)?, &filter, limit, selected.as_ref())
                })
                .await;
            let _ = view.update(c, |s, c| {
                if s.epoch == epoch {
                    match result {
                        Ok(keys) => s.marked = keys,
                        Err(e) => s.notice = e.to_string(),
                    }
                    c.notify();
                }
            });
        }));
    }
    fn modal(&mut self, dialog: Dialog, w: &mut Window, c: &mut Context<Self>) {
        if self.busy || self.marked.is_empty() {
            return;
        }
        self.dialog = Some(dialog);
        self.group_picks.clear();
        self.group_input.update(c, |s, c| s.set_value("", w, c));
        c.notify();
    }
    fn mutate(&mut self, c: &mut Context<Self>) {
        if self.busy || self.dialog.is_none() {
            return;
        }
        let groups = if matches!(self.dialog, Some(Dialog::Archive)) {
            let mut picks = self.group_picks.clone();
            let value = self.group_input.read(c).value().trim().to_owned();
            if !value.is_empty() {
                picks.insert(value);
            }
            if picks.is_empty() {
                self.notice = "请选择归档分组".into();
                c.notify();
                return;
            }
            Some(picks.into_iter().collect::<Vec<_>>())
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
                            .map_or(Action::Delete, |g| Action::ArchiveTo(g)),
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

    pub(super) fn handle_escape(&mut self, c: &mut Context<Self>) -> bool {
        if self.dialog.is_some() {
            if !self.busy {
                self.dialog = None;
                self.notice.clear();
            }
        } else if self.source_open {
            self.source_open = false;
        } else if !self.marked.is_empty() {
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
        let n = self.list.read(c).len;
        if self.dialog.is_some() || n == 0 {
            return;
        }
        let key = e.keystroke.key.as_str();
        if e.keystroke.modifiers.control && key == "a" {
            self.query_selection(false, c);
            c.stop_propagation();
            return;
        }
        let current = self.active.unwrap_or(0);
        match key {
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                let Some(next) = widgets::list_target(&self.scroll, key, self.active, n) else {
                    return;
                };
                self.active = Some(next);
                self.scroll.scroll_to_item(next, ScrollStrategy::Center);
            }
            "enter" | "space" | " " => {
                if let Some(item) = self.list.read(c).get(current).cloned() {
                    self.open(Page::Detail(item), w, c);
                }
            }
            _ => return,
        }
        c.stop_propagation();
        c.notify();
    }
    fn row_data(&mut self, item: &Item) -> String {
        let key = ClipboardKey::from_item(item);
        if let Some((_, _, label)) = self
            .cache
            .iter()
            .find(|(k, u, _)| k == &key && *u == item.updated)
        {
            return label.clone();
        }
        let category = data::rule_for(&self.store.db, item, &self.rules, self.custom_rules)
            .unwrap_or_else(|_| "未分类".into());
        let category = fields::rule_label(&category).to_owned();
        self.cache.push_front((key, item.updated, category.clone()));
        self.cache.truncate(48);
        category
    }
}
