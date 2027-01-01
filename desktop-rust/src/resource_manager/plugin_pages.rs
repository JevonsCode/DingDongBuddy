use super::*;
impl ResourceManager {
    pub(super) fn clear_plugin(&mut self) {
        self.plugin = None;
        self.show_inventory = false;
        self.screenshot_view = None;
        self.selection_view = None;
    }
    fn read_inventory(&mut self, c: &mut Context<Self>) {
        if self.inventory_busy {
            return;
        }
        self.inventory_busy = true;
        c.notify();
        c.spawn(async move |v, c| {
            let result = c
                .background_executor()
                .spawn(async { super::inventory::local() })
                .await;
            let _ = v.update(c, |s, c| {
                if s.modules.library {
                    s.inventory = Some(result);
                }
                s.inventory_busy = false;
                c.notify();
            });
        })
        .detach();
    }
    pub(super) fn inventory_screen(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        use crate::locale::{message, ui};
        let Some(result) = &self.inventory else {
            return widgets::empty_state("plug", "尚未读取本机清单", p.accent, p.selection, p)
                .child(
                    label(
                        "查看 Codex 和 Claude Code 注册的插件，仅在你操作时读取。",
                        13.,
                        p.sub,
                    )
                    .text_center(),
                )
                .child(
                    widgets::action(
                        "manager-inventory-read",
                        "refresh",
                        if self.inventory_busy {
                            "正在读取…"
                        } else {
                            "读取本机清单"
                        },
                        true,
                        p,
                        cx.listener(|s, _, w, c| {
                            w.focus(&s.manager_focus);
                            s.read_inventory(c);
                        }),
                    )
                    .mt(px(4.)),
                )
                .into_any_element();
        };
        let mut view = column()
            .id("manager-agent-plugin-list")
            .track_scroll(&self.inventory_scroll)
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(16.));
        for (host, entries) in [("Codex", &result.codex), ("Claude Code", &result.claude)] {
            let mut list = column().w_full().flex_shrink_0().gap(px(3.)).child(
                row()
                    .gap(px(9.))
                    .h(px(33.))
                    .child(label(host, 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .when_some(entries.as_ref().ok(), |v, items| {
                        v.child(label(items.len().to_string(), 13., p.sub))
                    }),
            );
            list = match entries {
                Ok(items) if items.is_empty() => {
                    list.child(label("清单未报告已安装插件。", 13., p.sub))
                }
                Ok(items) => {
                    for item in items {
                        let (state, color) = match item.enabled {
                            Some(true) => ("配置已启用", p.success),
                            Some(false) => ("配置已禁用", p.sub),
                            None => ("启用状态待确认", p.sub),
                        };
                        let version = item.version.as_deref().unwrap_or(ui("未报告"));
                        let source = item.market.as_deref().map_or_else(
                            || ui("来源未知").to_owned(),
                            |name| format!("{} · {name}", ui("插件市场")),
                        );
                        let details = message(
                            "{source}　·　版本 {version}",
                            &[("source", &source), ("version", version)],
                        );
                        list = list.child(
                            row()
                                .w_full()
                                .gap(px(14.))
                                .min_h(px(62.))
                                .py(px(10.))
                                .border_b_1()
                                .border_color(rgb(p.divider))
                                .child(
                                    row()
                                        .size(px(35.))
                                        .rounded(px(10.))
                                        .bg(rgb(p.selection))
                                        .justify_center()
                                        .flex_shrink_0()
                                        .child(icon("plug", p.accent, 18.)),
                                )
                                .child(
                                    column()
                                        .min_w_0()
                                        .flex_1()
                                        .gap(px(4.))
                                        .child(
                                            label(item.name.clone(), 14., p.ink)
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(label(details, 13., p.sub)),
                                )
                                .child(
                                    row()
                                        .gap(px(7.))
                                        .flex_shrink_0()
                                        .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                                        .child(label(state, 13., color)),
                                ),
                        );
                    }
                    list
                }
                Err(error) => list.child(label(
                    crate::locale::search_term(error)
                        .unwrap_or(error)
                        .to_owned(),
                    13.,
                    p.sub,
                )),
            };
            view = view.child(list);
        }
        view.child(column().gap(px(5.)).flex_shrink_0().child(label("“配置已启用”来自原生配置，不代表工具已调用成功。Claude Code 仅读取用户级启用配置，项目和本地范围的启用状态仍待确认。",12.,p.sub).line_height(px(19.)))
              .child(label("插件可提供 Skill、MCP 等组件。工具归属于 MCP 服务或宿主；此处不安装工具，也不代表运行时可用性已验证。",12.,p.sub).line_height(px(19.)))).into_any_element()
    }
    pub(super) fn plugins_screen(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut view = column()
            .size_full()
            .min_h_0()
            .min_w_0()
            .px(px(widgets::GUTTER))
            .py(px(24.))
            .gap(px(15.));
        if self.show_inventory || self.plugin.is_some() {
            let content = if self.show_inventory {
                scroll_region(&self.inventory_scroll, self.inventory_screen(p, cx))
                    .id("manager-inventory-viewport")
                    .into_any_element()
            } else {
                match self.plugin {
                    Some("截图") => self
                        .screenshot_view
                        .clone()
                        .map(IntoElement::into_any_element),
                    Some("系统级划词工具") => self
                        .selection_view
                        .clone()
                        .map(IntoElement::into_any_element),
                    _ => None,
                }
                .unwrap_or_else(|| {
                    label(
                        "暂时无法加载插件，请从 DingDong 重新打开此窗口。",
                        13.,
                        p.sub,
                    )
                    .into_any_element()
                })
            };
            return view
                .child(
                    row()
                        .gap(px(12.))
                        .child(widgets::action(
                            "manager-plugin-back",
                            "arrow-left",
                            if self.destination == Destination::Resources {
                                "返回资源列表"
                            } else {
                                "返回插件"
                            },
                            false,
                            p,
                            cx.listener(|s, _, w, c| {
                                w.focus(&s.manager_focus);
                                if s.destination == Destination::Resources {
                                    s.back(c);
                                } else if s.dirty(c) {
                                    s.pending_leave = Some(Destination::Plugins);
                                } else {
                                    s.clear_plugin();
                                }
                                c.notify();
                            }),
                        ))
                        .child(icon("chevron-right",p.sub,15.))
                        .child(label(self.plugin.unwrap_or("Agent 插件"),17.,p.ink).font_weight(FontWeight::SEMIBOLD))
                        .child(div().flex_1())
                        .when(self.show_inventory && self.inventory.is_some(), |v| {
                            v.child(widgets::action("manager-inventory-refresh","refresh",if self.inventory_busy{"正在读取…"}else{"刷新清单"},false,p,cx.listener(|s,_,_,c|s.read_inventory(c))))
                        }),
                )
                .when(self.show_inventory, |v|v.child(label("只读查看 Codex 和 Claude Code 的插件；安装、更新、启停和卸载由原生 Agent 管理。",13.,p.sub).line_height(px(20.))))
                .child(column().flex_1().min_h_0().child(content))
                .into_any_element();
        }
        view = view
            .child(
                row()
                    .justify_between()
                    .child(widgets::heading("插件", p))
                    .child(widgets::action(
                        "manager-agent-plugins",
                        "plug",
                        "Agent 插件",
                        false,
                        p,
                        cx.listener(|s, _, w, c| {
                            w.focus(&s.manager_focus);
                            s.show_inventory = true;
                            c.notify();
                        }),
                    )),
            )
            .child(label("管理 DingDong 自身的可选扩展功能。", 13., p.sub));
        if !self.modules.clipboard {
            return view
                .child(label("剪贴板已关闭", 13., p.sub))
                .into_any_element();
        }
        let mut list = column()
            .id("manager-plugin-list")
            .track_scroll(&self.plugins_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (index, (title, caption, glyph)) in [
            ("截图", "用自定义快捷键打开系统截图工具。", "image"),
            (
                "系统级划词工具",
                "在支持读取选区的 App 中显示轻量工具条。复制始终本地完成；翻译和解释需要你配置可用的模型服务。",
                "text",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            list = list.child(
                focusable_control(row().id(("plugin-row", index)),p)
                    .cursor_pointer()
                    .gap(px(15.))
                    .px(px(10.))
                    .py(px(20.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(p.divider))
                    .hover(move |r| r.bg(rgb(p.bg)))
                    .focus(move |r| r.bg(rgb(p.selection)))
                    .on_click(cx.listener(move |s, _, w, c| s.open_plugin(title, w, c)))
                    .child(
                        row()
                            .size(px(42.))
                            .rounded(px(12.))
                            .bg(rgb(p.selection))
                            .justify_center()
                            .child(icon(glyph, p.accent, 21.)),
                    )
                    .child(column().flex_1().min_w_0().gap(px(5.))
                        .child(label(title, 15., p.ink).font_weight(FontWeight::SEMIBOLD))
                        .child(label(caption, 13., p.sub).line_height(px(20.))))
                    .child(icon("chevron-right", p.dim, 17.)),
            );
        }
        view.child(scroll_region(&self.plugins_scroll, list).id("manager-plugins-viewport"))
            .into_any_element()
    }
    fn open_plugin(&mut self, title: &'static str, w: &mut Window, c: &mut Context<Self>) {
        let modules = Modules::load(&self.store);
        if !modules.library || !modules.clipboard {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let status = owner.read(c).status.clone();
        match title {
            "截图" => {
                self.screenshot_view = Some(c.new(|cx| {
                    crate::screenshot_plugin::ScreenshotView::new(
                        self.store.clone(),
                        status,
                        self.appearance.clone(),
                        cx,
                    )
                }))
            }
            "系统级划词工具" => {
                self.selection_view = Some(c.new(|cx| {
                    crate::selection_plugin::SelectionSettings::new(
                        status.selection.clone(),
                        self.appearance.clone(),
                        w,
                        cx,
                    )
                }))
            }
            _ => return,
        }
        w.focus(&self.manager_focus);
        self.plugin = Some(title);
        c.notify();
    }
}
