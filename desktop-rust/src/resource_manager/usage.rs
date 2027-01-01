//! The table and editor share the stage names and the same local clock.
use super::*;
use crate::{
    locale::{language_code, message, ui},
    store::usage::Usage,
};
use gpui_component::tooltip::Tooltip;

#[derive(Clone, Copy)]
struct Metric {
    name: &'static str,
    count: i64,
    at: Option<i64>,
}

fn metrics(kind: &str, s: Usage) -> impl Iterator<Item = Metric> {
    let primary = Metric {
        name: match kind {
            "skill" | "mcp" => "候选",
            "prompt" => "激活",
            _ => "使用",
        },
        count: s.offered,
        at: s.last_offer,
    };
    let secondary = match kind {
        "skill" => Some(Metric {
            name: "加载",
            count: s.loaded,
            at: s.last_load,
        }),
        "mcp" => Some(Metric {
            name: "调用",
            count: s.invoked,
            at: s.last_call,
        }),
        _ => None,
    };
    std::iter::once(primary).chain(secondary)
}

fn number(n: i64, language: &str) -> String {
    let text = n.max(0).to_string();
    if text.len() <= 3 || (language == "es" && text.len() == 4) {
        return text;
    }
    let mut result = String::new();
    for (idx, digit) in text.char_indices() {
        if idx > 0 && (text.len() - idx).is_multiple_of(3) {
            result.push(if language == "es" { '.' } else { ',' });
        }
        result.push(digit);
    }
    result
}

impl Metric {
    fn date(self) -> String {
        let Some(t) = self.at.and_then(chrono::DateTime::from_timestamp_millis) else {
            return ui(if self.count == 0 {
                "从未"
            } else {
                "未记录时间"
            })
            .to_owned();
        };
        let format = match language_code() {
            "zh" => "%Y/%m/%d %H:%M",
            "es" => "%d/%m/%Y %H:%M",
            _ => "%b %-d, %Y %H:%M",
        };
        let stamp = t.with_timezone(&chrono::Local).format(format).to_string();
        message("最近一次 {time}", &[("time", &stamp)])
    }
    fn caption(self) -> String {
        format!(
            "{} {} · {}",
            ui(self.name),
            number(self.count, language_code()),
            self.date()
        )
    }
}

fn help(id: &'static str, p: Palette) -> Stateful<Div> {
    row().id(id).gap(px(5.)).flex_shrink_0()
        .child(label("用量",12.,p.sub).font_weight(FontWeight::MEDIUM))
        .child(icon("chart",p.dim,14.))
        .tooltip(|w,c|Tooltip::new(ui("叮咚从 2026 年 8 月 19 日起在本机记录资源用量。更早的使用情况及未迁移的记录不计入统计。")).build(w,c))
}

pub(super) fn header(p: Palette, width: f32) -> Stateful<Div> {
    help("usage-heading", p).w(px(width))
}

pub(super) fn compact(
    index: usize,
    kind: &str,
    stats: Option<Usage>,
    width: f32,
    p: Palette,
) -> AnyElement {
    let Some(usage) = stats else {
        return columns::cell(("manager-usage", index), String::new(), width, p).into_any_element();
    };
    let mut view = column()
        .w(px(width))
        .pr(px(10.))
        .gap(px(2.))
        .flex_shrink_0()
        .overflow_hidden();
    for m in metrics(kind, usage) {
        view = view.child(
            row()
                .gap(px(6.))
                .w_full()
                .whitespace_nowrap()
                .child(label(m.name, 12., p.sub).flex_shrink_0())
                .child(
                    label(number(m.count, language_code()), 12., p.ink)
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        );
    }
    let resource_type = kind.to_owned();
    view.id(("manager-usage", index))
        .tooltip(move |w, c| {
            let lines = metrics(&resource_type, usage)
                .map(Metric::caption)
                .collect::<Vec<_>>()
                .join("\n");
            Tooltip::new(lines).build(w, c)
        })
        .into_any_element()
}

pub(super) fn detail(kind: &str, stats: Usage, p: Palette) -> Div {
    let mut strip = row()
        .w_full()
        .flex_shrink_0()
        .gap(px(16.))
        .flex_wrap()
        .child(help("usage-detail-help", p));
    for (line, m) in metrics(kind, stats).enumerate() {
        strip = strip.child(
            row()
                .id(("usage-stage", line))
                .gap(px(6.))
                .flex_shrink_0()
                .child(label(m.name, 12., p.sub))
                .child(
                    label(number(m.count, language_code()), 13., p.ink)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label(m.date(), 11., p.sub).ml(px(2.)))
                .tooltip(move |w, c| Tooltip::new(m.caption()).build(w, c)),
        );
    }
    strip
}

#[cfg(test)]
mod tests {
    use super::{Usage, metrics, number};
    #[test]
    fn resource_stages_and_counts_follow_type() {
        let stats = Usage {
            offered: 1000,
            loaded: 8,
            invoked: 6,
            ..Default::default()
        };
        let stages = |kind| {
            metrics(kind, stats)
                .map(|m| (m.name, m.count))
                .collect::<Vec<_>>()
        };
        assert_eq!(stages("prompt"), [("激活", 1000)]);
        assert_eq!(stages("skill"), [("候选", 1000), ("加载", 8)]);
        assert_eq!(stages("mcp"), [("候选", 1000), ("调用", 6)]);
        assert_eq!(stages("knowledge"), [("使用", 1000)]);
        assert_eq!(number(1234567, "es"), "1.234.567");
        assert_eq!(number(1234, "en"), "1,234");
        assert_eq!(number(1234567, "zh"), "1,234,567");
    }
}
