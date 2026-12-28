use super::*;
use crate::locale::{message, ui};
use crate::resource_transfer::TransferAction;
use widgets::{GUTTER, action, heading};

impl Facets {
    fn count(&self) -> usize {
        usize::from(!self.project.is_empty())
            + usize::from(!self.agent.is_empty())
            + usize::from(self.issues)
    }
}

impl ResourceManager {
    fn actions(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let selected = self.marked.len() > 0;
        let import = Button::new("manager-import")
            .ghost()
            .child(
                row()
                    .gap(px(6.))
                    .child(label("导入与导出", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(icon("chevron-down", p.sub, 15.)),
            )
            .dropdown_menu_with_anchor(Corner::TopRight, move |menu, _, _| {
                let from_file = weak.clone();
                let from_link = weak.clone();
                let from_skill = weak.clone();
                let history = weak.clone();
                let export = weak.clone();
                menu.item(
                    PopupMenuItem::new(ui("导入 JSON 文件")).on_click(move |_, _, c| {
                        let _ = from_file
                            .update(c, |s, c| s.start_transfer(TransferAction::ImportFile, c));
                    }),
                )
                .item(
                    PopupMenuItem::new(ui("从链接导入")).on_click(move |_, _, c| {
                        let _ = from_link
                            .update(c, |s, c| s.start_transfer(TransferAction::ImportLink, c));
                    }),
                )
                .item(
                    PopupMenuItem::new(ui("导入 Skill")).on_click(move |_, _, c| {
                        let _ = from_skill.update(c, |s, c| {
                            s.new_skill = true;
                            s.skill_key = None;
                            c.notify();
                        });
                    }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(ui(if selected {
                        "导出所选"
                    } else {
                        "导出 JSON"
                    }))
                    .on_click(move |_, _, c| {
                        let _ = export
                            .update(c, |s, c| s.start_transfer(TransferAction::Export(None), c));
                    }),
                )
                .item(PopupMenuItem::new(ui("导入历史")).on_click(move |_, _, c| {
                    let _ = history.update(c, |s, c| s.start_transfer(TransferAction::History, c));
                }))
            });
        row()
            .gap(px(6.))
            .child(
                action(
                    "manager-inbox",
                    "inbox",
                    "收件箱",
                    false,
                    p,
                    cx.listener(|s, _, _, c| s.start_transfer(TransferAction::Inbox, c)),
                )
                .when(self.inbox_count > 0, |v| {
                    v.child(tag(self.inbox_count.to_string(), p.accent, p.selection))
                }),
            )
            .child(import)
            .child(action(
                "manager-new",
                "plus",
                "新建资源",
                true,
                p,
                cx.listener(|s, _, w, c| s.edit_resource(None, w, c)),
            ))
            .into_any_element()
    }

    pub(super) fn reset_filters(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.kind = ":configurable";
        self.facets = Facets::default();
        self.search.clear();
        self.input.update(c, |v, c| v.set_value("", w, c));
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.load(false, c);
    }

    fn search_bar(&self, width: f32, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut kinds = segment_strip(p).flex_shrink_0();
        for (id, title) in [
            (":configurable", "全部"),
            ("prompt", "Prompt"),
            ("skill", "Skill"),
            ("mcp", "MCP"),
            (":configurable-pinned", "已置顶"),
        ] {
            let selected = self.kind == id;
            kinds = kinds.child(
                segment(
                    SharedString::from(format!("manager-kind-{id}")),
                    title,
                    selected,
                    p,
                    cx.listener(move |s, _, w, c| {
                        let next = if selected && id == ":configurable-pinned" {
                            ":configurable"
                        } else {
                            id
                        };
                        if s.kind != next {
                            s.kind = next;
                            w.focus(&s.list_focus);
                            s.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                            s.load(false, c);
                        }
                    }),
                )
                .tab_index(0)
                .h(px(30.))
                .focus(move |v| v.bg(rgb(p.selection))),
            );
        }
        let count = self.facets.count();
        let active = self.facets.open || count > 0;
        let search = row()
            .gap(px(8.))
            .min_w_0()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(search_input(&self.input, p, cx)),
            )
            .child(
                action(
                    "manager-filters",
                    "filter",
                    "筛选",
                    false,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.facets.open = !s.facets.open;
                        if s.facets.open {
                            s.read_facets();
                        }
                        c.notify();
                    }),
                )
                .when(active, |v| v.bg(rgb(p.selection)))
                .when(count > 0, |v| {
                    v.child(label(count.to_string(), 13., p.accent).font_weight(FontWeight::BOLD))
                }),
            );
        if width < 655. {
            column()
                .gap(px(10.))
                .child(search)
                .child(row().child(kinds))
                .into_any_element()
        } else {
            row()
                .w_full()
                .gap(px(20.))
                .child(kinds)
                .child(search.flex_1())
                .into_any_element()
        }
    }

