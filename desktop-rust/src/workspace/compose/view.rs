use super::{Composer, Edit, Separator, eligible};
use crate::{
    clipboard,
    design::*,
    locale::{message, ui},
    store::Item,
    workspace::{Workspace, keyboard},
};
use gpui::{prelude::*, *};
use gpui_component::{scroll::ScrollableElement, tooltip::Tooltip};
use std::time::Duration;

// This GPUI-local drag never exports text or clipboard formats.
#[derive(Clone)]
struct DraftDrag {
    view: EntityId,
    index: usize,
    section: crate::store::Section,
    id: String,
    palette: Palette,
}
impl Render for DraftDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        row()
            .py(px(5.))
            .px(px(8.))
            .rounded(px(10.))
            .gap(px(5.))
            .bg(rgb(p.surface))
            .shadow_md()
            .child(icon("grip-vertical", p.sub, 14.))
            .child(number(self.index, p))
    }
}

impl Workspace {
    fn discard_draft_rows(&mut self, cx: &mut Context<Self>) {
        if self.tab == 2 {
            self.content.update(cx, |list, _| list.discard_rows());
        }
    }

    fn draft_failure(&mut self, error: &'static str, cx: &mut Context<Self>) {
        if matches!(error, super::CHANGED | super::RETRY) {
            self.discard_draft_rows(cx);
            self.load_list(false, cx);
        }
        self.compose_notice(ui(error).into(), cx);
    }

    fn edit_part(&mut self, index: usize, action: Edit, cx: &mut Context<Self>) {
        if self.tab != 2 {
            return;
        }
        if let Some(draft) = &mut self.composer
            && draft.reviewing()
        {
            if let Err(error) = draft
                .verify(&self.store)
                .and_then(|()| draft.edit(index, action))
            {
                self.draft_failure(error, cx);
            }
            cx.notify();
        }
    }

