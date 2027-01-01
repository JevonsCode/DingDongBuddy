use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HistoryKeys {
    #[default]
    Other,
    Groups,
    Original,
    Plain,
}

impl HistoryKeys {
    pub(super) fn current(m: Modifiers) -> Self {
        Self::for_os(m, cfg!(target_os = "macos"))
    }

    fn for_os(m: Modifiers, mac: bool) -> Self {
        match (mac, m.control, m.platform, m.alt, m.shift) {
            (true, true, false, false, false) | (false, false, false, true, false) => Self::Groups,
            (true, false, true, false, false) | (false, true, false, false, false) => {
                Self::Original
            }
            (true, false, true, true, false) => Self::Plain,
            _ => Self::Other,
        }
    }

    pub(super) fn rows(self) -> bool {
        matches!(self, Self::Original | Self::Plain)
    }

    pub(super) fn row_number(self, key: &str, clipboard: bool) -> Option<usize> {
        let visible = self == Self::Original || (clipboard && self == Self::Plain);
        if !visible {
            return None;
        }
        match key.as_bytes() {
            [n @ b'1'..=b'9'] => Some(usize::from(*n - b'0')),
            _ => None,
        }
    }

    pub(super) fn row_label(self, n: usize) -> String {
        self.row_label_for(n, cfg!(target_os = "macos"))
    }

    fn row_label_for(self, n: usize, mac: bool) -> String {
        if self == Self::Plain {
            format!("⌥⌘ {n}")
        } else if mac {
            format!("⌘ {n}")
        } else {
            format!("Ctrl {n}")
        }
    }
}

const SLOTS: usize = 5;

#[derive(Default)]
pub(super) struct GroupStrip {
    start: usize,
    saving: bool,
    menu: Option<WeakEntity<gpui_component::menu::PopupMenu>>,
}

fn selected(groups: &[String], scope: &str) -> Option<usize> {
    let name = scope.strip_prefix(":group:")?;
    groups.iter().position(|g| g == name)
}

impl GroupStrip {
    pub(super) fn sync(&mut self, groups: &[String], scope: &str, reveal: bool) {
        let last = groups.len().saturating_sub(SLOTS);
        self.start = self.start.min(last);
        if reveal {
            if let Some(index) = selected(groups, scope) {
                self.start = self.start.clamp(index.saturating_sub(SLOTS - 1), index);
            } else {
                self.start = 0;
            }
        }
    }

    pub(super) fn showing_selection(&self, groups: &[String], filter: &str) -> bool {
        selected(groups, filter).is_some_and(|i| (self.start..self.start + SLOTS).contains(&i))
    }

    fn slot(&self, key: &str) -> Option<usize> {
        let n = key.parse::<usize>().ok()?;
        (1..=SLOTS).contains(&n).then(|| self.start + n - 1)
    }

    fn shift(&mut self, len: usize, delta: isize) {
        self.start = self
            .start
            .saturating_add_signed(delta)
            .min(len.saturating_sub(SLOTS));
    }
}

#[derive(Clone)]
struct GroupDrag {
    owner: EntityId,
    index: usize,
    name: String,
    palette: Palette,
}

impl Render for GroupDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .h(px(30.))
            .px(px(10.))
            .max_w(px(200.))
            .rounded_full()
            .shadow_md()
            .bg(rgb(self.palette.surface))
            .child(label(self.name.clone(), 13., self.palette.accent).truncate())
    }
}

impl Workspace {
    /// Holding Alt (Control on Mac) must not invalidate pages or thumbnails.
    pub(super) fn reveal_groups(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.filters_open {
            let groups = match self.store.groups(Section::Clipboard) {
                Ok(groups) if groups.is_empty() => return false,
                Ok(groups) => groups,
                Err(e) => {
                    self.notice = e.to_string();
                    cx.notify();
                    return false;
                }
            };
            self.filters_open = true;
            self.refresh_history_options(Ok(groups));
            self.group_strip.sync(&self.groups, &self.filter, true);
            // Reconcile a removed group if needed, skipping identical queries.
            self.load_list(true, cx);
        }
        !self.groups.is_empty()
    }

