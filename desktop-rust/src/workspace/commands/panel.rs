use super::*;

pub(crate) struct ActionPanel {
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    search: Entity<InputState>,
    entries: Vec<Action>,
    matches: Vec<Action>,
    caption: String,
    target: Option<Item>,
    return_to_search: bool,
    current: usize,
    scroll: UniformListScrollHandle,
}

impl Workspace {
    pub(in crate::workspace) fn toggle_actions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.actions.is_some() {
            self.actions = None;
            w.focus(&self.focus);
            cx.notify();
            return;
        }
        let data = self.content.read(cx);
        let target = if self.tab != 0
            && self.current_composer().is_none()
            && !data.loading
            && data.error.is_none()
        {
            self.selected_index(data)
                .filter(|ix| self.pending_selection.is_none() && self.visible_rows().contains(ix))
                .and_then(|ix| data.get(ix))
                .cloned()
        } else {
            None
        };
        let mut entries = target
            .as_ref()
            .map(|item| self.item_commands(item))
            .unwrap_or_default();
        let modules = self.status.clipboard_mode.modules();
        entries.extend(tools(
            self.tab,
            modules == crate::clipboard_mode::Modules::legacy(true),
            self.current_composer().is_some(),
        ));
        entries.retain(|entry| match entry.kind {
            Command::Switch(tab) => modules.allows(tab),
            Command::Reminders | Command::FindActivity => modules.notifications,
            Command::Folder => modules.library,
            _ => true,
        });
        if self.filters_open
            && let Some(filter) = entries.iter_mut().find(|v| v.kind == Command::Filters)
        {
            filter.name = if self.has_history_filter() {
                "清除筛选"
            } else {
                "收起筛选"
            };
        }
        if self.current_composer().is_some_and(|v| v.reviewing()) {
            if let Some(entry) = entries
                .iter_mut()
                .find(|v| v.kind == Command::ReviewCompose)
            {
                entry.name = "继续选择";
            }
            entries.retain(|v| v.kind != Command::Filters);
        }
        let owner = cx.weak_entity();
        let appearance = self.theme.clone();
        let return_to_search = self.search.read(cx).focus_handle(cx).is_focused(w);
        let caption = target
            .as_ref()
            .map(|item| {
                let title = item.title.trim();
                if item.kind == "sensitive" || title.is_empty() {
                    crate::locale::ui(kind_name(&item.kind)).to_owned()
                } else {
                    title
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(90)
                        .collect()
                }
            })
            .unwrap_or_default();
        self.actions = Some(cx.new(|c: &mut Context<ActionPanel>| {
            let search =
                c.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("搜索操作")));
            c.subscribe(&search, |s, field, event: &InputEvent, c| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(c).value().trim().to_lowercase();
                    s.matches = s
                        .entries
                        .iter()
                        .copied()
                        .filter(|v| v.matches(&text))
                        .collect();
                    s.current = 0;
                    s.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                    c.notify();
                }
            })
            .detach();
            search.update(c, |q, c| q.focus(w, c));
            ActionPanel {
                owner,
                appearance,
                search,
                matches: entries.clone(),
                entries,
                caption,
                return_to_search,
                target,
                current: 0,
                scroll: Default::default(),
            }
        }));
        cx.notify();
    }
}

impl ActionPanel {
    fn finish(&mut self, choice: Option<Command>, w: &mut Window, c: &mut Context<Self>) {
        let restore = self.return_to_search;
        let target = self.target.take();
        let _ = self.owner.update(c, |s, c| {
            s.actions = None;
            if restore && choice.is_none() {
                s.search.update(c, |q, c| q.focus(w, c));
            } else {
                w.focus(&s.focus);
            }
            if let Some(command) = choice {
                s.perform(command, target, w, c);
            }
            c.notify();
        });
    }
    fn composing(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.search
            .update(cx, |state, c| state.marked_text_range(w, c).is_some())
    }
    fn move_by(&mut self, up: bool, w: &mut Window, c: &mut Context<Self>) {
        if self.composing(w, c) {
            return;
        }
        c.stop_propagation();
        let len = self.matches.len();
        if len == 0 {
            return;
        }
        self.current = if up {
            (self.current + len - 1) % len
        } else {
            (self.current + 1) % len
        };
        self.scroll.scroll_to_item(
            self.current,
            if self.current == 0 || (up && self.current != len - 1) {
                ScrollStrategy::Top
            } else {
                ScrollStrategy::Bottom
            },
        );
        c.notify();
    }
    fn keyboard(&mut self, e: &KeyDownEvent, w: &mut Window, c: &mut Context<Self>) {
        c.stop_propagation();
        if e.is_held || self.composing(w, c) {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.finish(None, w, c),
            "k" if keyboard::command_modifier(e.keystroke.modifiers) => self.finish(None, w, c),
            "enter" if self.search.read(c).focus_handle(c).is_focused(w) => {
                if let Some(item) = self.matches.get(self.current) {
                    self.finish(Some(item.kind), w, c);
                }
            }
            _ => {}
        }
    }

