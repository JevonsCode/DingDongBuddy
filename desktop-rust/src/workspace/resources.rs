use super::commands::{Command, menu_for};
use super::*;

impl Workspace {
    pub(super) fn resource_card(
        &self,
        index: usize,
        item: Arc<Item>,
        w: &Window,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = w.viewport_size().width;
        // Outer gutters, row padding, icon, both gaps and the action grid.
        let action_width = 2. * TOOL_SIZE + 4.;
        let summary_width =
            (width - px(20. + 14. + TOOL_SIZE + 10. + action_width + 10.)).max(px(1.));
        let search = Matches::new(&self.query).for_width(summary_width);
        let available = item.enabled;
        let copied = self.just_copied(&item);
        let edit = item.clone();
        let owner = cx.weak_entity();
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

        let summary =
            search.resource_summary(&title, summary, self.content.read(cx).context(index));

        // Measure fallback glyphs. Keep a late match intact for the search excerpt.
        let summary = if search.contains(&summary) {
            summary
        } else {
            crate::panel::fitted_line(&summary, summary_width, 13., FontWeight::NORMAL, w)
        };

        // Keep the original two-by-two actions in fixed slots. The
        // contextual menu and Ctrl+K still expose the template alternatives.
        let action = |id: &'static str, glyph, tip, tint, fill, command| {
            let target = item.clone();
            tile(
                // Tooltip state follows the current verb, even under a stationary pointer.
                SharedString::from(format!("{id}-{glyph}-{}", item.id)),
                glyph,
                tip,
                tint,
                fill,
                p.resource_action(tint),
                cx.listener(move |s, _, w, c| {
                    c.stop_propagation();
                    s.perform(command, Some((*target).clone()), w, c);
                }),
            )
            .rounded(px(8.))
            .when(fill == p.field, |v| {
                v.group_hover("resource-card", move |v| v.bg(rgb(p.surface)))
            })
        };
        let status = action(
            "resource-status",
            if available { "check" } else { "pause" },
            if available { "停用" } else { "启用" },
            if available { p.success } else { p.dim },
            if available { p.success_bg } else { p.field },
            Command::Toggle,
        );
        let copy = action(
            "copy",
            if copied {
                "copy-check"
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
            if copied { p.success_bg } else { p.field },
            if manual_template {
                Command::UsePrompt
            } else {
                Command::Copy
            },
        );
        let actions = column()
            .flex_shrink_0()
            .w(px(action_width))
            .gap(px(4.))
            .child(row().gap(px(4.)).child(status).child(copy))
            .child(
                row()
                    .gap(px(4.))
                    .child(action(
                        "resource-edit",
                        "edit",
                        "编辑",
                        p.sub,
                        p.field,
                        Command::Edit,
                    ))
                    .child(action(
                        "resource-delete",
                        "delete",
                        "删除",
                        p.danger,
                        p.field,
                        Command::Delete,
                    )),
            );
        let selected = self.is_selected(&item)
            && (self.history_keys.rows()
                || self.keyboard_selection
                || !self.query.trim().is_empty());
        let labels = labels.join("  ·  ");
        row()
            .id(SharedString::from(format!("resource-{}", item.id)))
            .group("resource-card")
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
                        row().w_full().gap(px(6.)).child(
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
                                    s.perform(Command::Edit, Some((*edit).clone()), w, c)
                                }))
                                .child(
                                    search
                                        .line(title, 14., if available { p.ink } else { p.sub }, p)
                                        .min_w_0()
                                        .line_clamp(1)
                                        .text_ellipsis()
                                        .font_weight(FontWeight::NORMAL),
                                )
                                .when(!available, |r| {
                                    r.child(div().flex_shrink_0().child(tag(
                                        "已停用",
                                        p.sub,
                                        p.divider,
                                    )))
                                }),
                        ),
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
            .child(actions)
            .context_menu(move |m, _, c| menu_for(m, &item, &owner, c))
            .into_any_element()
    }
}
