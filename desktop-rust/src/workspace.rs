pub(crate) mod clipboard_row;
mod commands;
mod compose;
pub(crate) mod computer_filter;
mod favorites;
mod filters;
mod header;
mod history_keys;
use history_keys::HistoryKeys;
mod keyboard;
mod library_filters;
pub(crate) mod mascot;
mod navigation;
mod onboarding;
mod resources;
mod today;
mod tray_exposure;
mod upgrade;
use crate::{
    clipboard_mode::Modules,
    design::*,
    paged_list::{PagedList, RowKey},
    panel::{Page, Panel},
    platform,
    store::{Filters, Item, Section, Store, clip_groups::GroupView},
};
use gpui::{prelude::*, *};
use gpui_component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_component::{
    Root,
    input::{InputEvent, InputState, Rope},
};
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::Instant};

// GPUI can render a new window inline while the workspace entity is still updating.
pub(crate) struct WorkspaceStatus {
    pub(crate) upgrade: upgrade::Upgrade,
    pub clipboard_mode: crate::clipboard_mode::Mode,
    pub events: async_channel::Sender<platform::Event>,
    pub selection: Entity<crate::selection_plugin::SelectionPlugin>,
    pub screenshot: std::cell::RefCell<crate::screenshot_plugin::ScreenshotPlugin>,
    pub shortcuts: std::cell::RefCell<crate::shortcuts::Shortcuts>,
    pub monitoring: platform::Monitoring,
    pub default_tab: Cell<usize>,
    pub opacity: Cell<u8>,
    pub api_port: Cell<Option<u16>>,
    pub loaded_port_preference: u16,
    pub release: Entity<crate::release_panel::ReleasePanel>,
    pub devices: Entity<crate::device_panel::DeviceModel>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Copy,
    Paste,
    PastePlain,
}