    pub(in crate::workspace) fn compose_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.cancelled_draft = None;
        self.notice.clone_from(&text);
        self.copied = None;
        // Replacing a notice cancels its timer. Two copies of the same row
        // should leave the feedback visible after the more recent click.
        let delay = if text == ui("已复制") {
            1600
        } else if text == ui("已取消拼接") {
            6500
        } else {
            3000
        };
        self.notice_expiry = Some(cx.spawn(async move |view, c| {
            c.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = view.update(c, |s, c| {
                s.copied = None;
                s.cancelled_draft = None;
                if s.notice == text {
                    s.notice.clear();
                }
                c.notify();
            });
        }));
        cx.notify();
    }

    // The caller refreshes the list on failure. Workspace::reload already
    // schedules it, even when the composition is suspended on another tab.
    pub(in crate::workspace) fn check_composition(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(draft) = &mut self.composer
            && let Err(error) = draft.verify(&self.store)
        {
            self.discard_draft_rows(cx);
            self.compose_notice(ui(error).into(), cx);
            return false;
        }
        true
    }

    pub(in crate::workspace) fn forget_cancelled_draft(&mut self) {
        if self.cancelled_draft.take().is_some() && self.notice == ui("已取消拼接") {
            self.notice.clear();
            self.notice_expiry.take();
        }
    }

    pub(in crate::workspace) fn undo_cancel_compose(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab != 2 || self.composer.is_some() {
            return;
        }
        if let Some(draft) = self.cancelled_draft.take() {
            self.notice.clear();
            self.notice_expiry.take();
            self.composer = Some(draft);
            if !self.check_composition(cx) {
                self.load_list(false, cx);
            }
            w.focus(&self.focus);
            cx.notify();
        }
    }

    pub(in crate::workspace) fn toggle_compose(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab != 2 {
            return;
        }
        self.forget_cancelled_draft();
        if let Some(draft) = self.composer.take() {
            if !draft.is_empty() {
                self.compose_notice(ui("已取消拼接").to_owned(), cx);
                self.cancelled_draft = Some(draft);
            }
        } else {
            self.close_page("detail", cx);
            self.composer = Some(Composer::default());
        }
        w.focus(&self.focus);
        cx.notify();
    }

    pub(in crate::workspace) fn pick_clip(&mut self, item: &Item, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.composer
            && let Err(error) = draft.toggle(&self.store, item)
        {
            self.draft_failure(error, cx);
        }
        cx.notify();
    }

    pub(in crate::workspace) fn review_clips(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.composer else {
            return;
        };
        if draft.is_empty() {
            self.compose_notice(ui("请先选择要拼接的文字").to_owned(), cx);
            return;
        }
        if draft.reviewing() {
            draft.preview = None;
        } else if let Err(error) = draft.verify(&self.store).and_then(|()| draft.preview()) {
            self.draft_failure(error, cx);
        }
        w.focus(&self.focus);
        cx.notify();
    }

    fn copy_composition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.composer else {
            return;
        };
        match draft.copy_to(&self.store, |text| clipboard::write_text(w, cx, text)) {
            Ok(n) => {
                self.composer = None;
                self.compose_notice(
                    message("已复制 {count} 段文字", &[("count", &n.to_string())]),
                    cx,
                );
                w.focus(&self.focus);
            }
            Err(error) => {
                if !draft.reviewing() {
                    self.discard_draft_rows(cx);
                    self.load_list(false, cx);
                }
                self.compose_notice(error.to_string(), cx)
            }
        }
        cx.notify();
    }

    pub(in crate::workspace) fn compose_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let command = keyboard::command_modifier(m);
        if command && m.shift && key == "j" {
            if !e.is_held {
                self.toggle_compose(w, cx);
            }
            return true;
        }
        let filtering = !self.query.is_empty() || self.filters_open || self.has_history_filter();
        let Some(draft) = &mut self.composer else {
            return false;
        };
        if key == "escape" {
            if draft.reviewing() {
                self.review_clips(w, cx);
            } else if filtering {
                // Esc clears a search and its filters before dismissing an
                // ordered selection that may span several different queries.
                return false;
            } else {
                self.toggle_compose(w, cx);
            }
        } else if command && key == "enter" {
            if !e.is_held {
                self.copy_composition(w, cx);
            }
        } else if draft.reviewing() {
            if !m.modified() && matches!(key, "left" | "right") {
                let page = draft.preview.as_ref().and_then(|view| {
                    if key == "left" {
                        view.page.checked_sub(1)
                    } else {
                        (view.page + 1 < view.starts.len()).then_some(view.page + 1)
                    }
                });
                if let Some(page) = page {
                    self.show_draft_page(page, w, cx);
                }
                return true;
            }
            if scroll_page(&draft.result_scroll, e) {
                cx.notify();
                return true;
            }
            if command && !m.shift && key == "f" {
                draft.preview = None;
                cx.notify();
                return false;
            }
            if key == "enter" && !e.is_held {
                self.copy_composition(w, cx);
            }
        } else {
            return false;
        }
        true
    }

    fn show_draft_page(&mut self, page: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.check_composition(cx) {
            self.load_list(false, cx);
            return;
        }
        if let Some(draft) = &mut self.composer {
            draft.turn_page(page);
            w.focus(&self.focus);
            cx.notify();
        }
    }

    pub(in crate::workspace) fn compose_button(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.composer.is_some();
        compact_control(row().id("clip-compose"), p)
            .px(px(7.))
            .gap(px(5.))
            .flex_shrink_0()
            .when(active, |v| v.bg(rgb(p.selection)))
            .hover(move |v| v.bg(rgb(p.field)))
            .on_click(cx.listener(|s, _, w, c| s.toggle_compose(w, c)))
            .child(icon(
                if active { "close" } else { "compose" },
                if active { p.accent } else { p.sub },
                16.,
            ))
            .child(label(
                if active { "取消" } else { "拼接" },
                13.,
                if active { p.accent } else { p.sub },
            ))
            .tooltip(move |w, c| {
                Tooltip::element(move |_, _| {
                    ui(if active {
                        "取消拼接 · Esc"
                    } else {
                        keyboard::key_hint("按顺序拼接文字 · ⌘⇧J", "按顺序拼接文字 · Ctrl+Shift+J")
                    })
                })
                .build(w, c)
            })
    }

    pub(in crate::workspace) fn compose_bar(
        &self,
        draft: &Composer,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let n = draft.parts.len();
        let reviewing = draft.reviewing();
        row()
            .w_full()
            .h(px(54.))
            .flex_shrink_0()
            .px(px(16.))
            .gap(px(7.))
            .border_t_1()
            .border_color(rgb(p.border))
            .bg(rgb(p.surface))
            .child(
                label(
                    if n == 0 {
                        ui("按顺序选择文字").to_owned()
                    } else {
                        message("已选 {count} 段", &[("count", &n.to_string())])
                    },
                    12.,
                    if n == 0 { p.sub } else { p.accent },
                )
                .min_w_0()
                .flex_1()
                .truncate(),
            )
            .when(n == 0, |v| {
                v.child(label("仅限非敏感文本", 11., p.dim).truncate())
            })
            .when(n > 0, |v| {
                v.child(button(
                    "clip-review",
                    if reviewing { "继续选择" } else { "预览" },
                    false,
                    p,
                    cx.listener(|s, _, w, c| s.review_clips(w, c)),
                ))
                .child(
                    button(
                        "clip-copy-all",
                        "复制",
                        true,
                        p,
                        cx.listener(|s, _, w, c| s.copy_composition(w, c)),
                    )
                    .tooltip(|w, c| {
                        Tooltip::element(|_, _| {
                            ui(keyboard::key_hint("拼接复制 · ⌘↩", "拼接复制 · Ctrl+Enter"))
                        })
                        .build(w, c)
                    }),
                )
            })
    }

    pub(in crate::workspace) fn compose_preview(
        &self,
        draft: &Composer,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview = draft.preview.as_ref().expect("reviewing composition");
        let count = draft.parts.len();
        // Allocate whole rows so the smallest window still shows two lines
        // of the result, including when a long preview needs its footer.
        let height = window.viewport_size().height;
        let compact = height < px(510.);
        let rows = ((f32::from(height) - 440.) / 90.).floor().clamp(0., 6.) + 2.;
        let scroll_order = count as f32 > rows;
        let title_width = window.viewport_size().width - px(if scroll_order { 209. } else { 200. });
        let order = column()
            .id("compose-order")
            .w_full()
            .h_full()
            .track_scroll(&draft.order_scroll)
            .overflow_y_scroll()
            .children(draft.parts.iter().enumerate().map(|(i, part)| {
                let drag = DraftDrag {
                    view: cx.entity_id(),
                    index: i,
                    id: part.id.clone(),
                    section: part.section,
                    palette: p,
                };
                row()
                    .id(("compose-step", i))
                    .w_full()
                    .h(px(38.))
                    .flex_shrink_0()
                    .px(px(7.))
                    .gap(px(4.))
                    .when(scroll_order, |v| v.pr(px(14.)))
                    .when(i > 0, |v| v.border_t_1().border_color(rgb(p.divider)))
                    .when(count > 1, |v| {
                        v.drag_over::<DraftDrag>(move |v, d, _, _| {
                            if d.index == i {
                                return v;
                            }
                            let style = v.bg(rgb(p.selection)).border_color(rgb(p.accent));
                            if d.index < i {
                                style.border_b_2()
                            } else {
                                style.border_t_2()
                            }
                        })
                        .on_drop(cx.listener(
                            move |s, d: &DraftDrag, w, c| {
                                if d.view == c.entity_id()
                                    && s.composer
                                        .as_ref()
                                        .and_then(|draft| draft.parts.get(d.index))
                                        .is_some_and(|entry| {
                                            entry.section == d.section && entry.id == d.id
                                        })
                                {
                                    s.edit_part(d.index, Edit::MoveTo(i), c);
                                    w.focus(&s.focus);
                                }
                            },
                        ))
                    })
                    .child(
                        row()
                            .id(("draft-grip", i))
                            .h_full()
                            .gap(px(3.))
                            .flex_shrink_0()
                            .when(count > 1, |v| {
                                v.cursor_grab()
                                    .tooltip(|w, c| {
                                        Tooltip::element(|_, _| ui("调整顺序")).build(w, c)
                                    })
                                    .on_drag(drag, |d, _, _, c| {
                                        c.stop_propagation();
                                        c.new(|_| d.clone())
                                    })
                                    .child(icon("grip-vertical", p.dim, 14.))
                            })
                            .child(number(i, p)),
                    )
                    .child(
                        label(
                            crate::panel::fitted_line(
                                &part.title,
                                title_width,
                                13.,
                                FontWeight::NORMAL,
                                window,
                            ),
                            13.,
                            p.ink,
                        )
                        .ml(px(3.))
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                    )
                    .children(
                        [
                            (Edit::Up, "arrow-up", "上移", i > 0),
                            (Edit::Down, "arrow-down", "下移", i + 1 < count),
                            (Edit::Remove, "close", "移除", true),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (action, glyph, tip, enabled))| {
                            let remove = matches!(action, Edit::Remove);
                            let control = row().id(("clip-move", 3 * i + index));
                            let control = if enabled {
                                focusable_control(control, p)
                            } else {
                                control
                            };
                            control
                                .size(px(26.))
                                .flex_shrink_0()
                                .justify_center()
                                .rounded(px(6.))
                                .when(enabled, |v| {
                                    v.cursor_pointer()
                                        .hover(move |e| {
                                            e.bg(rgb(if remove {
                                                p.danger_bg
                                            } else {
                                                p.selection
                                            }))
                                        })
                                        .tooltip(move |w, c| {
                                            Tooltip::element(move |_, _| ui(tip)).build(w, c)
                                        })
                                        .on_click(cx.listener(move |s, _, _, c| {
                                            s.edit_part(i, action, c);
                                        }))
                                })
                                .when(!enabled, |v| v.opacity(0.3))
                                .child(icon(glyph, p.sub, 15.))
                        }),
                    )
            }));
        let order = column()
            .relative()
            .w_full()
            .flex_shrink_0()
            .rounded(px(12.))
            .overflow_hidden()
            .h(px(38. * (count as f32).min(rows)))
            .bg(rgb(p.surface))
            .child(order)
            .when(scroll_order, |v| v.vertical_scrollbar(&draft.order_scroll));
        let separators = segment_strip(p).w_full().children(
            [
                (Separator::Line, "换行"),
                (Separator::Paragraph, "空行"),
                (Separator::Space, "空格"),
                (Separator::None, "紧接"),
                (Separator::Numbered, "编号"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (sep, caption))| {
                segment(
                    ("clip-delimiter", i),
                    caption,
                    draft.separator == sep,
                    p,
                    cx.listener(move |s, _, _, c| {
                        if let Some(draft) = &mut s.composer {
                            if let Err(error) = draft
                                .verify(&s.store)
                                .and_then(|()| draft.set_separator(sep))
                            {
                                s.draft_failure(error, c);
                            }
                            c.notify();
                        }
                    }),
                )
                .px(px(2.))
                .flex_1()
            }),
        );
        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .py(px(if compact { 6. } else { 10. }))
            .px(px(16.))
            .gap(px(if compact { 4. } else { 8. }))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .child(icon("compose", p.accent, 18.))
                    .child(
                        label(
                            message("{n} 字符", &[("n", &preview.characters.to_string())]),
                            12.,
                            p.sub,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(choice(
                        "clip-cancel",
                        "取消",
                        false,
                        p,
                        cx.listener(|s, _, w, c| s.toggle_compose(w, c)),
                    )),
            )
            .child(order)
            .child(separators.flex_shrink_0())
            .child(scroll_region(
                &draft.result_scroll,
                column()
                    .id("clip-composed-text")
                    .track_scroll(&draft.result_scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pl(px(13.))
                    .pr(px(16.))
                    .py(px(if compact { 7. } else { 12. }))
                    .rounded(px(12.))
                    .bg(rgb(p.surface))
                    .overflow_y_scroll()
                    .child(
                        label(preview.text.clone(), 14., p.ink)
                            .w_full()
                            .line_height(px(22.))
                            .flex_shrink_0(),
                    ),
            ))
            .when(preview.starts.len() > 1, |v| {
                let page = preview.page;
                let total = preview.starts.len();
                let step = |id: &'static str,
                            glyph: &'static str,
                            hint: &'static str,
                            target: Option<usize>| {
                    if let Some(page) = target {
                        tile(
                            id,
                            glyph,
                            hint,
                            p.sub,
                            p.surface,
                            p,
                            cx.listener(move |s, _, w, c| s.show_draft_page(page, w, c)),
                        )
                        .into_any_element()
                    } else {
                        row()
                            .size(px(30.))
                            .justify_center()
                            .opacity(0.38)
                            .child(icon(glyph, p.sub, 16.))
                            .into_any_element()
                    }
                };
                v.child(
                    row()
                        .w_full()
                        .flex_shrink_0()
                        .gap(px(8.))
                        .child(
                            label("复制时包含全部页面", 11., p.sub)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(step(
                            "draft-prev",
                            "chevron-left",
                            "上一页",
                            page.checked_sub(1),
                        ))
                        .child(label(format!("{} / {total}", page + 1), 12., p.ink))
                        .child(step(
                            "draft-next",
                            "chevron-right",
                            "下一页",
                            (page + 1 < total).then_some(page + 1),
                        )),
                )
            })
    }
}

fn number(index: usize, p: Palette) -> Div {
    row()
        .min_w(px(22.))
        .h(px(22.))
        .px(px(4.))
        .flex_shrink_0()
        .rounded(px(7.))
        .justify_center()
        .bg(rgb(p.accent))
        .child(label((index + 1).to_string(), 12., p.on_accent))
}

impl Composer {
    pub(in crate::workspace) fn marker(&self, item: &Item, p: Palette) -> Div {
        if !eligible(item) {
            return label("不可选", 11., p.dim).flex_shrink_0();
        }
        if let Some(i) = self.position(item) {
            number(i, p)
        } else {
            row()
                .size(px(22.))
                .flex_shrink_0()
                .justify_center()
                .child(check_mark(false, p))
        }
    }
}
