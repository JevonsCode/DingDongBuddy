use super::{Catalog, Operation, Plan, persist};
use crate::design::*;
use anyhow::Result;
use gpui::{prelude::*, *};
use gpui_component::tooltip::Tooltip;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// Preserve the command and the path that identifies the client in compact
/// rows. The full discovery evidence remains available on hover.
fn brief_evidence(text: &str) -> String {
    fn tail(piece: &str) -> Option<String> {
        let mut parts = piece.rsplit(['/', '\\']);
        let leaf = parts.next()?;
        let parent = parts.next()?;
        if piece.chars().count() < 32 || parts.next().is_none() || leaf.is_empty() {
            return None;
        }
        let sep = if piece.contains('\\') { '\\' } else { '/' };
        Some(if parent.is_empty() || parent.chars().count() > 18 {
            format!("…{sep}{leaf}")
        } else {
            format!("…{sep}{parent}{sep}{leaf}")
        })
    }
    text.split(" · ")
        .map(|piece| tail(piece).unwrap_or_else(|| piece.to_owned()))
        .collect::<Vec<_>>()
        .join(" · ")
}

struct ClientRow {
    id: String,
    name: String,
    status: &'static str,
    evidence: String,
    installable: bool,
    removable: bool,
}
fn status(
    catalog: &Catalog,
    client: agent_discovery::Client,
    exe: &Path,
    profile: &Path,
) -> ClientRow {
    let mut install = Plan::default();
    let mut removal = Plan::default();
    let manual = client.manual_env.is_some()
        || catalog.targets.get(&client.id).is_none_or(|d| {
            ["mcp", "hooks", "instructions", "permissions"]
                .iter()
                .all(|k| d[k].is_null())
        });
    let error = catalog
        .targets
        .get(&client.id)
        .and_then(|d| d["configurationError"].as_str());
    let (status, evidence, installable, removable) = if let Some(error) = error {
        ("配置冲突", error.to_owned(), false, false)
    } else if manual {
        (
            "需手动接入",
            BatchView::detection_summary(&client.evidence),
            false,
            false,
        )
    } else if let Err(e) = catalog.plan(&client.id, Operation::Install, exe, profile, &mut install)
    {
        ("配置冲突", e.to_string(), false, false)
    } else {
        let removable = catalog
            .plan(&client.id, Operation::Remove, exe, profile, &mut removal)
            .is_ok()
            && removal.changed().next().is_some();
        let change = install.changed().next().is_some();
        (
            if change && removable {
                "可更新"
            } else if change {
                "未接入"
            } else {
                "已接入"
            },
            BatchView::detection_summary(&client.evidence),
            change,
            removable,
        )
    };
    ClientRow {
        id: client.id,
        name: client.name,
        status,
        evidence,
        installable,
        removable,
    }
}
pub(crate) fn detected_update(profile: &Path) -> Result<bool> {
    let clients = crate::agent_adapters::discover(profile)?;
    let catalog = Catalog::load(profile)?;
    let exe = std::env::current_exe()?;
    Ok(clients
        .into_iter()
        .filter(|client| client.supported && !client.evidence.is_empty())
        .any(|client| status(&catalog, client, &exe, profile).status == "可更新"))
}
pub(crate) struct BatchView {
    clients_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    dir: PathBuf,
    appearance: Appearance,
    rows: Vec<ClientRow>,
    selected: BTreeSet<String>,
    scan_epoch: u64,
    initial: bool,
    busy: bool,
    operation: Operation,
    plan: Option<Plan>,
    home: PathBuf,
    notice: String,
    clients: Vec<agent_discovery::Client>,
}
impl BatchView {
    pub(crate) fn active_scroll(&self) -> &ScrollHandle {
        if self.plan.is_some() {
            &self.preview_scroll
        } else {
            &self.clients_scroll
        }
    }

