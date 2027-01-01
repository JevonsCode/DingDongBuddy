use super::*;

impl ActivityFeed {
    fn return_to_top(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.back_to_top.start(&self.track());
        if let Some(focus) = &self.list_focus {
            w.focus(focus);
        }
        c.notify();
    }
    fn card(&mut self, ix: usize, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let page = ix / PAGE;
        if !self.refreshing && self.error.is_none() {
            if !self.pages.contains_key(&page) {
                self.fetch(page, cx);
            }
            if self.more && ix + 6 >= self.len {
                self.fetch(self.len / PAGE, cx);
            }
        }
        let Some(row_data) = self.pages.get(&page).and_then(|v| v.get(ix % PAGE)) else {
            return div().h(px(super::scroll::ROW_HEIGHT)).into_any_element();
        };
        let id = row_data.id;
        let hits = Matches::new(self.lookup.as_ref().map(|q| q.text.as_str()).unwrap_or(""));
        let selected = self.lookup.as_ref().is_some_and(|q| q.index == ix);
        let expanded = self.expanded.as_ref().filter(|item| item.head == id);
        let pending = row_data.request_preview.as_ref();
        let (stamp, text, attention) = if let Some(selected) = expanded {
            (
                selected.entry.stamp,
                selected.entry.text.as_str(),
                selected.entry.attention,
            )
        } else if let Some((text, stamp)) = pending {
            (*stamp, text.as_str(), true)
        } else {
            (
                row_data.stamp,
                row_data.summary.as_str(),
                row_data.attention,
            )
        };
        let clock = clock_label(stamp);
        let open = expanded.is_some();
        let topic = if attention && !row_data.seen {
            crate::locale::ui("待处理").to_owned()
        } else if expanded.is_some_and(|v| v.entry.offset != 0) {
            crate::locale::ui(if attention {
                "需要处理"
            } else {
                "完成提醒"
            })
            .to_owned()
        } else {
            match row_data.topic.as_str() {
                "完成提醒" => crate::locale::ui("完成提醒").to_owned(),
                "需要处理" => crate::locale::ui("需要处理").to_owned(),
                _ => row_data.topic.clone(),
            }
        };
        let pending = attention && !row_data.seen;
        let (glyph, tint) = if pending {
            ("message-circle-question", p.marker())
        } else if attention {
            ("messages-square", p.accent)
        } else {
            ("circle-check", p.accent)
        };
        let rail = || div().absolute().left(px(23.)).w(px(1.)).bg(rgb(p.divider));
        // The timeline stays in the list's coordinate space. Its connectors
        // end at the first and last visible events, even after filtering.
        column()
            .id(SharedString::from(format!("activity-{id}")))
            .relative()
            .w_full()
            .min_h(px(super::scroll::ROW_HEIGHT))
            .gap(px(2.))
            .pt(px(10.))
            .pb(px(12.))
            .pl(px(48.))
            .pr(px(6.))
            .rounded(px(LIST_RADIUS))
            .cursor_pointer()
            .when(open || selected, |v| v.bg(rgb(p.selection)))
            .when(!open && !selected, |v| v.hover(move |v| v.bg(rgb(p.field))))
            .on_click(cx.listener(move |s, _, _, c| s.toggle(id, ix, c)))
            .when(ix > 0, |v| v.child(rail().top_0().h(px(6.))))
            .when(ix + 1 < self.len, |v| {
                v.child(rail().top(px(36.)).bottom_0())
            })
            .child(
                row()
                    .absolute()
                    .top(px(6.))
                    .left(px(8.))
                    .size(px(TOOL_SIZE))
                    .justify_center()
                    .child(icon(glyph, tint, LIST_GLYPH))
                    .when(!row_data.seen, |v| {
                        v.child(
                            div()
                                .absolute()
                                .right(px(1.))
                                .top(px(1.))
                                .size(px(8.))
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(if open || selected {
                                    p.selection
                                } else {
                                    p.bg
                                }))
                                .bg(rgb(if attention { p.marker() } else { p.accent })),
                        )
                    }),
            )
            .child(
                row()
                    .w_full()
                    .h(px(19.))
                    .min_w_0()
                    .gap(px(7.))
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .child(
                                hits.line(row_data.source.clone(), 14., p.ink, p)
                                    .min_w_0()
                                    .line_clamp(1)
                                    .text_ellipsis(),
                            )
                            .when(
                                !topic.is_empty()
                                    && (attention
                                        || open
                                        || topic != crate::locale::ui("完成提醒")),
                                |v| {
                                    v.child(
                                        label(
                                            topic,
                                            12.,
                                            if pending { p.attention } else { p.sub },
                                        )
                                        .max_w(px(92.))
                                        .flex_shrink_0()
                                        .min_w_0()
                                        .line_clamp(1)
                                        .text_ellipsis(),
                                    )
                                },
                            ),
                    )
                    .when(row_data.repeats > 1, |v| {
                        v.child(label(format!("×{}", row_data.repeats), 11., p.dim).flex_shrink_0())
                    })
                    .child(label(clock, 11., p.dim).flex_shrink_0()),
            )
            .when_some(
                expanded.filter(|_| row_data.entries > 1),
                |card, selected| {
                    let offset = selected.entry.offset;
                    let count = row_data.entries;
                    let control =
                        |key: &'static str, title: &'static str, target: Option<usize>| {
                            row()
                                .id((key, id as usize))
                                .px(px(8.))
                                .h(px(30.))
                                .rounded(px(6.))
                                .when_some(target, |v, position| {
                                    v.cursor_pointer()
                                        .hover(move |v| v.bg(rgb(p.selection)))
                                        .on_click(cx.listener(move |s, _, _, c| {
                                            c.stop_propagation();
                                            s.browse(id, ix, Some(position), c);
                                        }))
                                })
                                .when(target.is_none(), |v| {
                                    v.cursor(CursorStyle::Arrow)
                                        .on_click(|_, _, c| c.stop_propagation())
                                })
                                .child(label(
                                    title,
                                    12.,
                                    if target.is_some() { p.accent } else { p.dim },
                                ))
                        };
                    card.child(
                        row()
                            .w_full()
                            .justify_between()
                            .rounded(px(7.))
                            .bg(rgb(p.field))
                            .p(px(2.))
                            .child(control(
                                "history-older",
                                "‹ 较早",
                                (offset + 1 < count).then_some(offset + 1),
                            ))
                            .child(
                                label(format!("{} / {}", count - offset, count), 11., p.sub)
                                    .font_weight(FontWeight::NORMAL),
                            )
                            .child(control("history-newer", "较新 ›", offset.checked_sub(1))),
                    )
                },
            )
            .when_some(expanded, |card, selected| {
                let target = selected.entry.id;
                let launch = selected.can_open;
                card.child(
                    row()
                        .gap(px(6.))
                        .flex_wrap()
                        .child(button(
                            (
                                if launch {
                                    "activity-return"
                                } else {
                                    "activity-source"
                                },
                                target as usize,
                            ),
                            if launch {
                                "打开会话"
                            } else {
                                "查看来源"
                            },
                            launch,
                            p,
                            cx.listener(move |s, _, w, c| {
                                c.stop_propagation();
                                if s.expanded
                                    .as_ref()
                                    .is_some_and(|item| item.entry.id == target)
                                    && let Some(owner) = s.owner.upgrade()
                                {
                                    owner.update(c, |ws, c| {
                                        ws.reopen_conversation(target, launch, w, c)
                                    });
                                }
                            }),
                        ))
                        .when(selected.pending, |r| {
                            r.child(button(
                                ("activity-done", target as usize),
                                "标为已读",
                                false,
                                p,
                                cx.listener(move |s, _, _, c| {
                                    c.stop_propagation();
                                    if let Some(owner) = s.owner.upgrade() {
                                        owner.update(c, |ws, c| {
                                            if ws.store.notification_seen(target).is_ok() {
                                                ws.phone_activity(None, c);
                                            }
                                        });
                                        s.refresh(c);
                                    }
                                }),
                            ))
                        })
                        .when_some(selected.entry.pending.as_ref(), |r, next| {
                            r.child(
                                button(
                                    ("next-unread-request", id as usize),
                                    crate::locale::message(
                                        "还有 {count} 条请求",
                                        &[("count", &next.count.to_string())],
                                    ),
                                    false,
                                    p,
                                    cx.listener(move |s, _, _, c| {
                                        c.stop_propagation();
                                        s.browse(id, ix, None, c);
                                    }),
                                )
                                .bg(rgb(p.attention_bg))
                                .text_color(rgb(p.attention)),
                            )
                        }),
                )
            })
            .child(
                if open {
                    label(text.to_owned(), 14., p.ink)
                } else {
                    hits.line(text.to_owned(), 13., p.sub, p)
                }
                .line_height(px(if open { 21. } else { 18. }))
                .when(expanded.is_none(), |v| v.line_clamp(2).text_ellipsis()),
            )
            .into_any_element()
    }

    pub(crate) fn filters(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> Div {
        let counts = self.counts.unwrap_or_default();
        // Preserve all four tool targets. Spend the available width on
        // translated scope names and unread counts before adding padding.
        let base = match crate::locale::language_code() {
            "es" => 386.,
            "en" => 366.,
            _ => 350.,
        };
        let many = counts.unread > 9 || counts.requests > 9;
        let compact = w.viewport_size().width < px(base + if many { 34. } else { 0. });
        let mut chooser = row()
            .flex_1()
            .min_w_0()
            .gap(px(if compact { 2. } else { 4. }));
        for (scope, title, count) in [
            (ActivityScope::All, "全部", 0),
            (ActivityScope::Requests, "待处理", counts.requests),
            (ActivityScope::Unread, "未读", counts.unread),
        ] {
            let selected = self.lookup.is_none() && scope == self.scope;
            let attention = scope == ActivityScope::Requests;
            let ink = if selected { p.accent } else { p.sub };
            chooser = chooser.child(
                compact_control(row().id(("activity-scope", scope as usize)), p)
                    .gap(px(if compact { 4. } else { 5. }))
                    .min_w_0()
                    .px(px(if compact && many {
                        1.
                    } else if compact {
                        3.
                    } else {
                        5.5
                    }))
                    .when(selected, |v| v.bg(rgb(p.selection)))
                    .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.field))))
                    .on_click(cx.listener(move |s, _, _, c| s.filter(scope, c)))
                    .child(
                        label(title, if compact { 12. } else { 13. }, ink)
                            .min_w_0()
                            .truncate(),
                    )
                    .when(count > 0, |v| {
                        v.child(
                            label(
                                if count > 99 {
                                    "99+".to_owned()
                                } else {
                                    count.to_string()
                                },
                                if compact { 11. } else { 12. },
                                if attention { p.attention } else { ink },
                            )
                            .flex_shrink_0(),
                        )
                    }),
            )
        }
        chooser
    }

    fn empty(&self, p: Palette, small: bool, cx: &mut Context<Self>) -> Div {
        let filtered = self.scope != ActivityScope::All;
        let title = match self.scope {
            ActivityScope::All => "暂无通知",
            ActivityScope::Unread => "已读完所有通知",
            ActivityScope::Requests => "没有待处理的请求",
        };
        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(if small { 5. } else { 9. }))
            .px(px(12.))
            .child(
                if filtered {
                    crate::design::Spot::Done
                } else {
                    crate::design::Spot::Incoming
                }
                .view(p),
            )
            .child(label(title, 15., p.ink))
            .when(!filtered, |v| {
                v.child(
                    label(
                        "连接 AI 工具后，可以在这里处理请求、回到原会话。",
                        13.,
                        p.sub,
                    )
                    .text_center()
                    .max_w(px(275.))
                    .line_height(px(if small { 18. } else { 21. })),
                )
            })
            .child(button(
                "activity-empty-action",
                if filtered {
                    "查看全部通知"
                } else {
                    "接入 Agent"
                },
                !filtered,
                p,
                cx.listener(move |s, _, w, c| {
                    if filtered {
                        s.filter(ActivityScope::All, c);
                    } else {
                        let _ = s
                            .owner
                            .update(c, |owner, c| owner.present(Page::AgentApi, w, c));
                    }
                }),
            ))
    }
}

