use super::*;
use gpui_component::input::RopeExt;

fn updated(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|stamp| {
            let format = match crate::locale::language_code() {
                "zh" => "%Y年%-m月%-d日  %H:%M",
                "es" => "%d/%m/%Y  %H:%M",
                _ => "%b %-d, %Y  %H:%M",
            };
            stamp
                .with_timezone(&chrono::Local)
                .format(format)
                .to_string()
        })
        .unwrap_or_else(|| ui("未记录时间").to_owned())
}

fn chips(name: &'static str, values: &[String], p: Palette) -> Div {
    let section = column()
        .w_full()
        .flex_none()
        .gap(px(6.))
        .child(label(name, 12., p.sub));
    // Keep very long source histories readable without laying out an
    // unbounded number of individual controls before the text viewer.
    if values.len() > 64 {
        return section.child(
            label(values.join("   ·   "), 13., p.ink)
                .w_full()
                .p(px(10.))
                .rounded(px(8.))
                .bg(rgb(p.field)),
        );
    }
    section.child(
        row()
            .w_full()
            .flex_wrap()
            .gap(px(6.))
            .children(values.iter().map(|value| {
                label(value.clone(), 13., p.ink)
                    .max_w_full()
                    .px(px(9.))
                    .py(px(4.))
                    .rounded(px(8.))
                    .bg(rgb(p.field))
            })),
    )
}

fn datum(name: &'static str, value: String, p: Palette) -> Div {
    column()
        .min_w_0()
        .flex_1()
        .gap(px(3.))
        .child(label(name, 12., p.sub))
        .child(label(value, 14., p.ink).w_full())
}

impl Panel {
    // Wheel scrolling moves the visible text without moving the caret.
    // Use the reader's own hit testing (UTF-16) to resume from the visible
    // row when the previous keyboard position is above the viewport.
    fn sync_reader(&self, input: &Entity<InputState>, w: &mut Window, cx: &mut Context<Self>) {
        let scroll = &self.clip_state.scroll;
        let Some(body) = scroll.bounds_for_item(scroll.children_count().saturating_sub(1)) else {
            return;
        };
        // Last section: 17px caption, 6px gap, 1px border, 12px inset.
        let top = body.origin + scroll.offset() + point(px(14.), px(37.));
        let previous = w.focused(cx);
        input.update(cx, |state, cx| {
            // GPUI 0.2 translates the text element by the wheel offset.
            // Its IME bounds include the overscan row. Probe that row in
            // document coordinates, allowing for one partial row as well.
            let Some(first) = state.bounds_for_range(0..0, Bounds::default(), w, cx) else {
                return;
            };
            if first.top() <= px(0.) {
                return;
            }
            let Some(index) = (0..=2).find_map(|n| {
                let probe = top - point(px(0.), first.top() + first.size.height * n as f32);
                state.character_index_for_point(probe, w, cx)
            }) else {
                return;
            };
            let offset = state.text().offset_utf16_to_offset(index);
            if offset > state.cursor() {
                let pos = state.text().offset_to_position(offset);
                state.set_cursor_position(pos, w, cx);
                if let Some(previous) = previous {
                    w.focus(&previous);
                }
            }
        });
    }

    // Page through metadata first, then continue in the virtualized reader.
    // Dispatch to its node without stealing focus from the dialog controls.
    pub(in crate::panel) fn record_key(
        &self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use gpui_component::input::{MovePageDown, MovePageUp, MoveToEnd, MoveToStart};
        let scroll = &self.clip_state.scroll;
        let Some(input) = &self.clip_state.preview else {
            return scroll_page(scroll, e);
        };
        let focus = input.focus_handle(cx);
        let at_end = -scroll.offset().y + px(0.5) >= scroll.max_offset().height;
        if at_end && matches!(e.keystroke.key.as_str(), "pageup" | "pagedown") {
            self.sync_reader(input, w, cx);
        }
        match e.keystroke.key.as_str() {
            "end" | "home" => {
                scroll_page(scroll, e);
                if e.keystroke.key == "end" {
                    focus.dispatch_action(&MoveToEnd, w, cx);
                } else {
                    focus.dispatch_action(&MoveToStart, w, cx);
                }
            }
            "pagedown" if at_end => focus.dispatch_action(&MovePageDown, w, cx),
            "pageup" if at_end && input.read(cx).cursor() > 0 => {
                focus.dispatch_action(&MovePageUp, w, cx)
            }
            _ => return scroll_page(scroll, e),
        }
        true
    }

