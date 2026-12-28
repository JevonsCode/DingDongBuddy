use super::*;

impl Picker {
    fn record(&self, index: usize, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let Some(group) = self.entries.get(index) else {
            return div().into_any_element();
        };
        let id = group.id.clone();
        let entry = group.clone();
        let selected = self.selected.contains(&id);
        let summary = group
            .rules
            .iter()
            .map(|r| {
                format!(
                    "{} {} {}",
                    ui(field(&r.field)),
                    ui(operator(&r.operator)),
                    r.value
                )
            })
            .collect::<Vec<_>>()
            .join("  ·  ");
        let tip = summary.clone();
        row()
            .w_full()
            .h(px(65.))
            .gap(px(10.))
            .child(
                focusable_control(row().id(("select-trigger", index)), p)
                    .rounded(px(10.))
                    .px(px(12.))
                    .h(px(58.))
                    .gap(px(12.))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .when(selected, |v| v.bg(rgb(p.selection)))
                    .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.bg))))
                    .tooltip(move |w, c| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, c)
                    })
                    .on_click(c.listener(move |s, _, _, c| {
                        if s.selected.contains(&id) {
                            s.selected.retain(|v| v != &id);
                        } else {
                            s.selected.push(id.clone());
                        }
                        c.notify();
                    }))
                    .child(check_mark(selected, p))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                label(group.name.clone(), 14., p.ink)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_clamp(1)
                                    .text_ellipsis(),
                            )
                            .child(label(summary, 12., p.sub).line_clamp(1).text_ellipsis()),
                    ),
            )
            .child(tile(
                ("edit-trigger", index),
                "pencil",
                "编辑",
                p.sub,
                p.surface,
                p,
                c.listener(move |s, _, w, c| s.edit(Some(entry.clone()), w, c)),
            ))
            .into_any_element()
    }

    fn group_list(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let query = self.search.read(c).value().trim().to_lowercase();
        let indices = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, g)| g.lookup.contains(&query))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let mut content = column().w_full().gap(px(10.)).flex_1().min_h_0();
        if !self.entries.is_empty() {
            content = content.child(search_input(&self.search, p, c));
        }
        if indices.is_empty() {
            return content.child(widgets::empty_state(
                "search",
                if self.entries.is_empty() {
                    "暂无触发分组"
                } else {
                    "没有匹配的分组"
                },
                p.accent,
                p.selection,
                p,
            ));
        }
        content.child(
            crate::design::scroll_region(
                &self.list_scroll,
                uniform_list(
                    "trigger-choices",
                    indices.len(),
                    c.processor(move |s, range: std::ops::Range<usize>, _, c| {
                        range
                            .map(|slot| s.record(indices[slot], p, c))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(self.list_scroll.clone())
                .w_full()
                .flex_1()
                .min_h_0(),
            )
            .id("trigger-list-viewport"),
        )
    }

    fn apply(&mut self, c: &mut Context<Self>) {
        if self.confirm || self.discard || self.busy {
            return;
        }
        if self.draft.is_some() {
            self.save(false, c);
        } else {
            c.emit(Event::Done(Some(self.selected.clone())));
        }
    }

    fn discard_changes(&mut self, c: &mut Context<Self>) {
        self.discard = false;
        self.regain_focus = true;
        self.notice.clear();
        if self.draft.take().is_none() {
            c.emit(Event::Done(None));
        }
        c.notify();
    }

    fn prompt(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let deleting = self.confirm;
        let group = self
            .draft
            .as_ref()
            .and_then(|d| d.original.as_ref())
            .map_or("", |g| g.name.as_str());
        let title = if deleting {
            "删除触发分组？"
        } else {
            "放弃未保存的更改？"
        };
        column()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(15.))
            .child(icon("circle-alert", p.danger, 26.))
            .child(label(title, 17., p.ink).font_weight(FontWeight::SEMIBOLD))
            .when(deleting, |v| {
                v.child(
                    label(
                        message(
                            "将删除「{name}」并解除资源关联。仅关联此分组的资源会停用。",
                            &[("name", group)],
                        ),
                        13.,
                        p.sub,
                    )
                    .text_center()
                    .max_w(px(410.))
                    .line_height(px(20.)),
                )
            })
            .child(
                row()
                    .gap(px(8.))
                    .child(button(
                        "cancel-remove-trigger",
                        if deleting { "取消" } else { "继续编辑" },
                        false,
                        p,
                        c.listener(|s, _, _, c| s.back(c)),
                    ))
                    .child(button(
                        "confirm-remove-trigger",
                        if deleting { "删除" } else { "放弃更改" },
                        true,
                        p.destructive(),
                        c.listener(|s, _, _, c| {
                            if s.confirm {
                                s.save(true, c);
                            } else {
                                s.discard_changes(c);
                            }
                        }),
                    )),
            )
    }
}

