use super::commands::menu_for;
use super::*;
use gpui_component::Icon;

impl Workspace {
    pub(super) fn resource_card(
        &self,
        index: usize,
        item: Item,
        w: &Window,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = w.viewport_size().width;
        let search = Matches::new(&self.query).for_width(width - px(157.));
        let available = item.enabled;
        let copied = self.just_copied(&item);
        let copy = item.clone();
        let edit = item.clone();
        let owner = cx.weak_entity();
        let popup_owner = owner.clone();
        let more = item.clone();
        let details = self.content.read(cx).card_details(index, &item.id);
        let manual_template = details.is_some_and(|card| card.manual_template);
        let mut labels = Vec::new();
        let mut add = |value: &str| {
            let value = value.trim();
            if !value.is_empty()
                && !labels
                    .iter()
                    .any(|s: &String| s.eq_ignore_ascii_case(value))
            {
                labels.push(value.to_owned());
            }
        };
        if manual_template {
            add(crate::locale::ui("模板"));
        }
        match item.kind.as_str() {
            "skill" => {
                if let Some(data) = details {
                    add(crate::locale::ui(if data.variant == "在线" {
                        "在线"
                    } else {
                        "本地"
                    }));
                    if data.scoped {
                        add(crate::locale::ui("限定范围"));
                    }
                }
            }
            "mcp" => {
                if let Some(data) = details {
                    add(&data.variant);
                }
            }
            _ => {
                for group in &item.groups {
                    if !matches!(group.as_str(), "Prompt" | "Prompts" | "提示词") {
                        add(group);
                    }
                }
            }
        }
        if let Some(data) = details {
            for tag in &data.tags {
                add(tag);
            }
        }
        let extra = labels.len().saturating_sub(4);
        labels.truncate(4);
        if extra > 0 {
            labels.push(format!("+{extra}"));
        }
        let title = details
            .map(|v| &v.name)
            .filter(|s| !s.is_empty())
            .unwrap_or(&item.title)
            .clone();
        let summary = details
            .and_then(|data| {
                let summary = if item.kind == "mcp" {
                    // The transport is already next to the kind. Keep the public host
                    // or executable name as the summary, never the raw configuration.
                    data.summary
                        .strip_prefix(&data.variant)?
                        .strip_prefix(" · ")?
                } else {
                    data.summary.as_str()
                };
                (!summary.is_empty()).then(|| summary.to_owned())
            })
            .unwrap_or_else(|| {
                if item.kind == "mcp" {
                    crate::locale::ui("MCP 服务配置").to_owned()
                } else {
                    item.summary()
                }
            });

        let summary = if !search.contains(&title) && !search.contains(&summary) {
            self.content
                .read(cx)
                .context(index)
                .map(str::to_owned)
                .unwrap_or(summary)
        } else {
            summary
        };

        // Outer gutters, row padding, icon, gap and a small trailing inset.
        let summary_width = (width - px(20. + 14. + TOOL_SIZE + 10. + 6.)).max(px(1.));
        // Measure fallback glyphs. Keep a late match intact for the search excerpt.
        let summary = if search.contains(&summary) {
            summary
        } else {
            crate::panel::fitted_line(&summary, summary_width, 13., FontWeight::NORMAL, w)
        };

        // Keep copy one click away. The same context menu is available from
        // the visible ellipsis and a right click anywhere in the row.
        let actions = row()
            .flex_shrink_0()
            .gap(px(4.))
            .child(tile(
                SharedString::from(format!("copy-{}", item.id)),
                if copied {
                    "check"
                } else if manual_template {
                    "text-cursor-input"
                } else {
                    "copy"
                },
                if copied {
                    "已复制"
                } else if manual_template {
                    "填写模板"
                } else if item.kind == "mcp" {
                    "复制配置模板"
                } else {
                    "复制"
                },
                if copied { p.success } else { p.sub },
                if copied { p.success_bg } else { p.surface },
                p,
                cx.listener(move |s, _, w, c| {
                    c.stop_propagation();
                    s.write_item(&copy, w, Transfer::Copy, c);
                }),
            ))
            .child(
                compact_menu(SharedString::from(format!("options-{}", item.id)), p)
                    .w(px(TOOL_SIZE))
                    .dropdown_caret(false)
                    .icon(Icon::default().path(symbol_path("details")))
                    .dropdown_menu_with_anchor(Corner::TopRight, move |m, _, c| {
                        menu_for(m, &more, &popup_owner, c)
                    }),
            );
        let selected = self.selected.as_ref() == Some(&item.id)
            && (self.control_down || self.keyboard_selection || !self.query.trim().is_empty());
        let labels = labels.join("  ·  ");
        row()
            .id(SharedString::from(format!("resource-{}", item.id)))
            .w_full()
            .h(px(88.))
            .pl(px(8.))
            .pr(px(6.))
            .gap(px(10.))
            .rounded(px(LIST_RADIUS))
            .bg(rgb(if selected { p.selection } else { p.surface }))
            .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.field))))
            .child(column().h_full().pt(px(7.)).flex_shrink_0().child(
                row().size(px(TOOL_SIZE)).justify_center().child(icon(
                    kind_icon(&item.kind),
                    if available { p.accent } else { p.dim },
                    LIST_GLYPH,
                )),
            ))
            .child(
                column()
                    .h_full()
                    .py(px(7.))
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        row()
                            .w_full()
                            .gap(px(6.))
                            .child(
                                row()
                                    .id(SharedString::from(format!("edit-{}", item.id)))
                                    .min_w_0()
                                    .flex_1()
                                    .h(px(28.))
                                    .gap(px(6.))
                                    .cursor_pointer()
                                    .tooltip(|w, c| {
                                        gpui_component::tooltip::Tooltip::element(|_, _| {
                                            crate::locale::ui("编辑")
                                        })
                                        .build(w, c)
                                    })
                                    .on_click(cx.listener(move |s, _, w, c| {
                                        s.present(Page::Edit(edit.clone()), w, c)
                                    }))
                                    .child(
                                        search
                                            .line(
                                                title,
                                                14.,
                                                if available { p.ink } else { p.sub },
                                                p,
                                            )
                                            .min_w_0()
                                            .line_clamp(1)
                                            .text_ellipsis()
                                            .font_weight(FontWeight::NORMAL),
                                    )
                                    .when(!available, |r| {
                                        r.child(div().flex_shrink_0().child(tag(
                                            "已停用",
                                            p.sub,
                                            p.field,
                                        )))
                                    }),
                            )
                            .child(actions),
                    )
                    .child(
                        search
                            .line(summary, 13., p.sub, p)
                            .w(summary_width)
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .child(
                        row()
                            .min_w_0()
                            .h(px(21.))
                            .gap(px(7.))
                            .child(
                                label(kind_name(&item.kind), 12., p.dim)
                                    .font_weight(FontWeight::NORMAL)
                                    .flex_shrink_0(),
                            )
                            .when(!labels.is_empty(), |v| {
                                v.child(div().size(px(3.)).rounded_full().bg(rgb(p.dim)))
                                    .child(
                                        search
                                            .line(labels, 12., p.dim, p)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate(),
                                    )
                            }),
                    ),
            )
            .context_menu(move |m, _, c| menu_for(m, &item, &owner, c))
            .into_any_element()
    }
}
