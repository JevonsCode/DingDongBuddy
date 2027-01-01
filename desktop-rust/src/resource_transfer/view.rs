mod bundled;
mod receipts;
mod sharing;
use super::{
    files,
    format::Candidate,
    persist::{self, Outcome, Prepared, Receipt},
    selection::Selection,
};
use crate::locale::{message, ui};
use crate::{
    design::{Appearance, Palette, button, check_mark, column, kind_name, label, row},
    store::Store,
};
use anyhow::{Context as _, Result};
use gpui::{prelude::*, *};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(crate) enum TransferAction {
    Bundled,
    ImportFile,
    ImportLink,
    Inbox,
    Send(Vec<String>, Entity<crate::device_panel::DeviceModel>),
    PreparingExport,
    Export(Vec<String>),
    History,
}
pub(crate) enum TransferEvent {
    Done,
    Exported(usize),
    Imported,
    ImportNotice(&'static str),
}
pub(crate) struct TransferView {
    dir: PathBuf,
    appearance: Appearance,
    action: TransferAction,
    manager_focus: FocusHandle,
    busy: bool,
    notice: String,
    items: Arc<Vec<Candidate>>,
    outcomes: Vec<Outcome>,
    selected: Selection,
    plan: Option<Arc<Prepared>>,
    receipt: Option<Receipt>,
    bundled: Option<crate::bridge::library_api::bundled::Added>,
    history: Option<Vec<Receipt>>,
    opened: bool,
    link: Option<Entity<gpui_component::input::InputState>>,
    arrivals: Option<Result<Vec<super::inbox::Entry>, String>>,
    origin: (String, String),
    observing: bool,
}
impl EventEmitter<TransferEvent> for TransferView {}
impl TransferView {
    pub(crate) fn new(
        dir: PathBuf,
        appearance: Appearance,
        action: TransferAction,
        manager_focus: FocusHandle,
    ) -> Self {
        Self {
            dir,
            appearance,
            action,
            manager_focus,
            busy: false,
            notice: String::new(),
            items: Default::default(),
            outcomes: Vec::new(),
            selected: Selection::default(),
            plan: None,
            receipt: None,
            bundled: None,
            history: None,
            opened: false,
            link: None,
            arrivals: None,
            origin: ("file".into(), "JSON 文件".into()),
            observing: false,
        }
    }
    fn importing(&self) -> bool {
        matches!(self.action, TransferAction::ImportFile)
    }
    pub(crate) fn open_picker(&mut self, cx: &mut Context<Self>) {
        match self.action {
            TransferAction::ImportFile => self.choose_import_file(cx),
            TransferAction::Export(_) => self.export(cx),
            _ => {}
        }
    }
    pub(crate) fn export_selection(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if matches!(self.action, TransferAction::PreparingExport) {
            self.action = TransferAction::Export(ids);
            self.export(cx);
        }
    }
    fn choose_import_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::locale::ui("选择资源包 JSON").into()),
        });
        let dir = self.dir.clone();
        self.busy = true;
        self.notice.clear();
        cx.notify();
        cx.spawn(async move |this, c| {
            let result: Result<_> = match pick.await {
                Ok(Ok(Some(paths))) => {
                    c.background_executor()
                        .spawn(async move {
                            let path = paths.first().context("请选择一个 JSON 文件")?;
                            let items = files::read_file(path)?;
                            let matches = persist::inspect(&Store::reader(&dir)?, &items)?;
                            let source = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or_default()
                                .to_owned();
                            Ok(Some((items, matches, source)))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(anyhow::anyhow!("无法打开文件选择器")),
            };
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(Some((items, states, source))) => {
                        s.origin = ("file".into(), source);
                        s.selected = Selection::new(&items, true);
                        s.items = Arc::new(items);
                        s.outcomes = states;
                        s.plan = None;
                        s.opened = true;
                    }
                    Ok(None) if !s.opened => s.close(c),
                    Ok(None) => (),
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify();
            });
        })
        .detach();
    }
    fn prepare(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected.count == 0 {
            return;
        }
        let all = self.items.clone();
        let choices = self.selected.clone();
        let dir = self.dir.clone();
        self.busy = true;
        self.notice.clear();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let selected = choices.collect(&all);
            persist::prepare(&Store::reader(&dir)?, selected, files::fetch_online)
        });
        cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(plan) => s.plan = Some(Arc::new(plan)),
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify()
            });
        })
        .detach();
    }
    fn install(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(plan) = self.plan.clone() else {
            return;
        };
        let dir = self.dir.clone();
        self.busy = true;
        self.notice.clear();
        cx.notify();
        let (kind, source) = self.origin.clone();
        // A confirmed import completes even if the user navigates back while
        // the transaction is running. Keep its change notification alive.
        let keep_alive = cx.entity();
        let job = cx.background_executor().spawn(async move {
            persist::commit_from(&Store::open(&dir, false)?, &plan, &kind, &source)
        });
        cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(receipt) => {
                        if receipt.imported > 0 {
                            c.emit(TransferEvent::Imported);
                        }
                        if receipt.history_unavailable {
                            c.emit(TransferEvent::ImportNotice(
                                "原导入历史无法读取，本次结果未记入历史。",
                            ));
                        }
                        s.receipt = Some(receipt);
                        s.plan = None;
                        s.items = Default::default();
                        s.selected = Selection::default();
                        s.outcomes.clear();
                    }
                    Err(e) => {
                        s.notice = e.to_string();
                        c.emit(TransferEvent::ImportNotice(
                            "资源导入失败，未保存本次更改。请重试。",
                        ));
                    }
                };
                c.notify();
            });
            drop(keep_alive);
        })
        .detach();
    }
    fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let TransferAction::Export(ids) = &self.action else {
            return;
        };
        let ids = ids.clone();
        let dir = self.dir.clone();
        let initial = dir.parent().unwrap_or(&dir);
        let picker = cx.prompt_for_new_path(initial, Some("dingdong-library.json"));
        self.busy = true;
        self.notice.clear();
        cx.notify();
        cx.spawn(async move |this, c| {
            let result: Result<_> = match picker.await {
                Ok(Ok(Some(path))) => {
                    c.background_executor()
                        .spawn(async move {
                            files::export(&Store::reader(&dir)?, Some(&ids), &path).map(Some)
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(anyhow::anyhow!("无法打开保存位置选择器")),
            };
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(Some(n)) => c.emit(TransferEvent::Exported(n)),
                    Ok(None) => s.close(c),
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify();
            });
        })
        .detach();
    }
    fn load_history(&mut self, cx: &mut Context<Self>) {
        self.opened = true;
        self.busy = true;
        let dir = self.dir.clone();
        let job = cx
            .background_executor()
            .spawn(async move { persist::history(&Store::reader(&dir)?) });
        cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(rows) => s.history = Some(rows),
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify();
            });
        })
        .detach();
    }
    fn choices(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let reviewing = self.plan.is_some();
        let len = self
            .plan
            .as_ref()
            .map_or(self.items.len(), |plan| plan.rows.len());
        uniform_list(
            "transfer-items",
            len,
            cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                range
                    .filter_map(|ix| {
                        let (item, outcome) = if let Some(plan) = &s.plan {
                            let (item, outcome) = plan.rows.get(ix)?;
                            (item, *outcome)
                        } else {
                            (s.items.get(ix)?, *s.outcomes.get(ix)?)
                        };
                        let mut caption = ui(match outcome {
                            Outcome::New if reviewing => "待导入",
                            Outcome::New => "待复核",
                            Outcome::Duplicate if !reviewing => "可能重复，复核时确认",
                            Outcome::Conflict if !reviewing => "可能冲突，复核时确认",
                            Outcome::Duplicate => "重复，跳过",
                            Outcome::Conflict => "同 ID 内容冲突，保留本地",
                            Outcome::Online => "在线资源",
                        })
                        .to_owned();
                        if item.review && (!reviewing || outcome == Outcome::New) {
                            caption.push_str(" · ");
                            caption.push_str(ui("导入后停用，需复核规则"));
                        }
                        if let Some(link) = &item.link {
                            let domain = url::Url::parse(link)
                                .ok()
                                .and_then(|u| u.host_str().map(str::to_owned))
                                .unwrap_or_else(|| ui("无效地址").into());
                            caption += &format!(" · {domain}");
                        }
                        let selected = s.selected.contains(ix);
                        let tone = if outcome == Outcome::Conflict {
                            p.danger
                        } else {
                            p.sub
                        };
                        let mut line = row()
                            .id(("transfer-item", ix))
                            .h(px(61.))
                            .border_b_1()
                            .border_color(rgb(p.divider))
                            .w_full()
                            .px(px(5.))
                            .gap(px(8.))
                            .when(!reviewing, |r| r.child(check_mark(selected, p)))
                            .child(crate::design::kind_tile(item.kind(), p, 32.))
                            .child(
                                column()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        row()
                                            .w_full()
                                            .gap(px(8.))
                                            .child(
                                                label(item.title().to_owned(), 14., p.ink)
                                                    .min_w_0()
                                                    .line_clamp(1)
                                                    .text_ellipsis()
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .child(
                                                label(kind_name(item.kind()), 11., p.sub)
                                                    .flex_shrink_0(),
                                            ),
                                    )
                                    .child(label(caption, 12., tone).line_clamp(1).text_ellipsis()),
                            );
                        if !reviewing {
                            line = line
                                .cursor_pointer()
                                .on_click(c.listener(move |s, _, _, c| {
                                    if !s.busy && s.plan.is_none() {
                                        s.selected.toggle(&s.items, ix);
                                    }
                                    c.notify();
                                }));
                        }
                        Some(line)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .min_h_0()
        .into_any_element()
    }
    fn close(&self, cx: &mut Context<Self>) {
        cx.emit(TransferEvent::Done);
    }
}
impl Render for TransferView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.appearance.colors(w);
        let p = palette;
        if matches!(self.action, TransferAction::History) && !self.opened {
            self.load_history(cx);
        }
        let name = match self.action {
            TransferAction::Bundled => "补回内置资源",
            TransferAction::ImportFile => "导入资源包",
            TransferAction::Inbox => "收到的资源包",
            TransferAction::ImportLink => "从链接导入",
            TransferAction::Send(..) => "发送到电脑",
            TransferAction::PreparingExport | TransferAction::Export(_) => "导出资源包",
            TransferAction::History => "导入历史",
        };
        let mut view =
            column()
                .size_full()
                .min_h_0()
                .gap(px(9.))
                .p(px(12.))
                .bg(rgb(p.surface))
                .child(row().justify_between().child(label(name, 16., p.ink)).when(
                    !self.busy,
                    |r| {
                        r.child(button(
                            "transfer-back",
                            "返回资源管理",
                            false,
                            p,
                            cx.listener(|s, _, _, c| s.close(c)),
                        ))
                    },
                ));
        if self.busy || matches!(self.action, TransferAction::PreparingExport) {
            // The clicked button is removed during asynchronous work. Keep
            // Escape routed to the manager instead of a detached tab stop.
            w.focus(&self.manager_focus);
            return view.child(label("正在处理…", 12., p.sub));
        }
        if matches!(self.action, TransferAction::Bundled) {
            return view.child(self.bundled_card(p, cx));
        }
        if !self.notice.is_empty() {
            view = view.child(label(self.notice.clone(), 12., p.ink));
        }
        if let Some(receipt) = &self.receipt {
            return view
                .child(receipt.card(p))
                .when(receipt.history_unavailable, |v| {
                    v.child(label(
                        "原导入历史无法读取，本次结果未记入历史。",
                        12.,
                        p.danger,
                    ))
                });
        }
        if matches!(self.action, TransferAction::Send(..)) {
            return if self.opened {
                view
            } else {
                view.child(self.target_list(p, cx))
            };
        }
        if matches!(self.action, TransferAction::ImportLink) && !self.opened {
            return view.child(self.link_form(w, p, cx));
        }
        if matches!(self.action, TransferAction::Inbox) && !self.opened {
            return view.child(self.inbox_list(p, cx));
        }
        if let TransferAction::Export(ids) = &self.action {
            let description = message("已选 {count} 项", &[("count", &ids.len().to_string())]);
            return view
                .child(label(description, 13., p.sub))
                .child(label(
                    "在线资源仅导出来源链接，MCP 凭据以占位符表示。",
                    12.,
                    p.sub,
                ))
                .child(button(
                    "transfer-save",
                    "选择保存位置",
                    true,
                    p,
                    cx.listener(|s, _, _, c| s.export(c)),
                ));
        }
        if matches!(self.action, TransferAction::History) {
            return view.child(self.history_list(p));
        }
        if self.importing() && !self.opened {
            return view.child(button(
                "transfer-open",
                "选择 JSON 文件",
                true,
                p,
                cx.listener(|s, _, _, c| s.choose_import_file(c)),
            ));
        }
        if let Some(plan) = &self.plan {
            view = view
                .child(label(
                    receipts::counts(plan.new_count, plan.duplicates, plan.conflicts),
                    13.,
                    p.sub,
                ))
                .child(self.choices(p, cx))
                .child(
                    row()
                        .gap(px(6.))
                        .when(!matches!(self.action, TransferAction::ImportLink), |r| {
                            r.child(button(
                                "transfer-reselect",
                                "调整选择",
                                false,
                                p,
                                cx.listener(|s, _, w, c| {
                                    w.focus(&s.manager_focus);
                                    s.plan = None;
                                    s.notice.clear();
                                    c.notify();
                                }),
                            ))
                        })
                        .child(button(
                            "transfer-commit",
                            "确认导入",
                            true,
                            p,
                            cx.listener(|s, _, _, c| s.install(c)),
                        )),
                );
        } else {
            let switches = row()
                .gap(px(6.))
                .child(button(
                    "transfer-all",
                    "全选",
                    false,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.selected = Selection::new(&s.items, true);
                        c.notify();
                    }),
                ))
                .child(button(
                    "transfer-none",
                    "清空选择",
                    false,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.selected = Selection::new(&s.items, false);
                        c.notify();
                    }),
                ))
                .when(matches!(self.action, TransferAction::ImportFile), |r| {
                    r.child(button(
                        "transfer-reopen",
                        "重新选择文件",
                        false,
                        p,
                        cx.listener(|s, _, _, c| s.choose_import_file(c)),
                    ))
                });
            view = view.child(switches).child(self.choices(p, cx));
            let next = if self.selected.online > 0 {
                "获取所选在线正文并复核"
            } else {
                "复核所选资源"
            };
            view = view.child(
                row()
                    .gap(px(8.))
                    .child(label(
                        message(
                            "已选 {count} 项",
                            &[("count", &self.selected.count.to_string())],
                        ),
                        12.,
                        p.sub,
                    ))
                    .when(self.selected.count > 0, |r| {
                        r.child(button(
                            "transfer-review",
                            next,
                            true,
                            p,
                            cx.listener(|s, _, _, c| s.prepare(c)),
                        ))
                    }),
            );
        }
        view
    }
}
