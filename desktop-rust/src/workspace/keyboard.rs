use super::*;

impl Workspace {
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
        let workspace =
            crate::shortcuts::model::Chord::from_physical(k, m.control, m.platform, m.alt, m.shift)
                .ok()
                .and_then(|chord| {
                    self.status
                        .shortcuts
                        .borrow()
                        .config
                        .workspaces
                        .iter()
                        .position(|configured| configured.matches(&chord))
                });
        if let Some(index) = workspace.filter(|i| *i == 2 || !self.status.clipboard_mode.get()) {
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
        if m.control
            && m.shift
            && !m.alt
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
        if m.control && !m.alt && !m.shift && k == "k" && !self.composing_text(w, cx) {
            if !e.is_held {
                self.toggle_actions(w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.tab == 0 {
            // Avoid invoking paste or filters on a list hidden behind Inbox.
            if k == "f" && m.control && !m.alt && !m.shift {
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
        if m.control && k == "f" {
            if !e.is_held {
                self.find_started = Some(Instant::now());
            }
            let clear = self
                .find_started
                .is_some_and(|t| t.elapsed().as_secs() >= 2);
            self.search.update(cx, |q, c| {
                q.focus(w, c);
                if clear {
                    q.set_value("", w, c);
                }
            });
            if clear {
                self.find_started = None;
            }
            cx.stop_propagation();
            return;
        }
        if self.tab == 2 && m.control && !m.alt && !m.shift && k == "r" {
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
        if !m.modified()
            && matches!(k, "pageup" | "pagedown")
            && (searching || self.focus.is_focused(w))
        {
            self.move_page(k == "pageup", cx);
            cx.stop_propagation();
            return;
        }
        let number = if m.control && !m.alt && !m.shift && !m.platform {
            k.parse::<usize>().ok().filter(|n| (1..=9).contains(n))
        } else {
            None
        };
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
                self.write_item(&item, w, Transfer::Paste, cx);
            }
            return;
        }
        if m.alt
            && let Ok(n) = k.parse::<usize>()
            && n > 0
        {
            let groups = self.store.groups(self.section()).unwrap_or_default();
            if let Some(group) = groups.get(n - 1) {
                self.filters_open = true;
                self.set_filter(format!(":group:{group}"), cx);
                return;
            }
        }
        if k == "up" || k == "down" {
            self.move_selection(k == "up", cx);
            cx.stop_propagation();
            return;
        }
        if e.is_held || m.alt || m.platform {
            return;
        }
        let Some(index) = self
            .selected
            .as_deref()
            .and_then(|id| self.content.read(cx).index_of(id))
        else {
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
                "enter" if self.tab == 1 || m.control => {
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
            .selected
            .as_deref()
            .and_then(|id| data.index_of(id))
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
        let focused = self
            .selected
            .as_deref()
            .and_then(|id| data.index_of(id))
            .filter(|i| visible.contains(i));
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
        self.keyboard_selection = true;
        self.pending_selection = None;
        let data = self.content.read(cx);
        if target >= data.len && data.has_more() {
            self.pending_selection = Some(target);
            let last = data.len.saturating_sub(1);
            self.content
                .update(cx, |v, c| v.ensure_visible(last, last + 1, c));
            return;
        }
        if let Some(item) = data.get(target) {
            self.selected = Some(item.id.clone());
            self.scroll.scroll_to_item(
                target,
                if up {
                    ScrollStrategy::Top
                } else {
                    ScrollStrategy::Bottom
                },
            );
            cx.notify();
        } else {
            self.pending_selection = Some(target);
            self.content
                .update(cx, |v, c| v.ensure_visible(target, target + 1, c));
        }
    }

    pub(super) fn reset_selection(&mut self) {
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.selected = None;
        self.pending_selection = None;
        self.keyboard_selection = false;
    }

    pub(super) fn clear_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.filter.clear();
        self.clip_kind.clear();
        self.rule_id.clear();
        self.source.clear();
        self.sort_copies = false;
        self.filters_open = false;
        self.query.clear();
        self.search.update(cx, |q, c| q.set_value("", w, c));
        self.reset_selection();
        self.reload(cx);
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
    use super::centre_rows;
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
