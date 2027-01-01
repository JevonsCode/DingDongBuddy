use super::*;
use crate::locale::{message, ui};
impl ClipboardWorkspace {
    fn choose_group(&mut self, value: String, c: &mut Context<Self>) {
        let next = if self.category == value {
            String::new()
        } else {
            value
        };
        self.set_scope(next);
        self.reload_from_top(false, c);
    }
    fn set_scope(&mut self, next: String) {
        if let Err(error) = GroupView::Manager.remember(&self.store, &self.category, &next) {
            self.notice = error.to_string();
        }
        self.category = next;
    }
    fn header(&self, p: Palette, w: &Window, c: &mut Context<Self>) -> AnyElement {
        let list = self.list.read(c);
        let count = list.len;
        let has_more = list.has_more();
        let selected = self.marked.len();
        let label_all = if count > 0 && selected == count {
            "取消全选"
        } else if has_more {
            "选择已加载项"
        } else {
            "全选"
        };
        let mut rules = row()
            .id("manager-clip-category-strip")
            .min_w_0()
            .flex_1()
            .gap(px(4.))
            .overflow_x_scroll()
            .child(
                choice(
                    "manager-clip-all",
                    "全部",
                    self.rule_id.is_empty(),
                    p,
                    c.listener(|s, _, _, c| {
                        s.rule_id.clear();
                        s.reload_from_top(false, c);
                    }),
                )
                .tab_index(0)
                .flex_shrink_0(),
            );
        for (ix, rule) in self.rules.iter().filter(|r| r.enabled).enumerate() {
            let id = rule.id.clone();
            rules = rules.child(
                choice(
                    ("manager-clip-rule", ix),
                    rule.display_name().to_owned(),
                    self.rule_id == id,
                    p,
                    c.listener(move |s, _, _, c| {
                        s.rule_id = id.clone();
                        s.reload_from_top(false, c);
                    }),
                )
                .tab_index(0)
                .flex_shrink_0(),
            );
        }
        let archive = !self.category.is_empty();
        let mut groups = row()
            .id("manager-clip-group-strip")
            .min_w_0()
            .w_full()
            .gap(px(5.))
            .overflow_x_scroll()
            .child(label("分组", 12., p.sub).flex_shrink_0().pr(px(4.)));
        for (ix, group) in self.groups.iter().enumerate() {
            let key = format!(":group:{group}");
            let owner = self.owner.clone();
            let focus = self.focus.clone();
            let group = group.clone();
            groups = groups.child(
                choice(
                    ("manager-clip-group", ix),
                    group.clone(),
                    self.category == key,
                    p,
                    c.listener(move |s, _, _, c| s.choose_group(key.clone(), c)),
                )
                .tab_index(0)
                .flex_shrink_0()
                .context_menu(move |menu, _, _| {
                    crate::clip_group_menu::menu(
                        menu.action_context(focus.clone()),
                        &group,
                        &owner,
                        p,
                    )
                }),
            );
        }
        let source_title = match self.picked.len() {
            0 => ui("全部来源").to_owned(),
            1 => self.picked.first().unwrap().clone(),
            n => message("{count} 个来源", &[("count", &n.to_string())]),
        };
        let weak = c.weak_entity();
        let copies_first = self.copies_first;
        let sort = Button::new("manager-sort")
            .ghost()
            .child(
                row()
                    .gap(px(6.))
                    .child(icon("arrow-down-up", p.sub, 16.))
                    .child(label(
                        if copies_first {
                            "按次数排序"
                        } else {
                            "默认排序"
                        },
                        13.,
                        p.ink,
                    )),
            )
            .dropdown_menu_with_anchor(Corner::TopRight, move |mut menu, _, _| {
                for (copies, name) in [(false, "默认排序"), (true, "按次数排序")] {
                    let owner = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(ui(name))
                            .checked(copies == copies_first)
                            .on_click(move |_, _, c| {
                                let _ = owner.update(c, |s, c| {
                                    s.copies_first = copies;
                                    s.reload_from_top(false, c);
                                });
                            }),
                    );
                }
                menu
            });
        let total = format!("{count}{}", if has_more { "+" } else { "" });
        column()
            .gap(px(14.))
            .w_full()
            .flex_shrink_0()
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(widgets::heading("剪贴板", p))
                    .child(label(
                        message("{count} 个结果", &[("count", &total)]),
                        13.,
                        p.sub,
                    ))
                    .child(div().flex_1())
                    .child(
                        widgets::action(
                            "manager-clip-archives",
                            "archive",
                            "永久归档",
                            false,
                            p,
                            c.listener(|s, _, _, c| s.choose_group(":archive".into(), c)),
                        )
                        .when(archive, |v| v.bg(rgb(p.selection))),
                    )
                    .child(widgets::action(
                        "manager-clip-rules",
                        "settings",
                        "管理分类",
                        false,
                        p,
                        c.listener(|_, _, _, c| c.emit(ManageCategories)),
                    )),
            )
            .child(
                row()
                    .mt(px(4.))
                    .gap(px(10.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(search_input(&self.input, p, c)),
                    )
                    .when(!self.sources.is_empty(), |v| {
                        v.child(
                            row()
                                .id("manager-clip-source")
                                .tab_index(0)
                                .h(px(34.))
                                .max_w(px(185.))
                                .px(px(10.))
                                .gap(px(7.))
                                .rounded(px(9.))
                                .cursor_pointer()
                                .when(self.source_open || !self.picked.is_empty(), |v| {
                                    v.bg(rgb(p.selection))
                                })
                                .hover(move |v| v.bg(rgb(p.field)))
                                .focus(move |v| v.bg(rgb(p.selection)))
                                .child(icon("filter", p.sub, 16.))
                                .child(
                                    label(source_title, 13., p.ink)
                                        .min_w_0()
                                        .line_clamp(1)
                                        .text_ellipsis(),
                                )
                                .child(icon("chevron-down", p.sub, 14.))
                                .on_click(c.listener(|s, _, w, c| {
                                    s.source_open = !s.source_open;
                                    if s.source_open {
                                        s.source_input.update(c, |i, c| i.focus(w, c));
                                    }
                                    c.notify();
                                })),
                        )
                    })
                    .child(sort),
            )
            .when(self.source_open, |v| v.child(self.source_picker(p, c)))
            .child(
                row()
                    .gap(px(10.))
                    .child(rules)
                    .when(self.computer.visible(), |v| {
                        v.child(self.computer.picker(p, w, c, |s, id, c| {
                            s.computer.selected = id;
                            s.source_open = false;
                            s.reload_from_top(false, c);
                        }))
                    })
                    .when(count > 0, |v| {
                        v.child(
                            button(
                                "manager-clip-select-loaded",
                                label_all,
                                false,
                                p,
                                c.listener(|s, _, _, c| s.select_loaded(c)),
                            )
                            .tab_index(0),
                        )
                    }),
            )
            .when(!self.groups.is_empty(), |v| v.child(groups))
            .child(div().w_full().h(px(1.)).bg(rgb(p.divider)))
            .into_any_element()
    }
    fn source_picker(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let needle = self.source_query.trim().to_lowercase();
        let mut options = column()
            .id("manager-clip-source-options")
            .track_scroll(&self.sources_scroll)
            .w_full()
            .min_h_0()
            .h_full()
            .max_h(px(128.))
            .overflow_y_scroll()
            .gap(px(2.));
        let mut visible = 0;
        for (ix, name) in self
            .sources
            .iter()
            .enumerate()
            .filter(|(_, s)| s.to_lowercase().contains(&needle))
        {
            let key = name.clone();
            let active = self.picked.contains(name);
            visible += 1;
            options = options.child(
                focusable_control(row().id(("manager-clip-source-option", ix)), p)
                    .w_full()
                    .flex_shrink_0()
                    .h(px(31.))
                    .px(px(6.))
                    .rounded(px(7.))
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.surface)))
                    .focus(move |v| v.bg(rgb(p.selection)))
                    .child(check_mark(active, p))
                    .child(
                        label(name.clone(), 12., p.ink)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .on_click(c.listener(move |s, _, _, c| {
                        if !s.picked.insert(key.clone()) {
                            s.picked.remove(&key);
                        }
                        s.reload_from_top(false, c);
                    })),
            );
        }
        if visible == 0 {
            options = options.child(row().h(px(32.)).px(px(6.)).child(label(
                "没有匹配的来源",
                12.,
                p.sub,
            )));
        }
        column()
            .p(px(10.))
            .gap(px(6.))
            .rounded(px(12.))
            .bg(rgb(p.bg))
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(search_input(&self.source_input, p, c)),
                    )
                    .child(button(
                        "manager-clip-source-clear",
                        "清除选择",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            s.picked.clear();
                            s.reload_from_top(false, c);
                        }),
                    ))
                    .child(button(
                        "manager-clip-source-done",
                        "完成",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            s.source_open = false;
                            c.notify();
                        }),
                    )),
            )
            .child(
                fixed_scroll_region(
                    &self.sources_scroll,
                    options,
                    px((visible * 33).clamp(32, 128) as f32),
                )
                .id("clip-source-viewport"),
            )
            .into_any_element()
    }
    fn selection_bar(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        row()
            .min_h(px(52.))
            .px(px(14.))
            .gap(px(10.))
            .rounded(px(12.))
            .bg(rgb(p.bg))
            .child(
                label(
                    message(
                        "已选 {count} 项",
                        &[("count", &self.marked.len().to_string())],
                    ),
                    13.,
                    p.ink,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(div().flex_1())
            .child(button(
                "manager-clip-clear",
                "清除选择",
                false,
                p,
                c.listener(|s, _, _, c| s.clear_selection(c)),
            ))
            .child(button(
                "manager-clip-bulk-archive",
                "归档",
                false,
                p,
                c.listener(|s, _, w, c| s.modal(Dialog::Archive, w, c)),
            ))
            .child(button(
                "manager-clip-bulk-delete",
                "删除",
                false,
                p.destructive(),
                c.listener(|s, _, w, c| s.modal(Dialog::Delete, w, c)),
            ))
            .into_any_element()
    }
    fn dialog_view(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let deleting = matches!(self.dialog, Some(Dialog::Delete));
        let mut card = column()
            .w(px(400.))
            .max_h(px(530.))
            .min_h_0()
            .p(px(24.))
            .gap(px(16.))
            .rounded(px(18.))
            .bg(rgb(p.surface))
            .shadow_md()
            .child(icon(
                if deleting { "delete" } else { "archive" },
                if deleting { p.danger } else { p.accent },
                24.,
            ))
            .child(
                label(
                    if deleting {
                        "删除所选条目？"
                    } else {
                        "永久归档"
                    },
                    18.,
                    p.ink,
                )
                .font_weight(FontWeight::SEMIBOLD),
            );
        card = card.child(label(
            message(
                "已选 {count} 项",
                &[("count", &self.marked.len().to_string())],
            ),
            13.,
            p.sub,
        ));
        if !deleting {
            let mut choices = column()
                .id("manager-archive-group-choices")
                .track_scroll(&self.groups_scroll)
                .w_full()
                .h_full()
                .max_h(px(190.))
                .min_h_0()
                .overflow_y_scroll()
                .gap(px(3.));
            for (ix, group) in self.groups.iter().enumerate() {
                let key = group.clone();
                let selected = self.group_picks.contains(group);
                choices = choices.child(
                    focusable_control(row().id(("manager-grp-option", ix)), p)
                        .w_full()
                        .flex_shrink_0()
                        .gap(px(6.))
                        .h(px(27.))
                        .cursor_pointer()
                        .child(check_mark(selected, p))
                        .child(
                            label(group.clone(), 13., p.ink)
                                .min_w_0()
                                .flex_1()
                                .truncate(),
                        )
                        .on_click(c.listener(move |s, _, _, c| {
                            if !s.group_picks.insert(key.clone()) {
                                s.group_picks.remove(&key);
                            }
                            c.notify();
                        })),
                );
            }
            card = card
                .when(!self.groups.is_empty(), |v| {
                    v.child(
                        fixed_scroll_region(
                            &self.groups_scroll,
                            choices,
                            px((self.groups.len() * 30).min(190) as f32),
                        )
                        .id("archive-groups-viewport"),
                    )
                })
                .child(Input::new(&self.group_input));
        }
        card = card
            .when(!self.notice.is_empty(), |v| {
                v.child(widgets::error(&self.notice, p))
            })
            .child(
                row()
                    .gap(px(6.))
                    .justify_end()
                    .child(button(
                        "manager-clip-bulk-cancel",
                        "取消",
                        false,
                        p,
                        c.listener(|s, _, w, c| {
                            s.handle_escape(c);
                            w.focus(&s.focus);
                        }),
                    ))
                    .child(button(
                        "manager-clip-bulk-confirm",
                        if self.busy {
                            "处理中…"
                        } else if deleting {
                            "删除"
                        } else {
                            "归档"
                        },
                        true,
                        if deleting { p.destructive() } else { p },
                        c.listener(|s, _, _, c| s.mutate(c)),
                    )),
            );
        column()
            .size_full()
            .min_h_0()
            .track_focus(&self.focus)
            .items_center()
            .justify_center()
            .bg(rgb(p.bg))
            .child(card)
            .into_any_element()
    }
}
impl Render for ClipboardWorkspace {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let language = crate::locale::language_code();
        if language != self.language {
            self.language = language;
            for (field, hint) in [
                (&self.input, "搜索剪贴板"),
                (&self.group_input, "新分组名称"),
                (&self.source_input, "搜索来源"),
            ] {
                field.update(c, |input, c| {
                    input.set_placeholder(crate::locale::ui(hint), w, c)
                });
            }
        }
        let p = self.appearance.colors(w);
        if self.dialog.is_some() {
            return self.dialog_view(p, c);
        }
        let model = self.list.read(c);
        let size = model.len;
        let list = if let Some(error) = &model.error {
            widgets::error(error, p).into_any_element()
        } else if size == 0 {
            let filtered = !self.category.is_empty()
                || !self.rule_id.is_empty()
                || !self.search.is_empty()
                || !self.computer.selected.is_empty()
                || !self.picked.is_empty();
            if model.loading {
                div().flex_1().into_any_element()
            } else if filtered {
                widgets::empty_state("search", "没有匹配的条目", p.accent, p.selection, p)
                    .child(button(
                        "manager-clip-reset",
                        "清除搜索和筛选",
                        false,
                        p,
                        c.listener(|s, _, w, c| {
                            s.set_scope(String::new());
                            s.rule_id.clear();
                            s.picked.clear();
                            s.computer.selected.clear();
                            s.search.clear();
                            s.source_open = false;
                            s.input.update(c, |i, c| i.set_value("", w, c));
                            s.source_input.update(c, |i, c| i.set_value("", w, c));
                            s.reload_from_top(false, c);
                        }),
                    ))
                    .into_any_element()
            } else {
                widgets::empty_state("clipboard", "暂无剪贴板记录", p.accent, p.selection, p)
                    .child(label("找回复制过的文字、图片、链接和文件路径，分类、预览、复用，也能保存常用内容。", 13., p.sub)
                        .max_w(px(410.)).text_center())
                    .into_any_element()
            }
        } else {
            let top = (-f32::from(self.scroll.0.borrow().base_handle.offset().y)
                / widgets::ROW_HEIGHT)
                .max(0.) as usize;
            let records = uniform_list(
                "manager-clipboard-records",
                size,
                c.processor(move |s, range: std::ops::Range<usize>, _, c| {
                    s.list
                        .update(c, |v, c| v.ensure_visible(range.start, range.end, c));
                    range
                        .map(|i| {
                            let item = s.list.read(c).get_shared(i);
                            match item {
                                Some(item) => s.clip_row(i, item, p, c),
                                None => div().h(px(widgets::ROW_HEIGHT)).into_any_element(),
                            }
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .with_width_from_item(Some(top.min(size.saturating_sub(1))))
            .track_scroll(self.scroll.clone())
            .h_full()
            .min_h_0()
            .flex_1();
            scroll_region(&self.scroll, records)
                .id("clip-records-viewport")
                .into_any_element()
        };
        column()
            .size_full()
            .min_w_0()
            .min_h_0()
            .px(px(widgets::GUTTER))
            .pt(px(24.))
            .pb(px(18.))
            .child(self.header(p, w, c))
            .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                if e.keystroke.modifiers.control && e.keystroke.key == "f" {
                    s.input.update(c, |i, c| i.focus(w, c));
                    c.stop_propagation();
                }
            }))
            .when(!self.notice.is_empty(), |v| {
                v.child(
                    widgets::error(&self.notice, p)
                        .w_full()
                        .flex_shrink_0()
                        .px(px(12.))
                        .py(px(8.))
                        .bg(rgb(p.field))
                        .border_b_1()
                        .border_color(rgb(p.divider)),
                )
            })
            .child(
                column()
                    .id("manager-clip-list-focus")
                    .track_focus(&self.focus)
                    .tab_index(0)
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| s.key(e, w, c)))
                    .child(list),
            )
            .when(!self.marked.is_empty(), |v| {
                v.child(self.selection_bar(p, c))
            })
            .into_any_element()
    }
}