    // Discovery stores a stable command marker. Keep paths and command
    // names verbatim while translating only the UI label.
    pub(crate) fn detection_summary(evidence: &[String]) -> String {
        evidence
            .iter()
            .map(|item| match item.strip_prefix("command: ") {
                Some(name) => format!("{} {name}", crate::locale::ui("命令")),
                None => item.clone(),
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub(crate) fn new(dir: PathBuf, appearance: Appearance) -> Self {
        Self {
            dir,
            appearance,
            clients_scroll: Default::default(),
            preview_scroll: Default::default(),
            rows: Vec::new(),
            selected: Default::default(),
            scan_epoch: 0,
            initial: true,
            busy: false,
            operation: Operation::Install,
            plan: None,
            home: Default::default(),
            notice: String::new(),
            clients: vec![],
        }
    }
    pub(crate) fn scanned(
        &mut self,
        clients: Vec<agent_discovery::Client>,
        cx: &mut Context<Self>,
    ) {
        self.clients = clients.clone();
        self.scan_epoch += 1;
        let epoch = self.scan_epoch;
        let dir = self.dir.clone();
        self.busy = true;
        self.plan = None;
        cx.notify();
        cx.spawn(async move |view, c| {
            let result: Result<_> = c
                .background_executor()
                .spawn(async move {
                    let catalog = Catalog::load(&dir)?;
                    let exe = std::env::current_exe()?;
                    let rows = clients
                        .into_iter()
                        .filter(|v| v.supported && !v.evidence.is_empty())
                        .map(|v| status(&catalog, v, &exe, &dir))
                        .collect::<Vec<_>>();
                    Ok((catalog.home, rows))
                })
                .await;
            let _ = view.update(c, |s, c| {
                if s.scan_epoch != epoch {
                    return;
                }
                s.busy = false;
                match result {
                    Ok((home, rows)) => {
                        let offered: BTreeSet<_> = rows
                            .iter()
                            .filter(|r| r.installable)
                            .map(|r| r.id.clone())
                            .collect();
                        if s.initial {
                            s.selected = offered;
                            s.initial = false
                        } else {
                            s.selected.retain(|id| offered.contains(id))
                        }
                        s.rows = rows;
                        s.home = home;
                    }
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }
    fn preview(&mut self, ids: Vec<String>, operation: Operation, cx: &mut Context<Self>) {
        if self.busy || ids.is_empty() {
            return;
        }
        self.busy = true;
        self.operation = operation;
        self.preview_scroll.set_offset(Point::default());
        self.notice.clear();
        let dir = self.dir.clone();
        let epoch = self.scan_epoch;
        cx.notify();
        cx.spawn(async move |v, c| {
            let result: Result<_> = c
                .background_executor()
                .spawn(async move {
                    let catalog = Catalog::load(&dir)?;
                    let exe = std::env::current_exe()?;
                    let mut plan = Plan::default();
                    for id in ids {
                        if let Err(e) = catalog.plan(&id, operation, &exe, &dir, &mut plan) {
                            plan.problems.push(format!("{id} · {e}"));
                        }
                    }
                    Ok(plan)
                })
                .await;
            let _ = v.update(c, |s, c| {
                if s.scan_epoch != epoch {
                    return;
                }
                s.busy = false;
                match result {
                    Ok(plan) => s.plan = Some(plan),
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }
    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy || cfg!(feature = "preview") {
            return;
        }
        let Some(plan) = self.plan.take() else { return };
        let dir = self.dir.clone();
        self.busy = true;
        cx.notify();
        cx.spawn(async move |v, c| {
            let result = c
                .background_executor()
                .spawn(async move { persist::apply(&plan, &dir, cfg!(feature = "preview")) })
                .await;
            let _ = v.update(c, |s, c| {
                s.notice = match result {
                    Ok(Some(path)) => crate::locale::message(
                        "已完成。配置备份保存在 {path}",
                        &[("path", &path.display().to_string())],
                    ),
                    Ok(None) => crate::locale::ui("配置已一致").into(),
                    Err(e) => e.to_string(),
                };
                s.busy = false;
                s.scanned(s.clients.clone(), c);
            });
        })
        .detach();
    }
}
impl BatchView {
    pub(crate) fn failed_scan(&mut self, cx: &mut Context<Self>) {
        self.scan_epoch += 1;
        self.initial = false;
        self.busy = false;
        self.rows.clear();
        self.selected.clear();
        self.plan = None;
        cx.notify();
    }

    pub(crate) fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.plan.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.selected.remove(id) {
            self.selected.insert(id.to_owned());
        }
        cx.notify();
    }
}

impl Render for BatchView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let mut frame = column().size_full().min_h_0().gap(px(10.));
        let mut body = column()
            .id(if self.plan.is_some() {
                "agent-plan"
            } else {
                "agent-connection-content"
            })
            .flex_1()
            .min_h_0()
            .track_scroll(self.active_scroll())
            .overflow_y_scroll()
            .rounded(px(14.))
            .bg(rgb(p.surface));
        if !self.notice.is_empty() {
            frame = frame.child(label(self.notice.clone(), 12., p.sub));
        }
        if let Some(plan) = &self.plan {
            body = body.p(px(14.)).gap(px(8.)).child(
                label(
                    if self.operation == Operation::Install {
                        "预览接入改动"
                    } else {
                        "预览移除改动"
                    },
                    16.,
                    p.ink,
                )
                .font_weight(FontWeight::SEMIBOLD),
            );
            for line in plan.summarize(&self.home) {
                body = body.child(label(line, 12., p.sub));
            }
            for error in &plan.problems {
                body = body.child(label(error.clone(), 12., p.danger));
            }
            if plan.changed().next().is_none() && plan.problems.is_empty() {
                body = body.child(label("配置已一致", 12., p.sub));
            }
            let can_apply = !cfg!(feature = "preview")
                && plan.problems.is_empty()
                && plan.changed().next().is_some();
            return frame
                .child(scroll_region(self.active_scroll(), body))
                .child(
                    row()
                        .flex_none()
                        .justify_end()
                        .gap(px(8.))
                        .child(button(
                            "agent-plan-close",
                            "返回",
                            false,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.back(c);
                            }),
                        ))
                        .when(can_apply, |r| {
                            r.child(button(
                                "agent-plan-apply",
                                if self.operation == Operation::Remove {
                                    "确认移除"
                                } else {
                                    "确认接入"
                                },
                                true,
                                p,
                                cx.listener(|s, _, _, c| s.apply(c)),
                            ))
                        }),
                )
                .into_any_element();
        }
        if self.rows.is_empty() {
            body = body.child(
                column()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon("plug", p.dim, 24.))
                    .child(label(
                        if self.busy || self.initial && self.notice.is_empty() {
                            "正在检查本机客户端…"
                        } else {
                            "未发现可接入的客户端"
                        },
                        13.,
                        p.sub,
                    )),
            );
        }
        for (i, r) in self.rows.iter().enumerate() {
            let id = r.id.clone();
            let remove_id = id.clone();
            let selected = self.selected.contains(&id);
            let can_pick = r.installable && !self.busy;
            let status_color = match r.status {
                "配置冲突" => p.danger,
                "已接入" => p.success,
                "可更新" => p.accent,
                _ => p.sub,
            };
            let pick = row()
                .flex_1()
                .min_w_0()
                .ml(px(-6.))
                .px(px(6.))
                .my(px(4.))
                .py(px(6.))
                .gap(px(12.))
                .child(
                    row()
                        .w(px(18.))
                        .flex_none()
                        .justify_center()
                        .when(r.installable, |v| v.child(check_mark(selected, p)))
                        .when(!r.installable && r.status == "已接入", |v| {
                            v.child(icon("check", p.success, 16.))
                        }),
                )
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(label(r.name.clone(), 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                        .when(!r.evidence.is_empty(), |v| {
                            let detail = r.evidence.clone();
                            if r.status == "配置冲突" {
                                v.child(label(detail, 12., p.sub))
                            } else {
                                v.child(
                                    label(brief_evidence(&detail), 12., p.sub)
                                        .w_full()
                                        .truncate()
                                        .id(("client-evidence", i))
                                        .tooltip(move |w, c| {
                                            let detail = detail.clone();
                                            Tooltip::element(move |_, _| detail.clone()).build(w, c)
                                        }),
                                )
                            }
                        }),
                )
                .child(label(r.status, 12., status_color));
            let mut item = row()
                .track_focus(&crate::panel::list_focus(
                    "client-focus",
                    i,
                    &self.clients_scroll,
                    w,
                    cx,
                ))
                .px(px(15.))
                .gap(px(8.))
                .flex_none()
                .when(i != 0, |v| v.border_t_1().border_color(rgb(p.divider)))
                .when(can_pick, |v| v.hover(move |d| d.bg(rgb(p.field))))
                .child(if can_pick {
                    focusable_control(pick.id(("choose-agent", i)), p)
                        .rounded(px(7.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |s, _, _, c| s.toggle(&id, c)))
                        .into_any_element()
                } else {
                    pick.into_any_element()
                });
            if r.removable {
                item = item.child(choice(
                    ("remove-agent", i),
                    "移除…",
                    false,
                    p.destructive(),
                    cx.listener(move |s, _, _, c| {
                        s.preview(vec![remove_id.clone()], Operation::Remove, c)
                    }),
                ));
            }
            body = body.child(item);
        }
        let installable = self.rows.iter().filter(|r| r.installable).count();
        let selected = self.selected.len();
        let can_preview = !self.busy && selected > 0;
        frame
            .child(scroll_region(self.active_scroll(), body))
            .when(installable > 0, |v| {
                v.child(
                    row()
                        .gap(px(8.))
                        .flex_none()
                        .justify_between()
                        .child(choice(
                            "choose-all",
                            if selected == installable {
                                "清除选择"
                            } else {
                                "全选"
                            },
                            false,
                            p,
                            cx.listener(move |s, _, _, c| {
                                if s.busy {
                                    return;
                                }
                                s.selected.clear();
                                if selected < installable {
                                    s.selected.extend(
                                        s.rows
                                            .iter()
                                            .filter(|r| r.installable)
                                            .map(|r| r.id.clone()),
                                    );
                                }
                                c.notify();
                            }),
                        ))
                        .child(
                            button(
                                "agent-plan-selected",
                                crate::locale::message(
                                    "预览接入 · {n}",
                                    &[("n", &selected.to_string())],
                                ),
                                can_preview,
                                p,
                                cx.listener(move |s, _, _, c| {
                                    if can_preview {
                                        s.preview(
                                            s.selected.iter().cloned().collect(),
                                            Operation::Install,
                                            c,
                                        )
                                    }
                                }),
                            )
                            .when(!can_preview, |v| v.opacity(0.55).cursor_default()),
                        ),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod evidence_tests {
    use super::brief_evidence;

    #[test]
    fn compact_client_path_preserves_executable_and_leaf() {
        assert_eq!(
            brief_evidence("命令 codex · ~/.codex"),
            "命令 codex · ~/.codex"
        );
        assert_eq!(
            brief_evidence("command codex · /Users/a-long-nickname/.codex/config.toml"),
            "command codex · …/.codex/config.toml"
        );
        assert_eq!(
            brief_evidence(r"C:\Users\my-user-name\AppData\Roaming\Code\User\settings.json"),
            r"…\User\settings.json"
        );
    }
}
