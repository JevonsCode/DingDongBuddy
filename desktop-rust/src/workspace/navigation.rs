use super::*;

// The navigation is part of the panel, sharing the list inset and selection.
const TAB_HEIGHT: f32 = 40.;
const SIDE_INSET: f32 = 10.;
const TAB_PADDING: f32 = 8.;

fn notice_shadow(p: Palette) -> BoxShadow {
    BoxShadow {
        color: rgba(if p.dark { 0x00000050 } else { 0x19314b21 }).into(),
        offset: point(px(0.), px(3.)),
        blur_radius: px(10.),
        spread_radius: px(0.),
    }
}

impl Workspace {
    pub(super) fn workspace_tabs(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> Div {
        let modules = self.status.clipboard_mode.modules();
        let names = ["动态", "资源库", "剪贴板"].map(crate::locale::ui);
        let keys = self.status.shortcuts.borrow();
        let show_key = self.shortcut_modifiers != 0
            && keys
                .config
                .workspaces
                .iter()
                .any(|key| key.modifiers() == self.shortcut_modifiers);
        let width = ((f32::from(w.viewport_size().width) - 2. * SIDE_INSET)
            / modules.count().max(1) as f32)
            .clamp(34., 150.);
        let size = 13.;
        let with_icons = names.iter().all(|name| {
            crate::panel::fitted_line(name, px((width - 40.).max(1.)), size, FontWeight::NORMAL, w)
                == *name
        });
        let icons_only = !with_icons
            && names.iter().any(|name| {
                crate::panel::fitted_line(name, px(width - 12.), size, FontWeight::NORMAL, w)
                    != *name
            });
        let pos = self.thumb();
        if (pos - modules.position(self.tab)).abs() > 0.001 {
            w.request_animation_frame();
        }
        let mut tabs = row().relative().flex_shrink_0().h(px(TAB_HEIGHT)).child(
            div()
                .absolute()
                .left(px(pos * width))
                .top_0()
                .w(px(width))
                .h(px(TAB_HEIGHT))
                .bg(rgb(p.selection))
                .rounded(px(crate::design::LIST_RADIUS)),
        );
        let requests = self.mascot.read(cx).requests;
        for (i, name) in names.into_iter().enumerate() {
            if !modules.allows(i) {
                continue;
            }
            let active = self.tab == i;
            let suspended = !active
                && ((i == 1 && self.inline_prompt.is_some())
                    || (i == 2 && self.composer.is_some()));
            let color = if active { p.accent } else { p.sub };
            let marker = !show_key && (suspended || (i == 0 && requests > 0));
            let mark = || {
                div()
                    .absolute()
                    .size(px(6.))
                    .rounded_full()
                    .bg(rgb(if suspended { p.accent } else { p.marker() }))
            };
            let tab_icon = || {
                row()
                    .relative()
                    .size(px(17.))
                    .flex_shrink_0()
                    .child(icon(["today", "library", "clipboard"][i], color, 17.))
                    .when(marker, |v| v.child(mark().top(px(-2.)).right(px(-3.))))
            };
            let tip = if suspended {
                format!("{} · {}", name, crate::locale::ui("继续编辑草稿"))
            } else if i == 0 && requests > 0 {
                format!("{name} ({requests})")
            } else {
                name.to_owned()
            };
            tabs = tabs.child(
                row()
                    .id(("tab", i))
                    .relative()
                    .w(px(width))
                    .h(px(TAB_HEIGHT))
                    .gap(px(6.))
                    .flex_shrink_0()
                    .justify_center()
                    .rounded(px(crate::design::LIST_RADIUS))
                    .cursor_pointer()
                    .when(
                        !active && (pos - modules.position(self.tab)).abs() < 0.001,
                        |r| r.hover(move |v| v.bg(rgb(p.field))),
                    )
                    .on_click(cx.listener(move |s, _, w, c| s.navigate(i, w, c)))
                    .when(
                        icons_only || suspended || show_key || (i == 0 && requests > 0),
                        |el| {
                            el.tooltip(move |w, c| {
                                let tip = tip.clone();
                                gpui_component::tooltip::Tooltip::element(move |_, _| tip.clone())
                                    .build(w, c)
                            })
                        },
                    )
                    .when(with_icons && !show_key, |v| v.child(tab_icon()))
                    .child(if show_key {
                        let key = &keys.config.workspaces[i].key;
                        let caption = if width >= 64. && name.chars().count() <= 3 {
                            format!("{key} · {name}")
                        } else {
                            key.to_owned()
                        };
                        label(caption, 12., color).truncate().into_any_element()
                    } else if icons_only {
                        tab_icon().into_any_element()
                    } else {
                        label(name.to_owned(), size, color)
                            .whitespace_nowrap()
                            .font_weight(FontWeight::NORMAL)
                            .into_any_element()
                    })
                    .when(marker && !with_icons && !icons_only, |el| {
                        el.child(mark().top(px(6.)).right(px(5.)))
                    }),
            );
        }
        row()
            .w_full()
            .justify_center()
            .flex_shrink_0()
            .bg(rgb(p.surface))
            .border_t_1()
            .border_color(rgb(p.divider))
            .py(px(TAB_PADDING))
            .child(tabs)
    }

    pub(super) fn list_toolbar(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> Div {
        let library = self.tab == 1;
        let history = self.content.read(cx);
        let total = history.library.total;
        let count = (!history.loading && history.len > 0)
            .then(|| crate::locale::item_count(history.len, history.has_more()));
        let monitoring = self.status.monitoring.get();
        let filters = self.filters_open || self.has_history_filter();
        column()
            .flex_shrink_0()
            .px(px(16.))
            .gap(px(5.))
            .pt(px(3.))
            .pb(px(6.))
            .child(
                row()
                    .w_full()
                    .gap(px(4.))
                    .when(!library, |v| {
                        if let Some(strip) = self.favorite_strip(p, cx) {
                            return v.child(strip).child(self.compose_button(p, cx));
                        }
                        let title = if !monitoring {
                            "已暂停"
                        } else if filters || !self.query.is_empty() {
                            "剪贴板"
                        } else {
                            "最近"
                        };
                        v.child(
                            row()
                                .id("recording-state")
                                .gap(px(7.))
                                .pl(px(5.))
                                .min_w_0()
                                .tooltip(move |w, c| {
                                    gpui_component::tooltip::Tooltip::element(move |_, _| {
                                        crate::locale::ui(if monitoring {
                                            "剪贴板监听已开启"
                                        } else {
                                            "剪贴板监听已关闭"
                                        })
                                    })
                                    .build(w, c)
                                })
                                .child(
                                    div()
                                        .size(px(6.))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(rgb(if monitoring { p.accent } else { p.dim })),
                                )
                                .child(label(title, 13., p.sub).whitespace_nowrap())
                                .when_some(count, |v, n| v.child(label(n, 12., p.dim).truncate())),
                        )
                        .child(div().flex_1())
                        .child(self.compose_button(p, cx))
                    })
                    .when(library, |v| {
                        let compact = w.viewport_size().width < px(362.);
                        v.child(
                            row()
                                .id("filter-strip")
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .children(
                                    [
                                        ("", "全部"),
                                        ("prompt", "Prompts"),
                                        ("skill", "Skills"),
                                        ("mcp", "MCP"),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(ix, (f, name))| {
                                        choice(
                                            ("scope", ix),
                                            name,
                                            self.filter == f,
                                            p,
                                            cx.listener(move |s, _, _, c| {
                                                s.set_filter(f.to_owned(), c)
                                            }),
                                        )
                                        .when(ix == 0 && w.viewport_size().width >= px(400.), |b| {
                                            b.gap(px(4.)).child(super::library_filters::badge(
                                                total,
                                                self.filter.is_empty(),
                                                p,
                                            ))
                                        })
                                        .px(px(if compact { 2. } else { 6. }))
                                        .rounded_full()
                                    }),
                                ),
                        )
                        .child(tile(
                            "quick-resource-folder",
                            "folder-sync",
                            "资源文件夹",
                            p.sub,
                            p.surface,
                            p,
                            cx.listener(|s, _, w, c| {
                                s.present(
                                    Page::ManagerAt(crate::resource_manager::Destination::Folder),
                                    w,
                                    c,
                                )
                            }),
                        ))
                        .child(tile(
                            "resource-manager",
                            "manage",
                            "资源管理",
                            p.sub,
                            p.surface,
                            p,
                            cx.listener(|s, _, w, c| s.present(Page::Manager, w, c)),
                        ))
                    })
                    .child(self.actions_button(p, cx)),
            )
            .when(library, |el| el.child(self.library_filters(p, w, cx)))
            .when(!library && filters, |el| {
                el.child(self.history_filters(p, w, cx))
            })
    }

    pub(super) fn notice_banner(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let copied = self.copied.is_some() && self.notice == crate::locale::ui("已复制");
        let can_undo =
            self.cancelled_draft.is_some() && self.notice == crate::locale::ui("已取消拼接");
        row()
            .absolute()
            .bottom(px(if self.status.clipboard_mode.modules().count() < 2 {
                10.
            } else {
                TAB_HEIGHT + 2. * TAB_PADDING + 1. + SIDE_INSET
            }))
            .left(px(18.))
            .right(px(18.))
            .justify_center()
            .child(
                row()
                    .id("notice")
                    .occlude()
                    .min_w_0()
                    .py(px(4.))
                    .pl(px(12.))
                    .pr(px(if copied { 12. } else { 4. }))
                    .gap(px(6.))
                    .rounded(px(crate::design::LIST_RADIUS))
                    .bg(rgb(p.surface))
                    .border_1()
                    .border_color(rgb(p.divider))
                    .shadow(vec![notice_shadow(p)])
                    .when(copied, |v| v.child(icon("circle-check", p.success, 15.)))
                    .child(
                        label(self.notice.clone(), 13., p.ink)
                            .min_w_0()
                            .line_clamp(2)
                            .text_ellipsis(),
                    )
                    .when(can_undo, |v| {
                        v.child(
                            button(
                                "undo-compose",
                                "撤销",
                                false,
                                p,
                                cx.listener(|s, _, w, c| s.undo_cancel_compose(w, c)),
                            )
                            .h(px(26.))
                            .px(px(9.))
                            .bg(rgb(p.selection))
                            .text_color(rgb(p.accent)),
                        )
                    })
                    .when(!copied, |v| {
                        v.child(tile(
                            "dismiss-notice",
                            "close",
                            "关闭",
                            p.sub,
                            p.surface,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.notice.clear();
                                c.notify();
                            }),
                        ))
                    }),
            )
    }
}
