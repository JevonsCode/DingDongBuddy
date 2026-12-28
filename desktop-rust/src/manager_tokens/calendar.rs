use super::{
    model::{Day, Source, Totals},
    view::ManagerTokens,
};
use crate::design::{Palette, column, label, row};
use chrono::{Datelike, Days, NaiveDate};
use gpui::{prelude::*, *};
use std::collections::{BTreeMap, BTreeSet};
pub(super) fn counts<'a>(rows: impl Iterator<Item = &'a Day>) -> BTreeMap<NaiveDate, Totals> {
    let mut values = BTreeMap::new();
    for entry in rows {
        values
            .entry(entry.day)
            .or_insert_with(Totals::zero)
            .add(&entry.totals)
    }
    values
}
fn month_label(month: u32) -> String {
    let index = month as usize - 1;
    match crate::locale::language_code() {
        "zh" => format!("{month}月"),
        "es" => [
            "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
        ][index]
            .to_owned(),
        _ => [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ][index]
            .to_owned(),
    }
}

fn position(day: NaiveDate) -> (usize, usize) {
    let offset = day
        .with_ordinal(1)
        .unwrap()
        .weekday()
        .num_days_from_monday() as usize;
    let index = offset + day.ordinal0() as usize;
    (index / 7, index % 7)
}

pub(super) fn scale(p: Palette) -> [u32; 5] {
    if p.dark {
        [0x303944, 0x214870, 0x2866a8, 0x4494df, 0x9bd0ff]
    } else {
        [0xf2f5f8, 0xd6eaff, 0x96cbff, 0x4896e6, 0x0865c6]
    }
}

pub(super) fn year(
    view: &ManagerTokens,
    sources: &BTreeSet<Source>,
    p: Palette,
    cx: &mut Context<ManagerTokens>,
) -> AnyElement {
    let first = NaiveDate::from_ymd_opt(view.year, 1, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(view.year, 12, 31).unwrap();
    let offset = position(first).1;
    let days = counts(
        view.snapshot
            .days
            .iter()
            .filter(|entry| entry.day.year() == view.year && sources.contains(&entry.source)),
    );
    let mut active: Vec<i64> = days
        .values()
        .filter(|v| v.total > 0)
        .map(|v| v.total)
        .collect();
    active.sort_unstable();
    let quartiles = if active.is_empty() {
        [0; 3]
    } else {
        [1, 2, 3].map(|i| active[(active.len() * i).div_ceil(4) - 1])
    };
    let colors = scale(p);
    let count = position(end).0 + 1;
    let mut months = div().relative().w_full().h(px(19.)).flex_shrink_0();
    for month in 1..=12 {
        let date = NaiveDate::from_ymd_opt(view.year, month, 1).unwrap();
        months = months.child(
            label(month_label(month), 12., p.sub)
                .absolute()
                .top_0()
                .left(relative(position(date).0 as f32 / count as f32)),
        );
    }
    let mut weeks = row().items_start().w_full().gap(px(2.));
    for week in 0..count {
        let mut cells = column().gap(px(2.)).flex_1().min_w_0();
        for weekday in 0..7 {
            let ordinal = week * 7 + weekday;
            let cell = div().w_full().h(px(13.)).flex_shrink_0().rounded(px(3.));
            if ordinal < offset || ordinal - offset >= end.ordinal() as usize {
                cells = cells.child(cell);
                continue;
            }
            let day = first
                .checked_add_days(Days::new((ordinal - offset) as u64))
                .unwrap();
            let totals = days.get(&day);
            let tone = totals.filter(|v| v.total > 0).map_or(0, |v| {
                1 + quartiles.iter().filter(|&&cut| v.total > cut).count()
            });
            let text = match totals {
                Some(t) => format!("{}  ·  {} Token", day, t.amount()),
                None => format!("{}  ·  {}", day, crate::locale::ui("暂无记录")),
            };
            let selected = view.selected == day;
            cells = cells.child(
                cell.id(("tokens-day", ordinal))
                    .bg(rgb(colors[tone]))
                    .cursor_pointer()
                    .when(selected, |v| v.border_2().border_color(rgb(p.ink)))
                    .hover(move |v| v.border_1().border_color(rgb(p.ink)))
                    .tooltip(move |w, c| {
                        gpui_component::tooltip::Tooltip::new(text.clone()).build(w, c)
                    })
                    .on_click(cx.listener(move |s, _, w, c| {
                        s.selected = day;
                        s.expanded_row = None;
                        w.focus(&s.chart_focus);
                        c.notify();
                    })),
            );
        }
        weeks = weeks.child(cells);
    }
    let mut labels = column().w(px(35.)).flex_shrink_0().gap(px(2.)).pt(px(22.));
    for day in ["周一", "", "周三", "", "周五", "", "周日"] {
        labels = labels.child(
            label(day, 11., p.sub)
                .h(px(13.))
                .line_height(px(13.))
                .whitespace_nowrap(),
        );
    }
    row()
        .id("tokens-calendar-weeks")
        .items_start()
        .w_full()
        .overflow_x_scroll()
        .flex_shrink_0()
        .track_focus(&view.chart_focus)
        .tab_index(0)
        .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, c| {
            let next = match e.keystroke.key.as_str() {
                "home" => Some(first),
                "end" => Some(end),
                "left" => s.selected.checked_sub_days(Days::new(7)),
                "right" => s.selected.checked_add_days(Days::new(7)),
                "up" => s.selected.pred_opt(),
                "down" => s.selected.succ_opt(),
                _ => return,
            };
            if let Some(day) = next.filter(|day| day.year() == s.year) {
                s.selected = day;
                s.expanded_row = None;
                c.notify();
            }
            c.stop_propagation();
        }))
        .child(labels)
        .child(
            column()
                .min_w(px(510.))
                .flex_1()
                .gap(px(3.))
                .child(months)
                .child(weeks),
        )
        .into_any_element()
}

#[cfg(test)]
mod layout_tests {
    use super::{NaiveDate, position};
    #[test]
    fn leap_year_starting_on_sunday_gets_a_final_week_column() {
        assert_eq!(
            position(NaiveDate::from_ymd_opt(2012, 1, 1).unwrap()),
            (0, 6)
        );
        assert_eq!(
            position(NaiveDate::from_ymd_opt(2012, 1, 2).unwrap()),
            (1, 0)
        );
        assert_eq!(
            position(NaiveDate::from_ymd_opt(2012, 12, 31).unwrap()),
            (53, 0)
        );
        assert_eq!(
            position(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
            (0, 0)
        );
    }
}
