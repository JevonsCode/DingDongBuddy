use super::*;
impl AdapterView {
    fn status(&self, p: Palette) -> Div {
        let mut out = form_card(p);
        let Some(entry) = &self.selected else {
            return out;
        };
        if let Some(error) = &entry.error {
            return out.p(px(16.)).child(label(error.clone(), 13., p.danger));
        }
        let Some(adapter) = &entry.adapter else {
            return out;
        };
        let detail = |icon_name, heading: &'static str, lines: Vec<String>, tint, separator| {
            row()
                .px(px(16.))
                .py(px(12.))
                .gap(px(12.))
                .items_start()
                .when(separator, |v| v.border_t_1().border_color(rgb(p.divider)))
                .child(div().pt(px(2.)).child(icon(icon_name, tint, 16.)))
                .child(
                    column()
                        .min_w_0()
                        .flex_1()
                        .gap(px(4.))
                        .child(label(heading, 13., tint).font_weight(FontWeight::SEMIBOLD))
                        .children(lines.into_iter().map(|line| label(line, 12., p.sub))),
                )
        };
        out = out.child(detail(
            "folder-open",
            if entry.installed {
                "已检测到目录"
            } else {
                "未检测到目录"
            },
            vec![adapter.detect.directory.clone()],
            if entry.installed { p.success } else { p.ink },
            false,
        ));
        if let Some(skills) = &adapter.skills {
            out = out.child(detail(
                "blocks",
                "Skill 目录",
                vec![skills.global.clone(), skills.project.clone()],
                p.ink,
                true,
            ));
        }
        if let Some(mcp) = &adapter.mcp {
            out = out.child(detail(
                "plug",
                "MCP 配置",
                vec![format!("{} · {}", mcp.format, mcp.file)],
                p.ink,
                true,
            ));
        }
        if let Some(prompt) = &adapter.prompt {
            let mut lines = vec![prompt.file.clone()];
            if prompt.include_bridge_routing_instructions {
                lines.push(crate::locale::ui("包含桥接路由说明").to_owned());
            }
            out = out.child(detail("file-text", "Prompt 配置", lines, p.ink, true));
        }
        out
    }
    fn history_view(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let revisions = self.revisions();
        let mut out = form_card(p)
            .p(px(16.))
            .gap(px(10.))
            .child(label("修订历史", 14., p.ink).font_weight(FontWeight::SEMIBOLD));
        let reference = self
            .selected
            .as_ref()
            .map(|v| normalized(&v.document))
            .unwrap_or_default();
        for (i, rev) in revisions.iter().enumerate().rev() {
            let time = rev
                .recorded_at
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            let current = i + 1 == revisions.len() && normalized(&rev.document) == reference;
            let mut line = row()
                .gap(px(7.))
                .flex_wrap()
                .justify_between()
                .child(label(time, 12., p.sub));
            if current {
                line = line.child(label("当前版本", 12., p.success));
            } else {
                line = line
                    .child(button(
                        ("adapter-diff", i),
                        "查看差异",
                        self.comparison == Some(i),
                        p,
                        c.listener(move |s, _, _, c| {
                            s.comparison = (s.comparison != Some(i)).then_some(i);
                            c.notify();
                        }),
                    ))
                    .child(button(
                        ("adapter-restore", i),
                        "恢复此版本",
                        false,
                        p,
                        c.listener(move |s, _, w, c| s.request(Action::Restore(i), w, c)),
                    ));
            }
            out = out.child(line);
            if self.comparison == Some(i) {
                let draft = if self.editing {
                    self.editor.read(c).value().to_string()
                } else {
                    reference.clone()
                };
                let mut changes = column().p(px(8.)).bg(rgb(p.field)).rounded(px(7.));
                for line in diff::lines(&rev.document, &draft) {
                    let color = match line.mark {
                        '−' => p.danger,
                        '+' => p.success,
                        _ => p.sub,
                    };
                    let left = line.before.map(|v| v.to_string()).unwrap_or_default();
                    let right = line.after.map(|v| v.to_string()).unwrap_or_default();
                    changes = changes.child(
                        label(
                            format!("{left:>3}  {right:>3}  {}  {}", line.mark, line.text),
                            11.,
                            color,
                        )
                        .font_family("Consolas"),
                    );
                }
                out = out.child(changes);
            }
        }
        out
    }
}
impl Render for AdapterView {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let rail = if w.viewport_size().width < px(700.) {
            154.
        } else {
            198.
        };
        let mut list = column()
            .id("adapter-list")
            .flex_1()
            .min_h_0()
            .pr(px(14.))
            .track_scroll(&self.list_scroll)
            .overflow_y_scroll();
        self.entry_focus.clear();
        for (i, entry) in self.snapshot.rows.iter().enumerate() {
            let target = key(entry);
            let active = self.selected.as_ref().is_some_and(|v| key(v) == target);
            let source = match (entry.builtin.is_some(), entry.file.is_some()) {
                (true, true) => "本地覆盖",
                (true, false) => "内置",
                _ => "自定义",
            };
            let focus = crate::panel::list_focus("adapter-focus", i, &self.list_scroll, w, c)
                .tab_stop(true);
            let button = focusable_control(column().id(("adapter-entry", i)), p)
                .track_focus(&focus)
                .w_full()
                .flex_none()
                .px(px(8.))
                .py(px(8.))
                .rounded(px(7.))
                .cursor_pointer()
                .when(active, |v| v.bg(rgb(p.selection)))
                .when(!active, |v| v.hover(move |d| d.bg(rgb(p.field))))
                .on_click(
                    c.listener(move |s, _, w, c| s.request(Action::Select(target.clone()), w, c)),
                )
                .child(
                    label(
                        entry.name.clone(),
                        13.,
                        if entry.error.is_some() {
                            p.danger
                        } else if active {
                            p.accent
                        } else {
                            p.ink
                        },
                    )
                    .truncate(),
                )
                .child(label(source, 11., p.sub));
            self.entry_focus.push(focus);
            // Account for the focus ring even at the clipping boundary.
            list = list.child(column().flex_none().p(px(3.)).child(button));
        }
        let mut details = column()
            .id("adapter-details")
            .track_scroll(&self.detail_scroll)
            .min_h_0()
            .flex_1()
            .min_w_0()
            .gap(px(10.))
            .pl(px(6.))
            .py(px(4.))
            .pr(px(10.))
            .overflow_y_scroll();
        let title = self
            .selected
            .as_ref()
            .map(|e| e.name.clone())
            .unwrap_or_else(|| crate::locale::ui("新建适配器").into());
        let mut header = row().justify_between().gap(px(6.)).child(
            label(title, 18., p.ink)
                .min_w_0()
                .flex_1()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD),
        );
        if self.selected.is_some() {
            header = header.child(button(
                "adapter-toggle",
                if self.editing {
                    "查看状态"
                } else {
                    "编辑 YAML"
                },
                false,
                p,
                c.listener(|s, _, w, c| {
                    if s.editing {
                        s.request(Action::Status, w, c);
                    } else {
                        s.editing = true;
                        s.editor.update(c, |v, c| v.focus(w, c));
                        c.notify();
                    }
                }),
            ));
        }
        details = details.child(header);
        if let Some(entry) = &self.selected {
            let path = entry
                .file
                .as_deref()
                .map(|file| format!("{DIRECTORY}/{file}"))
                .unwrap_or_else(|| format!("{}.yaml", entry.id));
            details =
                details.child(label(format!("{} · {path}", entry.id), 12., p.sub).mt(px(-7.)));
        }
        if self.external {
            details = details.child(
                row()
                    .gap(px(6.))
                    .child(label("磁盘版本已更改，编辑草稿已保留。", 12., p.attention).flex_1())
                    .child(button(
                        "adapter-reload-disk",
                        "加载磁盘版本",
                        false,
                        p,
                        c.listener(|s, _, w, c| s.request(Action::TakeDisk, w, c)),
                    )),
            );
        }
        if self.editing {
            let can_save = !self.busy && (self.creating || self.dirty(c));
            let mut actions = row().flex_row_reverse().gap(px(6.)).flex_wrap().child(
                button(
                    "save-adapter",
                    "保存",
                    can_save,
                    p,
                    c.listener(move |s, _, w, c| {
                        if !can_save {
                            return;
                        }
                        let text = s.editor.read(c).value().to_string();
                        s.write(Some(text), w, c);
                    }),
                )
                .when(!can_save, |v| v.opacity(0.55).cursor_default()),
            );
            if let Some(entry) = &self.selected
                && entry.file.is_some()
            {
                actions = actions.child(button(
                    "remove-adapter",
                    if entry.builtin.is_some() {
                        "恢复内置配置"
                    } else {
                        "删除自定义适配器"
                    },
                    false,
                    p.destructive(),
                    c.listener(|s, _, w, c| s.request(Action::Remove, w, c)),
                ));
            }
            details = details
                .child(
                    div()
                        .flex_none()
                        .h((w.viewport_size().height - px(300.)).clamp(px(160.), px(570.)))
                        .child(
                            Input::new(&self.editor)
                                .size_full()
                                .disabled(self.busy || self.confirm.is_some())
                                .font_family("Consolas"),
                        ),
                )
                .child(actions);
        } else {
            details = details.child(self.status(p));
        }
        if !self.editing
            && self
                .selected
                .as_ref()
                .is_some_and(|entry| entry.id == "codex")
        {
            let mut controls = row().gap(px(7.)).flex_wrap().child(button(
                "inspect-codex-hook",
                "检查 Hook 状态",
                false,
                p,
                c.listener(|s, _, _, c| s.inspect_hook(None, c)),
            ));
            if self.hook.repairable()
                && let Some(receipt) = self.hook.receipt.clone()
            {
                controls = controls.child(button(
                    "trust-codex-hook",
                    if cfg!(feature = "preview") {
                        "预览信任更改"
                    } else {
                        "信任并启用"
                    },
                    false,
                    p,
                    c.listener(move |s, _, w, c| s.request(Action::Trust(receipt.clone()), w, c)),
                ));
            }
            let mut card = form_card(p)
                .p(px(16.))
                .gap(px(5.))
                .child(label("Codex 完成 Hook", 14., p.ink))
                .child(label(
                    if self.checking_hook {
                        "正在检查…"
                    } else {
                        self.hook.caption()
                    },
                    12.,
                    p.sub,
                ));
            if let Some(receipt) = &self.hook.receipt {
                card = card.child(label(
                    format!("{} · {}", receipt.key, receipt.hash),
                    11.,
                    p.sub,
                ));
            }
            if !self.hook.detail.is_empty() {
                card = card.child(label(self.hook.detail.clone(), 12., p.sub));
            }
            details = details.child(card.child(controls));
        }
        if !self.revisions().is_empty() {
            details = details.child(self.history_view(p, c));
        }
        let invalid = self
            .snapshot
            .rows
            .iter()
            .filter(|entry| entry.error.is_some())
            .count();
        let summary = crate::locale::message(
            if invalid == 0 {
                "{configurationCount} 个配置 · 检测到 {detectedCount} 个目录"
            } else {
                "{configurationCount} 个配置 · 检测到 {detectedCount} 个目录 · {invalidCount} 个无效"
            },
            &[
                ("configurationCount", &self.snapshot.rows.len().to_string()),
                (
                    "detectedCount",
                    &self
                        .snapshot
                        .rows
                        .iter()
                        .filter(|entry| entry.installed)
                        .count()
                        .to_string(),
                ),
                ("invalidCount", &invalid.to_string()),
            ],
        );
        let mut out = column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(10.))
            .child(crate::panel::secondary_header(
                "Agent 适配器",
                row()
                    .gap(px(6.))
                    .child(tile(
                        "refresh-adapters",
                        "refresh",
                        "刷新",
                        p.sub,
                        p.bg,
                        p,
                        c.listener(|s, _, w, c| s.reload(None, false, w, c)),
                    ))
                    .child(button(
                        "new-adapter",
                        if self.creating {
                            "取消"
                        } else {
                            "新建适配器"
                        },
                        !self.editing,
                        p,
                        c.listener(|s, _, w, c| {
                            let action = if s.creating {
                                Action::Status
                            } else {
                                Action::New
                            };
                            s.request(action, w, c)
                        }),
                    )),
                p,
                c.listener(|s, _, w, c| s.close(w, c)),
            ))
            .child(label(summary, 12., p.sub).mt(px(-10.)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.))
                    .child(
                        scroll_region(&self.list_scroll, list)
                            .id("adapter-list-viewport")
                            .w(px(rail))
                            .flex_none(),
                    )
                    .child(
                        scroll_region(&self.detail_scroll, details)
                            .id("adapter-detail-viewport")
                            .min_w_0(),
                    ),
            );
        if !self.message.is_empty() {
            out = out.child(label(self.message.clone(), 12., p.sub));
        }
        if let Some(pending) = &self.confirm {
            let caption = match pending {
                Action::Remove => "确认移除当前自定义配置？",
                Action::Restore(_) => "确认恢复所选版本？",
                Action::Trust(_) => "确认复核当前 Hook 哈希？",
                _ => "放弃尚未保存的编辑？",
            };
            out = out.child(
                row()
                    .flex_none()
                    .p(px(12.))
                    .rounded(px(12.))
                    .bg(rgb(p.surface))
                    .gap(px(8.))
                    .child(label(caption, 13., p.ink).min_w_0().flex_1())
                    .child(button(
                        "cancel-adapter-action",
                        "取消",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            s.confirm = None;
                            c.notify();
                        }),
                    ))
                    .child(button(
                        "confirm-adapter-action",
                        if matches!(
                            pending,
                            Action::Close
                                | Action::Select(_)
                                | Action::New
                                | Action::Status
                                | Action::TakeDisk
                        ) {
                            "放弃更改"
                        } else {
                            "确认"
                        },
                        true,
                        if matches!(pending, Action::Trust(_)) {
                            p
                        } else {
                            p.destructive()
                        },
                        c.listener(|s, _, w, c| {
                            if let Some(action) = s.confirm.take() {
                                s.apply(action, w, c);
                            }
                        }),
                    )),
            );
        }
        out
    }
}