pub struct Workspace {
    applied_modules: Modules,
    language: &'static str,
    pub store: Rc<Store>,
    pub tab: usize,
    pub focus: FocusHandle,
    pub theme: Appearance,
    search: Entity<InputState>,
    query: String,
    clipboard_search: String,
    filter: String,
    clip_kind: String,
    computer: computer_filter::ComputerFilter,
    filters_open: bool,
    content: Entity<PagedList>,
    pending_selection: Option<(usize, ScrollStrategy)>,
    keyboard_selection: bool,
    actions: Option<Entity<commands::ActionPanel>>,
    scroll: UniformListScrollHandle,
    back_to_top: BackToTop,
    sources: Vec<String>,
    source: String,
    sort_copies: bool,
    rule_id: String,
    rule_options: Vec<(String, String)>,
    groups: Vec<String>,
    selected: Option<RowKey>,
    history_keys: HistoryKeys,
    group_strip: history_keys::GroupStrip,
    composer: Option<compose::Composer>,
    cancelled_draft: Option<compose::Composer>,
    shortcut_modifiers: u32,
    find_hold: Option<(HistoryKeys, Task<()>)>,
    pages: HashMap<&'static str, (WindowHandle<Root>, WeakEntity<Panel>)>,
    motion_from: f32,
    motion_at: Instant,
    notice: String,
    copied: Option<(RowKey, i64)>,
    notice_expiry: Option<Task<()>>,
    inline_prompt: Option<Entity<crate::template_form::TemplateForm>>,
    activity_view: Entity<crate::activity_feed::ActivityFeed>,
    tray_ack: Option<Task<()>>,
    pending_cards: std::cell::RefCell<std::collections::BTreeSet<i64>>,
    header_drag: HeaderDrag,
    header_issues: Entity<header::HeaderIssues>,
    mascot: Entity<mascot::Mascot>,
    welcome: onboarding::Welcome,
    pub(crate) status: Rc<WorkspaceStatus>,
    capture_task: Option<Task<()>>,
    pending_paste: Option<Task<()>>,
    applied_opacity: Option<u8>,
}
impl Workspace {
    pub fn new(
        store: Rc<Store>,
        source: Option<crate::legacy::upgrade::Source>,
        shortcut_events: async_channel::Sender<crate::platform::Event>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let default_tab = store
            .setting("default_tab")
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n < 3)
            .unwrap_or(0);
        let modules = Modules::load(&store);
        let mode = crate::clipboard_mode::Mode::new(modules);
        let tab = modules.active(default_tab).unwrap_or(default_tab);
        let search = cx.new(|c| InputState::new(w, c).placeholder(search_prompt(tab)));
        // AppKit can update or cancel marked text without an InputEvent::Change.
        cx.observe(&search, |s, state, cx| {
            if sync_search_query(&mut s.query, state.read(cx).text()) {
                s.find_hold = None;
                // A wider query can still contain the previously selected
                // item at a different index. Start fresh, but keep the draft.
                s.reset_selection();
                s.load_list(true, cx);
            }
        })
        .detach();
        let theme = store.setting("theme").unwrap_or_else(|| "light".into());
        let loaded_port_preference =
            crate::api_port::preference(&store).unwrap_or(crate::api_port::DEFAULT);
        let monitoring = modules.monitoring(&store);
        let content = cx.new(|_| PagedList::new(store.dir.clone(), Section::Clipboard));
        cx.observe(&content, |s, list, c| {
            let data = list.read(c);
            if !data.loading
                && let Some(e) = &data.error
            {
                s.notice = e.clone();
            }
            if !data.loading
                && data.error.is_none()
                && s.tab == 1
                && let Some(name) = s.filter.strip_prefix(":group:")
                && !data.library.groups.iter().any(|(key, _)| key == name)
            {
                s.set_filter(String::new(), c);
                return;
            }
            if !data.loading && !s.back_to_top.is_returning() {
                if let Some((ix, direction)) = s.pending_selection
                    && !data.fetching_row(ix)
                {
                    // A shorter or empty final page must not block further keys.
                    s.pending_selection = None;
                    if let Some(item) = data.get(ix) {
                        s.selected = Some(RowKey::new(item));
                        s.scroll.scroll_to_item(ix, direction);
                    }
                }
                if s.selected_index(data).is_none() {
                    s.selected = data
                        .get(s.first_visible(c))
                        .or_else(|| data.get(0))
                        .map(RowKey::new);
                }
            }
            c.notify();
        })
        .detach();
        let appearance = Appearance::new(theme);
        cx.observe_window_appearance(w, |view, w, cx| {
            if view.theme.mode() == "system" {
                apply_appearance("system", Some(w), cx);
                cx.refresh_windows();
            }
        })
        .detach();
        let release = cx
            .new(|c| crate::release_panel::ReleasePanel::new(store.clone(), appearance.clone(), c));
        let owner = cx.weak_entity();
        let activity_view = cx.new(|_| {
            crate::activity_feed::ActivityFeed::new(store.dir.clone(), owner, appearance.clone())
        });
        cx.observe(&activity_view, |_, _, c| c.notify()).detach();
        let mascot =
            cx.new(|c| mascot::Mascot::new(store.dir.clone(), appearance.clone(), mode.get(), c));
        cx.observe(&mascot, |_, _, c| c.notify()).detach();
        let header_issues =
            cx.new(|c| header::HeaderIssues::new(store.dir.clone(), modules.library, c));
        cx.observe(&header_issues, |_, _, c| c.notify()).detach();
        cx.observe(&release, |_, _, c| c.notify()).detach();
        let opacity = crate::design::saved_opacity(&store);
        let devices =
            cx.new(|c| crate::device_panel::DeviceModel::new(&store, shortcut_events.clone(), c));
        let mut previous = devices.read(cx).connected_count();
        cx.observe(&devices, move |s, model, c| {
            if s.computer.sync(model.read(c)) && s.tab == 2 {
                s.reload(c);
            }
            let count = model.read(c).connected_count();
            if count != previous {
                previous = count;
                c.notify();
            }
        })
        .detach();
        cx.subscribe(
            &devices,
            |s, _, _: &crate::device_panel::ReceivedText, c| {
                s.captured_mascot(c);
                if s.tab == 2 {
                    s.reload(c);
                }
            },
        )
        .detach();
        cx.subscribe(
            &devices,
            |s, _, _: &crate::device_panel::PhoneActivityChanged, c| {
                s.sync_pending();
                s.refresh_activity(c);
                s.mascot.update(c, |m, c| m.refresh_agent(c));
            },
        )
        .detach();
        cx.subscribe(
            &devices,
            |s, _, _: &crate::device_panel::ReceivedBundle, c| s.refresh_manager(c),
        )
        .detach();
        let shortcuts = std::cell::RefCell::new(crate::shortcuts::Shortcuts::new(
            &store,
            shortcut_events.clone(),
        ));
        let screenshot = std::cell::RefCell::new(crate::screenshot_plugin::ScreenshotPlugin::new(
            &store,
            shortcut_events.clone(),
            &shortcuts.borrow().config,
        ));
        let selection = cx.new(|c| {
            crate::selection_plugin::SelectionPlugin::new(store.clone(), appearance.clone(), c)
        });
        let welcome = onboarding::Welcome::load(&store);
        let upgrade = upgrade::Upgrade::new(source, &store);
        cx.observe_window_activation(w, |s, window, c| {
            if window.is_window_active() {
                s.refresh_first_use(c);
            } else {
                s.history_keys = HistoryKeys::Other;
                s.shortcut_modifiers = 0;
                s.find_hold = None;
                c.notify();
                #[cfg(target_os = "macos")]
                {
                    crate::platform::forget_window();
                    crate::platform::shortcut_resigned(window);
                }
            }
        })
        .detach();
        let mut this = Self {
            applied_modules: modules,
            welcome,
            store,
            language: "",
            tab,
            search,
            focus: cx.focus_handle(),
            theme: appearance,
            query: String::new(),
            clipboard_search: String::new(),
            filter: String::new(),
            clip_kind: String::new(),
            computer: Default::default(),
            filters_open: false,
            content,
            pending_selection: None,
            keyboard_selection: false,
            actions: None,
            scroll: UniformListScrollHandle::default(),
            back_to_top: Default::default(),
            sources: Vec::new(),
            source: String::new(),
            sort_copies: false,
            rule_id: String::new(),
            rule_options: Vec::new(),
            groups: vec![],
            selected: None,
            history_keys: HistoryKeys::Other,
            group_strip: Default::default(),
            composer: None,
            cancelled_draft: None,
            shortcut_modifiers: 0,
            find_hold: None,
            pages: HashMap::new(),
            motion_from: modules.position(tab),
            motion_at: Instant::now(),
            notice: String::new(),
            copied: None,
            notice_expiry: None,
            inline_prompt: None,
            activity_view,
            tray_ack: None,
            pending_cards: Default::default(),
            header_drag: Default::default(),
            header_issues,
            mascot,
            status: Rc::new(WorkspaceStatus {
                upgrade,
                selection,
                screenshot,
                shortcuts,
                monitoring: platform::Monitoring::new(monitoring),
                default_tab: Cell::new(default_tab),
                clipboard_mode: mode,
                events: shortcut_events,
                opacity: Cell::new(opacity),
                api_port: Cell::new(None),
                loaded_port_preference,
                release,
                devices,
            }),
            capture_task: None,
            pending_paste: None,
            applied_opacity: None,
        };
        #[cfg(target_os = "macos")]
        if monitoring {
            this.observe_pasteboard(cx);
        }
        if tab == 2 {
            this.filter = GroupView::Popup.load(&this.store);
        }
        this.reload(cx);
        this.refresh_first_use(cx);
        this
    }
    pub fn colors(&self, w: &Window) -> Palette {
        self.theme.colors(w)
    }
    fn selected_index(&self, data: &PagedList) -> Option<usize> {
        data.index_of(self.selected.as_ref()?)
    }

    fn is_selected(&self, item: &Item) -> bool {
        self.selected.as_ref().is_some_and(|key| key.matches(item))
    }

    fn section(&self) -> Section {
        if self.tab == 1 {
            Section::Library
        } else {
            Section::Clipboard
        }
    }
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let modules = self.status.clipboard_mode.modules();
        if !modules.allows(self.tab) {
            cx.notify();
            return;
        }
        if modules.clipboard {
            self.check_composition(cx);
        }
        if self.tab == 1 {
            self.content.update(cx, |list, _| list.invalidate_library());
        } else if self.tab == 2 && (self.filters_open || self.has_history_filter()) {
            let groups = self.store.groups(Section::Clipboard);
            self.refresh_history_options(groups);
        }
        self.refresh_activity(cx);
        self.load_list(false, cx);
    }
    pub fn refresh_activity(&self, cx: &mut Context<Self>) {
        if self.tab == 0 && self.status.clipboard_mode.modules().notifications {
            self.activity_view.update(cx, |s, c| s.refresh(c));
        }
    }
    #[cfg(windows)]
    pub(crate) fn preview_tray_sleep(&self, c: &mut Context<Self>) {
        self.mascot.update(c, |m, c| m.preview_sleep(c));
    }
    pub(crate) fn captured_mascot(&self, cx: &mut Context<Self>) {
        self.mascot.update(cx, |m, c| m.captured(c));
    }
    pub(crate) fn refresh_on_show(&mut self, cx: &mut Context<Self>) {
        if self.tab == 1 || self.current_composer().is_some_and(|d| !d.is_empty()) {
            self.reload(cx);
        } else {
            self.refresh_activity(cx);
        }
    }
    pub fn open_tray(&mut self, toggle: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.clipboard_mode.modules().count() == 0 {
            self.present(Page::Settings, w, cx);
            return;
        }
        self.tray_ack.take();
        let ids = if self.status.clipboard_mode.get() {
            Vec::new()
        } else {
            self.store.tray_snapshot().unwrap_or_default()
        };
        // Activation can finish asynchronously. Observe interruptions from
        // before the show request, but start exposure at actual visibility.
        let epoch = if ids.is_empty() {
            None
        } else {
            platform::watch_panel(w)
        };
        let opening = if toggle {
            platform::toggle(w)
        } else {
            platform::show(w);
            w.focus(&self.focus);
            true
        };
        if opening {
            self.refresh_on_show(cx);
        }
        let Some(epoch) = epoch.filter(|_| opening) else {
            return;
        };
        let start = Instant::now();
        let mut exposure = tray_exposure::Exposure::new(epoch);
        self.tray_ack = Some(cx.spawn_in(w, async move |owner, window| {
            use tray_exposure::Step;
            while let Ok(Step::Wait(delay)) = owner.update_in(window, |s, w, _| {
                if s.status.clipboard_mode.get() {
                    return Step::Cancel;
                }
                let visible = platform::panel_visible(w);
                let step = exposure.sample(start.elapsed(), visible, platform::panel_epoch());
                if step == Step::Confirm && s.store.acknowledge_tray(&ids).is_ok() {
                    s.sync_pending();
                }
                step
            }) {
                window.background_executor().timer(delay).await;
            }
        }));
    }
    pub fn sync_pending(&self) {
        let (next, tray) = if self.status.clipboard_mode.get() {
            Default::default()
        } else if let Ok(active) = self.store.tray_state() {
            active
        } else {
            return;
        };
        let mut old = self.pending_cards.borrow_mut();
        for id in old.difference(&next) {
            platform::dismiss_activity(*id);
        }
        if let Some(id) = platform::pending_undo_id()
            && (self.status.clipboard_mode.get() || matches!(self.store.is_snoozed(id), Ok(false)))
        {
            platform::dismiss_activity(id);
        }
        platform::set_tray_state(tray);
        if *old != next {
            *old = next;
        }
    }
    pub fn postpone(&self, id: i64, undo: bool, cx: &mut Context<Self>) {
        if self.status.clipboard_mode.get() || !self.store.snooze(id, undo).unwrap_or(false) {
            return;
        }
        if !undo {
            self.pending_cards.borrow_mut().remove(&id);
            platform::snoozed_activity(id);
        } else {
            platform::dismiss_activity(id);
        }
        self.phone_activity(None, cx);
        self.refresh_activity(cx);
    }
    pub fn phone_activity(&self, id: Option<i64>, cx: &mut Context<Self>) {
        self.sync_pending();
        self.mascot.update(cx, |m, c| m.refresh_agent(c));
        self.status.devices.read(cx).activity(id.map_or(
            crate::devices::Command::AgentState,
            crate::devices::Command::AgentEvent,
        ));
    }
    pub(crate) fn development_completed(&self, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        if let Some((_, panel)) = self.pages.get("development") {
            let _ = panel.update(cx, |s, c| s.finish_development(result, c));
        }
    }
    pub fn reminders_changed(&self, cx: &mut Context<Self>) {
        self.refresh_activity(cx);
        for slot in ["settings", "reminders"] {
            if let Some((_, panel)) = self.pages.get(slot) {
                let panel = panel.clone();
                cx.defer(move |c| {
                    let _ = panel.update(c, |s, c| s.refresh_reminders(c));
                });
            }
        }
    }
    pub fn refresh_manager_receipts(&self, cx: &mut Context<Self>) {
        if self.status.clipboard_mode.modules().library {
            self.header_issues.update(cx, |v, c| v.fresh_failures(c));
        }
        if let Some((_, panel)) = self.pages.get("manager") {
            let panel = panel.clone();
            cx.defer(move |c| {
                let _ = panel.update(c, |s, c| s.refresh_receipts(c));
            });
        }
    }
    pub(crate) fn groups_changed(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
        self.refresh_manager(cx);
        self.refresh_group_editor(cx);
    }

    fn refresh_group_editor(&self, cx: &mut Context<Self>) {
        if let Some((_, panel)) = self.pages.get("clip-organization") {
            let panel = panel.clone();
            cx.defer(move |c| {
                let _ = panel.update(c, |s, c| s.refresh_group_editor(c));
            });
        }
    }

    pub fn refresh_manager(&self, cx: &mut Context<Self>) {
        if let Some((_, panel)) = self.pages.get("manager") {
            let panel = panel.clone();
            cx.defer(move |c| {
                let _ = panel.update(c, |s, c| s.refresh_manager(c));
            });
        }
    }
    fn load_list(&mut self, typing: bool, cx: &mut Context<Self>) {
        if self.tab > 0 && self.status.clipboard_mode.modules().allows(self.tab) {
            let sec = self.section();
            let filters = Filters {
                text: self.query.clone(),
                category: if sec == Section::Library && self.filter.is_empty() {
                    ":configurable".into()
                } else {
                    self.filter.clone()
                },
                clip_kind: self.clip_kind.clone(),
                computer: self.computer.selected.clone(),
                source: self.source.clone(),
                rule_id: self.rule_id.clone(),
                copies_first: self.sort_copies,
                ..Default::default()
            };
            // A pending keyboard jump is an offset within the old query only.
            let changed = self.content.update(cx, |model, c| {
                let before = model.revision();
                model.reset(sec, filters, typing, c);
                before != model.revision()
            });
            if changed {
                self.pending_selection = None;
            }
        }
        cx.notify();
    }
    fn thumb(&self) -> f32 {
        let t = (self.motion_at.elapsed().as_secs_f32() / 0.18).min(1.);
        self.motion_from
            + (self.status.clipboard_mode.modules().position(self.tab) - self.motion_from)
                * (1. - (1. - t).powi(3))
    }
    // A tab switch suspends a draft. Its content is never serialized or
    // accessible to the shortcut handlers on the other two pages.
    fn current_prompt(&self) -> Option<&Entity<crate::template_form::TemplateForm>> {
        self.inline_prompt.as_ref().filter(|_| self.tab == 1)
    }

    fn current_composer(&self) -> Option<&compose::Composer> {
        self.composer.as_ref().filter(|_| self.tab == 2)
    }

    pub(crate) fn show_requests(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.clipboard_mode.get() {
            return;
        }
        self.navigate(0, w, cx);
        self.activity_view.update(cx, |s, c| {
            s.filter(crate::store::ActivityScope::Requests, c)
        });
        w.focus(&self.focus);
        cx.notify();
    }
    pub fn navigate(&mut self, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab || !self.status.clipboard_mode.modules().allows(tab) {
            return;
        }
        if self.tab == 0 {
            self.activity_view.update(cx, |feed, c| feed.end_find(c));
        }
        self.motion_from = if platform::motion_enabled() {
            self.thumb()
        } else {
            self.status.clipboard_mode.modules().position(tab)
        };
        self.motion_at = Instant::now();
        if self.tab == 2 && self.status.clipboard_mode.modules().clipboard {
            self.clipboard_search = std::mem::take(&mut self.query);
        }
        self.find_hold = None;
        self.tab = tab;
        self.pending_paste.take();
        self.actions = None;
        w.focus(&self.focus);
        self.composer.take_if(|draft| draft.is_empty());
        self.forget_cancelled_draft();
        if let Some(form) = self.current_prompt() {
            form.update(cx, |s, c| s.resume(w, c));
        }
        self.source.clear();
        self.computer.selected.clear();
        self.sort_copies = false;
        self.reset_selection();
        self.filter = if tab == 2 {
            GroupView::Popup.load(&self.store)
        } else {
            String::new()
        };
        self.clip_kind.clear();
        self.query = if tab == 2 {
            std::mem::take(&mut self.clipboard_search)
        } else {
            String::new()
        };
        self.filters_open = false;
        self.rule_id.clear();
        self.search.update(cx, |q, c| {
            q.set_placeholder(search_prompt(tab), w, c);
            q.set_value(self.query.clone(), w, c);
        });
        self.close_page("detail", cx);
        self.reload(cx);
        if tab == 0 {
            self.refresh_first_use(cx);
        }
    }
    pub(crate) fn handle_global_shortcut(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.status.clipboard_mode.modules().clipboard || self.capture_registered_shortcut(cx) {
            return;
        }

        #[cfg(target_os = "macos")]
        if !platform::toggle_shortcut(w) {
            return;
        }
        if self.tab != 2 {
            self.navigate(2, w, cx);
        } else {
            self.reload(cx);
        }

        #[cfg(not(target_os = "macos"))]
        platform::toggle(w);
    }
    pub(crate) fn capture_registered_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((handle, panel)) = self.pages.get("settings") else {
            return false;
        };
        handle
            .update(cx, |_, w, c| {
                w.is_window_active()
                    && panel
                        .update(c, |p, c| p.captured_global(c))
                        .unwrap_or(false)
            })
            .unwrap_or(false)
    }
    pub(crate) fn close_item_detail(&mut self, item: &Item, cx: &mut App) -> bool {
        let mut closed = false;
        for key in ["detail", "clip-record"] {
            if self
                .pages
                .get(key)
                .and_then(|(_, panel)| panel.upgrade())
                .is_some_and(|panel| panel.read(cx).previews_item(item))
            {
                closed |= self.close_page(key, cx);
            }
        }
        closed
    }

    pub fn close_page(&mut self, key: &str, cx: &mut App) -> bool {
        if key == "detail" {
            self.close_page("qr", cx);
        }
        if let Some((h, _)) = self.pages.remove(key) {
            return h.update(cx, |_, w, _| w.remove_window()).is_ok();
        }
        false
    }
    pub(crate) fn can_change_modules(&self, next: Modules, cx: &App) -> bool {
        self.pages.iter().all(|(&key, (_, view))| {
            key == "settings"
                || view
                    .upgrade()
                    .is_none_or(|v| !v.read(cx).would_suspend_draft(next, cx))
        })
    }

    pub(crate) fn apply_clipboard_mode(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let modules = Modules::load(&self.store);
        let previous = self.applied_modules;
        self.applied_modules = modules;
        self.status.clipboard_mode.set_modules(modules);
        self.tray_ack.take();
        self.actions = None;
        self.pending_paste.take();
        self.notice.clear();
        if !modules.clipboard {
            self.clipboard_search.clear();
            if self.tab == 2 {
                self.query.clear();
                self.search.update(cx, |q, c| q.set_value("", w, c));
            }
        }
        if previous.clipboard != modules.clipboard {
            self.status.shortcuts.borrow_mut().clipboard_changed(
                &self.store,
                self.status.events.clone(),
                modules.clipboard,
            );
        }
        if previous.plugins() != modules.plugins() {
            self.status
                .selection
                .update(cx, |v, c| v.modules_changed(modules.plugins(), c));
            self.status
                .screenshot
                .borrow_mut()
                .modules_changed(modules.plugins(), &self.status.shortcuts.borrow().config);
        }
        self.monitoring_changed(modules.monitoring(&self.store), cx);
        if !modules.notifications {
            self.welcome.scan = None;
            self.welcome.detected_update = None;
        } else if !previous.notifications {
            self.refresh_first_use(cx);
        }
        if previous.notifications != modules.notifications {
            self.mascot
                .update(cx, |m, c| m.mode_changed(!modules.notifications, c));
        }
        let restricted = self
            .pages
            .iter()
            .filter_map(|(&key, (_, view))| {
                view.upgrade()
                    .filter(|v| {
                        key != "manager"
                            && !v.read(cx).available(modules)
                            && !v.read(cx).would_suspend_draft(modules, cx)
                    })
                    .map(|_| key)
            })
            .collect::<Vec<_>>();
        for key in restricted {
            self.close_page(key, cx);
        }
        if let Some(tab) = modules.active(self.tab) {
            self.navigate(tab, w, cx);
            self.motion_from = modules.position(tab);
        } else {
            platform::hide(w);
        }
        if modules.library && !previous.library {
            self.header_issues.update(cx, |s, c| s.load(c));
        }
        self.status
            .devices
            .update(cx, |v, c| v.clipboard_mode_changed(modules, c));
        self.refresh_manager(cx);
        self.reload(cx);
        cx.refresh_windows();
    }
    pub fn present(&mut self, mut page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if !page.available(self.status.clipboard_mode.modules()) {
            return;
        }
        if matches!(page, Page::AgentApi)
            && let Err(error) = self.welcome.mark_seen(&self.store)
        {
            self.notice = error.to_string();
            cx.notify();
            return;
        }
        if page.requires_hidden_body() {
            self.notice = crate::locale::ui("敏感内容已隐藏").into();
            cx.notify();
            return;
        }
        let data = match &mut page {
            Page::Detail(i) if matches!(i.kind.as_str(), "mcp" | "sensitive") => {
                i.body.clear();
                None
            }
            Page::Detail(i)
            | Page::SavePrompt(i)
            | Page::ClipboardEdit(i, crate::store::clipboard_edit::EditField::Text) => {
                Some((i.section, i))
            }
            Page::Edit(i) => Some((Section::Library, i)),
            _ => None,
        };
        if let Some((section, item)) = data {
            let result = if section == Section::Library {
                self.store.body(section, &item.id)
            } else {
                self.store.card_body(item)
            };
            match result {
                Ok(body) => item.body = body,
                Err(e) => {
                    self.notice = e.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        if let Page::Group(i) = &mut page {
            match self.store.editable_groups(i) {
                Ok(groups) => i.groups = groups,
                Err(e) => {
                    self.notice = e.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        self.pages.retain(|_, (_, v)| v.upgrade().is_some());
        let key = page.slot();
        let detail = key == "detail";
        if detail {
            self.close_page("qr", cx);
        }
        if let Some((handle, view)) = self.pages.get(key)
            && let Some(panel) = view.upgrade()
            && handle
                .update(cx, |_, win, c| {
                    panel.update(c, |p, cc| p.request_replace(page.clone(), win, cc));
                    if !detail {
                        win.activate_window();
                    }
                })
                .is_ok()
        {
            return;
        }
        let title = crate::locale::ui(page.caption());
        let placement = page.window_placement(w, cx);
        let owner = cx.weak_entity();
        let db = self.store.clone();
        let appearance = self.theme.clone();
        let status = self.status.clone();
        let mut weak = None;
        let result = cx.open_window(
            WindowOptions {
                titlebar: Some(if page.immersive_preview() {
                    popup_titlebar(title)
                } else {
                    TitlebarOptions {
                        title: Some(title.into()),
                        ..Default::default()
                    }
                }),
                focus: !detail,
                ..placement
            },
            |win, c| {
                let guards_close = page.guards_close();
                #[cfg(windows)]
                if !guards_close {
                    win.on_window_should_close(c, |window, _| {
                        // Let GPUI release the registered OLE drop target before it destroys the HWND.
                        window.remove_window();
                        false
                    });
                }
                let view = c.new(|cc| Panel::new(page, owner, db, appearance, status, win, cc));
                if guards_close {
                    let panel = view.downgrade();
                    win.on_window_should_close(c, move |w, c| {
                        let _ = panel.update(c, |p, c| p.request_close(w, c));
                        false
                    });
                }
                weak = Some(view.downgrade());
                c.new(|cc| Root::new(view, win, cc))
            },
        );
        match result {
            Ok(handle) => {
                if let Some(weak) = weak {
                    if matches!(key, "detail" | "qr")
                        && let Some(view) = weak.upgrade()
                    {
                        // Native close, Escape and artwork clicks all release the view.
                        // Programmatic dismissal/replacement unlinks it first.
                        cx.observe_release(&view, move |s, _, c| {
                            if !s
                                .pages
                                .get(key)
                                .is_some_and(|(h, _)| h.window_id() == handle.window_id())
                            {
                                return;
                            }
                            s.pages.remove(key);
                            if key == "detail" {
                                s.close_page("qr", c);
                            } else if let Some((parent, _)) = s.pages.get("detail") {
                                let _ = parent.update(c, |_, w, _| w.activate_window());
                            }
                        })
                        .detach();
                    }
                    self.pages.insert(key, (handle, weak));
                }
            }
            Err(e) => {
                self.notice = e.to_string();
                cx.notify();
            }
        }
    }
    pub fn set_agent_endpoint(&mut self, value: Result<u16, String>, cx: &mut Context<Self>) {
        match value {
            Ok(port) => self.status.api_port.set(Some(port)),
            Err(reason) => self.notice = reason,
        };
        cx.notify();
    }
    pub(crate) fn set_monitoring(
        &mut self,
        on: bool,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.status.clipboard_mode.modules().clipboard,
            "剪贴板已关闭"
        );
        if let Err(error) = self
            .store
            .set_setting("monitoring", if on { "true" } else { "false" })
        {
            self.notice = error.to_string();
            cx.notify();
            return Err(error);
        }
        self.monitoring_changed(on, cx);
        cx.refresh_windows();
        cx.notify();
        Ok(())
    }
    fn monitoring_changed(&mut self, on: bool, _cx: &mut Context<Self>) {
        self.status.monitoring.set(on);
        #[cfg(target_os = "macos")]
        if on && self.capture_task.is_none() {
            self.observe_pasteboard(_cx);
        }
        if !on {
            self.capture_task.take();
        }
    }
    #[cfg(target_os = "macos")]
    fn observe_pasteboard(&mut self, cx: &mut Context<Self>) {
        let mut enabled = self.status.monitoring.session();
        let mut dir = self.store.dir.clone();
        let mut observer = crate::macos_clipboard::Observer::new();
        self.capture_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let timer = cx.background_executor().clone();
                let (next, path, monitoring, result) = cx
                    .background_executor()
                    .spawn(async move {
                        loop {
                            timer.timer(std::time::Duration::from_millis(160)).await;
                            if !enabled() {
                                break (observer, dir, enabled, Ok(None));
                            }
                            match observer.poll(&dir, &enabled) {
                                Ok(None) => continue,
                                result => break (observer, dir, enabled, result),
                            }
                        }
                    })
                    .await;
                if !monitoring() {
                    return;
                }
                if this
                    .update(cx, |s, c| {
                        match result {
                            Ok(Some(id)) => {
                                // DevicePanel and the relay both check live opt-in.
                                s.status.devices.read(c).captured(id);
                                s.captured_mascot(c);
                                s.reload(c);
                            }
                            Ok(_) => {}
                            Err(e) => {
                                s.notice = e.to_string();
                                c.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    return;
                }
                observer = next;
                dir = path;
                enabled = monitoring;
            }
        }));
    }

    #[cfg(windows)]
    pub fn capture(&mut self, cx: &mut Context<Self>) {
        use crate::windows_clipboard::{self, Read};
        let enabled = self.status.monitoring.session();
        let stamp = windows_clipboard::sequence();
        let share = self.status.devices.read(cx).shares_captures();
        let folder = self.store.dir.clone();
        self.capture_task = Some(cx.spawn(async move |this, c| {
            for delay in [0, 45, 125, 300, 550, 850, 1150] {
                if delay > 0 {
                    c.background_executor()
                        .timer(std::time::Duration::from_millis(delay))
                        .await;
                }
                if !enabled() || windows_clipboard::sequence() != stamp {
                    return;
                }
                let read = c
                    .background_executor()
                    .spawn(async move { windows_clipboard::read(stamp) })
                    .await;
                match read {
                    Ok(Read::Skip) => return,
                    Ok(Read::Ready(payload)) => {
                        let result = c
                            .background_executor()
                            .spawn(async move {
                                let store = Store::open(&folder, false)?;
                                let source =
                                    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "本机".into());
                                store
                                    .capture_if(&payload, &source, |_| Ok(enabled()))
                                    .map(|id| id.filter(|_| share))
                            })
                            .await;
                        let _ = this.update(c, |s, c| {
                            if result.is_ok() {
                                s.captured_mascot(c);
                            }
                            match result {
                                Ok(Some(id)) => s.status.devices.read(c).captured(id),
                                Ok(None) => {}
                                Err(e) => s.notice = e.to_string(),
                            }
                            s.reload(c);
                        });
                        return;
                    }
                    Ok(Read::Empty) | Err(_) => {}
                }
            }
        }));
    }
    #[cfg(not(windows))]
    pub fn capture(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|clip| clip.text()) {
            if let Err(e) = self
                .store
                .capture_payload(&crate::clipboard::Payload::text(text), "本机")
            {
                self.notice = e.to_string();
            } else {
                self.captured_mascot(cx);
            }
            self.reload(cx);
        }
    }
    pub(super) fn open_prompt_form(
        &mut self,
        item: &Item,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tab != 1 || item.section != Section::Library || item.kind != "prompt" {
            return false;
        }

        let state = match self.store.prompt_state(&item.id) {
            Ok(Some(state)) => state,
            Ok(None) => return false,
            Err(err) => {
                self.notice = err.to_string();
                cx.notify();
                return true;
            }
        };

        if state.template.automatic_body().is_some() {
            return false;
        }

        let owner = cx.weak_entity();
        let theme = self.theme.clone();
        let source = item.clone();
        let store = self.store.clone();
        let template = state.template;

        let form = cx.new(|cx| {
            crate::template_form::TemplateForm::new(
                source,
                store,
                template,
                theme,
                move |paste, win, app| {
                    let _ = owner.update(app, |s, cx| {
                        s.inline_prompt = None;
                        win.focus(&s.focus);
                        if paste {
                            s.paste_back(win, cx);
                        }
                        cx.notify();
                    });
                },
                w,
                cx,
            )
        });

        self.inline_prompt = Some(form);
        cx.notify();
        true
    }
    fn write_item(
        &mut self,
        item: &Item,
        w: &mut Window,
        action: Transfer,
        cx: &mut Context<Self>,
    ) {
        if self.open_prompt_form(item, w, cx) {
            self.pending_paste.take();
            self.copied = None;
            return;
        }
        self.transfer_card(item, w, action, cx);
    }
    fn transfer_card(
        &mut self,
        item: &Item,
        w: &mut Window,
        action: Transfer,
        cx: &mut Context<Self>,
    ) {
        self.pending_paste.take();
        self.copied = None;
        if let Err(e) =
            crate::clipboard::restore(&self.store, item, w, cx, action == Transfer::PastePlain)
        {
            self.notice = e.to_string();
            cx.notify();
            return;
        }
        if action == Transfer::Copy {
            let key = RowKey::new(item);
            self.selected = Some(key.clone());
            self.pending_selection = None;
            self.keyboard_selection = true;
            self.compose_notice(crate::locale::ui("已复制").into(), cx);
            self.copied = Some((key, item.updated));
        } else {
            self.close_item_detail(item, cx);
            self.paste_back(w, cx);
        }
    }
    fn just_copied(&self, item: &Item) -> bool {
        self.copied
            .as_ref()
            .is_some_and(|(key, updated)| key.matches(item) && *updated == item.updated)
            && self.notice == crate::locale::ui("已复制")
    }
    fn paste_back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let attempt = platform::PasteAttempt::new();
        if self.finish_paste(&attempt, w, cx) {
            return;
        }
        self.pending_paste = Some(cx.spawn_in(w, async move |owner, window| {
            loop {
                window
                    .background_executor()
                    .timer(std::time::Duration::from_millis(24))
                    .await;
                if owner
                    .update_in(window, |s, w, c| s.finish_paste(&attempt, w, c))
                    .unwrap_or(true)
                {
                    break;
                }
            }
        }));
    }
    fn finish_paste(
        &mut self,
        attempt: &platform::PasteAttempt,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use platform::PasteOutcome::*;
        let feedback = match attempt.poll(w) {
            Sent => return true,
            Waiting => return false,
            Manual => "已复制，请切回原窗口粘贴",
            Changed => "剪贴板已变化，已取消粘贴",
        };
        self.compose_notice(crate::locale::ui(feedback).to_owned(), cx);
        cx.notify();
        true
    }
    fn set_filter(&mut self, f: String, cx: &mut Context<Self>) {
        if self.tab == 2
            && let Err(error) = GroupView::Popup.remember(&self.store, &self.filter, &f)
        {
            self.notice = error.to_string();
        }
        if self.tab == 2 && self.filter != f {
            self.group_strip.sync(&self.groups, &f, true);
        }
        self.filter = f;
        self.reset_selection();
        if self.tab == 1 {
            self.load_list(false, cx);
        } else {
            self.reload(cx);
        }
    }
    fn toggle_filter(&mut self, cx: &mut Context<Self>) {
        if self.tab == 2 {
            self.filters_open = !self.filters_open;
            if self.filters_open {
                self.group_strip.sync(&self.groups, &self.filter, true);
                self.reload(cx)
            } else {
                cx.notify()
            }
        }
    }
    fn list_stride(&self) -> f32 {
        if self.tab == 1 {
            92.
        } else {
            clipboard_row::STRIDE
        }
    }
    fn first_visible(&self, cx: &App) -> usize {
        self.visible_rows()
            .start
            .min(self.content.read(cx).len.saturating_sub(1))
    }

    fn open_clip_content(&self, item: &Item, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Ok(body) = self.store.body(item.section, &item.id) else {
            return false;
        };
        match item.kind.as_str() {
            "url" => {
                let Ok(url) = url::Url::parse(body.trim()) else {
                    return false;
                };
                if !matches!(url.scheme(), "https" | "http") || !url.has_host() {
                    return false;
                }
                cx.open_url(url.as_str());
            }
            "file" | "path" | "image" => {
                let item = item.clone();
                cx.spawn_in(w, async move |view, window| {
                    let path = window
                        .background_executor()
                        .spawn(async move {
                            body.lines()
                                .map(str::trim)
                                .map(std::path::Path::new)
                                .find(|path| path.is_absolute() && path.exists())
                                .map(std::path::Path::to_path_buf)
                        })
                        .await;
                    let _ = view.update_in(window, |s, w, c| {
                        if let Some(path) = path {
                            c.open_with_system(&path);
                        } else if s.section() == item.section && s.tab != 0 {
                            s.present(Page::Detail(item), w, c);
                        }
                    });
                })
                .detach();
            }
            _ => return false,
        }
        true
    }
    fn artwork(
        item: &Item,
        device: Option<&'static str>,
        image: Option<Arc<RenderImage>>,
        p: Palette,
    ) -> AnyElement {
        if item.kind == "image"
            && let Some(image) = image
        {
            return clipboard_row::picture(image, p).into_any_element();
        }
        let (ink, fill) = match item.kind.as_str() {
            "sensitive" => (p.danger, p.danger_bg),
            "url" | "email" => (p.accent, p.selection),
            _ if device.is_some() => (p.accent, p.selection),
            _ => (p.sub, p.field),
        };
        row()
            .size(px(clipboard_row::ICON_SIZE))
            .flex_shrink_0()
            .justify_center()
            .bg(rgb(fill))
            .rounded(px(8.))
            .child(icon(
                device
                    .filter(|_| item.kind != "sensitive")
                    .unwrap_or_else(|| kind_icon(&item.kind)),
                ink,
                17.,
            ))
            .into_any_element()
    }
    fn clip_card(
        &mut self,
        index: usize,
        item: Arc<Item>,
        shortcut: Option<usize>,
        available: Pixels,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let picking = self.composer.is_some();
        let current = self.is_selected(&item);
        let selected = self
            .composer
            .as_ref()
            .map_or(current, |draft| draft.position(&item).is_some());
        let focused = picking && compose::eligible(&item) && current;
        let control_id = |part: &str| {
            SharedString::from(format!("clip-{part}-{}-{}", item.section.key(), item.id))
        };
        let preview = item.clone();
        let menu = item.clone();
        let owner = cx.weak_entity();
        let clock = (!picking).then(|| item.clock());
        let mut reserved = if picking { 136. } else { 162. };
        let plain = shortcut.is_some() && self.history_keys == HistoryKeys::Plain && !picking;
        let hint_width = if plain { 72. } else { 44. };
        if shortcut.is_some() {
            reserved += clipboard_row::SHORTCUT_GUTTER;
            reserved += if picking {
                hint_width + 8.
            } else {
                hint_width - 30.
            };
        }
        // The corner pin never consumes width in either line.
        let summary_width = (available - px(reserved)).max(px(1.));
        let search = Matches::new(&self.query).for_width(summary_width);
        let copy = item.clone();
        let page = self.content.read(cx);
        let details = page.clipboard_details(index, &item);
        let device = if details.is_some_and(|v| v.computer_origin) {
            Some("monitor")
        } else if item.source.starts_with("来自 ") || details.is_some_and(|v| v.device_origin) {
            Some("phone")
        } else {
            None
        };
        let picture = page.image_preview(&item);
        let (title, second_line) = if item.kind == "image" {
            clipboard_row::image_lines(&item, details.and_then(|v| v.png_bytes), &search, picture)
        } else {
            clipboard_row::lines(&item, None, page.context(index), &search)
        };
        let code = matches!(item.kind.as_str(), "code" | "command" | "json");
        let wrap = second_line.is_none() && (code || item.kind == "text");
        let leading = Self::artwork(&item, device, picture.and_then(|v| v.image.clone()), p);
        let copied = self.just_copied(&item);
        let has_copy = !picking && shortcut.is_none() && item.kind != "sensitive";
        let open_item = item.clone();
        let opens = matches!(item.kind.as_str(), "url" | "path" | "file" | "image");
        row()
            .id(control_id("row"))
            .w_full()
            .h(px(clipboard_row::HEIGHT))
            .gap(px(8.))
            .pl(px(8.))
            .pr(px(6.))
            .relative()
            .rounded(px(LIST_RADIUS))
            .when(selected, |v| v.bg(rgb(p.selection)))
            .when(focused, |v| v.border_1().border_color(rgb(p.accent)))
            .when(picking && !compose::eligible(&item), |v| v.opacity(0.58))
            .when(!picking || compose::eligible(&item), |v| {
                v.cursor_pointer()
                    .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.field))))
            })
            .on_click(cx.listener(move |s, event: &ClickEvent, w, c| {
                w.focus(&s.focus);
                s.back_to_top.cancel();
                s.keyboard_selection = false;
                s.pending_selection = None;
                s.selected = Some(RowKey::new(&preview));
                if s.composer.is_some() {
                    s.pick_clip(&preview, c);
                } else if event.click_count() >= 2 {
                    s.write_item(&preview, w, Transfer::Paste, c);
                } else {
                    s.present(Page::Detail((*preview).clone()), w, c);
                }
                c.notify();
            }))
            .child(
                div()
                    .id(control_id("leading"))
                    .flex_shrink_0()
                    .child(leading)
                    .when(opens && !picking, |v| {
                        v.cursor_pointer().on_click(cx.listener(move |s, _, w, c| {
                            if s.open_clip_content(&open_item, w, c) {
                                c.stop_propagation();
                            }
                        }))
                    }),
            )
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(1.))
                    .child(
                        search
                            .line(title, 13., p.ink, p)
                            .min_w_0()
                            .w_full()
                            .when(code && wrap, |v| v.font_family("Consolas"))
                            .line_clamp(if wrap { 2 } else { 1 })
                            .text_ellipsis(),
                    )
                    .when_some(second_line, |v, text| {
                        // Use the same budget as highlighted excerpts. A percentage width
                        // can collapse during the first pass of uniform-list measurement.
                        v.child(
                            search
                                .for_width(summary_width)
                                .line(text, 12., p.dim, p)
                                .when(code, |v| v.font_family("Consolas"))
                                .w(summary_width)
                                .min_w_0()
                                .line_clamp(1)
                                .text_ellipsis(),
                        )
                    }),
            )
            .when(clock.is_some() || item.copies > 1, |v| {
                v.child(
                    column()
                        .flex_shrink_0()
                        .items_end()
                        .gap(px(1.))
                        .when_some(clock, |v, time| {
                            v.child(label(time, 11., p.dim).whitespace_nowrap())
                        })
                        .when(item.copies > 1, |v| {
                            v.child(label(clipboard_row::copy_count(item.copies), 11., p.dim))
                        }),
                )
            })
            .when_some(self.composer.as_ref(), |v, draft| {
                v.child(draft.marker(&item, p))
            })
            .when_some(shortcut, |v, n| {
                v.child(
                    row()
                        .flex_shrink_0()
                        .w(px(hint_width))
                        .mr(px(clipboard_row::SHORTCUT_GUTTER))
                        .h(px(if plain { 36. } else { 29. }))
                        .flex_col()
                        .justify_center()
                        .rounded(px(8.))
                        .bg(rgb(p.accent))
                        .child(label(self.history_keys.row_label(n), 11., p.on_accent))
                        .when(plain, |v| {
                            v.child(label("纯文本", 11., p.on_accent).truncate())
                        }),
                )
            })
            .when(has_copy, |v| {
                // Keep the full 30 px hit target and keyboard focus ring. Use
                // a quieter glyph so a whole column of actions does not read as content.
                v.child(
                    copy_control(control_id("copy"), p, selected, copied)
                        .tooltip(move |w, c| {
                            gpui_component::tooltip::Tooltip::element(move |_, _| {
                                crate::locale::ui(if copied { "已复制" } else { "复制" })
                            })
                            .build(w, c)
                        })
                        .on_click(cx.listener(move |s, _, w, c| {
                            c.stop_propagation();
                            s.write_item(&copy, w, Transfer::Copy, c);
                        }))
                        .child(icon(
                            if copied { "check" } else { "copy" },
                            if copied {
                                p.success
                            } else if selected {
                                p.accent
                            } else {
                                p.dim
                            },
                            15.,
                        )),
                )
            })
            .when(item.pinned, |v| {
                v.child(clipboard_row::pin_indicator(index, p, shortcut.is_some()))
            })
            .context_menu(move |popup, _, c| commands::menu_for(popup, &menu, &owner, c))
            .into_any_element()
    }
    fn return_to_top(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.tab != 2 {
            return;
        }
        self.pending_selection = None;
        self.keyboard_selection = false;
        self.scroll.0.borrow_mut().deferred_scroll_to_item = None;
        self.back_to_top.start(&self.scroll);
        self.selected = self.content.read(c).get(0).map(RowKey::new);
        w.focus(&self.focus);
        c.notify();
    }
    fn list(&mut self, p: Palette, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.content.read(cx).len == 0 {
            return self.empty_list(p, cx);
        }
        let len = self.content.read(cx).len;
        // GPUI measures one item during both layout and prepaint. Measuring
        // index 0 here reloaded an evicted first page on every deep scroll.
        let show_top = if self.tab == 2 {
            let viewport = {
                let scroll = self.scroll.0.borrow();
                // Deferred keyboard navigation is applied during list prepaint.
                if scroll.deferred_scroll_to_item.is_some() {
                    w.request_animation_frame();
                }
                scroll.base_handle.bounds().size.height
            };
            let returning = self.back_to_top.is_returning();
            let show = self.back_to_top.show(&self.scroll, viewport, w);
            if returning && !self.back_to_top.is_returning() {
                // Deep scrolling can evict page zero. Resolve the selection only at
                // rest, never against a transient page in the middle of the flight.
                // If still loading, the content observer above completes the choice.
                self.selected = self
                    .content
                    .read(cx)
                    .get(self.first_visible(cx))
                    .map(RowKey::new);
            }
            show
        } else {
            false
        };
        let measure = self.first_visible(cx);
        scroll_region(
            &self.scroll,
            uniform_list(
                "items",
                len,
                cx.processor(move |s, r: std::ops::Range<usize>, w, c| {
                    let available = w.viewport_size().width;
                    let start = r.start;
                    let end = r.end;
                    s.content.update(c, |v, c| v.ensure_visible(start, end, c));
                    let shortcuts = if s.history_keys.rows() {
                        s.shortcut_rows()
                    } else {
                        0..0
                    };
                    let h = s.list_stride();
                    r.map(|i| {
                        let mut frame = div().w_full().h(px(h)).px(px(10.));
                        if let Some(item) = s.content.read(c).get_shared(i) {
                            frame = frame.child(if s.tab == 1 {
                                s.resource_card(i, item, w, p, c)
                            } else {
                                let number = (s.history_keys.rows() && shortcuts.contains(&i))
                                    .then(|| i - shortcuts.start + 1);
                                s.clip_card(i, item, number, available, p, c)
                            });
                        }
                        frame
                    })
                    .collect::<Vec<_>>()
                }),
            )
            .with_width_from_item(Some(measure))
            .track_scroll(self.scroll.clone())
            .bg(rgb(p.surface))
            .flex_1()
            .w_full()
            .min_h_0(),
        )
        // Let the last clipped line blend into the space above navigation.
        // This overlay has no hit target and leaves the scrollbar exposed.
        .when(
            self.status.clipboard_mode.modules().count() > 1 && self.current_composer().is_none(),
            |v| {
                v.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right(px(9.))
                        .h(px(18.))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(rgba(p.surface << 8), 0.),
                            linear_color_stop(rgb(p.surface), 0.80),
                        )),
                )
            },
        )
        .when(show_top, |v| {
            v.child(top_button(p, cx, Self::return_to_top))
        })
        .into_any_element()
    }
}