    fn action_row(&self, index: usize, p: Palette, c: &mut Context<Self>) -> Div {
        let Some(&action) = self.matches.get(index) else {
            return div();
        };
        let active = index == self.current;
        let tint = if action.kind == Command::Delete {
            p.danger
        } else if active {
            p.accent
        } else {
            p.ink
        };
        div().w_full().h(px(40.)).child(
            row()
                .id(("palette-item", index))
                .w_full()
                .h(px(38.))
                .gap(px(11.))
                .px(px(11.))
                .rounded(px(10.))
                .cursor_pointer()
                .when(active, |v| v.bg(rgb(p.selection)))
                .when(!active, |v| v.hover(move |v| v.bg(rgb(p.field))))
                .on_click(c.listener(move |s, _, w, c| {
                    c.stop_propagation();
                    s.finish(Some(action.kind), w, c);
                }))
                .child(icon(
                    action.glyph,
                    if active || action.kind == Command::Delete {
                        tint
                    } else {
                        p.sub
                    },
                    17.,
                ))
                .child(
                    label(action.name, 14., tint)
                        .min_w_0()
                        .flex_1()
                        .line_clamp(1)
                        .text_ellipsis(),
                )
                .when(!action.shortcut.is_empty(), |v| {
                    v.child(
                        label(action.shortcut.to_owned(), 11.5, p.sub)
                            .flex_shrink_0()
                            .px(px(6.))
                            .py(px(1.))
                            .bg(rgb(if active { p.surface } else { p.field }))
                            .rounded(px(5.)),
                    )
                }),
        )
    }
}

impl Render for ActionPanel {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let list_h = (f32::from(w.viewport_size().height) - 174.).clamp(80., 400.);
        let max_h = (list_h / 40.).floor() * 40.;
        // Keep the insertion point anchored as the results shrink.
        let top = ((f32::from(w.viewport_size().height) - max_h - 144.) / 2.).max(12.);
        let list_h = if self.matches.is_empty() {
            max_h.min(100.)
        } else {
            (self.matches.len() as f32 * 40.).min(max_h)
        };
        let position = if self.matches.is_empty() {
            String::new()
        } else {
            format!("{} / {}", self.current + 1, self.matches.len())
        };
        let search = search_input(&self.search, p, c);
        let results = if self.matches.is_empty() {
            column()
                .h(px(list_h))
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(icon("search-x", p.dim, 27.))
                .child(label("没有匹配的操作", 14., p.sub))
                .into_any_element()
        } else {
            column()
                .flex_none()
                .h(px(list_h))
                .w_full()
                .child(
                    scroll_region(
                        &self.scroll,
                        uniform_list(
                            "palette-results",
                            self.matches.len(),
                            c.processor(move |s, range: std::ops::Range<usize>, _, c| {
                                range.map(|i| s.action_row(i, p, c)).collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .h(px(list_h))
                        .w_full(),
                    )
                    .w_auto()
                    .mr(px(-10.))
                    .pr(px(10.)),
                )
                .into_any_element()
        };
        div()
            .id("command-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(if p.dark { 0x070814a8 } else { 0x17233054 }))
            .flex()
            .items_start()
            .justify_center()
            .px(px(12.))
            .pt(px(top))
            .on_click(c.listener(|s, _, w, c| s.finish(None, w, c)))
            .on_key_down(c.listener(Self::keyboard))
            .capture_action(
                c.listener(|s, _: &gpui_component::input::MoveUp, w, c| s.move_by(true, w, c)),
            )
            .capture_action(
                c.listener(|s, _: &gpui_component::input::MoveDown, w, c| s.move_by(false, w, c)),
            )
            .child(
                column()
                    .id("command-dialog")
                    .on_click(|_, _, c| c.stop_propagation())
                    .w_full()
                    .max_w(px(470.))
                    .min_w_0()
                    .rounded(px(18.))
                    .p(px(12.))
                    .gap(px(9.))
                    .bg(rgb(p.surface))
                    .shadow_lg()
                    .child(
                        row()
                            .w_full()
                            .gap(px(8.))
                            .px(px(3.))
                            .child(label("操作", 16., p.ink).flex_shrink_0())
                            .child(
                                label(self.caption.clone(), 12., p.sub)
                                    .min_w_0()
                                    .flex_1()
                                    .line_clamp(1)
                                    .text_ellipsis(),
                            )
                            .child(label(position, 11.5, p.dim).flex_shrink_0())
                            .child(tile(
                                "close-actions",
                                "close",
                                "关闭",
                                p.sub,
                                p.surface,
                                p,
                                c.listener(|s, _, w, c| {
                                    c.stop_propagation();
                                    s.finish(None, w, c);
                                }),
                            )),
                    )
                    .child(search)
                    .child(results)
                    .child(
                        row()
                            .w_full()
                            .px(px(4.))
                            .pt(px(9.))
                            .gap(px(5.))
                            .border_t_1()
                            .border_color(rgb(p.divider))
                            .child(icon("arrow-up", p.dim, 13.))
                            .child(icon("arrow-down", p.dim, 13.))
                            .child(label("选择", 12., p.sub))
                            .child(div().flex_1())
                            .child(icon("corner-down-left", p.dim, 14.))
                            .child(label("执行", 12., p.sub))
                            .child(label("Esc".to_owned(), 12., p.dim).ml(px(10.)))
                            .child(label("关闭", 12., p.sub)),
                    ),
            )
    }
}