    pub(in crate::panel) fn clip_record(
        &self,
        item: &Item,
        p: Palette,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(record) = &self.clip_state.record else {
            return column()
                .size_full()
                .px(px(20.))
                .child(secondary_header("剪贴板详情", div(), p, |_, w, _| {
                    w.remove_window()
                }))
                .into_any_element();
        };
        let hidden = item.kind == "sensitive";
        let title = if hidden {
            ui("敏感内容").to_owned()
        } else if item.title.trim().is_empty() {
            ui("未命名剪贴板条目").to_owned()
        } else {
            item.title.clone()
        };
        let head = row()
            .min_w_0()
            .w_full()
            .gap(px(12.))
            .child(
                row()
                    .size(px(36.))
                    .flex_none()
                    .rounded(px(10.))
                    .justify_center()
                    .bg(rgb(p.selection))
                    .child(icon(kind_icon(&item.kind), p.accent, 19.)),
            )
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        label(title.clone(), 17., p.ink)
                            .id("record-title")
                            .w_full()
                            .truncate()
                            .tooltip(move |w, c| {
                                let title = title.clone();
                                gpui_component::tooltip::Tooltip::element(move |_, _| {
                                    label(title.clone(), 13., p.ink).max_w(px(400.))
                                })
                                .build(w, c)
                            }),
                    )
                    .child(label("剪贴板详情", 12., p.sub)),
            );
        let pair = |a, b| {
            row()
                .w_full()
                .items_start()
                .px(px(14.))
                .py(px(10.))
                .gap(px(12.))
                .child(a)
                .child(b)
        };
        let overview = form_card(p)
            .child(pair(
                datum("分类", record.category.clone(), p),
                datum("内容类型", ui(kind_name(&item.kind)).into(), p),
            ))
            .child(div().h(px(1.)).mx(px(14.)).bg(rgb(p.divider)))
            .child(pair(
                datum("复制次数", item.copies.to_string(), p),
                datum("更新时间", updated(item.updated), p),
            ));
        let image = item.kind == "image";
        // Give the scroll region and text viewer a definite width. When
        // wrapped chips expand beyond the viewport GPUI may otherwise
        // measure percentage widths against the intrinsic text width.
        let width = w.viewport_size().width;
        let inner = (width - px(40.)).max(px(1.));
        let scroll = &self.clip_state.scroll;
        let lines = self
            .clip_state
            .preview
            .as_ref()
            .map_or(0, |i| i.read(cx).text().lines_len());
        let height = if image {
            130.
        } else {
            let rows =
                usize::from(!record.groups.is_empty()) + usize::from(!record.sources.is_empty());
            (f32::from(w.viewport_size().height) - 324. - rows as f32 * 63.).max(150.)
        };
        let body = column()
            .id("record-body")
            .w(width)
            .h_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .px(px(20.))
            .pb(px(16.))
            .gap(px(14.))
            .when(image, |v| {
                v.child(form_card(p).h(px(232.)).child(self.preview_image(p, w)))
            })
            .child(overview)
            .when(!record.groups.is_empty(), |v| {
                v.child(chips("分组", &record.groups, p))
            })
            .when(!record.sources.is_empty(), |v| {
                v.child(chips("来源", &record.sources, p))
            })
            .child(
                column()
                    .w(inner)
                    .flex_none()
                    .gap(px(6.))
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .child(label("内容", 12., p.sub))
                            .when(lines > 1, |v| {
                                v.child(label(
                                    crate::locale::message(
                                        "{count} 行",
                                        &[("count", &lines.to_string())],
                                    ),
                                    12.,
                                    p.sub,
                                ))
                            }),
                    )
                    .child(
                        form_card(p)
                            .w(inner)
                            .h(px(height))
                            .when(
                                matches!(item.kind.as_str(), "code" | "command" | "json"),
                                |v| v.font_family(CODE_FONT),
                            )
                            .child(self.preview_content(item, p, w)),
                    ),
            );
        let copied = self.clip_state.copied.is_some();
        let footer = row()
            .w(width)
            .flex_none()
            .justify_end()
            .gap(px(10.))
            .px(px(20.))
            .py(px(14.))
            .border_t_1()
            .border_color(rgb(p.divider))
            .child(button("record-close", "关闭", false, p, |_, w, _| {
                w.remove_window()
            }))
            .when(!hidden, |v| {
                v.child(
                    button(
                        "record-copy",
                        if copied { "已复制" } else { "复制内容" },
                        true,
                        p,
                        cx.listener(|s, _, w, c| s.copy_detail(w, c)),
                    )
                    .gap(px(6.))
                    .flex_row_reverse()
                    .child(icon(
                        if copied { "copy-check" } else { "copy" },
                        p.on_accent,
                        15.,
                    )),
                )
            })
            .when(hidden, |v| {
                v.child(
                    row()
                        .px(px(11.))
                        .h(px(32.))
                        .rounded(px(9.))
                        .bg(rgb(p.field))
                        .child(label("复制内容", 13., p.sub)),
                )
            });
        column()
            .w(width)
            .h_full()
            .child(
                div()
                    .px(px(20.))
                    .py(px(16.))
                    .flex_none()
                    .child(preview_header(head, p)),
            )
            .child(scroll_region(scroll, body).w(width))
            .child(footer)
            .into_any_element()
    }
}
