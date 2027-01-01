use super::*;

// GPUI 0.2 may reuse truncated byte ranges on a wider DirectWrite layout.
// Clip the row geometrically and bound variable labels at grapheme boundaries.
fn caption_text(value: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut parts = value.graphemes(true);
    let mut result: String = parts.by_ref().take(100).collect();
    if parts.next().is_some() {
        result.push('…');
    }
    result.replace(['\r', '\n'], " ")
}

fn source_lines(url: &str) -> String {
    // Keep path segments together on compact windows.
    let mut rest = url;
    let mut lines = Vec::new();
    while let Some(prefix) = rest.get(..60)
        && rest.len() > 60
    {
        let end = prefix.rfind('/').filter(|i| *i >= 24).map_or(60, |i| i + 1);
        lines.push(&rest[..end]);
        rest = &rest[end..];
    }
    lines.push(rest);
    lines.join("\n")
}

fn version(index: usize) -> String {
    message("版本 {number}", &[("number", &(index + 1).to_string())])
}

fn size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MiB", bytes as f64 / 1048576.)
    }
}

impl History {
    fn picker(&self, side: usize, p: Palette, c: &Context<Self>) -> impl IntoElement + use<> {
        let count = self.record.history().revision_digests().len();
        let selected = self.indexes[side];
        let record = self.record.clone();
        let weak = c.weak_entity();
        Button::new(("revision-picker", side))
            .ghost()
            .child(
                row()
                    .gap(px(6.))
                    .child(label(version(selected), 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(icon("chevron-down", p.sub, 15.)),
            )
            .dropdown_menu_with_anchor(Corner::TopLeft, move |mut menu, _, _| {
                menu = menu.scrollable(true).max_h(px(288.));
                for index in (0..count).rev() {
                    let weak = weak.clone();
                    let mut caption = version(index);
                    if let Some(date) = record.history().imported_at(index) {
                        caption.push_str(
                            &date
                                .with_timezone(&chrono::Local)
                                .format(" · %Y-%m-%d %H:%M")
                                .to_string(),
                        );
                    }
                    if index + 1 == count {
                        caption.push_str(" · ");
                        caption.push_str(ui("当前版本"));
                    }
                    menu = menu.item(
                        PopupMenuItem::new(caption)
                            .checked(index == selected)
                            .on_click(move |_, _, c| {
                                let _ = weak.update(c, |s, c| {
                                    if s.indexes[side] != index || s.error.is_some() {
                                        s.indexes[side] = index;
                                        s.compare(c);
                                    }
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn files(&self, count: usize, p: Palette, cx: &mut Context<Self>) -> Div {
        let list = uniform_list(
            "skill-changes",
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                range
                    .filter_map(|i| {
                        let f = s.pair.as_ref()?.changes.get(i)?;
                        let (status, tint) = match f.change {
                            ChangeKind::Added => ("+", p.success),
                            ChangeKind::Removed => ("−", p.danger),
                            ChangeKind::Modified => ("~", p.accent),
                        };
                        let selected = s.file == Some(i);
                        Some(
                            row()
                                .id(("skill-change", i))
                                .w_full()
                                .h(px(38.))
                                .gap(px(5.))
                                .px(px(7.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .when(selected, |r| r.bg(rgb(p.selection)))
                                .when(!selected, |r| r.hover(|r| r.bg(rgb(p.field))))
                                .child(
                                    label(status, 15., tint)
                                        .w(px(13.))
                                        .font_weight(FontWeight::BOLD),
                                )
                                .child(
                                    label(
                                        caption_text(&f.path),
                                        13.,
                                        if selected { p.accent } else { p.ink },
                                    )
                                    .min_w_0()
                                    .flex_1()
                                    .whitespace_nowrap()
                                    .overflow_hidden(),
                                )
                                .on_click(c.listener(move |s, _, _, c| s.select_file(Some(i), c))),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.files.clone())
        .flex_1()
        .min_h_0()
        .pr(px(8.));
        column()
            .w(relative(0.29))
            .max_w(px(255.))
            .min_w_0()
            .h_full()
            .border_r_1()
            .border_color(rgb(p.divider))
            .pr(px(4.))
            .child(row().h(px(38.)).px(px(8.)).flex_shrink_0().child(label(
                message("{count} 处变化", &[("count", &count.to_string())]),
                12.,
                p.sub,
            )))
            .child(scroll_region(&self.files, list))
    }

    fn preview_pane(&self, p: Palette) -> Div {
        let mut pane = column().min_w_0().flex_1().min_h_0().h_full();
        if let Some(error) = self.error {
            return pane
                .items_center()
                .justify_center()
                .child(label(error, 13., p.danger));
        }
        let Some(pair) = &self.pair else {
            return pane
                .items_center()
                .justify_center()
                .child(label("正在比较…", 13., p.sub));
        };
        let path = self.selected_path().unwrap_or_default();
        let mut header = row()
            .w_full()
            .min_h(px(38.))
            .px(px(12.))
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                label(caption_text(path), 13., p.ink)
                    .id("selected-change-path")
                    .tooltip({
                        let path = path.to_owned();
                        move |w, c| {
                            let path = path.clone();
                            gpui_component::tooltip::Tooltip::element(move |_, _| {
                                div().max_w(px(360.)).child(path.clone())
                            })
                            .build(w, c)
                        }
                    })
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .flex_1()
                    .whitespace_nowrap()
                    .overflow_hidden(),
            );
        if let Some(file) = self.file {
            let (title, fg, bg) = match pair.changes[file].change {
                ChangeKind::Added => ("新增", p.success, p.success_bg),
                ChangeKind::Removed => ("已移除", p.danger, p.danger_bg),
                ChangeKind::Modified => ("已修改", p.accent, p.selection),
            };
            header = header.child(
                label(title, 11., fg)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .bg(rgb(bg)),
            );
        } else {
            header = header.child(label("文件内容相同", 12., p.sub));
        }
        let mut sides = row().w_full().flex_shrink_0().bg(rgb(p.bg));
        for (i, side) in pair.sides.iter().enumerate() {
            let bytes = side
                .files()
                .get(path)
                .map(|f| {
                    if f.executable {
                        format!("{} · {}", size(f.bytes), ui("可执行"))
                    } else {
                        size(f.bytes)
                    }
                })
                .unwrap_or_else(|| "—".to_owned());
            sides = sides.child(
                row()
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .px(px(12.))
                    .justify_between()
                    .child(
                        label(version(self.indexes[i]), 12., p.ink)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(
                        self.record.history().text_title(self.indexes[i]).is_some(),
                        |el| {
                            el.child(
                                label(
                                    caption_text(
                                        self.record
                                            .history()
                                            .text_title(self.indexes[i])
                                            .unwrap_or(""),
                                    ),
                                    12.,
                                    p.sub,
                                )
                                .ml(px(10.))
                                .min_w_0()
                                .flex_1()
                                .whitespace_nowrap()
                                .overflow_hidden(),
                            )
                        },
                    )
                    .child(label(bytes, 12., p.sub)),
            );
        }
        pane = pane.child(header).child(sides);
        let hint = match self.preview.as_ref() {
            Some(Preview::Text(blocks)) => {
                let body = column()
                    .id("skill-preview")
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .pr(px(8.))
                    .children(blocks.iter().map(|b| comparison_block(b, false, p)));
                return pane.child(scroll_region(&self.scroll, body));
            }
            Some(Preview::Directory) => "目录结构变化",
            Some(Preview::Binary) => "二进制文件，仅显示大小。",
            Some(Preview::LineEndings) => "仅换行符不同",
            Some(Preview::Large) => "文件超过 128 KiB，仅显示大小。",
            None => "正在比较…",
        };
        pane.child(
            column()
                .flex_1()
                .justify_center()
                .items_center()
                .gap(px(9.))
                .child(icon(
                    if path.ends_with('/') {
                        "folder"
                    } else {
                        "file"
                    },
                    p.dim,
                    23.,
                ))
                .child(label(hint, 13., p.sub)),
        )
    }

    fn confirmation(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let target = self.indexes[1];
        let source = self.record.history().update_source(target);
        let scripts = self.pair.as_ref().map_or(0, |pair| {
            pair.sides[1]
                .files()
                .values()
                .filter(|f| f.executable)
                .count()
        });
        column()
            .flex_1()
            .min_h_0()
            .justify_center()
            .items_center()
            .gap(px(14.))
            .p(px(16.))
            .child(icon("history", p.accent, 28.))
            .child(
                label(
                    message(
                        "将版本 {number} 恢复为新版本？",
                        &[("number", &(target + 1).to_string())],
                    ),
                    16.,
                    p.ink,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                label(
                    if self.record.history().text_only(target) {
                        if self.record.is_text() {"恢复标题和正文，保留当前分组、启用状态及作用范围。"}else{
                            "恢复标题和正文。附件仍可从历史找回。已有交付设置需要文件包时，将保留单文件包。"
                        }
                    } else if self.record.is_text(){
                        "恢复标题、正文及全部附件。此版本将作为文件包管理。"
                    }else {
                        "恢复正文和全部附件，保留启用状态、作用范围及交付设置。"
                    },
                    13.,
                    p.sub,
                )
                .text_center()
                .max_w(px(500.)),
            )
            .child(label("同步已启用的原生副本，保留手动修改。",12.,p.sub).text_center())
            .when_some(source, |view, url| {
                if url.is_empty() {
                    return view.child(label("恢复为本地版本，移除在线更新地址。",12.,p.sub));
                }
                // The allowlist is ASCII. Bound the line length even for
                // long repository paths without hiding the destination.
                let address = source_lines(url);
                view.child(column().gap(px(4.)).items_center().px(px(14.)).py(px(9.)).rounded(px(9.)).bg(rgb(p.field))
                     .child(label("同时恢复更新地址。仅在手动更新时联网。",12.,p.sub))
                     .child(label(address,12.,p.ink).text_center()))
            })
            .when(scripts>0, |view|view.child(label(message(if cfg!(unix) {
                "将为 {count} 个文件恢复所有者执行权限。"
            }else{
                "保留 {count} 个文件的可执行标记，Windows 下不更改权限。"
            }, &[("count",&scripts.to_string())]),12.,p.sub).text_center()))
            .child(
                row()
                    .gap(px(10.))
                    .child(button(
                        "cancel-restore",
                        "取消",
                        false,
                        p,
                        c.listener(|s, _, w, c| {
                            w.focus(&s.focus);
                            s.confirm = false;
                            c.notify();
                        }),
                    ))
                    .child(button(
                        "apply-restore",
                        "确认恢复",
                        true,
                        p,
                        c.listener(move |s, _, _, c| {
                            if s.confirm && target == s.indexes[1] && s.can_restore() {
                                s.confirm = false;
                                c.emit(Restore(target));
                                c.notify();
                            }
                        }),
                    )),
            )
    }
}

impl Render for History {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        if self.confirm {
            w.focus(&self.focus);
            return self.confirmation(p, c).track_focus(&self.focus);
        }
        let mut bar = row()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .gap(px(7.))
            .child(self.picker(0, p, c))
            .child(
                button(
                    "reverse-pair",
                    "⇄",
                    false,
                    p,
                    c.listener(|s, _, _, c| {
                        s.indexes.swap(0, 1);
                        s.compare(c);
                    }),
                )
                .tooltip(|w, c| gpui_component::tooltip::Tooltip::new(ui("交换版本")).build(w, c)),
            )
            .child(self.picker(1, p, c))
            .child(div().flex_1());
        if self.can_restore() {
            bar = bar.child(button(
                "review-restore",
                message(
                    "恢复版本 {number}",
                    &[("number", &(self.indexes[1] + 1).to_string())],
                ),
                false,
                p,
                c.listener(|s, _, _, c| {
                    s.confirm = true;
                    c.notify();
                }),
            ));
        } else if self.unsaved {
            bar = bar.child(label("请先保存或放弃当前修改。", 12., p.sub));
        } else if self.indexes[1] + 1 == self.record.history().revision_digests().len() {
            bar = bar.child(tag("当前版本", p.success, p.success_bg));
        }
        let count = self.pair.as_ref().map_or(0, |pair| pair.changes.len());
        let mut body = row()
            .w_full()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(p.divider))
            .overflow_hidden();
        if count > 0 {
            body = body.child(self.files(count, p, c));
        }
        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(px(10.))
            .child(bar)
            .track_focus(&self.focus)
            .child(body.child(self.preview_pane(p)))
    }
}

#[cfg(test)]
mod tests {
    use super::{caption_text, source_lines};
    #[test]
    fn source_keeps_each_visible_path_segment_intact() {
        let raw = "https://github.com/example/tide/tree/main/skills/qa";
        assert_eq!(source_lines(raw), raw);
        let long = format!("{raw}/{}", "m".repeat(63));
        assert_eq!(
            source_lines(&long).lines().next(),
            Some(format!("{raw}/").as_str())
        );
        assert_eq!(source_lines(&long).replace('\n', ""), long);
    }
    #[test]
    fn bounded_label_keeps_chinese_and_joined_emoji_intact() {
        let title = "潮汐 · 冬日";
        assert_eq!(caption_text(title), title);
        let emoji = "👩‍💻";
        assert_eq!(
            caption_text(&format!("{}{}冬", "潮".repeat(99), emoji)),
            format!("{}{}…", "潮".repeat(99), emoji)
        );
    }
}