    pub(super) fn group_key(
        &mut self,
        e: &KeyDownEvent,
        editing: bool,
        keys: HistoryKeys,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        let numbered = keys == HistoryKeys::Groups && self.group_strip.slot(key).is_some();
        let arrow =
            !editing && !e.keystroke.modifiers.modified() && matches!(key, "left" | "right");
        if !(numbered || arrow) || !self.reveal_groups(cx) {
            return false;
        }
        if numbered && e.is_held {
            return true;
        }
        let scope = if numbered {
            let Some(group) = self.group_strip.slot(key).and_then(|i| self.groups.get(i)) else {
                return true;
            };
            format!(":group:{group}")
        } else {
            let current = selected(&self.groups, &self.filter).map_or(0, |i| i + 1);
            if key == "left" && current == 0 {
                return true;
            }
            let target = if key == "left" {
                current.saturating_sub(1)
            } else {
                (current + 1).min(self.groups.len())
            };
            if target == 0 {
                String::new()
            } else {
                format!(":group:{}", self.groups[target - 1])
            }
        };
        if scope != self.filter {
            self.set_filter(scope, cx);
        }
        true
    }

    fn drop_group(&mut self, drag: &GroupDrag, to: usize, cx: &mut Context<Self>) {
        if self.tab != 2
            || self.group_strip.saving
            || drag.owner != cx.entity_id()
            || drag.index == to
            || self.groups.get(drag.index) != Some(&drag.name)
            || to >= self.groups.len()
        {
            return;
        }
        let dir = self.store.dir.clone();
        let order = self.groups.clone();
        let from = drag.index;
        self.group_strip.saving = true;
        cx.spawn(async move |weak, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    Store::open(&dir, false)?.move_clip_group_checked(
                        &order[from],
                        to as isize - from as isize,
                        Some(&order),
                    )
                })
                .await;
            let _ = weak.update(c, |s, c| {
                s.group_strip.saving = false;
                if let Err(e) = result {
                    s.notice = e.to_string();
                }
                if s.tab == 2 && s.status.clipboard_mode.modules().clipboard {
                    s.refresh_history_options(s.store.groups(Section::Clipboard));
                    s.load_list(true, c);
                }
                s.refresh_manager(c);
                s.refresh_group_editor(c);
                c.notify();
            });
        })
        .detach();
    }

    pub(super) fn group_bar(
        &self,
        p: Palette,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let start = self.group_strip.start;
        let paged = self.groups.len() > SLOTS;
        let hints = self.history_keys == HistoryKeys::Groups;
        let nav = |forward: bool| {
            let enabled = if forward {
                start + SLOTS < self.groups.len()
            } else {
                start > 0
            };
            let (id, glyph, title, delta) = if forward {
                ("next-groups", "chevron-right", "下一页", SLOTS as isize)
            } else {
                ("prev-groups", "chevron-left", "上一页", -(SLOTS as isize))
            };
            tile(
                id,
                glyph,
                title,
                p.sub,
                p.surface,
                p,
                cx.listener(move |s, _, _, c| {
                    s.group_strip.shift(s.groups.len(), delta);
                    c.notify();
                }),
            )
            .w(px(24.))
            .when(!enabled, |v| v.opacity(0.35).cursor_default())
        };
        let width = (f32::from(w.viewport_size().width)
            - 32.
            - if paged { 56. } else { 0. }
            - (self.groups.len().min(SLOTS) - 1) as f32 * 4.)
            / self.groups.len().min(SLOTS) as f32;
        let mut bar = row()
            .id("clip-quick-groups")
            .w_full()
            .gap(px(4.))
            .when(paged, |v| v.child(nav(false)))
            .on_scroll_wheel(cx.listener(|s, e: &ScrollWheelEvent, _, c| {
                let d = e.delta.pixel_delta(px(30.));
                let step = if d.x.abs() > d.y.abs() { d.x } else { d.y };
                if step != px(0.) {
                    s.group_strip
                        .shift(s.groups.len(), if step < px(0.) { 1 } else { -1 });
                    c.notify();
                    c.stop_propagation();
                }
            }));
        let tight = hints && width < 52.;
        let font_size = if tight { 11. } else { 12. };
        let padding = if tight {
            19.
        } else if hints {
            23.
        } else {
            10.
        };
        for (offset, name) in self.groups.iter().skip(start).take(SLOTS).enumerate() {
            let index = start + offset;
            let scope = format!(":group:{name}");
            let active = self.filter == scope;
            let fg = if active { p.accent } else { p.sub };
            let caption = crate::panel::fitted_line(
                name,
                px((width.min(138.) - padding).max(15.)),
                font_size,
                FontWeight::NORMAL,
                w,
            );
            // A pending hover can otherwise appear on top of the right-click menu.
            let menu_open = self
                .group_strip
                .menu
                .as_ref()
                .and_then(WeakEntity::upgrade)
                .is_some();
            let full = (!menu_open && caption != *name).then(|| name.clone());
            let drag = GroupDrag {
                owner: cx.entity_id(),
                index,
                name: name.clone(),
                palette: p,
            };
            let group = name.clone();
            let owner = cx.weak_entity();
            let focus = self.focus.clone();
            bar = bar.child(
                compact_control(row().id(("clip-group", index)), p)
                    .flex_1()
                    .min_w_0()
                    .max_w(px(138.))
                    .gap(px(2.))
                    .bg(rgb(if active { p.selection } else { p.field }))
                    .hover(move |v| v.bg(rgb(p.selection)))
                    .when(hints, |v| {
                        v.child(
                            row()
                                .size(px(if tight { 14. } else { 16. }))
                                .flex_none()
                                .justify_center()
                                .rounded(px(5.))
                                .bg(rgb(if active { p.accent } else { p.surface }))
                                .child(label(
                                    (offset + 1).to_string(),
                                    11.,
                                    if active { p.on_accent } else { p.accent },
                                )),
                        )
                    })
                    .child(label(caption, font_size, fg).min_w_0().truncate())
                    .when_some(full, |v, tip| {
                        v.tooltip(move |w, c| {
                            let name = tip.clone();
                            gpui_component::tooltip::Tooltip::element(move |_, _| {
                                div().max_w(px(260.)).child(name.clone())
                            })
                            .build(w, c)
                        })
                    })
                    .on_click(cx.listener(move |s, _, _, c| {
                        s.set_filter(if active { String::new() } else { scope.clone() }, c);
                    }))
                    .on_drag(drag, |d, _, _, c| {
                        c.stop_propagation();
                        c.new(|_| d.clone())
                    })
                    .drag_over::<GroupDrag>(move |v, d, _, _| {
                        if d.index == index {
                            v
                        } else if d.index < index {
                            v.border_r_2().border_color(rgb(p.accent))
                        } else {
                            v.border_l_2().border_color(rgb(p.accent))
                        }
                    })
                    .on_drop(cx.listener(move |s, d: &GroupDrag, w, c| {
                        w.focus(&s.focus);
                        s.drop_group(d, index, c);
                    }))
                    .context_menu(move |menu, _, c| {
                        let showing = c.weak_entity();
                        let _ = owner.update(c, |s, c| {
                            s.group_strip.menu = Some(showing);
                            c.notify();
                        });
                        let target = owner.clone();
                        c.subscribe_self(move |_, _: &DismissEvent, c| {
                            let id = c.entity_id();
                            let _ = target.update(c, |s, c| {
                                if s.group_strip
                                    .menu
                                    .as_ref()
                                    .is_some_and(|m| m.entity_id() == id)
                                {
                                    s.group_strip.menu = None;
                                    c.notify();
                                }
                            });
                        })
                        .detach();
                        crate::clip_group_menu::menu(
                            menu.action_context(focus.clone()),
                            &group,
                            &owner,
                            p,
                        )
                    }),
            );
        }
        bar.when(paged, |v| v.child(nav(true)))
    }
}

