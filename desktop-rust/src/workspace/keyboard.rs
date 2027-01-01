use super::*;
use crate::shortcuts::model::{Chord, Config};
use gpui_component::WindowExt as _;

// Command is the native Mac action modifier. The old panel also accepted
// Control for search and filtering. Numbered rows and groups stay distinct.
pub(super) fn command_modifier(m: Modifiers) -> bool {
    command_modifier_for(m, cfg!(target_os = "macos"))
}

fn command_modifier_for(m: Modifiers, mac: bool) -> bool {
    if mac {
        !m.alt && m.control != m.platform
    } else {
        m.control && !m.platform && !m.alt
    }
}

pub(super) const fn key_hint(mac: &'static str, windows: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        windows
    }
}

fn workspace_key(config: &Config, modules: Modules, key: &str, m: Modifiers) -> Option<usize> {
    let chord = Chord::from_physical(key, m.control, m.platform, m.alt, m.shift).ok()?;
    config
        .workspaces
        .iter()
        .position(|configured| configured.matches(&chord))
        .filter(|i| modules.allows(*i))
}

// On Mac, Input binds MoveEnd to Control-E, Command-Right and End.
// Only redirect Control-E when it would switch to another enabled workspace.
fn move_end_target(config: &Config, modules: Modules, tab: usize, m: Modifiers) -> Option<usize> {
    if m != Modifiers::control() {
        return None;
    }
    workspace_key(config, modules, "e", m).filter(|i| *i != tab)
}

// Keep the Beta Option shortcut in the Mac list, never in a text field.
// The platform's normal group modifier also works while filtering results.
fn library_group_slot(keys: HistoryKeys, m: Modifiers, key: &str, editing: bool) -> Option<usize> {
    if keys != HistoryKeys::Groups && (editing || m != Modifiers::alt()) {
        return None;
    }
    match key.as_bytes() {
        [n @ b'1'..=b'9'] => Some(usize::from(*n - b'1')),
        _ => None,
    }
}

impl Workspace {
    pub(super) fn focused_move_end(
        &mut self,
        _: &gpui_component::input::MoveEnd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = move_end_target(
            &self.status.shortcuts.borrow().config,
            self.status.clipboard_mode.modules(),
            self.tab,
            w.modifiers(),
        ) else {
            return;
        };
        if self.actions.is_some()
            || self.current_prompt().is_some()
            || self.status.upgrade.visible.get()
            || self.welcome.shown(self.status.clipboard_mode.get())
            || w.has_active_dialog(cx)
        {
            return;
        }
        // The inbox has its own search input. Library and clipboard share one.
        let Some(input) = w.focused_input(cx) else {
            return;
        };
        if (self.tab != 0 && input != self.search)
            || !input.focus_handle(cx).is_focused(w)
            || input.update(cx, |q, c| q.marked_text_range(w, c).is_some())
        {
            return;
        }
        cx.stop_propagation();
        self.navigate(index, w, cx);
    }

