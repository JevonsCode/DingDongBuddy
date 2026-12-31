pub(crate) mod clipboard_row;
mod commands;
mod compose;
mod favorites;
mod filters;
mod header;
mod keyboard;
pub(crate) mod mascot;
mod navigation;
mod onboarding;
mod resources;
mod today;
mod tray_exposure;
mod upgrade;
use crate::{
    design::*,
    paged_list::PagedList,
    panel::{Page, Panel},
    platform,
    store::{Filters, Item, Section, Store},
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
    language: &'static str,
    pub store: Rc<Store>,
    pub tab: usize,
    pub focus: FocusHandle,
    pub theme: Appearance,
    search: Entity<InputState>,
    query: String,
    filter: String,
    clip_kind: String,
    filters_open: bool,
    content: Entity<PagedList>,
    pending_selection: Option<usize>,
    keyboard_selection: bool,
    actions: Option<Entity<commands::ActionPanel>>,
    scroll: UniformListScrollHandle,
    sources: Vec<String>,
    source: String,
    sort_copies: bool,
    rule_id: String,
    rule_options: Vec<(String, String)>,
    groups: Vec<String>,
    selected: Option<String>,
    control_down: bool,
    composer: Option<compose::Composer>,
    cancelled_draft: Option<compose::Composer>,
    shortcut_modifiers: u32,
    find_started: Option<Instant>,
    pages: HashMap<&'static str, (WindowHandle<Root>, WeakEntity<Panel>)>,
    motion_from: f32,
    motion_at: Instant,
    notice: String,
    copied: Option<(Section, String, i64)>,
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
        let mode = crate::clipboard_mode::Mode::new(crate::clipboard_mode::enabled(&store));
        let tab = if mode.get() { 2 } else { default_tab };
        let search = cx.new(|c| InputState::new(w, c).placeholder(search_prompt(tab)));
        // AppKit can update or cancel marked text without an InputEvent::Change.
        cx.observe(&search, |s, state, cx| {
            if sync_search_query(&mut s.query, state.read(cx).text()) {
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
        let monitoring = store.setting("monitoring").as_deref() == Some("true");
        let content = cx.new(|_| PagedList::new(store.dir.clone(), Section::Clipboard));
        cx.observe(&content, |s, list, c| {
            let data = list.read(c);
            if !data.loading {
                if let Some(ix) = s.pending_selection
                    && let Some(item) = data.get(ix)
                {
                    s.selected = Some(item.id.clone());
                    s.pending_selection = None;
                    s.scroll.scroll_to_item(ix, ScrollStrategy::Bottom);
                } else if s.selected.is_none()
                    || s.selected
                        .as_ref()
                        .is_some_and(|id| data.index_of(id).is_none())
                {
                    s.selected = data
                        .get(s.first_visible(c))
                        .or_else(|| data.get(0))
                        .map(|i| i.id.clone());
                }
                if let Some(e) = &data.error {
                    s.notice = e.clone();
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
            cx.new(|c| header::HeaderIssues::new(store.dir.clone(), !mode.get(), c));
        cx.observe(&header_issues, |_, _, c| c.notify()).detach();
        cx.observe(&release, |_, _, c| c.notify()).detach();
        let opacity = crate::design::saved_opacity(&store);
        let devices =
            cx.new(|c| crate::device_panel::DeviceModel::new(&store, shortcut_events.clone(), c));
        let mut previous = devices.read(cx).connected_count();
        cx.observe(&devices, move |_, model, c| {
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
                #[cfg(target_os = "macos")]
                {
                    crate::platform::forget_window();
                    crate::platform::shortcut_resigned(window);
                }
            }
        })
        .detach();
        let mut this = Self {
            welcome,
            store,
            language: "",
            tab,
            search,
            focus: cx.focus_handle(),
            theme: appearance,
            query: String::new(),
            filter: String::new(),
            clip_kind: String::new(),
            filters_open: false,
            content,
            pending_selection: None,
            keyboard_selection: false,
            actions: None,
            scroll: UniformListScrollHandle::default(),
            sources: Vec::new(),
            source: String::new(),
            sort_copies: false,
            rule_id: String::new(),
            rule_options: Vec::new(),
            groups: vec![],
            selected: None,
            control_down: false,
            composer: None,
            cancelled_draft: None,
            shortcut_modifiers: 0,
            find_started: None,
            pages: HashMap::new(),
            motion_from: tab as f32,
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
        this.reload(cx);
        this.refresh_first_use(cx);
        this
    }
    pub fn colors(&self, w: &Window) -> Palette {
        self.theme.colors(w)
    }
    fn section(&self) -> Section {
        if self.tab == 1 {
            Section::Library
        } else {
            Section::Clipboard
        }
    }
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.check_composition(cx);
        if self.filters_open || self.has_history_filter() {
            if self.tab == 2 {
                self.rule_options = self
                    .store
                    .clip_rules()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|rule| rule.enabled)
                    .map(|rule| (rule.id.clone(), rule.display_name().to_owned()))
                    .collect();
                if !self.rule_options.iter().any(|(id, _)| id == &self.rule_id) {
                    self.rule_id.clear();
                }
            }
            self.groups = self.store.groups(self.section()).unwrap_or_default();
            self.sources = if self.tab == 2 {
                self.store.history_sources(&self.filter).unwrap_or_default()
            } else {
                vec![]
            };
        }
        self.refresh_activity(cx);
        self.load_list(false, cx);
    }
    pub fn refresh_activity(&self, cx: &mut Context<Self>) {
        if self.tab == 0 {
            self.activity_view.update(cx, |s, c| s.refresh(c));
        }
    }
    pub(crate) fn captured_mascot(&self, cx: &mut Context<Self>) {
        self.mascot.update(cx, |m, c| m.captured(c));
    }
    pub fn open_tray(&mut self, toggle: bool, w: &mut Window, cx: &mut Context<Self>) {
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
        if let Some((_, panel)) = self.pages.get("reminders") {
            let panel = panel.clone();
            cx.defer(move |c| {
                let _ = panel.update(c, |s, c| s.refresh_reminders(c));
            });
        }
    }
    pub fn refresh_manager_receipts(&self, cx: &mut Context<Self>) {
        if !self.status.clipboard_mode.get() {
            self.header_issues.update(cx, |v, c| v.fresh_failures(c));
        }
        if let Some((_, panel)) = self.pages.get("manager") {
            let panel = panel.clone();
            cx.defer(move |c| {
                let _ = panel.update(c, |s, c| s.refresh_receipts(c));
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
        if self.tab > 0 {
            let sec = self.section();
            let filters = Filters {
                text: self.query.clone(),
                category: self.filter.clone(),
                clip_kind: self.clip_kind.clone(),
                source: self.source.clone(),
                rule_id: self.rule_id.clone(),
                copies_first: self.sort_copies,
                ..Default::default()
            };
            self.content
                .update(cx, |model, c| model.reset(sec, filters, typing, c));
        }
        cx.notify();
    }
    fn thumb(&self) -> f32 {
        let t = (self.motion_at.elapsed().as_secs_f32() / 0.18).min(1.);
        self.motion_from + (self.tab as f32 - self.motion_from) * (1. - (1. - t).powi(3))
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
        if self.tab == tab || (self.status.clipboard_mode.get() && tab != 2) {
            return;
        }
        if self.tab == 0 {
            self.activity_view.update(cx, |feed, c| feed.end_find(c));
        }
        self.motion_from = if platform::motion_enabled() {
            self.thumb()
        } else {
            tab as f32
        };
        self.motion_at = Instant::now();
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
        self.sort_copies = false;
        self.reset_selection();
        self.filter.clear();
        self.clip_kind.clear();
        self.query.clear();
        self.filters_open = false;
        self.rule_id.clear();
        self.search.update(cx, |q, c| {
            q.set_placeholder(search_prompt(tab), w, c);
            q.set_value("", w, c);
        });
        self.close_page("detail", cx);
        self.reload(cx);
        if tab == 0 {
            self.refresh_first_use(cx);
        }
    }
    pub(crate) fn handle_global_shortcut(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.capture_registered_shortcut(cx) {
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
        let matches = self
            .pages
            .get("detail")
            .and_then(|(_, panel)| panel.upgrade())
            .is_some_and(|panel| panel.read(cx).previews_item(item));
        matches && self.close_page("detail", cx)
    }

    pub fn close_page(&mut self, key: &str, cx: &mut App) -> bool {
        if let Some((h, _)) = self.pages.remove(key) {
            return h.update(cx, |_, w, _| w.remove_window()).is_ok();
        }
        false
    }
    pub(crate) fn apply_clipboard_mode(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let on = crate::clipboard_mode::enabled(&self.store);
        self.tray_ack.take();
        self.status.clipboard_mode.set(on);
        if on {
            self.welcome.scan = None;
            self.welcome.detected_update = None;
        } else {
            self.refresh_first_use(cx);
        }
        self.mascot.update(cx, |m, c| m.mode_changed(on, c));
        if on {
            self.inline_prompt = None;
            let restricted = self
                .pages
                .iter()
                .filter_map(|(&key, (_, view))| {
                    view.upgrade()
                        .filter(|v| !v.read(cx).available_in_clipboard_mode())
                        .map(|_| key)
                })
                .collect::<Vec<_>>();
            for key in restricted {
                self.close_page(key, cx);
            }
            self.navigate(2, w, cx);
        } else {
            self.header_issues.update(cx, |s, c| s.load(c));
        }
        self.status
            .devices
            .update(cx, |v, c| v.clipboard_mode_changed(on, c));
        self.refresh_manager(cx);
        self.reload(cx);
        cx.refresh_windows();
    }
    pub fn present(&mut self, mut page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.clipboard_mode.get() && !page.available_in_clipboard_mode() {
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
            match self.store.body(section, &item.id) {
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
        if let Err(error) = self
            .store
            .set_setting("monitoring", if on { "true" } else { "false" })
        {
            self.notice = error.to_string();
            cx.notify();
            return Err(error);
        }
        self.status.monitoring.set(on);
        #[cfg(target_os = "macos")]
        if on && self.capture_task.is_none() {
            self.observe_pasteboard(cx);
        }
        if !on {
            self.capture_task.take();
        }
        cx.refresh_windows();
        cx.notify();
        Ok(())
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
                if windows_clipboard::sequence() != stamp {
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
                                if share {
                                    store.capture_if(&payload, &source, |_| Ok(true))
                                } else {
                                    store.capture_payload(&payload, &source).map(|_| None)
                                }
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
            self.selected = Some(item.id.clone());
            self.keyboard_selection = true;
            self.compose_notice(crate::locale::ui("已复制").into(), cx);
            self.copied = Some((item.section, item.id.clone(), item.updated));
        } else {
            self.close_item_detail(item, cx);
            self.paste_back(w, cx);
        }
    }
    fn just_copied(&self, item: &Item) -> bool {
        self.copied.as_ref().is_some_and(|(section, id, updated)| {
            *section == item.section && id == &item.id && *updated == item.updated
        }) && self.notice == crate::locale::ui("已复制")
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
        self.filter = f;
        self.reset_selection();
        self.reload(cx)
    }
    fn toggle_filter(&mut self, cx: &mut Context<Self>) {
        if self.tab == 2 {
            self.filters_open = !self.filters_open;
            if self.filters_open {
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
        device: bool,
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
            _ if device => (p.accent, p.selection),
            _ => (p.sub, p.field),
        };
        row()
            .size(px(clipboard_row::ICON_SIZE))
            .flex_shrink_0()
            .justify_center()
            .bg(rgb(fill))
            .rounded(px(8.))
            .child(icon(
                if device && item.kind != "sensitive" {
                    "phone"
                } else {
                    kind_icon(&item.kind)
                },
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
        let selected = self.composer.as_ref().map_or_else(
            || self.selected.as_ref() == Some(&item.id),
            |draft| draft.position(&item).is_some(),
        );
        let focused =
            picking && compose::eligible(&item) && self.selected.as_ref() == Some(&item.id);
        let preview = item.clone();
        let menu = item.clone();
        let owner = cx.weak_entity();
        let clock = (!picking).then(|| item.clock());
        let mut reserved = if picking { 136. } else { 162. };
        if shortcut.is_some() {
            reserved += 14.;
        }
        // The pin shares the title row only. Keep the second line aligned
        // with unpinned excerpts, including while choosing items to join.
        let summary_width = (available - px(reserved)).max(px(1.));
        let title_width = summary_width - px(if item.pinned { 20. } else { 0. });
        let search = Matches::new(&self.query).for_width(title_width);
        let copy = item.clone();
        let page = self.content.read(cx);
        let details = page.card_details(index, &item.id);
        let device = item.source.starts_with("来自 ") || details.is_some_and(|v| v.device_origin);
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
            .id(SharedString::from(format!("clip-{}", item.id)))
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
                s.keyboard_selection = false;
                s.pending_selection = None;
                s.selected = Some(preview.id.clone());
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
                    .id(SharedString::from(format!("clip-leading-{}", item.id)))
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
                        row()
                            .w_full()
                            .gap(px(6.))
                            .when(item.pinned, |v| v.child(icon("pin", p.marker(), 13.)))
                            .child(
                                search
                                    .line(title, 13., p.ink, p)
                                    .min_w_0()
                                    .flex_1()
                                    .when(code && wrap, |v| v.font_family("Consolas"))
                                    .line_clamp(if wrap { 2 } else { 1 })
                                    .text_ellipsis(),
                            ),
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
                            let count = if item.copies > 99 {
                                "99+".to_owned()
                            } else {
                                format!("×{}", item.copies)
                            };
                            v.child(label(count, 11., p.dim))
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
                        .w(px(44.))
                        .h(px(29.))
                        .justify_center()
                        .rounded(px(8.))
                        .bg(rgb(p.accent))
                        .child(label(format!("Ctrl {n}"), 11., p.on_accent)),
                )
            })
            .when(has_copy, |v| {
                // Keep the full 30 px hit target and keyboard focus ring. Use
                // a quieter glyph so a whole column of actions does not read as content.
                v.child(
                    copy_control(
                        SharedString::from(format!("clip-copy-{}", item.id)),
                        p,
                        selected,
                        copied,
                    )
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
            .context_menu(move |popup, _, c| commands::menu_for(popup, &menu, &owner, c))
            .into_any_element()
    }
    fn list(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        if self.content.read(cx).len == 0 {
            return self.empty_list(p, cx);
        }
        let len = self.content.read(cx).len;
        // GPUI measures one item during both layout and prepaint. Measuring
        // index 0 here reloaded an evicted first page on every deep scroll.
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
                    let shortcuts = if s.control_down {
                        s.shortcut_rows()
                    } else {
                        0..0
                    };
                    let h = s.list_stride();
                    r.map(|i| {
                        let mut frame = div().w_full().h(px(h)).px(px(10.));
                        if let Some(item) = s.content.read(c).get_shared(i) {
                            frame = frame.child(if s.tab == 1 {
                                s.resource_card(i, (*item).clone(), w, p, c)
                            } else {
                                let number = (s.control_down && shortcuts.contains(&i))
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
            !self.status.clipboard_mode.get() && self.current_composer().is_none(),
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
        if self.status.clipboard_mode.get() && self.tab != 2 {
            self.navigate(2, w, cx);
        }
        let opacity = self.status.opacity.get();
        if self.applied_opacity != Some(opacity) {
            if let Err(error) = platform::set_opacity(w, opacity) {
                self.notice = error.to_string();
            }
            self.applied_opacity = Some(opacity);
        }
        let p = self.colors(w);
        column()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keyboard))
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
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, c| {
                let m = e.modifiers;
                s.control_down = m.control && !m.platform && !m.shift && !m.alt;
                s.shortcut_modifiers = u32::from(m.alt)
                    | (u32::from(m.control) << 1)
                    | (u32::from(m.shift) << 2)
                    | (u32::from(m.platform) << 3);
                if !s.control_down {
                    s.find_started = None;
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
                    _ => v.child(self.list_toolbar(p, w, cx)).child(self.list(p, cx)),
                };
                v.when_some(self.current_composer(), |v, draft| {
                    v.child(self.compose_bar(draft, p, cx))
                })
            })
            .when(self.tab == 0, |v| v.child(self.activity(p, w, cx)))
            .when(!self.status.clipboard_mode.get(), |v| {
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
            )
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