#[cfg(test)]
mod tests {
    use super::{GroupStrip, HistoryKeys, Modifiers, Section, Store};

    #[test]
    fn numbered_rows_follow_the_displayed_modifier_on_each_desktop() {
        let control = Modifiers {
            control: true,
            ..Default::default()
        };
        let command = Modifiers {
            platform: true,
            ..Default::default()
        };
        let plain = Modifiers {
            alt: true,
            ..command
        };
        for (modifiers, mac, prefix) in [
            (command, true, "⌘"),
            (plain, true, "⌥⌘"),
            (control, false, "Ctrl"),
        ] {
            let keys = HistoryKeys::for_os(modifiers, mac);
            assert!(keys.rows());
            for number in 1..=9 {
                assert_eq!(keys.row_number(&number.to_string(), true), Some(number));
                assert_eq!(
                    keys.row_label_for(number, mac),
                    format!("{prefix} {number}")
                );
            }
            for other in ["0", "10", "01", "a", ""] {
                assert_eq!(keys.row_number(other, true), None);
            }
        }
        assert_eq!(
            HistoryKeys::for_os(plain, true).row_number("1", false),
            None
        );
        for (modifiers, mac) in [(control, true), (command, false), (plain, false)] {
            let keys = HistoryKeys::for_os(modifiers, mac);
            assert!(!keys.rows());
            assert_eq!(keys.row_number("1", true), None);
        }
    }

