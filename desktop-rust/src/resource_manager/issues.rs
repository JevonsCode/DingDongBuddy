use super::*;
pub(super) mod cleanup;
mod external;
mod inspect;
pub(crate) use inspect::{current_failure_count, initial_header_counts};
fn display_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(tail) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{tail}");
        }
        if let Some(tail) = text.strip_prefix(r"\\?\") {
            return tail.to_owned();
        }
    }
    text.into_owned()
}
fn path_tail(path: &std::path::Path, n: usize) -> String {
    let start = path.components().count().saturating_sub(n);
    display_path(
        &path
            .components()
            .skip(start)
            .collect::<std::path::PathBuf>(),
    )
}
pub(super) struct Issue {
    pub(super) id: String,
    title: String,
    kind: &'static str,
    detail: String,
    warning: bool,
    duplicate: Option<cleanup::Choice>,
}
impl Issue {
    fn problem(id: &str, title: &str, kind: &'static str, detail: String) -> Self {
        Self {
            id: id.to_owned(),
            title: title.to_owned(),
            kind,
            detail,
            warning: false,
            duplicate: None,
        }
    }
    fn duplicate(id: &str, title: &str, slug: String, version: String) -> Self {
        Self {
            warning: true,
            duplicate: Some(cleanup::Choice {
                id: id.into(),
                title: title.into(),
                name: slug.clone(),
                version,
                backup: true,
                conflict: cleanup::Conflict::Local,
                remove_external: false,
            }),
            ..Self::problem(
                id,
                title,
                "多个 Skill 使用同一名称",
                format!("SKILL.md · {slug}"),
            )
        }
    }
    fn warning(row: &external::Resource, kind: &'static str, detail: String) -> Self {
        Self {
            warning: true,
            ..Self::problem(&row.id, &row.title, kind, detail)
        }
    }
    fn external(row: &external::Resource, name: String, conflict: cleanup::Conflict) -> Self {
        use cleanup::Conflict;
        let (kind, detail) = match &conflict {
            Conflict::Skill {
                client,
                path,
                plugin: Some(plugin),
            } => (
                "Agent 插件提供了同名 Skill",
                format!(
                    "{client} · {} · {} · {}",
                    plugin.split('@').next().unwrap_or(plugin),
                    name,
                    path_tail(path, 4)
                ),
            ),
            Conflict::Skill {
                client,
                path,
                plugin: None,
            } => (
                "Skill 名称冲突",
                format!("{client} · {name} · {}", path_tail(path, 4)),
            ),
            Conflict::Mcp {
                client,
                path,
                table,
                key,
                ..
            } => (
                "MCP 服务重复",
                format!("{client} · {table} / {key} · {}", path_tail(path, 2)),
            ),
            Conflict::Local => unreachable!(),
        };
        let choice = cleanup::Choice {
            id: row.id.clone(),
            title: row.title.clone(),
            version: row.version.clone(),
            name,
            backup: true,
            remove_external: matches!(&conflict, Conflict::Mcp { .. }),
            conflict,
        };
        Self {
            duplicate: Some(choice),
            ..Self::warning(row, kind, detail)
        }
    }
}
impl ResourceManager {
    pub(super) fn refresh_issues(&mut self, c: &mut Context<Self>) {
        if !self.modules.library {
            return;
        }
        if self.issue_check_running {
            self.issue_check_again = true;
            return;
        }
        let dir = self.store.dir.clone();
        self.issue_check_running = true;
        c.notify();
        c.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move { inspect::collect(&Store::reader(&dir)?) })
                .await;
            let _ = view.update(c, |s, c| {
                s.issue_check_running = false;
                if !Modules::load(&s.store).library {
                    s.issue_check_again = false;
                    return;
                }
                match result {
                    Ok(report) => {
                        let other = report.items.len().saturating_sub(report.failures);
                        let _ = s
                            .store
                            .set_setting(inspect::FILESYSTEM_COUNT, &report.filesystem);
                        let _ = s
                            .owner
                            .update(c, |w, c| w.reset_header_issues(other, report.failures, c));
                        s.issues = report.items;
                        if s.facets.issues {
                            s.load(false, c);
                        }
                    }
                    Err(error) => {
                        s.notice = error.to_string();
                        s.issues = vec![Issue::problem(
                            "",
                            "资源检查失败",
                            "检查失败",
                            crate::locale::ui("请重新检查。").to_owned(),
                        )];
                        let _ = s.owner.update(c, |w, c| w.reset_header_issues(1, 0, c));
                    }
                }
                if std::mem::take(&mut s.issue_check_again) {
                    s.refresh_issues(c);
                }
                c.notify();
            });
        })
        .detach();
    }
    fn clean_duplicate(&mut self, c: &mut Context<Self>) {
        if self.cleaning {
            return;
        }
        let Some(choice) = self.issue_cleanup.clone() else {
            return;
        };
        self.cleaning = true;
        self.cleanup_receipt = None;
        self.notice.clear();
        let dir = self.store.dir.clone();
        c.notify();
        c.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move { cleanup::remove(&Store::open(&dir, false)?, &choice) })
                .await;
            let _ = view.update(c, |s, c| {
                s.cleaning = false;
                s.issue_cleanup = None;
                if !Modules::load(&s.store).library {
                    return;
                }
                s.cleanup_receipt = match result {
                    Ok(Some(path)) => Some(crate::locale::message(
                        "已清理，备份保存在 {path}",
                        &[("path", &display_path(&path))],
                    )),
                    Ok(None) => Some(crate::locale::ui("已删除重复项").into()),
                    Err(e) => {
                        s.notice = e.to_string();
                        None
                    }
                };
                s.refresh_issues(c);
                s.refresh(c);
                let _ = s.owner.update(c, |owner, c| owner.reload(c));
                c.notify();
            });
        })
        .detach();
    }
    fn open_issue(&mut self, id: &str, w: &mut Window, c: &mut Context<Self>) {
        match self.local_card(id) {
            Ok(item) => {
                self.navigate(Destination::Resources, w, c);
                self.show_resource(item, w, c);
            }
            Err(_) => {
                self.notice = crate::locale::ui("此资源已不存在。").into();
                self.refresh_issues(c);
            }
        }
    }
    fn cleanup_screen(
        &self,
        choice: &cleanup::Choice,
        p: Palette,
        c: &mut Context<Self>,
    ) -> AnyElement {
        use crate::locale::{message, ui};
        use cleanup::Conflict;
        let back = c.listener(|s, _, w, c| {
            if !s.cleaning {
                s.issue_cleanup = None;
                w.focus(&s.manager_focus);
                c.notify();
            }
        });
        let mut body = column()
            .id("issue-review-content")
            .track_scroll(&self.cleanup_scroll)
            .pr(px(14.))
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(17.))
            .child(label(choice.title.clone(), 20., p.ink).font_weight(FontWeight::SEMIBOLD))
            .child(label("选择要移除的副本", 14., p.ink).font_weight(FontWeight::SEMIBOLD));
        let external = matches!(choice.conflict, Conflict::Mcp { .. });
        let mut copies = column().w_full().gap(px(6.)).flex_shrink_0();
        for agent in [true, false] {
            if agent && !external {
                continue;
            }
            let (title, detail) = match &choice.conflict {
                Conflict::Mcp {
                    client,
                    key,
                    path,
                    table,
                    ..
                } if agent => (format!("{client} · {table} / {key}"), display_path(path)),
                _ => (
                    format!("DingDong · {}", choice.title),
                    message("资源 ID · {id}", &[("id", &choice.id)]),
                ),
            };
            let selected = choice.remove_external == agent;
            copies = copies.child(
                focusable_control(
                    row().id(if agent {
                        "issue-remove-agent"
                    } else {
                        "issue-remove-library"
                    }),
                    p,
                )
                .w_full()
                .gap(px(14.))
                .min_h(px(70.))
                .px(px(15.))
                .py(px(12.))
                .rounded(px(12.))
                .flex_shrink_0()
                .bg(rgb(if selected { p.selection } else { p.bg }))
                .when(external, |v| {
                    v.cursor_pointer().hover(move |r| r.bg(rgb(p.field)))
                })
                .child(
                    div()
                        .size(px(17.))
                        .rounded_full()
                        .flex_shrink_0()
                        .border_color(rgb(if selected { p.accent } else { p.sub }))
                        .when(selected, |r| r.border(px(5.)).bg(rgb(p.surface)))
                        .when(!selected, |r| r.border_1()),
                )
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(label(title, 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                        .child(label(detail, 12., p.sub).line_height(px(18.))),
                )
                .on_click(c.listener(move |s, _, _, c| {
                    if !s.cleaning
                        && let Some(v) = &mut s.issue_cleanup
                    {
                        v.remove_external = agent;
                        c.notify();
                    }
                })),
            );
        }
        body = body.child(copies);
        match &choice.conflict {
            Conflict::Skill { client, path, .. } => {
                body = body.child(
                    column()
                        .gap(px(4.))
                        .flex_shrink_0()
                        .child(label(
                            message("保留 {agent} 管理的 Skill", &[("agent", client)]),
                            13.,
                            p.ink,
                        ))
                        .child(label(display_path(path), 12., p.sub)),
                );
            }
            Conflict::Local => {
                body = body.child(label(
                    message("保留其他同名 Skill · {name}", &[("name", &choice.name)]),
                    13.,
                    p.sub,
                ));
            }
            Conflict::Mcp { .. } => {}
        }
        let tip = if choice.backup {
            "备份仅保存在此电脑，可能包含凭据。"
        } else {
            "删除后无法通过备份恢复此副本。"
        };
        let backup = focusable_control(row().id("issue-backup"), p)
            .w_full()
            .gap(px(13.))
            .cursor_pointer()
            .py(px(12.))
            .px(px(10.))
            .rounded(px(10.))
            .hover(move |v| v.bg(rgb(p.bg)))
            .child(check_mark(choice.backup, p))
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(4.))
                    .child(label("备份后删除", 14., p.ink).font_weight(FontWeight::MEDIUM))
                    .child(label(
                        tip,
                        13.,
                        if choice.backup { p.sub } else { p.danger },
                    )),
            )
            .on_click(c.listener(|s, _, _, c| {
                if !s.cleaning
                    && let Some(v) = &mut s.issue_cleanup
                {
                    v.backup = !v.backup;
                    c.notify();
                }
            }));
        let delete = if self.cleaning {
            "正在清理…"
        } else if choice.remove_external {
            "删除 Agent 中的副本"
        } else {
            "删除 DingDong 中的副本"
        };
        column()
            .size_full()
            .px(px(widgets::GUTTER))
            .py(px(24.))
            .gap(px(20.))
            .child(
                row()
                    .w_full()
                    .gap(px(12.))
                    .flex_shrink_0()
                    .child(widgets::action(
                        "issue-cancel",
                        "arrow-left",
                        "问题",
                        false,
                        p,
                        back,
                    ))
                    .child(icon("chevron-right", p.sub, 15.))
                    .child(label("处理重复项", 17., p.ink).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(
                scroll_region(&self.cleanup_scroll, body.child(backup)).id("issue-review-viewport"),
            )
            .child(
                row()
                    .w_full()
                    .gap(px(10.))
                    .pt(px(13.))
                    .border_t_1()
                    .border_color(rgb(p.divider))
                    .justify_end()
                    .flex_shrink_0()
                    .child(button(
                        "issue-review-cancel",
                        "取消",
                        false,
                        p,
                        c.listener(|s, _, w, c| {
                            if !s.cleaning {
                                s.issue_cleanup = None;
                                w.focus(&s.manager_focus);
                                c.notify();
                            }
                        }),
                    ))
                    .child(button(
                        "issue-confirm",
                        ui(delete),
                        true,
                        p.destructive(),
                        c.listener(|s, _, w, c| {
                            w.focus(&s.manager_focus);
                            s.clean_duplicate(c);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn issue_screen(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(choice) = &self.issue_cleanup {
            return self.cleanup_screen(choice, p, cx);
        }
        let mut view = column()
            .size_full()
            .min_w_0()
            .min_h_0()
            .px(px(widgets::GUTTER))
            .py(px(24.))
            .gap(px(18.))
            .child(
                row()
                    .w_full()
                    .gap(px(10.))
                    .flex_shrink_0()
                    .child(widgets::heading("问题", p))
                    .when(!self.issues.is_empty(), |v| {
                        v.child(label(self.issues.len().to_string(), 16., p.sub))
                    })
                    .child(div().flex_1())
                    .child(widgets::action(
                        "manager-issues-check",
                        "refresh",
                        if self.issue_check_running {
                            "正在检查…"
                        } else {
                            "检查"
                        },
                        false,
                        p,
                        cx.listener(|s, _, _, c| s.refresh_issues(c)),
                    )),
            );
        if let Some(receipt) = &self.cleanup_receipt {
            let tip = receipt.clone();
            view = view.child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(12.))
                    .py(px(8.))
                    .gap(px(10.))
                    .rounded(px(10.))
                    .bg(rgb(p.success_bg))
                    .child(icon("circle-check", p.success, 18.))
                    .child(
                        label(receipt.clone(), 13., p.ink)
                            .id("issue-receipt")
                            .flex_1()
                            .min_w_0()
                            .line_clamp(2)
                            .text_ellipsis()
                            .tooltip(move |w, c| {
                                gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, c)
                            }),
                    )
                    .child(tile(
                        "issue-dismiss",
                        "close",
                        "关闭",
                        p.sub,
                        p.success_bg,
                        p,
                        cx.listener(|s, _, w, c| {
                            s.cleanup_receipt = None;
                            w.focus(&s.manager_focus);
                            c.notify();
                        }),
                    )),
            );
        }
        if self.issues.is_empty() {
            return view
                .child(if self.issue_check_running {
                    widgets::empty_state("refresh", "正在检查…", p.accent, p.selection, p)
                } else {
                    widgets::empty_state("circle-check", "没有发现问题", p.success, p.success_bg, p)
                })
                .into_any_element();
        }
        let rows = uniform_list(
            "manager-issue-list",
            self.issues.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                range
                    .filter_map(|i| {
                        let issue = s.issues.get(i)?;
                        let id = issue.id.clone();
                        let detail =
                            format!("{} · {}", crate::locale::ui(issue.kind), issue.detail);
                        let tip = detail.clone();
                        let title = if id.is_empty() {
                            crate::locale::ui("资源检查失败").to_string()
                        } else {
                            issue.title.clone()
                        };
                        let icon_tint = if issue.warning { p.accent } else { p.danger };
                        let fill = if issue.warning {
                            p.selection
                        } else {
                            p.danger_bg
                        };
                        let text = row()
                            .id(("manager-open-issue", i))
                            .min_w_0()
                            .flex_1()
                            .h(px(64.))
                            .px(px(10.))
                            .gap(px(14.))
                            .rounded(px(9.))
                            .child(
                                row()
                                    .size(px(36.))
                                    .rounded(px(11.))
                                    .justify_center()
                                    .flex_shrink_0()
                                    .bg(rgb(fill))
                                    .child(icon("circle-alert", icon_tint, 18.)),
                            )
                            .child(
                                column()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        label(title, 14., p.ink)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .line_clamp(1)
                                            .text_ellipsis(),
                                    )
                                    .child(label(detail, 13., p.sub).line_clamp(1).text_ellipsis()),
                            )
                            .when(!id.is_empty(), |r| {
                                focusable_control(r, p)
                                    .cursor_pointer()
                                    .hover(move |v| v.bg(rgb(p.bg)))
                                    .tooltip(move |w, c| {
                                        gpui_component::tooltip::Tooltip::new(tip.clone())
                                            .build(w, c)
                                    })
                                    .child(icon("chevron-right", p.sub, 16.))
                                    .on_click(c.listener(move |s, _, w, c| s.open_issue(&id, w, c)))
                            });
                        Some(
                            row()
                                .w_full()
                                .min_w_0()
                                .h(px(76.))
                                .gap(px(12.))
                                .border_b_1()
                                .border_color(rgb(p.divider))
                                .child(text)
                                .when_some(issue.duplicate.clone(), |v, choice| {
                                    v.child(
                                        button(
                                            ("resolve-issue", i),
                                            "解决重复",
                                            false,
                                            p,
                                            c.listener(move |s, _, w, c| {
                                                if !s.cleaning {
                                                    s.issue_cleanup = Some(choice.clone());
                                                    w.focus(&s.manager_focus);
                                                    c.notify();
                                                }
                                            }),
                                        )
                                        .flex_shrink_0(),
                                    )
                                })
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h_0();
        view = view.child(
            scroll_region(
                &self.issues_scroll,
                rows.track_scroll(self.issues_scroll.clone()),
            )
            .id("manager-issues-viewport"),
        );
        view.into_any_element()
    }
}
