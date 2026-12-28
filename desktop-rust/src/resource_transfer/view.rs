mod sharing;
use super::{
    files,
    format::Candidate,
    persist::{self, Outcome, Prepared, Receipt},
};
use crate::{
    design::{Appearance, Palette, button, check_mark, column, kind_name, label, row},
    store::Store,
};
use anyhow::{Context as _, Result};
use gpui::{prelude::*, *};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(crate) enum TransferAction {
    ImportFile,
    ImportLink,
    Inbox,
    Send(Vec<String>, Entity<crate::device_panel::DeviceModel>),
    Export(Option<Vec<String>>),
    History,
}
pub(crate) enum TransferEvent {
    Done { changed: bool },
}
pub(crate) struct TransferView {
    dir: PathBuf,
    appearance: Appearance,
    action: TransferAction,
    busy: bool,
    notice: String,
    items: Arc<Vec<Candidate>>,
    outcomes: Vec<Outcome>,
    selected: HashSet<String>,
    plan: Option<Arc<Prepared>>,
    receipt: Option<Receipt>,
    history: Option<Vec<Receipt>>,
    opened: bool,
    link: Option<Entity<gpui_component::input::InputState>>,
    arrivals: Option<Result<Vec<super::inbox::Entry>, String>>,
    origin: (String, String),
    observing: bool,
}
impl EventEmitter<TransferEvent> for TransferView {}
impl TransferView {
    pub(crate) fn new(dir: PathBuf, appearance: Appearance, action: TransferAction) -> Self {
        Self {
            dir,
            appearance,
            action,
            busy: false,
            notice: String::new(),
            items: Default::default(),
            outcomes: Vec::new(),
            selected: HashSet::new(),
            plan: None,
            receipt: None,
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
    pub(crate) fn choose_import_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择资源包 JSON".into()),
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
                            Ok(Some((items, matches)))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(anyhow::anyhow!("无法打开文件选择器")),
            };
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(Some((items, states))) => {
                        s.selected = items.iter().map(|item| item.id().to_owned()).collect();
                        s.items = Arc::new(items);
                        s.outcomes = states;
                        s.plan = None;
                        s.opened = true;
                    }
                    Ok(None) => (),
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify();
            });
        })
        .detach();
    }
    fn prepare(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected.is_empty() {
            return;
        }
        let all = self.items.clone();
        let choices = self.selected.clone();
        let dir = self.dir.clone();
        self.busy = true;
        self.notice.clear();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let selected = all
                .iter()
                .filter(|i| choices.contains(i.id()))
                .cloned()
                .collect();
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
        let job = cx.background_executor().spawn(async move {
            persist::commit_from(&Store::open(&dir, false)?, &plan, &kind, &source)
        });
        cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(receipt) => {
                        s.receipt = Some(receipt);
                        s.plan = None;
                        s.items = Default::default();
                        s.selected.clear();
                        s.outcomes.clear();
                    }
                    Err(e) => s.notice = e.to_string(),
                };
                c.notify();
            });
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
                            files::export(&Store::reader(&dir)?, ids.as_deref(), &path).map(Some)
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(anyhow::anyhow!("无法打开保存位置选择器")),
            };
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(Some(n)) => s.notice = format!("已导出 {n} 项资源"),
                    Ok(None) => (),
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
                        let mut caption = match outcome {
                            Outcome::New => "新增",
                            Outcome::Duplicate => "重复，跳过",
                            Outcome::Conflict => "同 ID 内容冲突，保留本地",
                            Outcome::Online => "在线资源",
                        }
                        .to_owned();
                        if item.review {
                            caption.push_str(" · 导入后停用，需复核规则");
                        }
                        if let Some(link) = &item.link {
                            let domain = url::Url::parse(link)
                                .ok()
                                .and_then(|u| u.host_str().map(str::to_owned))
                                .unwrap_or_else(|| "无效地址".into());
                            caption += &format!(" · {domain}");
                        }
                        let id = item.id().to_owned();
                        let selected = s.selected.contains(&id);
                        let tone = if outcome == Outcome::Conflict {
                            p.danger
                        } else {
                            p.sub
                        };
                        let mut line = row()
                            .id(("transfer-item", ix))
                            .h(px(51.))
                            .w_full()
                            .px(px(5.))
                            .gap(px(8.))
                            .when(!reviewing, |r| r.child(check_mark(selected, p)))
                            .child(
                                column()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        label(
                                            format!(
                                                "{} · {}",
                                                item.title(),
                                                kind_name(item.kind())
                                            ),
                                            13.,
                                            p.ink,
                                        )
                                        .truncate(),
                                    )
                                    .child(label(caption, 11., tone).truncate()),
                            );
                        if !reviewing {
                            line = line
                                .cursor_pointer()
                                .on_click(c.listener(move |s, _, _, c| {
                                    if !s.busy && !s.selected.remove(&id) {
                                        s.selected.insert(id.clone());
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
        cx.emit(TransferEvent::Done {
            changed: self.receipt.as_ref().is_some_and(|r| r.imported > 0),
        });
    }
}
fn summary(receipt: &Receipt) -> String {
    format!(
        "新增 {} 项 · 重复 {} 项 · 冲突 {} 项",
        receipt.imported,
        receipt.duplicates.len(),
        receipt.conflicts.len()
    )
}
impl Render for TransferView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.appearance.colors(w);
        let p = palette;
        if matches!(self.action, TransferAction::History) && !self.opened {
            self.load_history(cx);
        }
        let name = match self.action {
            TransferAction::ImportFile => "导入资源包",
            TransferAction::Inbox => "收到的资源包",
            TransferAction::ImportLink => "从链接导入",
            TransferAction::Send(..) => "发送到电脑",
            TransferAction::Export(_) => "导出资源包",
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
        if self.busy {
            return view.child(label("正在处理…", 12., p.sub));
        }
        if !self.notice.is_empty() {
            view = view.child(label(self.notice.clone(), 12., p.ink));
        }
        if let Some(receipt) = &self.receipt {
            return view.child(label(summary(receipt), 14., p.ink));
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
        if matches!(self.action, TransferAction::Export(_)) {
            let description = match &self.action {
                TransferAction::Export(Some(ids)) => format!("已选择 {} 项资源", ids.len()),
                _ => "导出当前资源列表".to_owned(),
            };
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
            let mut history = column()
                .id("transfer-history")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap(px(6.));
            if let Some(rows) = &self.history {
                if rows.is_empty() {
                    history = history.child(label("暂无导入记录", 13., p.sub));
                }
                for entry in rows {
                    history = history.child(
                        column()
                            .gap(px(3.))
                            .child(label(
                                format!("{} · {}", entry.source_label(), entry.at),
                                11.,
                                p.sub,
                            ))
                            .child(label(summary(entry), 13., p.ink)),
                    );
                }
            }
            return view.child(history);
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
            let mut counts = [0; 3];
            for (_, out) in &plan.rows {
                match out {
                    Outcome::New => counts[0] += 1,
                    Outcome::Duplicate => counts[1] += 1,
                    Outcome::Conflict => counts[2] += 1,
                    _ => (),
                }
            }
            view = view
                .child(label(
                    format!(
                        "新增 {} 项 · 重复 {} 项 · 冲突 {} 项",
                        counts[0], counts[1], counts[2]
                    ),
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
                                cx.listener(|s, _, _, c| {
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
                        s.selected = s.items.iter().map(|i| i.id().to_owned()).collect();
                        c.notify();
                    }),
                ))
                .child(button(
                    "transfer-none",
                    "清空选择",
                    false,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.selected.clear();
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
            let online = self
                .items
                .iter()
                .any(|i| i.link.is_some() && self.selected.contains(i.id()));
            let next = if online {
                "获取所选在线正文并复核"
            } else {
                "复核所选资源"
            };
            view = view.child(
                row()
                    .gap(px(8.))
                    .child(label(
                        format!("已选 {} 项", self.selected.len()),
                        12.,
                        p.sub,
                    ))
                    .when(!self.selected.is_empty(), |r| {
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