fn sync_search_query(query: &mut String, text: &Rope) -> bool {
    // Cursor and focus notifications need neither a copy nor a new query.
    if text == query.as_str() {
        return false;
    }
    *query = text.to_string();
    true
}

fn search_prompt(tab: usize) -> &'static str {
    crate::locale::ui(match (tab, crate::locale::language_code()) {
        (1, "zh") => "搜索资源",
        (2, "zh") => "搜索剪贴板",
        _ => "搜索",
    })
}

impl Render for Workspace {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let modules = self.status.clipboard_mode.modules();
        if modules.count() == 0 {
            let p = self.colors(w);
            return column()
                .size_full()
                .bg(rgb(p.surface))
                .items_center()
                .justify_center()
                .gap(px(18.))
                .child(mascot::portrait(p.dark))
                .child(button(
                    "restore-modules",
                    "设置",
                    true,
                    p,
                    cx.listener(|s, _, w, c| s.present(Page::Settings, w, c)),
                ))
                .into_any_element();
        }
        if self.status.upgrade.visible.get() {
            if !self.focus.contains_focused(w, cx) {
                w.focus(&self.focus);
            }
        } else {
            self.welcome
                .focus_when_shown(self.status.clipboard_mode.get(), &self.focus, w);
        }
        let language = crate::locale::language_code();
        if language != self.language {
            self.language = language;
            let placeholder = search_prompt(self.tab);
            self.search
                .update(cx, |input, c| input.set_placeholder(placeholder, w, c));
        }
        if let Some(tab) = modules.active(self.tab)
            && self.tab != tab
        {
            self.navigate(tab, w, cx);
        }
        let opacity = self.status.opacity.get();
        if self.applied_opacity != Some(opacity) {
            if let Err(error) = platform::set_opacity(w, opacity) {
                self.notice = error.to_string();
            }
            self.applied_opacity = Some(opacity);
        }
        let p = self.colors(w);
        let page = column()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keyboard))
            .when(cfg!(target_os = "macos"), |page| {
                page.capture_action(cx.listener(Self::focused_move_end))
            })
            .capture_action(
                cx.listener(|s, _: &gpui_component::input::Search, w, c| s.focused_find(w, c)),
            )
            .capture_action(cx.listener(|s, _: &gpui_component::input::MoveDown, w, c| {
                s.search_move(false, w, c)
            }))
            .capture_action(
                cx.listener(|s, _: &gpui_component::input::MoveUp, w, c| s.search_move(true, w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &gpui_component::input::MovePageUp, w, c| {
                    s.search_move_page(true, w, c)
                }),
            )
            .capture_action(
                cx.listener(|s, _: &gpui_component::input::MovePageDown, w, c| {
                    s.search_move_page(false, w, c)
                }),
            )
            .capture_key_up(cx.listener(|s, e: &KeyUpEvent, _, _| {
                if e.keystroke.key == "f" {
                    s.find_hold = None;
                }
            }))
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, c| {
                let m = e.modifiers;
                s.history_keys = HistoryKeys::current(m);
                if s.history_keys == HistoryKeys::Groups
                    && s.tab == 2
                    && !s.filters_open
                    && !s.status.upgrade.visible.get()
                    && !s.welcome.shown(s.status.clipboard_mode.get())
                    && s.actions.is_none()
                    && !s.current_composer().is_some_and(|d| d.reviewing())
                {
                    s.reveal_groups(c);
                }
                s.shortcut_modifiers = u32::from(m.alt)
                    | (u32::from(m.control) << 1)
                    | (u32::from(m.shift) << 2)
                    | (u32::from(m.platform) << 3);
                if s.find_hold
                    .as_ref()
                    .is_some_and(|(started, _)| *started != s.history_keys)
                {
                    s.find_hold = None;
                }
                c.notify();
            }))
            .font(panel_font(w.text_system()))
            .bg(rgb(p.surface))
            .text_color(rgb(p.ink))
            .child(self.header(p, w, cx))
            .when_some(self.current_prompt().cloned(), |v, form| {
                v.child(div().flex_1().min_h_0().child(form))
            })
            .when(self.tab > 0 && self.current_prompt().is_none(), |v| {
                let v = match self.current_composer() {
                    Some(draft) if draft.reviewing() => {
                        v.child(self.compose_preview(draft, p, w, cx))
                    }
                    _ => v
                        .child(self.list_toolbar(p, w, cx))
                        .child(self.list(p, w, cx)),
                };
                v.when_some(self.current_composer(), |v, draft| {
                    v.child(self.compose_bar(draft, p, cx))
                })
            })
            .when(self.tab == 0, |v| v.child(self.activity(p, w, cx)))
            .when(modules.count() > 1, |v| {
                v.child(self.workspace_tabs(p, w, cx))
            })
            .when(!self.notice.is_empty(), |v| {
                v.child(self.notice_banner(p, cx))
            })
            .when_some(self.actions.clone(), |v, menu| v.child(menu))
            .when(self.status.upgrade.visible.get(), |v| {
                v.child(self.upgrade_dialog(p, cx))
            })
            .when(
                !self.status.upgrade.visible.get()
                    && self.welcome.shown(self.status.clipboard_mode.get()),
                |v| v.child(self.welcome_dialog(p, cx)),
            );
        crate::clip_group_menu::with_dialog(page, w, cx)
    }
}

