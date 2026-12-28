use super::*;

impl Workspace {
    fn overview(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> Div {
        let counts = self.activity_view.read(cx).counts;
        let summary = counts.map_or_else(
            || "—".to_owned(),
            |c| {
                crate::locale::message(
                    "{hours} 小时内完成 {count} 次",
                    &[
                        ("hours", &c.hours.to_string()),
                        ("count", &c.completed.to_string()),
                    ],
                )
            },
        );
        let owner = cx.weak_entity();
        let port = self.status.api_port.get();
        let badge = self.welcome.badge();
        let status = match badge {
            Some("需要更新") => "接入待更新",
            Some("MCP") => "接入 Agent",
            _ => "Agent API",
        };
        let endpoint = port.map_or_else(
            || crate::locale::ui("待确认").to_owned(),
            |port| format!("127.0.0.1:{port}"),
        );
        let agent = format!("{}  ·  {endpoint}", crate::locale::ui(status));
        let stats = compact_menu("activity-summary", p)
            .w(px(TOOL_SIZE))
            .p_0()
            .flex_none()
            .tooltip(if badge.is_some() {
                format!("{}  ·  {}", summary, crate::locale::ui(status))
            } else {
                summary.clone()
            })
            .child(
                row()
                    .relative()
                    .size(px(22.))
                    .justify_center()
                    .child(icon("chart-no-axes-column", p.sub, 17.))
                    .when(badge.is_some(), |v| {
                        v.child(
                            div()
                                .absolute()
                                .top_0()
                                .right_0()
                                .size(px(6.))
                                .rounded_full()
                                .bg(rgb(p.marker())),
                        )
                    }),
            )
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.min_w(px(188.)).label(summary.clone());
                for (tab, title, count) in [
                    (1, "资源", counts.map(|v| v.library)),
                    (2, "剪贴板", counts.map(|v| v.clipboard)),
                ] {
                    let owner = owner.clone();
                    let count = count.map_or_else(|| "—".to_owned(), |n| n.to_string());
                    let text = format!("{}  ·  {count}", crate::locale::ui(title));
                    menu = menu.item(PopupMenuItem::new(text).on_click(move |_, w, c| {
                        let _ = owner.update(c, |s, c| s.navigate(tab, w, c));
                    }));
                }
                let owner = owner.clone();
                menu.separator()
                    .item(PopupMenuItem::new(agent.clone()).on_click(move |_, w, c| {
                        let _ = owner.update(c, |s, c| s.present(Page::AgentApi, w, c));
                    }))
            });
        row()
            .w_full()
            .flex_none()
            .gap(px(4.))
            .h(px(39.))
            .pt(px(3.))
            .pb(px(6.))
            .px(px(6.))
            .child(
                self.activity_view
                    .update(cx, |feed, c| feed.filters(p, w, c)),
            )
            .child(stats)
            .child(tile(
                "activity-more",
                "history",
                "通知历史",
                p.sub,
                p.surface,
                p,
                cx.listener(|s, _, w, c| {
                    s.present(
                        Page::ManagerAt(crate::resource_manager::Destination::Activity),
                        w,
                        c,
                    )
                }),
            ))
            .child(tile(
                "manage-reminders",
                "settings-2",
                "提醒设置",
                p.sub,
                p.surface,
                p,
                cx.listener(|s, _, w, c| s.present(Page::Reminders, w, c)),
            ))
            .child(self.actions_button(p, cx))
    }

    pub(super) fn activity(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        column()
            .id("activity-list")
            .flex_1()
            .min_h_0()
            .px(px(10.))
            .child(self.overview(p, w, cx))
            .child(self.activity_view.clone())
            .into_any_element()
    }
}