fn clock_label(stamp: i64) -> String {
    chrono::Local
        .timestamp_millis_opt(stamp)
        .single()
        .map(|d| {
            let today = chrono::Local::now().date_naive();
            d.format(if d.date_naive() == today {
                "%H:%M"
            } else {
                "%m/%d %H:%M"
            })
            .to_string()
        })
        .unwrap_or_default()
}

impl Render for ActivityFeed {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let frame = column().flex_1().min_h_0().w_full().gap(px(6.));
        if let Some(err) = &self.error {
            return frame.child(label(err.clone(), 12., p.danger)).child(button(
                "retry-activity",
                "重新读取",
                false,
                p,
                cx.listener(|s, _, _, c| s.refresh(c)),
            ));
        }
        if self.len == 0 {
            return frame.when(!self.refreshing, |v| {
                v.child(if self.lookup.is_some() {
                    self.lookup_empty(p)
                } else {
                    self.empty(p, w.viewport_size().height < px(520.), cx)
                })
            });
        }
        let view = cx.entity();
        let track = self.track();
        let show_top = self
            .back_to_top
            .show(&track, self.state.viewport_bounds().size.height, w);
        let focus = self.list_focus.get_or_insert_with(|| cx.focus_handle());
        frame.child(
            scroll_region(
                &track,
                list(self.state.clone(), move |ix, _, c| {
                    view.update(c, |s, c| s.card(ix, p, c))
                })
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .track_focus(focus)
            .mr(px(-10.))
            .pr(px(10.))
            .when(show_top, |v| {
                v.child(top_button(p, cx, Self::return_to_top))
            })
            .w_auto(),
        )
    }
}
