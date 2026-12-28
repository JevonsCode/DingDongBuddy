use super::*;

impl Render for ClipOrganizer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.clear_group_name {
            self.clear_group_name = false;
            self.group_name
                .update(cx, |input, c| input.set_value("", w, c));
        }
        let p = self.appearance.colors(w);
        let mut page = column()
            .size_full()
            .min_h_0()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(12.));
        if self.busy || !self.notice.is_empty() {
            page = page.child(label(
                if self.busy {
                    ui("正在保存…").into()
                } else {
                    self.notice.clone()
                },
                12.,
                if self.busy { p.sub } else { p.danger },
            ));
        }
        if let Some(input) = &self.editor {
            return page.child(self.rule_form(input, p, cx));
        }
        let mut tabs = segment_strip(p);
        for (tab, title) in [(Tab::Groups, "存档分组"), (Tab::Rules, "自动分类规则")] {
            tabs = tabs.child(segment(
                title,
                title,
                self.tab == tab,
                p,
                cx.listener(move |s, _, _, c| {
                    if s.tab != tab && s.allow_switch(c) {
                        s.tab = tab;
                        s.list_scroll.set_offset(Point::default());
                        c.notify();
                    }
                }),
            ));
        }
        page = page.child(row().child(tabs));
        match self.tab {
            Tab::Groups => page.child(self.groups_view(p, w, cx)),
            Tab::Rules => page.child(self.rules_view(p, w, cx)),
        }
    }
}