    pub(super) fn keyboard(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.upgrade.visible.get() {
            if e.keystroke.key == "escape" {
                self.dismiss_upgrade(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.actions.is_some() {
            return;
        }
        let k = e.keystroke.key.as_str();
        if self.welcome.shown(self.status.clipboard_mode.get()) {
            if k == "escape" {
                self.finish_first_use(onboarding::FirstUseChoice::Skip, w, cx);
            }
            return;
        }
        let m = e.keystroke.modifiers;
        let workspace = workspace_key(
            &self.status.shortcuts.borrow().config,
            self.status.clipboard_mode.modules(),
            k,
            m,
        );
        if let Some(index) = workspace {
            cx.stop_propagation();
            self.navigate(index, w, cx);
            return;
        }
        if self.current_prompt().is_some() {
            if k == "escape" {
                self.inline_prompt = None;
                w.focus(&self.focus);
                cx.notify();
            }
            return;
        }
        let command = command_modifier(m);
        if command
            && m.shift
            && k == "i"
            && !self.status.clipboard_mode.get()
            && !self.composing_text(w, cx)
        {
            if !e.is_held {
                self.show_requests(w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if command
            && !m.shift
            && k == "k"
            && !(cfg!(target_os = "macos") && m.control && w.focused_input(cx).is_some())
            && !self.composing_text(w, cx)
        {
            if !e.is_held {
                self.toggle_actions(w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.tab == 0 {
            // Avoid invoking paste or filters on a list hidden behind Inbox.
            if k == "f" && command && !m.shift {
                self.activity_view.update(cx, |s, c| s.find(w, c));
                cx.stop_propagation();
            } else if self.activity_view.update(cx, |s, c| s.page_key(e, c)) {
                cx.stop_propagation();
            } else if k == "escape" && !self.activity_view.update(cx, |s, c| s.end_find(c)) {
                platform::hide(w);
            }
            return;
        }
        let searching = self.search.read(cx).focus_handle(cx).is_focused(w);
        if !searching && !self.focus.is_focused(w) && matches!(k, "space" | "enter" | "down" | "up")
        {
            // A focused button synthesizes its own click on key-up.
            return;
        }
        if searching && self.composing_text(w, cx) {
            return;
        }
        if k == "escape" && e.is_held {
            cx.stop_propagation();
            return;
        }
        if self.tab == 2 && self.compose_key(e, w, cx) {
            cx.stop_propagation();
            return;
        }
        let keys = HistoryKeys::current(m);
        if self.tab == 2 && self.group_key(e, searching, keys, cx) {
            cx.stop_propagation();
            return;
        }
        if command && !m.shift && k == "f" {
            if !e.is_held {
                self.start_find(keys, w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.tab == 2 && command && !m.shift && k == "r" {
            if !e.is_held {
                self.cycle_history_filter(cx);
            }
            cx.stop_propagation();
            return;
        }
        if k == "escape" {
            if e.is_held || self.close_page("qr", cx) || self.close_page("detail", cx) {
                return;
            }
            if !self.query.is_empty() {
                self.search.update(cx, |q, c| q.set_value("", w, c));
            } else if self.filters_open || !self.filter.is_empty() || self.has_history_filter() {
                self.clear_filters(w, cx);
            } else {
                platform::hide(w);
            }
            cx.stop_propagation();
            return;
        }
        if self.tab == 2 && !m.modified() && k == "home" && self.focus.is_focused(w) {
            if !e.is_held {
                self.return_to_top(w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if !m.modified()
            && matches!(k, "pageup" | "pagedown")
            && (searching || self.focus.is_focused(w))
        {
            self.move_page(k == "pageup", cx);
            cx.stop_propagation();
            return;
        }
        if self.tab == 1
            && let Some(slot) = library_group_slot(keys, m, k, searching)
            && let Some((name, _)) = self.content.read(cx).library.groups.get(slot)
        {
            let filter = format!(":group:{name}");
            cx.stop_propagation();
            self.set_filter(filter, cx);
            return;
        }
        let number = keys.row_number(k, self.tab == 2);
        if searching && k != "enter" && number.is_none() {
            return;
        }
        if number.is_some() {
            cx.stop_propagation();
        }
        let data = self.content.read(cx);
        if data.loading
            || data.error.is_some()
            || data.len == 0
            || self.query != self.search.read(cx).value().as_ref()
        {
            return;
        }
        if let Some(n) = number {
            if e.is_held || self.pending_selection.is_some() {
                return;
            }
            let mut rows = self.shortcut_rows();
            let Some(item) = rows.nth(n - 1).and_then(|i| data.get(i)).cloned() else {
                return;
            };
            if self.current_composer().is_some() {
                self.pick_clip(&item, cx);
            } else {
                let action = if keys == HistoryKeys::Plain {
                    Transfer::PastePlain
                } else {
                    Transfer::Paste
                };
                self.write_item(&item, w, action, cx);
            }
            return;
        }
        if k == "up" || k == "down" {
            self.move_selection(k == "up", cx);
            cx.stop_propagation();
            return;
        }
        let copy_key = command && !m.shift && k == "enter";
        if e.is_held || m.alt || (m.platform && !copy_key) {
            return;
        }
        let Some(index) = self.selected_index(data) else {
            return;
        };
        if !matches!(k, "enter" | "space") || self.pending_selection.is_some() {
            return;
        }
        let visible = self.visible_rows();
        if !visible.contains(&index) {
            // A wheel or thumb drag can leave the old selection offscreen.
            // Restore a visible focus first. Never act on a hidden card.
            let top = visible.start.min(data.len - 1);
            self.select_at(top, true, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(item) = self.content.read(cx).get(index).cloned() {
            match k {
                "space" | "enter" if self.current_composer().is_some() => self.pick_clip(&item, cx),
                "space" if self.tab == 2 => self.present(Page::Detail(item), w, cx),
                "enter" if self.tab == 1 || command => {
                    self.write_item(&item, w, Transfer::Copy, cx)
                }
                "enter" if m.shift && !matches!(item.kind.as_str(), "file" | "image") => {
                    self.write_item(&item, w, Transfer::PastePlain, cx)
                }
                "enter" if !m.shift => self.write_item(&item, w, Transfer::Paste, cx),
                _ => return,
            }
            cx.stop_propagation();
        }
    }

    pub(super) fn focused_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // A focused input maps Ctrl/Cmd-F to Search before it bubbles to
        // keyboard(). Handle that action only for the workspace search field.
        if self.tab == 0
            || self.actions.is_some()
            || self.current_prompt().is_some()
            || self.status.upgrade.visible.get()
            || self.welcome.shown(self.status.clipboard_mode.get())
            || !self.search.read(cx).focus_handle(cx).is_focused(w)
            || self.composing_text(w, cx)
        {
            return;
        }
        let m = w.modifiers();
        if command_modifier(m) && !m.shift {
            self.start_find(HistoryKeys::current(m), w, cx);
            cx.stop_propagation();
        }
    }

    fn start_find(&mut self, keys: HistoryKeys, w: &mut Window, cx: &mut Context<Self>) {
        if self.find_hold.is_some() {
            return;
        }
        self.search.update(cx, |q, c| q.focus(w, c));
        // Autorepeat may be disabled. Dropping the task on F-up,
        // modifier release, tab change, edits or blur cancels it.
        if !self.query.is_empty() {
            self.find_hold = Some((
                keys,
                cx.spawn_in(w, async move |owner, window| {
                    window
                        .background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let _ = owner.update_in(window, |s, w, c| {
                        if s.search.read(c).focus_handle(c).is_focused(w)
                            && !s.composing_text(w, c)
                            && s.actions.is_none()
                        {
                            s.search.update(c, |q, c| q.set_value("", w, c));
                        }
                    });
                }),
            ));
        }
    }

    fn composing_text(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.search
            .update(cx, |q, c| q.marked_text_range(w, c).is_some())
    }

    // Input consumes its own single-line arrow actions before key-down bubbles.
    // Only redirect them while the actual search field owns keyboard focus.
    pub(super) fn search_move(&mut self, up: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab == 0
            || self.current_prompt().is_some()
            || self.status.upgrade.visible.get()
            || self.welcome.shown(self.status.clipboard_mode.get())
            || !self.search.read(cx).focus_handle(cx).is_focused(w)
            || self.composing_text(w, cx)
        {
            return;
        }
        cx.stop_propagation();
        self.move_selection(up, cx);
    }

    pub(super) fn search_move_page(&mut self, up: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab == 0
            || self.actions.is_some()
            || self.current_prompt().is_some()
            || self.status.upgrade.visible.get()
            || self.welcome.shown(self.status.clipboard_mode.get())
            || !self.search.read(cx).focus_handle(cx).is_focused(w)
            || self.composing_text(w, cx)
        {
            return;
        }
        cx.stop_propagation();
        self.move_page(up, cx);
    }

    pub(super) fn visible_rows(&self) -> std::ops::Range<usize> {
        let scroll = self.scroll.0.borrow();
        let visible = centre_rows(
            -f32::from(scroll.base_handle.offset().y),
            f32::from(scroll.base_handle.bounds().size.height),
            self.list_stride(),
            usize::MAX,
        );
        visible.start..visible.end.max(visible.start + 1)
    }

    /// Render and activate identical rows. Before the list's first layout or
    /// when the viewport is too small for a centre point, expose no numbers.
    pub(super) fn shortcut_rows(&self) -> std::ops::Range<usize> {
        let handle = self.scroll.0.borrow();
        centre_rows(
            -f32::from(handle.base_handle.offset().y),
            f32::from(handle.base_handle.bounds().size.height),
            self.list_stride(),
            9,
        )
    }

    fn move_page(&mut self, up: bool, cx: &mut Context<Self>) {
        let data = self.content.read(cx);
        if data.loading || data.len == 0 || data.error.is_some() || self.pending_selection.is_some()
        {
            return;
        }
        let visible = self.visible_rows();
        let ix = self
            .selected_index(data)
            .filter(|i| visible.contains(i))
            .unwrap_or_else(|| {
                if up {
                    visible.end.saturating_sub(1)
                } else {
                    visible.start
                }
            });
        let row_count = (f32::from(self.scroll.0.borrow().base_handle.bounds().size.height)
            / self.list_stride())
        .floor()
        .max(1.) as usize;
        let target = if up {
            ix.saturating_sub(row_count)
        } else {
            ix.saturating_add(row_count)
        };
        let target = if data.has_more() {
            target.min(data.len)
        } else {
            target.min(data.len - 1)
        };
        self.select_at(target, up, cx);
    }

    fn move_selection(&mut self, up: bool, cx: &mut Context<Self>) {
        let data = self.content.read(cx);
        if data.loading || data.len == 0 || data.error.is_some() {
            return;
        }
        let visible = self.visible_rows();
        let focused = self.selected_index(data).filter(|i| visible.contains(i));
        let target = match (focused, up) {
            (None, true) => visible.end.saturating_sub(1).min(data.len - 1),
            (None, false) => visible.start.min(data.len - 1),
            (Some(ix), true) => ix.saturating_sub(1),
            (Some(ix), false) => (ix + 1).min(if data.has_more() {
                data.len
            } else {
                data.len - 1
            }),
        };
        self.select_at(target, up, cx);
    }
    fn select_at(&mut self, target: usize, up: bool, cx: &mut Context<Self>) {
        self.back_to_top.cancel();
        self.keyboard_selection = true;
        self.pending_selection = None;
        let data = self.content.read(cx);
        let direction = if up {
            ScrollStrategy::Top
        } else {
            ScrollStrategy::Bottom
        };
        if let Some(item) = data.get(target) {
            self.selected = Some(RowKey::new(item));
            self.scroll.scroll_to_item(target, direction);
            cx.notify();
        } else {
            let visible = target.min(data.len.saturating_sub(1));
            self.pending_selection = self.content.update(cx, |v, c| {
                v.ensure_visible(visible, visible + 1, c);
                v.fetching_row(target).then_some((target, direction))
            });
        }
    }

    pub(super) fn reset_selection(&mut self) {
        self.back_to_top.cancel();
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.selected = None;
        self.pending_selection = None;
        self.keyboard_selection = false;
    }

    pub(super) fn clear_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.clip_kind.clear();
        self.rule_id.clear();
        self.source.clear();
        self.computer.selected.clear();
        self.sort_copies = false;
        self.filters_open = false;
        self.query.clear();
        self.search.update(cx, |q, c| q.set_value("", w, c));
        self.set_filter(String::new(), cx);
    }
}

// Repeated page keys and numbered shortcuts use the same half-row threshold.
fn centre_rows(offset: f32, height: f32, stride: f32, limit: usize) -> std::ops::Range<usize> {
    let offset = offset.max(0.);
    let first = (offset / stride + 0.5).floor() as usize;
    let end = ((offset + height.max(0.)) / stride + 0.5).floor() as usize;
    first..end.min(first.saturating_add(limit))
}

#[cfg(test)]
mod tests {
    use super::{Modifiers, centre_rows, command_modifier_for};

    #[test]
    fn library_groups_follow_native_keys_without_swallowing_option_text() {
        use super::{HistoryKeys, library_group_slot};
        let ctrl = Modifiers::control();
        let option = Modifiers::alt();
        assert_eq!(
            library_group_slot(HistoryKeys::Groups, ctrl, "5", true),
            Some(4)
        );
        assert_eq!(
            library_group_slot(HistoryKeys::Groups, option, "1", false),
            Some(0)
        );
        assert_eq!(
            library_group_slot(HistoryKeys::Other, option, "1", true),
            None
        );
        assert_eq!(
            library_group_slot(HistoryKeys::Other, option, "3", false),
            Some(2)
        );
        assert_eq!(
            library_group_slot(HistoryKeys::Original, ctrl, "1", false),
            None
        );
        assert_eq!(
            library_group_slot(HistoryKeys::Groups, ctrl, "0", false),
            None
        );
    }

    #[test]
    fn search_move_end_only_redirects_a_live_control_e_workspace_binding() {
        use super::{Chord, Config, Modules, move_end_target};
        let mut config = Config::default();
        let all = Modules::default();
        let ctrl = Modifiers::control();
        let target = |config: &Config, m| move_end_target(config, all, 1, m);
        assert_eq!(
            target(&config, ctrl),
            cfg!(target_os = "macos").then_some(2)
        );
        config.workspaces[2] = Chord::from_physical("e", true, false, false, false).unwrap();
        assert_eq!(target(&config, ctrl), Some(2));
        assert_eq!(target(&config, Modifiers::default()), None);
        assert_eq!(target(&config, Modifiers::super_key()), None);
        assert_eq!(move_end_target(&config, all, 2, ctrl), None);
        let disabled = Modules {
            clipboard: false,
            ..all
        };
        assert_eq!(move_end_target(&config, disabled, 1, ctrl), None);
        config.workspaces.swap(0, 2);
        assert_eq!(target(&config, ctrl), Some(0));
        config.workspaces[0].key = "T".into();
        assert_eq!(target(&config, ctrl), None);
    }

    #[test]
    fn search_and_filter_accept_the_old_mac_control_alias_but_not_option() {
        for (control, platform, alt, mac, windows) in [
            (true, false, false, true, true),
            (false, true, false, true, false),
            (false, false, true, false, false),
            (false, true, true, false, false),
            (true, true, false, false, false),
            (false, false, false, false, false),
        ] {
            let m = Modifiers {
                control,
                platform,
                alt,
                ..Default::default()
            };
            assert_eq!(command_modifier_for(m, true), mac);
            assert_eq!(command_modifier_for(m, false), windows);
        }
    }

    #[test]
    fn number_keys_are_limited_to_nine_visible_centres() {
        assert_eq!(centre_rows(0., 0., 72., 9), 0..0);
        assert_eq!(centre_rows(0., 522., 72., 9), 0..7);
        assert_eq!(centre_rows(42., 522., 72., 9), 1..8);
        assert_eq!(centre_rows(72. * 8., 720., 72., 9), 8..17);
        assert_eq!(centre_rows(100., 220., 109., 9), 1..3);
        assert_eq!(centre_rows(35., 0., 72., 9), 0..0);
    }
}