impl Workspace {
    pub fn show_return(&mut self, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.clipboard_mode.get() {
            return;
        }
        if !self.store.can_deliver(id) {
            return;
        }
        // Returning to the source isn't proof of an answer.
        if !self
            .store
            .active_attention()
            .is_ok_and(|ids| ids.contains(&id))
            && self.store.notification_seen(id).is_ok()
        {
            self.phone_activity(None, cx);
            self.refresh_activity(cx);
        }
        self.reopen_conversation(id, true, w, cx);
    }

    /// A lookup result is a single historical event, not an acknowledgement
    /// of the conversation. An inbox card was already read when expanded.
    pub(crate) fn reopen_conversation(
        &mut self,
        id: i64,
        launch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.status.clipboard_mode.get() {
            return;
        }
        let (Ok(detail), Ok(target)) = (
            self.store.activity_detail(id),
            self.store.activity_return(id),
        ) else {
            self.notice = "这条提醒已不存在，请查看动态".into();
            self.navigate(0, w, cx);
            w.activate_window();
            cx.notify();
            return;
        };
        let summary = crate::session_return::Source::new(&detail, &target);
        cx.spawn(async move |owner, c| {
            let choice = c
                .background_executor()
                .spawn(async move { crate::session_launch::local_options(&target) })
                .await;
            // Inspecting a source never dispatches a launch even if a missing
            // handler has become available since the card first appeared.
            if owner
                .read_with(c, |ws, _| ws.status.clipboard_mode.get())
                .unwrap_or(true)
            {
                return;
            }
            let mut note = String::new();
            if launch && let Some(dest) = choice.target.clone() {
                let result = c
                    .background_executor()
                    .spawn(async move { crate::session_launch::run(&dest) })
                    .await;
                match result {
                    Ok(()) => return,
                    Err(e) => note = e.to_string(),
                }
            }
            let _ = owner.update(c, |ws, c| {
                if !ws.status.clipboard_mode.get() {
                    ws.return_window(summary, choice, note, c);
                }
            });
        })
        .detach();
    }