impl ClipOrganizer {
    fn groups_view(&self, p: Palette, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rename = self.selected_group.is_some();
        let header = row()
            .w_full()
            .flex_none()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.group_name).disabled(self.busy)),
            )
            .when(rename || self.changed(cx), |v| {
                v.child(choice(
                    "cancel-group",
                    "取消",
                    false,
                    p,
                    cx.listener(|s, _, w, c| {
                        if !s.busy {
                            s.edit_group(None, w, c)
                        }
                    }),
                ))
            })
            .child(button(
                "save-group",
                if rename { "重命名" } else { "添加" },
                true,
                p,
                cx.listener(|s, _, _, c| s.save_group(c)),
            ));
        column()
            .min_h_0()
            .flex_1()
            .gap(px(12.))
            .child(header)
            .child(self.list(p, w, cx))
            .into_any_element()
    }

    fn rules_view(&self, p: Palette, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        column()
            .min_h_0()
            .flex_1()
            .gap(px(12.))
            .child(
                row()
                    .w_full()
                    .gap(px(8.))
                    .flex_none()
                    .child(
                        label("按顺序匹配，先匹配的规则生效", 12., p.sub)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(button(
                        "new-rule",
                        "新建规则",
                        true,
                        p,
                        cx.listener(|s, _, w, c| {
                            if s.allow_switch(c) {
                                s.edit_rule(None, w, c)
                            }
                        }),
                    )),
            )
            .when(self.limited > 0, |v| {
                v.child(label(
                    crate::locale::message(
                        "{count} 条记录超出规则匹配预算，仍保留在列表中。",
                        &[("count", &self.limited.to_string())],
                    ),
                    12.,
                    p.sub,
                ))
            })
            .child(self.list(p, w, cx))
            .into_any_element()
    }

    fn list(&self, p: Palette, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let groups = self.tab == Tab::Groups;
        let count = if groups {
            self.groups.len()
        } else {
            self.rules.len()
        };
        if count == 0 {
            return column()
                .items_center()
                .pt(px(56.))
                .gap(px(10.))
                .child(icon(if groups { "folder" } else { "filter" }, p.dim, 24.))
                .child(label(
                    if groups {
                        "暂无分组"
                    } else {
                        "暂无分类规则"
                    },
                    14.,
                    p.sub,
                ))
                .into_any_element();
        }
        let mut card = form_card(p);
        for ix in 0..count {
            let (key, name, status) = if groups {
                let name = self.groups[ix].clone();
                (Confirm::Group(name.clone()), name, None)
            } else {
                let rule = &self.rules[ix];
                let name = rule.display_name();
                let title = if name == rule.name {
                    name.to_owned()
                } else {
                    crate::locale::search_term(name).unwrap_or(name).to_string()
                };
                (Confirm::Rule(rule.id.clone()), title, Some(rule.enabled))
            };
            let confirm = self.confirm.as_ref() == Some(&key);
            let line = row()
                .w_full()
                .min_h(px(48.))
                .gap(px(5.))
                .child(icon(
                    if groups { "folder" } else { "list-filter" },
                    p.sub,
                    16.,
                ))
                .child(
                    label(name, 14., p.ink)
                        .ml(px(4.))
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .when_some(status, |v, on| {
                    v.child(
                        label(
                            if on { "已启用" } else { "已停用" },
                            12.,
                            if on { p.success } else { p.sub },
                        )
                        .mr(px(3.)),
                    )
                });
            let mut item = column()
                .w_full()
                .px(px(14.))
                .when(ix > 0, |v| v.border_t_1().border_color(rgb(p.border)));
            if confirm {
                item = item.child(line).child(
                    column()
                        .gap(px(10.))
                        .pb(px(12.))
                        .child(label(
                            if groups {
                                "仅属于此分组的存档也会删除。"
                            } else {
                                "删除这条分类规则？"
                            },
                            13.,
                            p.danger,
                        ))
                        .child(
                            row()
                                .justify_end()
                                .gap(px(6.))
                                .child(button(
                                    "stop-delete",
                                    "取消",
                                    false,
                                    p,
                                    cx.listener(|s, _, _, c| {
                                        s.confirm = None;
                                        c.notify()
                                    }),
                                ))
                                .child(button(
                                    "confirm-delete",
                                    "确认删除",
                                    true,
                                    p.destructive(),
                                    cx.listener(|s, _, _, c| s.delete_confirmed(c)),
                                )),
                        ),
                );
            } else {
                let mut line = line.child(tile(
                    ("organizer-edit", ix),
                    "edit",
                    if groups { "重命名" } else { "编辑" },
                    p.sub,
                    p.surface,
                    p,
                    cx.listener(move |s, _, w, c| {
                        if !s.allow_switch(c) {
                            return;
                        }
                        if groups {
                            s.edit_group(s.groups.get(ix).cloned(), w, c)
                        } else {
                            s.edit_rule(s.rules.get(ix).cloned(), w, c)
                        }
                    }),
                ));
                for (delta, glyph, tip, enabled) in [
                    (-1, "arrow-up", "上移", ix > 0),
                    (1, "arrow-down", "下移", ix + 1 < count),
                ] {
                    if enabled {
                        line = line.child(tile(
                            (glyph, ix),
                            glyph,
                            tip,
                            p.sub,
                            p.surface,
                            p,
                            cx.listener(move |s, _, _, c| {
                                if !s.allow_switch(c) {
                                    return;
                                }
                                if groups {
                                    if let Some(name) = s.groups.get(ix).cloned() {
                                        s.run(Change::MoveGroup(name, delta), c)
                                    }
                                } else {
                                    s.move_rule(ix, delta, c)
                                }
                            }),
                        ));
                    } else {
                        line = line.child(
                            row()
                                .size(px(30.))
                                .flex_none()
                                .justify_center()
                                .opacity(0.32)
                                .child(icon(glyph, p.sub, 16.)),
                        );
                    }
                }
                item = item.child(line.child(tile(
                    ("organizer-delete", ix),
                    "delete",
                    "删除",
                    p.sub,
                    p.surface,
                    p,
                    cx.listener(move |s, _, _, c| {
                        if s.allow_switch(c) {
                            s.confirm = Some(key.clone());
                            c.notify();
                        }
                    }),
                )));
            }
            card = card.child(crate::panel::focus_group(
                item,
                ("organizer-focus", ix),
                &self.list_scroll,
                w,
                cx,
            ));
        }
        scroll_region(
            &self.list_scroll,
            column()
                .id(if groups {
                    "group-scroll"
                } else {
                    "rule-scroll"
                })
                .min_h_0()
                .flex_1()
                .pr(px(10.))
                .track_scroll(&self.list_scroll)
                .overflow_y_scroll()
                .child(card),
        )
        .into_any_element()
    }

    fn delete_confirmed(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match self.confirm.take() {
            Some(Confirm::Group(name)) => self.run(Change::DeleteGroup(name), cx),
            Some(Confirm::Rule(id)) => {
                let mut rules = self.rules.clone();
                rules.retain(|r| r.id != id);
                self.run(Change::Rules(rules), cx)
            }
            _ => {}
        }
    }

    fn rule_form(&self, editor: &RuleInputs, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let field = |caption: &'static str, input: &Entity<InputState>| {
            column()
                .w_full()
                .min_w_0()
                .gap(px(5.))
                .child(label(caption, 13., p.sub))
                .child(Input::new(input).disabled(self.busy))
        };
        let mut controls =
            column()
                .w_full()
                .flex_none()
                .gap(px(11.))
                .child(field("分类名称", &editor.name))
                .child(field("内容正则表达式", &editor.content))
                .child(field("来源正则表达式", &editor.source))
                .child(label(
                    "高级正则每次最多处理 16 KiB，回溯上限为 2,048 次。",
                    12.,
                    p.sub,
                ))
                .child(
                    row()
                        .w_full()
                        .gap(px(10.))
                        .child(field("最少字符", &editor.min))
                        .child(field("最多字符", &editor.max)),
                )
                .child(label("内容类型（可多选，留空匹配全部）", 13., p.sub))
                .child(row().flex_wrap().gap(px(4.)).children(
                    KINDS.iter().copied().enumerate().map(|(ix, kind)| {
                        let selected = editor.draft.kinds.iter().any(|k| k == kind);
                        focusable_control(row().id(("capture-kind", ix)), p)
                            .h(px(30.))
                            .px(px(6.))
                            .gap(px(6.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .hover(move |v| v.bg(rgb(p.field)))
                            .child(check_mark(selected, p))
                            .child(label(
                                kind_name(kind),
                                13.,
                                if selected { p.accent } else { p.ink },
                            ))
                            .on_click(cx.listener(move |s, _, _, c| {
                                if !s.busy
                                    && let Some(editor) = &mut s.editor
                                {
                                    s.confirm = None;
                                    let kinds = &mut editor.draft.kinds;
                                    if kinds.iter().any(|v| v == kind) {
                                        kinds.retain(|v| v != kind)
                                    } else {
                                        kinds.push(kind.into())
                                    }
                                    c.notify();
                                }
                            }))
                    }),
                ));
        let switches = row()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap(px(8.))
            .children(
                [
                    ("启用", editor.draft.enabled),
                    ("区分大小写", editor.draft.case_sensitive),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (text, on))| {
                    row()
                        .gap(px(8.))
                        .child(label(text, 13., p.ink))
                        .child(switch_control(
                            ("toggle-rule", index),
                            on,
                            p,
                            cx.listener(move |s, _, _, c| {
                                if !s.busy
                                    && let Some(e) = &mut s.editor
                                {
                                    s.confirm = None;
                                    let value = if index == 0 {
                                        &mut e.draft.enabled
                                    } else {
                                        &mut e.draft.case_sensitive
                                    };
                                    *value = !*value;
                                    c.notify();
                                }
                            }),
                        ))
                }),
            );
        controls = controls.child(switches);
        let footer = if self.confirm == Some(Confirm::DiscardRule) {
            column()
                .gap(px(8.))
                .child(label("放弃未保存的更改？", 14., p.ink))
                .child(
                    row()
                        .justify_end()
                        .gap(px(8.))
                        .child(button(
                            "abandon-rule",
                            "放弃更改",
                            false,
                            p.destructive(),
                            cx.listener(|s, _, _, c| s.cancel_rule(c)),
                        ))
                        .child(button(
                            "continue-rule",
                            "继续编辑",
                            true,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.confirm = None;
                                c.notify()
                            }),
                        )),
                )
        } else {
            row()
                .justify_end()
                .gap(px(8.))
                .child(button(
                    "cancel-rule",
                    "取消",
                    false,
                    p,
                    cx.listener(|s, _, _, c| s.cancel_rule(c)),
                ))
                .child(button(
                    "save-rule",
                    "保存规则",
                    true,
                    p,
                    cx.listener(|s, _, _, c| s.save_rule(c)),
                ))
        };
        column()
            .min_h_0()
            .flex_1()
            .gap(px(12.))
            .child(scroll_region(
                &self.form_scroll,
                column()
                    .id("rule-input-scroll")
                    .track_scroll(&self.form_scroll)
                    .pr(px(10.))
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(controls),
            ))
            .child(footer.flex_none())
            .into_any_element()
    }
}
