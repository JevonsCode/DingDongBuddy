use super::{
    calendar, data,
    model::{self, Filters, Snapshot, Source, Totals},
};
use crate::{
    design::{
        Appearance, Palette, button, check_mark, choice, column, focusable_control, icon, label,
        row,
    },
    locale::{message, ui},
    resource_manager::widgets,
    store::Store,
};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use gpui::{prelude::*, *};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use std::{collections::BTreeSet, io::BufWriter, path::PathBuf, sync::Arc};
const INTERNAL: &str = "tokens.includeInternalInGlobal";
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Period {
    Yesterday,
    ThreeDays,
    Week,
    Month,
    LastMonth,
    Quarter,
    Year,
    Custom,
}
impl Period {
    const ALL: [Self; 8] = [
        Self::Yesterday,
        Self::ThreeDays,
        Self::Week,
        Self::Month,
        Self::LastMonth,
        Self::Quarter,
        Self::Year,
        Self::Custom,
    ];
    fn title(self) -> &'static str {
        match self {
            Self::Yesterday => "昨天",
            Self::ThreeDays => "最近三天",
            Self::Week => "本周",
            Self::Month => "本月",
            Self::LastMonth => "上月",
            Self::Quarter => "近三个月",
            Self::Year => "今年",
            Self::Custom => "自定义日期",
        }
    }
    pub(super) fn range(self, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
        let start = today.with_day(1)?;
        Some(match self {
            Self::Yesterday => {
                let y = today.pred_opt()?;
                (y, y)
            }
            Self::ThreeDays => (today.checked_sub_days(Days::new(2))?, today),
            Self::Week => (
                today.checked_sub_days(Days::new(today.weekday().num_days_from_monday() as u64))?,
                today,
            ),
            Self::Month => (start, today),
            Self::LastMonth => (start.checked_sub_months(Months::new(1))?, start.pred_opt()?),
            Self::Quarter => (start.checked_sub_months(Months::new(2))?, today),
            Self::Year => (today.with_ordinal(1)?, today),
            Self::Custom => return None,
        })
    }
}
pub(crate) struct ManagerTokens {
    pub(crate) scroll: ScrollHandle,
    dir: PathBuf,
    appearance: Appearance,
    pub(super) snapshot: Arc<Snapshot>,
    pub(super) year: i32,
    pub(super) selected: NaiveDate,
    pub(super) chart_focus: FocusHandle,
    pub(super) expanded_row: Option<(Source, Option<String>)>,
    coverage_open: bool,
    period: Period,
    from: NaiveDate,
    to: NaiveDate,
    agents: BTreeSet<Source>,
    internal: bool,
    only_internal: bool,
    edit_from: Entity<InputState>,
    edit_to: Entity<InputState>,
    busy: bool,
    scan_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    notice: String,
}
impl ManagerTokens {
    pub(crate) fn new(
        dir: PathBuf,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let today = Local::now().date_naive();
        let (from, to) = Period::Year.range(today).unwrap();
        let inp = |value: NaiveDate, w: &mut Window, c: &mut Context<Self>| {
            c.new(|cc| {
                let mut input = InputState::new(w, cc).placeholder("YYYY-MM-DD");
                input.set_value(value.to_string(), w, cc);
                input
            })
        };
        let mut page = Self {
            dir,
            appearance,
            scroll: Default::default(),
            snapshot: Arc::new(Snapshot::empty()),
            year: today.year(),
            selected: today,
            chart_focus: cx.focus_handle(),
            expanded_row: None,
            coverage_open: false,
            period: Period::Year,
            from,
            to,
            agents: [Source::Codex, Source::Claude, Source::Pi].into(),
            internal: false,
            only_internal: false,
            edit_from: inp(from, w, cx),
            edit_to: inp(to, w, cx),
            busy: false,
            scan_cancel: None,
            notice: String::new(),
        };
        page.load_cached(cx);
        page
    }
    fn load_cached(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let dir = self.dir.clone();
        let job = cx.background_executor().spawn(async move {
            let result = data::read_native(&dir);
            let flag = {
                Store::reader(&dir)
                    .ok()
                    .and_then(|v| v.setting(INTERNAL))
                    .as_deref()
                    == Some("true")
            };
            (result, flag)
        });
        cx.spawn(async move |this, c| {
            let (result, flag) = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                s.internal = flag;
                match result {
                    Ok(value) => {
                        s.snapshot = Arc::new(value);
                        s.notice.clear();
                    }
                    Err(_) => s.notice = "无法读取用量索引，可重试".into(),
                }
                c.notify();
                s.refresh(c);
            });
        })
        .detach();
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let dir = self.dir.clone();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.scan_cancel = Some(cancel.clone());
        self.busy = true;
        let job = cx.background_executor().spawn(async move {
            let refresh = super::background::refresh(&dir, &cancel);
            (
                data::read_native(&dir),
                refresh,
                cancel.load(std::sync::atomic::Ordering::Relaxed),
            )
        });
        cx.spawn(async move |this, c| {
            let (snapshot, result, cancelled) = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                s.scan_cancel = None;
                if let Ok(snapshot) = snapshot {
                    s.snapshot = Arc::new(snapshot);
                }
                s.notice = if cancelled {
                    "已取消刷新，可从已保存的位置继续".into()
                } else if result.is_err() {
                    "部分计量未能刷新，可重试".into()
                } else {
                    String::new()
                };
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn migrate(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let dir = self.dir.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(ui("选择旧版 DingDong 数据文件夹").into()),
        });
        cx.spawn(async move |this, c| {
            let result: anyhow::Result<_> = match picker.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    c.background_executor()
                        .spawn(async move {
                            let count = data::migrate(&dir, &paths[0])?.ok_or_else(|| {
                                anyhow::anyhow!("没有找到旧版 token-usage.sqlite")
                            })?;
                            Ok(Some((count, data::read_native(&dir)?)))
                        })
                        .await
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err(anyhow::anyhow!("无法打开文件夹选择器")),
            };
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(Some((n, snap))) => {
                        s.snapshot = Arc::new(snap);
                        s.notice = message("已更新 {n} 条每日来源记录", &[("n", &n.to_string())]);
                    }
                    Ok(None) => (),
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify()
            });
        })
        .detach();
    }
    fn sources(&self) -> BTreeSet<Source> {
        if self.only_internal {
            return [Source::DingDong].into();
        }
        let mut selected = self.agents.clone();
        if self.internal {
            selected.insert(Source::DingDong);
        }
        selected
    }
    fn filter(&self) -> Filters {
        Filters {
            from: self.from,
            to: self.to,
            year: self.year,
            sources: self.sources(),
        }
    }
    fn toggle_internal(&mut self, cx: &mut Context<Self>) {
        let new = !self.internal;
        let dir = self.dir.clone();
        self.busy = true;
        let job = cx.background_executor().spawn(async move {
            Store::open(&dir, false)?.set_setting(INTERNAL, if new { "true" } else { "false" })
        });
        cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(()) => s.internal = new,
                    Err(_) => s.notice = "无法保存来源偏好".into(),
                }
                c.notify()
            });
        })
        .detach();
    }
    fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let filter = self.filter();
        let data = self.snapshot.clone();
        if !data.days.iter().any(|d| filter.accepts(d)) {
            self.notice = "此范围没有可导出的记录".into();
            cx.notify();
            return;
        }
        let mut names = filter.sources.iter().map(Source::key).collect::<Vec<_>>();
        names.sort();
        let name = format!(
            "dingdong-token-usage-{}-{}-{}.csv",
            filter.from.format("%Y%m%d"),
            filter.to.format("%Y%m%d"),
            names.join("+")
        );
        let profile = self.dir.clone();
        let pick = cx.prompt_for_new_path(profile.parent().unwrap_or(&profile), Some(&name));
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, c| {
            let result: anyhow::Result<_> = match pick.await {
                Ok(Ok(Some(path))) => {
                    c.background_executor()
                        .spawn(async move {
                            let path = if path.extension().is_none() {
                                path.with_extension("csv")
                            } else {
                                path
                            };
                            anyhow::ensure!(
                                path.extension()
                                    .and_then(|v| v.to_str())
                                    .is_some_and(|v| v.eq_ignore_ascii_case("csv")),
                                "请选择 CSV 文件"
                            );
                            let folder = path
                                .parent()
                                .ok_or_else(|| anyhow::anyhow!("无效的保存位置"))?;
                            let mut temp = tempfile::NamedTempFile::new_in(folder)?;
                            let count = {
                                use std::io::Write;
                                let mut buffer = BufWriter::new(temp.as_file_mut());
                                let n = model::write_csv(&data, &filter, &mut buffer)?;
                                buffer.flush()?;
                                n
                            };
                            temp.as_file().sync_all()?;
                            temp.persist(path)
                                .map_err(|_| anyhow::anyhow!("保存 CSV 失败"))?;
                            Ok(Some(count))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(anyhow::anyhow!("无法打开保存位置选择器")),
            };
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(Some(n)) => {
                        s.notice = message("已导出 {n} 条用量记录", &[("n", &n.to_string())])
                    }
                    Ok(None) => (),
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify()
            });
        })
        .detach();
    }
    fn dates(&mut self, from: NaiveDate, to: NaiveDate, w: &mut Window, c: &mut Context<Self>) {
        self.expanded_row = None;
        self.from = from;
        self.to = to;
        self.year = to.year();
        self.selected = to;
        self.edit_from
            .update(c, |i, c| i.set_value(from.to_string(), w, c));
        self.edit_to
            .update(c, |i, c| i.set_value(to.to_string(), w, c));
        c.notify();
    }
    fn choose_year(&mut self, year: i32, w: &mut Window, c: &mut Context<Self>) {
        let today = Local::now().date_naive();
        let Some(start) = NaiveDate::from_ymd_opt(year, 1, 1) else {
            return;
        };
        let Some(end) = NaiveDate::from_ymd_opt(year, 12, 31) else {
            return;
        };
        self.period = Period::Custom;
        self.dates(start, end.min(today), w, c);
        if year != today.year() {
            self.selected = self
                .snapshot
                .days
                .iter()
                .filter(|d| d.day.year() == year)
                .map(|r| r.day)
                .max()
                .unwrap_or(end);
        }
    }
    fn custom(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let date = |v: &Entity<InputState>| {
            NaiveDate::parse_from_str(v.read(c).value().trim(), "%Y-%m-%d").ok()
        };
        match (date(&self.edit_from), date(&self.edit_to)) {
            (Some(a), Some(b)) if a <= b && a.year() >= 1 && b.year() <= 9999 => {
                self.notice.clear();
                self.dates(a, b, w, c)
            }
            _ => {
                self.notice = "请输入有效的开始和结束日期（YYYY-MM-DD）".into();
                c.notify();
            }
        }
    }
    fn controls(&self, p: Palette, c: &Context<Self>) -> AnyElement {
        let active = self.period;
        let owner = c.weak_entity();
        let period = Button::new("tokens-range")
            .small()
            .ghost()
            .dropdown_caret(true)
            .label(ui(self.period.title()))
            .dropdown_menu(move |mut menu, _, _| {
                for value in Period::ALL {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(ui(value.title()))
                            .checked(value == active)
                            .on_click(move |_, w, c| {
                                let _ = owner.update(c, |s, c| {
                                    s.period = value;
                                    if let Some((from, to)) = value.range(Local::now().date_naive())
                                    {
                                        s.dates(from, to, w, c)
                                    } else {
                                        c.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            });
        let owner = c.weak_entity();
        let active = self.agents.clone();
        let sources = Button::new("tokens-agents")
            .small()
            .ghost()
            .dropdown_caret(true)
            .label(if self.agents.len() == 3 {
                ui("全部 Agent").to_owned()
            } else {
                message(
                    "{count} 个 Agent",
                    &[("count", &self.agents.len().to_string())],
                )
            })
            .dropdown_menu(move |mut menu, _, _| {
                let all = owner.clone();
                menu = menu.item(
                    PopupMenuItem::new(ui("全部 Agent"))
                        .checked(active.len() == 3)
                        .on_click(move |_, _, c| {
                            let _ = all.update(c, |s, c| {
                                s.agents = [Source::Codex, Source::Claude, Source::Pi].into();
                                s.only_internal = false;
                                s.expanded_row = None;
                                c.notify();
                            });
                        }),
                );
                for value in [Source::Codex, Source::Claude, Source::Pi] {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(value.label())
                            .checked(active.contains(&value))
                            .on_click(move |_, _, c| {
                                let _ = owner.update(c, |s, c| {
                                    s.only_internal = false;
                                    s.expanded_row = None;
                                    if !s.agents.remove(&value) {
                                        s.agents.insert(value);
                                    }
                                    c.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let controls_line = row()
            .w_full()
            .gap(px(9.))
            .flex_wrap()
            .child(
                row()
                    .px(px(2.))
                    .h(px(34.))
                    .rounded(px(8.))
                    .bg(rgb(p.field))
                    .child(period),
            )
            .child(
                row()
                    .px(px(2.))
                    .h(px(34.))
                    .rounded(px(8.))
                    .bg(rgb(p.field))
                    .child(sources),
            )
            .child(div().min_w_0().flex_1())
            .child(
                focusable_control(row().id("tokens-internal"), p)
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.bg)))
                    .child(check_mark(self.internal, p))
                    .child(label("包含 DingDong 自身用量", 13., p.ink))
                    .on_click(c.listener(|s, _, _, c| {
                        if !s.busy {
                            s.only_internal = false;
                            s.toggle_internal(c);
                        }
                    })),
            )
            .child(choice(
                "tokens-only",
                "仅看 DingDong",
                self.only_internal,
                p,
                c.listener(|s, _, _, c| {
                    s.only_internal = !s.only_internal;
                    s.expanded_row = None;
                    c.notify();
                }),
            ));
        let mut controls = column()
            .w_full()
            .gap(px(10.))
            .flex_shrink_0()
            .child(controls_line);
        if self.period == Period::Custom {
            controls = controls.child(
                row()
                    .gap(px(5.))
                    .child(div().w(px(118.)).child(Input::new(&self.edit_from).small()))
                    .child(label("至", 12., p.sub))
                    .child(div().w(px(118.)).child(Input::new(&self.edit_to).small()))
                    .child(button(
                        "tokens-dates",
                        "应用日期",
                        false,
                        p,
                        c.listener(|s, _, w, c| s.custom(w, c)),
                    )),
            );
        }
        controls.into_any_element()
    }

    fn calendar_heading(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let owner = c.weak_entity();
        let years: BTreeSet<_> = std::iter::once(Local::now().year())
            .chain(self.snapshot.days.iter().map(|r| r.day.year()))
            .collect();
        let selected = self.year;
        let yr = Button::new("tokens-year")
            .small()
            .ghost()
            .dropdown_caret(true)
            .label(self.year.to_string())
            .dropdown_menu(move |mut menu, _, _| {
                for &value in years.iter().rev() {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(value.to_string())
                            .checked(value == selected)
                            .on_click(move |_, w, c| {
                                let _ = owner.update(c, |s, c| s.choose_year(value, w, c));
                            }),
                    );
                }
                menu
            });

        let mut legend = row().gap(px(4.)).child(label("少", 12., p.sub).mr(px(4.)));
        for color in calendar::scale(p) {
            legend = legend.child(div().size(px(12.)).rounded(px(3.)).bg(rgb(color)));
        }
        row()
            .w_full()
            .gap(px(8.))
            .flex_shrink_0()
            .child(label("每日用量", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
            .child(yr)
            .child(div().flex_1())
            .child(legend.child(label("多", 12., p.sub).ml(px(4.))))
    }

    fn toolbar(&self, p: Palette, c: &mut Context<Self>) -> Div {
        row()
            .w_full()
            .gap(px(8.))
            .flex_wrap()
            .flex_shrink_0()
            .child(widgets::heading("Token 用量", p))
            .child(div().min_w_0().flex_1())
            .when(self.scan_cancel.is_some(), |v| {
                v.child(button(
                    "tokens-cancel",
                    "取消刷新",
                    false,
                    p,
                    c.listener(|s, _, _, c| {
                        if let Some(flag) = &s.scan_cancel {
                            flag.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        c.notify();
                    }),
                ))
            })
            .when(!self.busy, |v| {
                v.child(widgets::action(
                    "tokens-reload",
                    "refresh",
                    "刷新",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.refresh(c)),
                ))
                .child(widgets::action(
                    "tokens-migrate",
                    "arrow-up-from-line",
                    "导入旧版计量",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.migrate(c)),
                ))
                .child(widgets::action(
                    "tokens-export",
                    "arrow-down-to-line",
                    "导出 CSV",
                    true,
                    p,
                    c.listener(|s, _, _, c| s.export(c)),
                ))
            })
    }

    fn day_details(&self, filter: &Filters, p: Palette, c: &mut Context<Self>) -> Div {
        let entries = self
            .snapshot
            .days
            .iter()
            .filter(|d| d.day == self.selected && filter.sources.contains(&d.source))
            .collect::<Vec<_>>();
        let mut block = column().w_full().flex_shrink_0().gap(px(2.)).child(
            row()
                .gap(px(10.))
                .mb(px(9.))
                .child(label("当日明细", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(label(self.selected.to_string(), 13., p.sub)),
        );
        if entries.is_empty() {
            return block.child(
                row()
                    .gap(px(9.))
                    .h(px(46.))
                    .child(icon("circle-dashed", p.sub, 17.))
                    .child(label("这一天还没有 Token 用量记录。", 13., p.sub)),
            );
        }
        let title = |caption| {
            label(caption, 12., p.sub)
                .font_weight(FontWeight::MEDIUM)
                .flex_1()
                .min_w_0()
                .text_right()
        };
        block = block.child(
            row()
                .gap(px(8.))
                .h(px(32.))
                .px(px(12.))
                .rounded(px(8.))
                .bg(rgb(p.bg))
                .child(label("来源", 12., p.sub).min_w_0().flex_1())
                .child(title("输入"))
                .child(title("输出"))
                .child(title("缓存读取"))
                .child(title("总用量"))
                .child(div().w(px(16.))),
        );
        for (ix, d) in entries.iter().enumerate() {
            let source = d.source;
            let key = (source, d.purpose.clone());
            let selected = self.expanded_row.as_ref() == Some(&key);
            let totals = &d.totals;
            let shown = |num: Option<i64>| {
                num.map(model::display_count)
                    .unwrap_or_else(|| ui("未提供").into())
            };
            let value = |text: String| label(text, 13., p.ink).min_w_0().flex_1().text_right();
            let purpose = match d.purpose.as_deref() {
                Some("connectionTest") => Some("连接测试"),
                Some("resourceSelection") => Some("资源选择"),
                Some("analysis") => Some("分析"),
                _ => None,
            };
            let main = focusable_control(row().id(("token-detail", ix)), p)
                .w_full()
                .gap(px(8.))
                .min_h(px(42.))
                .py(px(6.))
                .px(px(12.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |v| v.bg(rgb(p.bg)))
                .when(selected, |v| v.bg(rgb(p.selection)))
                .child(
                    column()
                        .min_w_0()
                        .flex_1()
                        .gap(px(2.))
                        .child(label(source.label(), 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                        .when_some(purpose, |v, name| v.child(label(name, 12., p.sub))),
                )
                .child(value(shown(totals.input)))
                .child(value(shown(totals.output)))
                .child(value(shown(totals.cached)))
                .child(value(totals.amount()).font_weight(FontWeight::SEMIBOLD))
                .child(icon(
                    if selected {
                        "chevron-up"
                    } else {
                        "chevron-down"
                    },
                    p.sub,
                    16.,
                ))
                .on_click(c.listener(move |s, _, _, c| {
                    s.expanded_row = (!selected).then(|| key.clone());
                    c.notify();
                }));
            block = block.child(main);
            if selected {
                let mut meta = row()
                    .w_full()
                    .gap(px(15.))
                    .flex_wrap()
                    .px(px(12.))
                    .py(px(8.));
                for (name, n) in [
                    ("缓存写入", totals.write),
                    ("推理", totals.reasoning),
                    ("非缓存", totals.non_cached()),
                    ("记录数", Some(d.events)),
                    ("部分计量", Some(d.partial)),
                ] {
                    meta = meta.child(
                        column()
                            .gap(px(4.))
                            .min_w(px(91.))
                            .flex_1()
                            .child(label(name, 12., p.sub))
                            .child(label(shown(n), 13., p.ink)),
                    );
                }
                block = block.child(meta);
            }
        }
        block
    }

    fn coverage(&self, filter: &Filters, p: Palette, c: &mut Context<Self>) -> Div {
        let mut block = column()
            .flex_shrink_0()
            .gap(px(7.))
            .border_t_1()
            .border_color(rgb(p.divider))
            .pt(px(6.))
            .child(
                focusable_control(row().id("token-coverage"), p)
                    .gap(px(9.))
                    .h(px(35.))
                    .w_full()
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.bg)))
                    .child(icon("database", p.sub, 16.))
                    .child(label("本地数据覆盖", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(div().flex_1())
                    .child(icon(
                        if self.coverage_open {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        p.sub,
                        16.,
                    ))
                    .on_click(c.listener(|s, _, _, c| {
                        s.coverage_open = !s.coverage_open;
                        c.notify();
                    })),
            );
        if self.coverage_open {
            for source in &filter.sources {
                let coverage = self.snapshot.coverage.iter().find(|v| v.source == *source);
                let details=coverage.map(|info|{
                    let state=ui(match info.availability.as_str(){"available"=>"可用","missing"=>"未找到",_=>"不可读取"});
                    message("{state} · {files} 个文件 · {bad} 条损坏 · {undated} 条缺日期 · {pending} 个待续文件",&[
                        ("state",state),("files",&info.files.to_string()),("bad",&info.malformed.to_string()),
                        ("undated",&info.undated.to_string()),("pending",&info.pending.to_string())
                    ])
                }).unwrap_or_else(||ui("尚未取得计量索引").to_owned());
                block = block.child(
                    row()
                        .gap(px(10.))
                        .min_h(px(26.))
                        .child(label(source.label(), 13., p.ink).w(px(116.)))
                        .child(label(details, 12., p.sub).min_w_0().flex_1()),
                );
            }
        }
        block
    }
}

impl Render for ManagerTokens {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let filter = self.filter();
        let today = Local::now().date_naive();
        let mut period = Totals::zero();
        let mut now = Totals::zero();
        let mut active = BTreeSet::new();
        let mut any_period = false;
        let mut any_today = false;
        for d in &self.snapshot.days {
            if filter.accepts(d) {
                period.add(&d.totals);
                any_period = true;
                if d.totals.total > 0 {
                    active.insert(d.day);
                }
            }
            if d.day == today && filter.sources.contains(&d.source) {
                now.add(&d.totals);
                any_today = true;
            }
        }
        let status = if self.busy {
            ui("正在读取用量…").to_owned()
        } else {
            crate::locale::search_term(&self.notice)
                .unwrap_or(&self.notice)
                .to_owned()
        };
        let metric = |caption, text: String, accent| {
            column()
                .min_w_0()
                .flex_1()
                .gap(px(5.))
                .child(label(caption, 13., p.sub))
                .child(
                    label(text, 25., if accent { p.accent } else { p.ink })
                        .font_weight(FontWeight::SEMIBOLD),
                )
        };
        let display = |t: &Totals, present: bool| {
            if present {
                t.amount()
            } else {
                "—".to_owned()
            }
        };
        let metrics = row()
            .w_full()
            .gap(px(20.))
            .flex_shrink_0()
            .child(metric("今日用量", display(&now, any_today), false))
            .child(metric("期间总量", display(&period, any_period), true))
            .child(metric("活跃天数", active.len().to_string(), false));
        let no_sources = filter.sources.is_empty();
        let chart = column()
            .w_full()
            .flex_shrink_0()
            .gap(px(8.))
            .pt(px(13.))
            .border_t_1()
            .border_color(rgb(p.divider))
            .child(self.calendar_heading(p, c))
            .child(calendar::year(self, &filter.sources, p, c));
        column()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(rgb(p.surface))
            .px(px(widgets::GUTTER))
            .pt(px(24.))
            .gap(px(18.))
            .child(self.toolbar(p, c))
            .child(
                crate::design::scroll_region(
                    &self.scroll,
                    column()
                        .id("manager-tokens")
                        .track_scroll(&self.scroll)
                        .pr(px(14.))
                        .w_full()
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .gap(px(18.))
                        .pb(px(22.))
                        .child(self.controls(p, c))
                        .when(!status.is_empty(), |v| v.child(label(status, 13., p.sub)))
                        .when(
                            !self.only_internal
                                && self.snapshot.warnings.contains("unverified_legacy_overlap"),
                            |v| {
                                v.child(label(
                                    "部分旧版日期缺少事件标识，重叠用量只显示可确认的下限。",
                                    13.,
                                    p.sub,
                                ))
                            },
                        )
                        .when(no_sources, |v| {
                            v.child(
                                row()
                                    .gap(px(10.))
                                    .flex_wrap()
                                    .child(label("请选择至少一个用量来源", 13., p.sub))
                                    .child(button(
                                        "reset-token-filters",
                                        "全部 Agent",
                                        false,
                                        p,
                                        c.listener(|s, _, _, c| {
                                            s.agents =
                                                [Source::Codex, Source::Claude, Source::Pi].into();
                                            c.notify();
                                        }),
                                    )),
                            )
                        })
                        .when(!no_sources, |v| {
                            v.child(metrics)
                                .child(chart)
                                .child(self.day_details(&filter, p, c))
                                .child(self.coverage(&filter, p, c))
                        }),
                )
                .id("manager-tokens-viewport"),
            )
    }
}

impl Drop for ManagerTokens {
    fn drop(&mut self) {
        if let Some(cancel) = &self.scan_cancel {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}
