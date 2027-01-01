use super::*;

impl Panel {
    pub(in crate::panel) fn detail(
        &self,
        item: &Item,
        p: Palette,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let protected = item.kind == "sensitive";
        let title = if protected {
            ui("敏感内容").to_owned()
        } else {
            visible_title(item)
        };
        let max = w.viewport_size().width
            - px(32. + TOOL_SIZE + 10. + if cfg!(windows) { 38. } else { 0. });
        let heading = crate::panel::fitted_line(&title, max, 15., FontWeight::NORMAL, w);
        let kind = ui(kind_name(&item.kind));
        let mut details = vec![];
        if !protected && kind != title && !kind.eq_ignore_ascii_case(&item.source) {
            details.push(kind.to_owned());
        }
        if !item.source.trim().is_empty() {
            details.push(item.source.clone());
        }
        details.push(item.clock());
        let head = row()
            .w_full()
            .min_w_0()
            .gap(px(10.))
            .child(row().size(px(TOOL_SIZE)).justify_center().child(icon(
                kind_icon(&item.kind),
                p.accent,
                LIST_GLYPH,
            )))
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        label(heading, 15., p.ink)
                            .id("preview-title")
                            .w_full()
                            .font_weight(FontWeight::NORMAL)
                            .truncate()
                            .tooltip(move |w, c| {
                                let title = title.clone();
                                gpui_component::tooltip::Tooltip::element(move |_, _| {
                                    label(title.clone(), 13., p.ink).max_w(px(420.))
                                })
                                .build(w, c)
                            }),
                    )
                    .child(label(details.join("  ·  "), 12., p.sub).w_full().truncate()),
            );
        let copied = self.clip_state.copied.is_some();
        let showing = self.clip_state.show_qr;
        let open = item.kind == "url"
            && (item.body.starts_with("https://") || item.body.starts_with("http://"));
        let two_rows = open && self.clip_state.code.is_some();
        let action = |id: &'static str, glyph: &'static str, title: &'static str, active: bool| {
            let (fill, ink, hover) = match id {
                "side-copy" => (p.accent, p.on_accent, p.accent_hover),
                _ if active => (p.selection, p.accent, p.field),
                _ => (p.field, p.ink, p.selection),
            };
            let name = ui(title);
            focusable_control(row().id(id), p)
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .gap(px(5.))
                .rounded(px(9.))
                .justify_center()
                .cursor_pointer()
                .bg(rgb(fill))
                .hover(move |v| v.bg(rgb(hover)))
                .when(two_rows || name.chars().count() <= 7, |v| {
                    v.child(icon(glyph, ink, 15.))
                })
                .child(label(name, 13., ink).truncate())
        };
        let bar = || row().w_full().flex_none().gap(px(8.));
        let mut top = bar().child(
            action(
                "side-copy",
                if copied { "copy-check" } else { "copy" },
                if copied { "已复制" } else { "复制" },
                false,
            )
            .on_click(cx.listener(|s, _, w, c| s.copy_detail(w, c))),
        );
        if open {
            let url = item.body.clone();
            top = top.child(
                action("open-url", "external-link", "打开", true)
                    .on_click(move |_, _, c| c.open_url(&url)),
            );
        }
        let mut actions = column().w_full().flex_none().gap(px(8.));
        if two_rows {
            actions = actions.child(top);
            top = bar();
        }
        top = top.child(
            action("side-share", "share", "发送", false).on_click(cx.listener(|s, _, w, c| {
                if let Page::Detail(i) = &s.page {
                    s.present(Page::Share(i.clone()), w, c)
                }
            })),
        );
        if self.clip_state.code.is_some() {
            top = top.child(action("side-qr", "scan-line", "二维码", showing).on_click(
                cx.listener(|s, _, w, c| {
                    if s.clip_state.show_qr {
                        s.hide_qr(c);
                    } else if s.qr_is_current(w, c) {
                        s.clip_state.show_qr = true;
                    }
                    c.notify();
                }),
            ));
        }
        let actions = actions.child(top);
        let content = if showing && let Some(code) = &self.clip_state.code {
            let space = f32::from(w.viewport_size().height)
                - if two_rows { 182. } else { 142. }
                - if item.groups.is_empty() { 0. } else { 40. };
            column()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .child(
                    div()
                        .id("enlarge")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .max_h(px(360.))
                        .cursor_pointer()
                        .on_click(cx.listener(|s, _, w, c| {
                            if s.qr_is_current(w, c)
                                && let Page::Detail(i) = &s.page
                                && let Some(code) = &s.clip_state.code
                            {
                                s.present(Page::Qr(code.clone(), i.section), w, c)
                            }
                        }))
                        .child(qr_art(code.clone())),
                )
                .when(
                    space > (code.width() + 8) as f32 / w.scale_factor() + 36.,
                    |v| v.child(label("点击二维码放大", 12., p.sub)),
                )
                .into_any_element()
        } else if item.kind == "image" {
            self.preview_image(p, w)
        } else {
            self.preview_content(item, p, w)
        };
        column()
            .size_full()
            .p(px(16.))
            .gap(px(12.))
            .child(preview_header(head, p))
            .when(!item.groups.is_empty(), |v| {
                v.child(
                    row()
                        .id("detail-tags")
                        .flex_none()
                        .overflow_x_scroll()
                        .gap(px(4.))
                        .children(
                            item.groups
                                .iter()
                                .cloned()
                                .map(|name| tag(name, p.sub, p.field)),
                        ),
                )
            })
            .child(
                div()
                    .min_h_0()
                    .flex_1()
                    .overflow_hidden()
                    .bg(rgb(p.surface))
                    .rounded(px(12.))
                    .child(content),
            )
            .child(actions)
            .into_any_element()
    }

    pub(super) fn preview_image(&self, p: Palette, w: &Window) -> AnyElement {
        if let Some(image) = &self.picture {
            let size = image.size(0);
            let bounds = preview_limit(size.width.0, size.height.0, w.scale_factor());
            row()
                .size_full()
                .justify_center()
                .child(
                    img(image.clone())
                        .size_full()
                        .when_some(bounds, |v, (width, height)| {
                            v.max_w(px(width)).max_h(px(height))
                        })
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        } else {
            let status = if self.picture_busy {
                "加载中…"
            } else {
                "无法预览图片"
            };
            row()
                .size_full()
                .justify_center()
                .child(label(ui(status), 13., p.sub))
                .into_any_element()
        }
    }

    pub(super) fn preview_content(&self, item: &Item, p: Palette, w: &Window) -> AnyElement {
        if item.kind == "sensitive" {
            column()
                .size_full()
                .justify_center()
                .items_center()
                .gap(px(10.))
                .child(icon("sensitive", p.sub, 24.))
                .child(label("敏感内容已隐藏", 14., p.sub))
                .into_any_element()
        } else if let Some(input) = &self.clip_state.preview {
            let width = w.viewport_size().width;
            wrapped_field(input, |v| {
                v.appearance(false)
                    .disabled(true)
                    .text_size(px(14.))
                    .text_color(rgb(p.ink))
                    .p(px(12.))
                    .when(matches!(self.page, Page::ClipRecord(_)), |v| {
                        v.w((width - px(42.)).max(px(1.)))
                    })
            })
            .fill_height()
            .into_any_element()
        } else {
            label(item.body.clone(), 13., p.sub).into_any_element()
        }
    }

    fn hide_qr(&mut self, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |owner, c| owner.close_page("qr", c));
        self.clip_state.show_qr = false;
    }

    fn qr_is_current(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Page::Detail(i) = &self.page
            && self.store.matches_card(i).unwrap_or(false)
        {
            return true;
        }
        self.hide_qr(cx);
        self.clip_state.code = None;
        // The action that held focus disappears on a stale selection.
        w.focus(&self.focus);
        self.error = ui("条目已变化，请重新选择").into();
        cx.notify();
        false
    }

    pub(super) fn copy_detail(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let result = match &self.page {
            Page::Detail(i) => crate::clipboard::restore(&self.store, i, w, c, false),
            Page::ClipRecord(i) if self.clip_state.record.is_some() => {
                crate::clipboard::copy_record(&self.store, i, w, c)
            }
            _ => return,
        };
        match result {
            Ok(()) => {
                self.error.clear();
                let now = std::time::Instant::now();
                self.clip_state.copied = Some(now);
                c.spawn(async move |weak, c| {
                    c.background_executor()
                        .timer(std::time::Duration::from_millis(1600))
                        .await;
                    let _ = weak.update(c, |s, c| {
                        if s.clip_state.copied == Some(now) {
                            s.clip_state.copied = None;
                            c.notify();
                        }
                    });
                })
                .detach();
            }
            Err(e) => self.error = e.to_string(),
        }
        c.notify();
    }
}

fn preview_limit(w: i32, h: i32, scale: f32) -> Option<(f32, f32)> {
    (w > 0 && h > 0 && scale > 0.).then_some((w as f32 / scale, h as f32 / scale))
}

#[cfg(test)]
mod limits {
    #[test]
    fn preview_keeps_small_sources_at_native_resolution() {
        assert_eq!(super::preview_limit(90, 45, 1.5), Some((60., 30.)));
        assert_eq!(super::preview_limit(0, 45, 1.), None);
        assert_eq!(super::preview_limit(90, 45, 0.), None);
    }
}