    fn return_window(
        &mut self,
        summary: crate::session_return::Source,
        choice: crate::session_launch::Options,
        note: String,
        cx: &mut Context<Self>,
    ) {
        let appearance = self.theme.clone();
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(466.), px(388.)),
                cx,
            ))),
            window_min_size: Some(size(px(342.), px(306.))),
            titlebar: Some(popup_titlebar(crate::locale::ui("提醒来源"))),
            ..Default::default()
        };
        let result = cx.open_window(opts, move |w, c| {
            let view = c.new(|ctx| {
                let focus = ctx.focus_handle();
                w.focus(&focus);
                crate::session_return::SessionReturn::new(summary, choice, appearance, note, focus)
            });
            c.new(|cc| Root::new(view, w, cc))
        });

        if let Err(e) = result {
            self.notice = e.to_string();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod search_tests {
    use super::{Rope, Section, Store, sync_search_query};
    use gpui_component::RopeExt;

    #[test]
    fn visible_text_tracks_marked_edits_and_backspace() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path(), false)?;
        for text in ["north-12", "north-13", "north-20"] {
            db.capture(text, "text", "fixture")?;
        }
        let reader = Store::reader(dir.path())?;
        let mut query = String::new();
        let mut visible = Rope::from("north-");
        // A marked suffix may be updated or cancelled with only a notification.
        for (suffix, count) in [("1", 2), ("12", 1), ("1", 2), ("2", 1), ("", 3)] {
            visible.replace("north-".len()..visible.len(), suffix);
            assert!(sync_search_query(&mut query, &visible));
            assert_eq!(query, format!("north-{suffix}"));
            let rows = reader.list(Section::Clipboard, &query, "", 50)?;
            assert_eq!(rows.len(), count);
            assert!(rows.iter().all(|row| row.body.starts_with(&query)));
            assert!(!sync_search_query(&mut query, &visible));
        }
        Ok(())
    }

    #[test]
    fn cursor_notifications_leave_the_query_buffer_untouched() {
        let mut query = "中文🔍".repeat(1_024);
        let mut visible = Rope::from(query.as_str());
        let original = query.as_ptr();
        assert!(!sync_search_query(&mut query, &visible));
        assert_eq!(original, query.as_ptr());
        visible.replace(0.."中".len(), "英");
        assert!(sync_search_query(&mut query, &visible));
        assert!(query.starts_with("英文🔍"));
    }
}
