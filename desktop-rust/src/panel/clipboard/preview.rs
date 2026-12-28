use super::*;

impl Panel {
    pub(in crate::panel) fn detail(
        &self,
        item: &Item,
        p: Palette,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A read-only Input measures its wrapping width at paint time. An
        // inactive side window has no caret timer, so arrange one extra draw
        // after layout and after a resize instead of waiting for a mouse event.
        let width = w.viewport_size().width;
        if self.clip_state.preview.is_some()
            && self.clip_state.preview_width.replace(Some(width)) != Some(width)
        {
            w.on_next_frame(|w, _| w.refresh());
        }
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
        let mut actions = row().w_full().flex_none().gap(px(6.));
        if self.code.is_some() {
            actions = actions.child(choice(
                "side-qr",
                if self.show_qr {
                    "纯文本"
                } else {
                    "二维码"
                },
                self.show_qr,
                p,
                cx.listener(|s, _, _, c| {
                    s.show_qr = !s.show_qr;
                    c.notify()
                }),
            ));
        }
        if !protected
            && item.kind == "url"
            && (item.body.starts_with("https://") || item.body.starts_with("http://"))
        {
            let url = item.body.clone();
            actions = actions.child(tile(
                "open-url",
                "external-link",
                "打开链接",
                p.sub,
                p.bg,
                p,
                move |_, _, c| c.open_url(&url),
            ));
        }
        actions = actions.child(div().flex_1()).child(tile(
            "side-share",
            "share",
            "发送到设备",
            p.sub,
            p.bg,
            p,
            cx.listener(|s, _, w, c| {
                if let Page::Detail(i) = &s.page {
                    s.present(Page::Share(i.clone()), w, c)
                }
            }),
        ));
        if !protected {
            actions = actions.child(button(
                "side-copy",
                if self.clip_state.copied.is_some() {
                    "已复制"
                } else {
                    "复制"
                },
                true,
                p,
                cx.listener(|s, _, w, c| {
                    let Page::Detail(i) = &s.page else { return };
                    match crate::clipboard::restore(&s.store, i, w, c, false) {
                        Ok(()) => {
                            s.error.clear();
                            let now = std::time::Instant::now();
                            s.clip_state.copied = Some(now);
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
                        Err(e) => s.error = e.to_string(),
                    }
                    c.notify();
                }),
            ));
        }
        let content = if protected {
            column()
                .size_full()
                .justify_center()
                .items_center()
                .gap(px(10.))
                .child(icon("sensitive", p.sub, 24.))
                .child(label("敏感内容已隐藏", 14., p.sub))
                .into_any_element()
        } else if self.show_qr
            && let Some(code) = &self.code
        {
            let side = (f32::from(w.viewport_size().width) - 60.)
                .min(f32::from(w.viewport_size().height) - 202.)
                .clamp((code.width() + 8) as f32 / w.scale_factor(), 320.);
            column()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("enlarge")
                        .size(px(side))
                        .cursor_pointer()
                        .on_click(cx.listener(|s, _, w, c| {
                            if let Page::Detail(i) = &s.page {
                                s.present(Page::Qr(i.body.clone(), i.section), w, c)
                            }
                        }))
                        .child(qr_art(code.clone())),
                )
                .child(label("点击二维码放大", 12., p.sub))
                .into_any_element()
        } else if let Some(image) = &self.picture {
            // Images in the UI store are PNG previews. Keep tiny originals
            // at their physical resolution, even on a scaled display.
            let bounds = preview_limit(&image.bytes, w.scale_factor());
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
        } else if let Some(input) = &self.clip_state.preview {
            Input::new(input)
                .appearance(false)
                .disabled(true)
                .text_size(px(14.))
                .text_color(rgb(p.ink))
                .p(px(12.))
                .h_full()
                .into_any_element()
        } else {
            label(item.body.clone(), 13., p.sub).into_any_element()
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
}

fn preview_limit(png: &[u8], scale: f32) -> Option<(f32, f32)> {
    let [a, b, c, d, e, f, g, h] = *png.get(16..24)? else {
        return None;
    };
    let w = u32::from_be_bytes([a, b, c, d]);
    let h = u32::from_be_bytes([e, f, g, h]);
    (w > 0 && h > 0 && scale > 0.).then_some((w as f32 / scale, h as f32 / scale))
}

#[cfg(test)]
mod limits {
    #[test]
    fn preview_keeps_small_sources_at_native_resolution() {
        let mut input = [0u8; 24];
        input[19] = 90;
        input[23] = 45;
        assert_eq!(super::preview_limit(&input, 1.5), Some((60., 30.)));
        assert_eq!(super::preview_limit(&input[..22], 1.), None);
        assert_eq!(super::preview_limit(&input, 0.), None);
    }
}