    #[test]
    fn group_and_paste_keys_are_disjoint_on_both_platforms() {
        let mut m = Modifiers {
            control: true,
            ..Default::default()
        };
        assert_eq!(HistoryKeys::for_os(m, true), HistoryKeys::Groups);
        assert_eq!(HistoryKeys::for_os(m, false), HistoryKeys::Original);
        m.alt = true;
        assert_eq!(HistoryKeys::for_os(m, false), HistoryKeys::Other);
        assert_eq!(HistoryKeys::for_os(m, true), HistoryKeys::Other);
        m.control = false;
        assert_eq!(HistoryKeys::for_os(m, false), HistoryKeys::Groups);
        assert_eq!(HistoryKeys::for_os(m, true), HistoryKeys::Other);
        m.platform = true;
        assert_eq!(HistoryKeys::for_os(m, true), HistoryKeys::Plain);
        assert_eq!(HistoryKeys::for_os(m, false), HistoryKeys::Other);
        m.alt = false;
        assert_eq!(HistoryKeys::for_os(m, true), HistoryKeys::Original);
        m.shift = true;
        assert_eq!(HistoryKeys::for_os(m, true), HistoryKeys::Other);
    }

    #[test]
    fn only_five_visible_groups_are_numbered() {
        let mut strip = GroupStrip::default();
        let groups = (0..11).map(|i| format!("g{i}")).collect::<Vec<_>>();
        strip.shift(groups.len(), 5);
        assert_eq!(strip.slot("0"), None);
        assert!(strip.showing_selection(&groups, ":group:g5"));
        assert!(!strip.showing_selection(&groups, ":group:g1"));
        assert!(!strip.showing_selection(&groups, ":archive"));
        assert_eq!(strip.slot("1"), Some(5));
        assert_eq!(strip.slot("5"), Some(9));
        assert_eq!(strip.slot("6"), None);
        strip.sync(&groups, ":group:g10", true);
        assert_eq!(strip.slot("5"), Some(10));
        strip.shift(groups.len(), -1);
        strip.sync(&groups, ":group:g10", false);
        assert_eq!(strip.slot("1"), Some(5));
        strip.sync(&groups[..2], ":group:g1", true);
        assert_eq!(strip.slot("1"), Some(0));
    }

    #[test]
    fn group_drag_never_overwrites_an_intervening_change() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path(), false)?;
        for group in ["A", "B", "C"] {
            db.create_clip_group(group)?;
        }
        let order = db.groups(Section::Clipboard)?;
        db.move_clip_group_checked("A", 2, Some(&order))?;
        assert!(db.move_clip_group_checked("B", 1, Some(&order)).is_err());
        assert_eq!(db.groups(Section::Clipboard)?, ["B", "C", "A"]);
        Ok(())
    }
}