    fn advanced_filters(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        row()
            .gap(px(9.))
            .flex_wrap()
            .child(self.facet_menu(true, cx))
            .child(self.facet_menu(false, cx))
            .child(
                row()
                    .id("manager-errors")
                    .tab_index(0)
                    .gap(px(7.))
                    .px(px(7.))
                    .h(px(30.))
                    .rounded(px(8.))
                    .hover(move |v| v.bg(rgb(p.bg)))
                    .focus(move |v| v.bg(rgb(p.selection)))
                    .cursor_pointer()
                    .child(check_mark(self.facets.issues, p))
                    .child(label("仅看异常", 13., p.ink))
                    .on_click(cx.listener(|s, _, _, c| {
                        s.facets.issues = !s.facets.issues;
                        s.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                        s.load(false, c);
                    })),
            )
            .when(self.facets.count() > 0, |v| {
                v.child(button(
                    "manager-reset-facets",
                    "重置",
                    false,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.facets.project.clear();
                        s.facets.agent.clear();
                        s.facets.issues = false;
                        s.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                        s.load(false, c);
                    }),
                ))
            })
            .into_any_element()
    }

    fn hidden_marks(&self) -> Option<String> {
        let hidden = self.marked.len().saturating_sub(self.matched_marks?);
        (hidden > 0).then(|| message("含 {count} 项隐藏结果", &[("count", &hidden.to_string())]))
    }

    fn bulk_actions(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let count = self.marked.len();
        row()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .gap(px(6.))
            .rounded(px(12.))
            .bg(rgb(p.bg))
            .px(px(10.))
            .py(px(9.))
            .child(
                column()
                    .pl(px(6.))
                    .min_w(px(102.))
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        label(
                            message("已选 {count} 项", &[("count", &count.to_string())]),
                            13.,
                            p.ink,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when_some(self.hidden_marks(), |v, text| {
                        v.child(label(text, 12., p.sub))
                    }),
            )
            .child(button(
                "manager-selected-clear",
                "清除选择",
                false,
                p,
                cx.listener(|s, _, _, c| {
                    s.marked.clear();
                    s.refresh_counts(c);
                    c.notify();
                }),
            ))
            .child(button(
                "manager-selected-export",
                "导出所选",
                false,
                p,
                cx.listener(|s, _, _, c| s.start_transfer(TransferAction::Export(None), c)),
            ))
            .child(button(
                "manager-selected-send",
                "发送到电脑",
                false,
                p,
                cx.listener(|s, _, _, c| {
                    if let Some(owner) = s.owner.upgrade() {
                        let devices = owner.read(c).status.devices.clone();
                        s.start_transfer(TransferAction::Send(s.marked.ordered(), devices), c)
                    }
                }),
            ))
            .child(button(
                "manager-selected-delete",
                "删除所选",
                false,
                p.destructive(),
                cx.listener(|s, _, _, c| s.review_removal(c)),
            ))
            .into_any_element()
    }

    fn list_key(&mut self, e: &KeyDownEvent, w: &mut Window, c: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if e.keystroke.modifiers.control && key == "f" {
            self.input.update(c, |i, c| i.focus(w, c));
            c.stop_propagation();
            return;
        }
        let count = self.list.read(c).len;
        if count == 0 {
            return;
        }
        if key == "down" && self.input.read(c).focus_handle(c).is_focused(w) {
            w.focus(&self.list_focus);
            self.active_row = None;
        }
        if !self.list_focus.is_focused(w) {
            return;
        }
        let current = self.active_row.unwrap_or(0).min(count - 1);
        match key {
            "a" if e.keystroke.modifiers.control => self.mark_visible(c),
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                let Some(next) = widgets::list_target(&self.scroll, key, self.active_row, count)
                else {
                    return;
                };
                self.active_row = Some(next);
                self.scroll.scroll_to_item(next, ScrollStrategy::Center);
            }
            "enter" | "space" | " " => {
                if let Some(item) = self.list.read(c).get(current).cloned() {
                    if key == "enter" {
                        self.show_resource(item, w, c);
                    } else {
                        self.active_row = Some(current);
                        self.marked.flip(&item.id);
                        self.refresh_counts(c);
                    }
                }
            }
            _ => return,
        }
        c.stop_propagation();
        c.notify();
    }

    pub(super) fn library(
        &mut self,
        w: &mut Window,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = f32::from(w.viewport_size().width) - self.sidebar_width(w) - GUTTER * 2.;
        let cols = Columns::for_width(width);
        if std::mem::take(&mut self.focus_list_on_render) {
            w.focus(&self.list_focus);
        }
        let title = row()
            .gap(px(12.))
            .min_w_0()
            .child(heading("资源库", p))
            .child(
                label(
                    message("{count} 个结果", &[("count", &self.total.to_string())]),
                    13.,
                    p.sub,
                )
                .whitespace_nowrap(),
            );
        let header = if width < 570. {
            column()
                .gap(px(10.))
                .child(title)
                .child(self.actions(p, cx))
                .into_any_element()
        } else {
            row()
                .gap(px(8.))
                .justify_between()
                .child(title)
                .child(self.actions(p, cx))
                .into_any_element()
        };
        column()
            .size_full()
            .min_h_0()
            .min_w_0()
            .px(px(GUTTER))
            .pt(px(24.))
            .pb(px(18.))
            .gap(px(18.))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, c| s.list_key(e, w, c)))
            .child(header)
            .child(self.search_bar(width, p, cx))
            .when(self.facets.open, |v| v.child(self.advanced_filters(p, cx)))
            .child(
                column()
                    .flex_1()
                    .min_h_0()
                    .when(self.list.read(cx).len > 0, |v| {
                        v.child(cols.header(
                            p,
                            widgets::select_all(
                                "manager-select-all",
                                self.total,
                                self.matched_marks.unwrap_or_default(),
                                p,
                                cx.listener(|s, _, w, c| {
                                    w.focus(&s.list_focus);
                                    s.mark_visible(c);
                                }),
                            ),
                        ))
                    })
                    .child(
                        column()
                            .id("manager-list-focus")
                            .track_focus(&self.list_focus)
                            .tab_index(0)
                            .flex_1()
                            .min_h_0()
                            .child(self.master(p, cols, cx)),
                    ),
            )
            .when(self.marked.len() > 0, |v| v.child(self.bulk_actions(p, cx)))
            .into_any_element()
    }

    pub(super) fn confirmation(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let deleting = self.confirm_delete.is_some();
        let body = if let Some(review) = &self.confirm_delete {
            crate::locale::message(
                "将删除所选的 {count} 项资源。",
                &[("count", &review.ids.len().to_string())],
            )
        } else {
            crate::locale::ui("当前编辑尚未保存，离开此页面将放弃这些更改。").to_owned()
        };
        column()
            .size_full()
            .bg(rgb(p.bg))
            .items_center()
            .justify_center()
            .child(
                column()
                    .w(px(420.))
                    .max_w_full()
                    .flex_shrink_0()
                    .gap(px(16.))
                    .p(px(24.))
                    .rounded(px(18.))
                    .shadow_md()
                    .child(icon(
                        if deleting { "delete" } else { "circle-alert" },
                        p.danger,
                        24.,
                    ))
                    .bg(rgb(p.surface))
                    .child(
                        label(
                            if deleting {
                                "删除所选资源？"
                            } else {
                                "放弃未保存的更改？"
                            },
                            17.,
                            p.ink,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        column()
                            .w_full()
                            .flex_shrink_0()
                            .gap(px(6.))
                            .child(label(body, 13., p.sub))
                            .when_some(self.confirm_delete.as_ref(), |v, review| {
                                let hidden = self.hidden_marks().or_else(|| {
                                    self.matched_marks.is_none().then(|| {
                                        crate::locale::ui("筛选外的已选项也会删除。").to_owned()
                                    })
                                });
                                v.when_some(review.title(), |v, title| {
                                    v.child(
                                        label(title.to_owned(), 14., p.ink)
                                            .w_full()
                                            .flex_shrink_0()
                                            .line_clamp(2)
                                            .text_ellipsis(),
                                    )
                                })
                                .when_some(review.effects(), |v, effects| {
                                    v.child(
                                        label(effects, 13., p.sub)
                                            .w_full()
                                            .flex_shrink_0()
                                            .line_height(px(19.)),
                                    )
                                })
                                .when_some(hidden, |v, text| v.child(label(text, 13., p.danger)))
                            }),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .justify_end()
                            .child(button(
                                "manager-confirm-keep",
                                if deleting { "取消" } else { "继续编辑" },
                                false,
                                p,
                                cx.listener(|s, _, _, c| {
                                    s.confirm_delete = None;
                                    s.pending_close = false;
                                    s.pending_leave = None;
                                    s.trail.cancel();
                                    s.pending_source = None;
                                    s.pending_create = false;
                                    s.pending_clipboard_only = false;
                                    c.notify();
                                }),
                            ))
                            .child(button(
                                "manager-confirm-discard",
                                if deleting { "删除" } else { "放弃更改" },
                                true,
                                p.destructive(),
                                cx.listener(|s, _, w, c| {
                                    if let Some(review) = s.confirm_delete.take() {
                                        match catalog::remove_selected(&s.store, &review) {
                                            Ok(_) => {
                                                s.marked.clear();
                                                s.refresh(c);
                                                let _ = s.owner.update(c, |o, c| o.reload(c));
                                            }
                                            Err(e) => s.notice = e.to_string(),
                                        }
                                    } else {
                                        let target = s
                                            .pending_leave
                                            .take()
                                            .unwrap_or(Destination::Resources);
                                        let close = std::mem::take(&mut s.pending_close);
                                        s.confirmation_focus = Some(s.manager_focus.clone());
                                        if s.destination == Destination::Plugins {
                                            s.clear_plugin();
                                        }
                                        if s.destination == Destination::Companion
                                            && let Some(view) = &s.companion
                                        {
                                            view.update(c, |v, c| v.cancel(c));
                                        }
                                        s.clear_detail();
                                        if close {
                                            w.remove_window();
                                            return;
                                        }
                                        let create = std::mem::take(&mut s.pending_create);
                                        if s.pending_clipboard_only {
                                            s.apply_mode(true, w, c);
                                        } else if create {
                                            s.create_first_resource(w, c);
                                        } else {
                                            s.navigate(target, w, c);
                                        }
                                    }
                                    c.notify();
                                }),
                            )),
                    ),
            )
            .into_any_element()
    }
}