impl Render for Picker {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        if std::mem::take(&mut self.regain_focus) {
            w.focus(&self.focus);
        }
        let root = column()
            .size_full()
            .min_h_0()
            .bg(rgb(p.surface))
            .gap(px(13.))
            .when(w.viewport_size().width < px(800.), |v| v.p(px(16.)))
            .track_focus(&self.focus)
            .on_key_down(c.listener(|s, e: &KeyDownEvent, _, c| {
                let key = &e.keystroke;
                if key.modifiers.control
                    && !key.modifiers.shift
                    && !key.modifiers.alt
                    && key.key == "s"
                {
                    c.stop_propagation();
                    s.apply(c);
                }
            }));
        if self.busy {
            return root
                .items_center()
                .justify_center()
                .child(label("正在保存…", 13., p.sub));
        }
        if self.confirm || self.discard {
            return root.child(self.prompt(p, c));
        }
        let title = if let Some(form) = &self.draft {
            if form.original.is_some() {
                "编辑触发分组"
            } else {
                "新建触发分组"
            }
        } else if self.exact {
            "项目安装范围"
        } else {
            "触发分组"
        };
        let head = row()
            .w_full()
            .flex_shrink_0()
            .gap(px(9.))
            .min_h(px(33.))
            .child(label(title, 17., p.ink).font_weight(FontWeight::SEMIBOLD))
            .when(self.draft.is_none(), |v| {
                v.child(label(
                    message(
                        "已选 {count} 项",
                        &[("count", &self.selected.len().to_string())],
                    ),
                    13.,
                    p.sub,
                ))
            });
        let mut actions = row()
            .w_full()
            .flex_shrink_0()
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(p.divider))
            .gap(px(8.));
        let mut page = root.child(head);
        if let Some(form) = &self.draft {
            page = page.child(
                crate::design::scroll_region(
                    &self.form_scroll,
                    column()
                        .id("trigger-rule-scroll")
                        .track_scroll(&self.form_scroll)
                        .pr(px(14.))
                        .w_full()
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .py(px(4.))
                        .child(form.render(self.exact, p, c)),
                )
                .id("trigger-rule-viewport"),
            );
            if form.original.is_some() {
                actions = actions.child(button(
                    "delete-trigger-group",
                    "删除分组",
                    false,
                    p.destructive(),
                    c.listener(|s, _, _, c| {
                        s.confirm = true;
                        s.regain_focus = true;
                        c.notify();
                    }),
                ));
            }
        } else {
            page = page.child(self.group_list(p, c));
            actions = actions.child(widgets::action(
                "new-trigger-group",
                "plus",
                "新建分组",
                false,
                p,
                c.listener(|s, _, w, c| s.edit(None, w, c)),
            ));
        }
        actions = actions
            .child(div().flex_1())
            .child(button(
                "cancel-trigger-edit",
                "取消",
                false,
                p,
                c.listener(|s, _, _, c| s.back(c)),
            ))
            .child(
                button(
                    "apply-trigger-selection",
                    if self.draft.is_some() {
                        "保存"
                    } else {
                        "应用"
                    },
                    true,
                    p,
                    c.listener(|s, _, _, c| s.apply(c)),
                )
                .min_w(px(72.)),
            );
        page.when(!self.notice.is_empty(), |v| {
            v.child(label(
                crate::locale::search_term(&self.notice)
                    .unwrap_or(&self.notice)
                    .to_owned(),
                13.,
                p.danger,
            ))
        })
        .child(actions)
    }
}
