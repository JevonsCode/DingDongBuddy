use super::*;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Destination {
    #[default]
    Resources,
    Folder,
    Plugins,
    Clipboard,
    Activity,
    Tokens,
    Companion,
    Agents,
    Issues,
}

impl Destination {
    pub(crate) const ALL: [Self; 9] = [
        Self::Resources,
        Self::Folder,
        Self::Clipboard,
        Self::Plugins,
        Self::Agents,
        Self::Companion,
        Self::Activity,
        Self::Tokens,
        Self::Issues,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Resources => "资源库",
            Self::Folder => "资源文件夹",
            Self::Plugins => "插件",
            Self::Clipboard => "剪贴板",
            Self::Activity => "最近通知",
            Self::Tokens => "Token 用量",
            Self::Companion => "AI+",
            Self::Agents => "Agent 接入",
            Self::Issues => "问题",
        }
    }

    pub(super) fn glyph(self) -> &'static str {
        match self {
            Self::Resources => "library",
            Self::Folder => "path",
            Self::Plugins => "plug",
            Self::Clipboard => "clipboard",
            Self::Activity => "bell",
            Self::Tokens => "chart",
            Self::Companion => "skill",
            Self::Agents => "mcp",
            Self::Issues => "circle-alert",
        }
    }

    pub(crate) fn from_route(txt: &str) -> Self {
        match txt {
            "resources" => Self::Resources,
            "folder" => Self::Folder,
            "plugins" => Self::Plugins,
            "clipboard" => Self::Clipboard,
            "recentAgents" => Self::Activity,
            "tokenUsage" => Self::Tokens,
            "aiCompanion" => Self::Companion,
            "agentAdapters" => Self::Agents,
            "issues" => Self::Issues,
            _ => Self::Resources,
        }
    }
}

const RAIL: f32 = 70.;

impl ResourceManager {
    pub(super) fn sidebar_width(&self, w: &Window) -> f32 {
        if self.collapsed || w.viewport_size().width < px(890.) {
            RAIL
        } else if crate::locale::language_code() == "es" {
            222.
        } else {
            202.
        }
    }

    pub(super) fn sidebar(&self, w: &Window, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let width = self.sidebar_width(w);
        let compact = width == RAIL;
        let mut links = column()
            .id("manager-sections")
            .track_scroll(&self.nav_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut last_group = None;
        for (idx, d) in Destination::ALL.into_iter().enumerate() {
            if !d.available(self.modules) {
                continue;
            }
            let index = idx / 3;
            if last_group != Some(index) {
                let has_previous = last_group.replace(index).is_some();
                let group = ["工作空间", "扩展与接入", "使用记录"][index];
                links = links.child(
                    row()
                        .flex_shrink_0()
                        .h(px(if compact { 20. } else { 27. }))
                        .when(has_previous && !compact, |v| v.mt(px(17.)))
                        .px(px(12.))
                        .when(!compact, |v| {
                            v.child(label(group, 12., p.dim).font_weight(FontWeight::MEDIUM))
                        })
                        .when(compact && has_previous, |v| {
                            v.child(div().h(px(1.)).w_full().bg(rgb(p.border)))
                        }),
                );
            }
            let selected = self.destination == d;
            let has_issues = d == Destination::Issues && !self.issues.is_empty();
            let color = if selected { p.accent } else { p.ink };
            links = links.child(
                focusable_control(row().id(("manager-navigation", idx)), p)
                    .h(px(40.))
                    .mb(px(2.))
                    .flex_shrink_0()
                    .rounded(px(10.))
                    .gap(px(11.))
                    .when(compact, |v| v.justify_center())
                    .when(!compact, |v| v.px(px(12.)))
                    .when(selected, |v| v.bg(rgb(p.selection)))
                    .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.field))))
                    .focus(move |v| v.bg(rgb(p.selection)))
                    .cursor_pointer()
                    .child(icon(
                        d.glyph(),
                        if selected { p.accent } else { p.sub },
                        18.,
                    ))
                    .when(!compact, |v| {
                        v.child(
                            label(d.label(), 14., color)
                                .min_w_0()
                                .flex_1()
                                .line_clamp(1)
                                .text_ellipsis()
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                }),
                        )
                    })
                    .when(has_issues, |v| {
                        if compact {
                            return v.child(div().size(px(6.)).rounded_full().bg(rgb(p.danger)));
                        }
                        let count = if self.issues.len() > 99 {
                            "99+".to_owned()
                        } else {
                            self.issues.len().to_string()
                        };
                        v.child(tag(count, p.danger, p.danger_bg))
                    })
                    .when(compact, |v| {
                        v.tooltip(move |w, c| {
                            gpui_component::tooltip::Tooltip::new(crate::locale::ui(d.label()))
                                .build(w, c)
                        })
                    })
                    .on_click(cx.listener(move |s, _, w, c| s.navigate(d, w, c))),
            );
        }
        let toggle = tile(
            "manager-collapse",
            if compact {
                "panel-left-open"
            } else {
                "panel-left-close"
            },
            if compact {
                "展开侧栏"
            } else {
                "收起侧栏"
            },
            p.sub,
            p.bg,
            p,
            cx.listener(|s, _, _, c| {
                s.collapsed = !s.collapsed;
                c.notify();
            }),
        );
        column()
            .flex_shrink_0()
            .w(px(width))
            .h_full()
            .pt(px(if cfg!(windows) { 15. } else { 18. }))
            .pb(px(14.))
            .px(px(12.))
            .bg(rgb(p.bg))
            .when(!cfg!(windows), |v| {
                v.child(
                    row()
                        .h(px(42.))
                        .mb(px(15.))
                        .gap(px(9.))
                        .when(compact, |v| v.justify_center())
                        .when(!compact, |v| v.px(px(9.)))
                        .child(mascot())
                        .when(!compact, |v| {
                            v.child(label("DingDong", 18., p.ink).font_weight(FontWeight::BOLD))
                        }),
                )
            })
            .child(scroll_region(&self.nav_scroll, links).id("manager-sidebar-viewport"))
            .child(
                row()
                    .mt(px(12.))
                    .gap(px(7.))
                    .when(compact, |v| v.justify_center())
                    .when(!compact, |v| {
                        v.pl(px(11.)).child(icon("monitor", p.dim, 16.)).child(
                            label(
                                if crate::locale::language_code() == "zh" {
                                    "数据保存在本机"
                                } else {
                                    "本机"
                                },
                                12.,
                                p.sub,
                            )
                            .flex_1()
                            .min_w_0()
                            .line_clamp(1)
                            .text_ellipsis(),
                        )
                    })
                    .when(w.viewport_size().width >= px(890.), |v| v.child(toggle)),
            )
            .into_any_element()
    }
}
