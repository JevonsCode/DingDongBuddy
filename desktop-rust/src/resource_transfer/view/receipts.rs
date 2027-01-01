use super::*;
use crate::design::icon;
use chrono::{DateTime, Local};

pub(super) fn counts(imported: usize, duplicates: usize, conflicts: usize) -> String {
    message(
        "新增 {new} 项 · 重复 {duplicates} 项 · 冲突 {conflicts} 项",
        &[
            ("new", &imported.to_string()),
            ("duplicates", &duplicates.to_string()),
            ("conflicts", &conflicts.to_string()),
        ],
    )
}

impl Receipt {
    fn heading(&self) -> (&'static str, String) {
        let (symbol, kind) = match self.kind.as_str() {
            "link" => ("link", ui("链接")),
            "device" => ("monitor", ui("来源设备")),
            "api" => return ("link", "Agent API".into()),
            _ => ("file-text", ui("JSON 文件")),
        };
        let title = match self.source.trim() {
            "" | "JSON 文件" | "JSON file" | "Archivo JSON" => kind.to_owned(),
            source => format!("{kind} · {source}"),
        };
        (symbol, title)
    }
    fn timestamp(&self) -> String {
        DateTime::parse_from_rfc3339(&self.at)
            .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|_| "—".into())
    }
    fn online_hint(&self) -> String {
        let titles = self
            .online
            .iter()
            .take(5)
            .map(|s| s.chars().take(100).collect::<String>())
            .collect::<Vec<_>>()
            .join(" · ");
        let more = if self.online.len() > 5 {
            format!(" +{}", self.online.len() - 5)
        } else {
            String::new()
        };
        message(
            "在线资源 · {titles}",
            &[("titles", &format!("{titles}{more}"))],
        )
    }
    pub(super) fn card(&self, p: Palette) -> Div {
        let (symbol, title) = self.heading();
        let summary = message(
            "已导入 {imported} 项 · 跳过 {skipped} 项",
            &[
                ("imported", &self.imported.to_string()),
                (
                    "skipped",
                    &(self.duplicates.len() + self.conflicts.len()).to_string(),
                ),
            ],
        );
        let details = if self.conflicts.is_empty() && self.duplicates.is_empty() {
            summary
        } else {
            format!(
                "{}   ·   {}",
                summary,
                message(
                    "重复 {duplicates} 项 · 冲突 {conflicts} 项",
                    &[
                        ("duplicates", &self.duplicates.len().to_string()),
                        ("conflicts", &self.conflicts.len().to_string())
                    ]
                )
            )
        };
        row()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .py(px(12.))
            .px(px(8.))
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(p.divider))
            .child(
                row()
                    .size(px(34.))
                    .rounded(px(10.))
                    .justify_center()
                    .flex_shrink_0()
                    .bg(rgb(p.selection))
                    .child(icon(symbol, p.accent, 18.)),
            )
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(
                        row()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.))
                            .child(
                                label(title, 14., p.ink)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1()
                                    .min_w_0()
                                    .line_clamp(1)
                                    .text_ellipsis(),
                            )
                            .child(
                                label(self.timestamp(), 12., p.sub)
                                    .whitespace_nowrap()
                                    .flex_shrink_0(),
                            ),
                    )
                    .child(label(details, 13., p.sub))
                    .when(!self.online.is_empty(), |v| {
                        v.child(
                            label(self.online_hint(), 12., p.accent)
                                .line_clamp(2)
                                .text_ellipsis(),
                        )
                    }),
            )
    }
}

impl TransferView {
    pub(super) fn history_list(&self, p: Palette) -> AnyElement {
        let Some(entries) = &self.history else {
            return div().into_any_element();
        };
        if entries.is_empty() {
            return column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(icon("history", p.dim, 26.))
                .child(label("暂无导入记录", 13., p.sub))
                .into_any_element();
        }
        column()
            .id("transfer-history")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(entries.iter().map(|entry| entry.card(p)))
            .into_any_element()
    }
}
