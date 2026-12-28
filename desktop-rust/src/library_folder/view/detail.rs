use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Import,
    ReplaceLocal,
    Create,
    ExportTool,
    ReplaceFile,
}

impl Change {
    fn for_entry(item: &Row) -> Option<Self> {
        match item.state {
            State::New | State::Removed => Some(Self::Import),
            State::Conflict | State::Changed => Some(Self::ReplaceLocal),
            State::Library if item.kind == Kind::Tool => Some(Self::ExportTool),
            State::Library => Some(Self::Create),
            State::LocalEdit => Some(Self::ReplaceFile),
            _ => None,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Import | Self::ReplaceLocal => "采用文件版本",
            Self::Create | Self::ExportTool => "写入新文件",
            Self::ReplaceFile => "写回原文件",
        }
    }
    fn confirm_title(self) -> Option<&'static str> {
        match self {
            Self::Import | Self::Create => None,
            Self::ReplaceLocal => Some("替换本地"),
            Self::ReplaceFile => Some("覆盖原文件"),
            Self::ExportTool => Some("写入完整配置"),
        }
    }
    fn action(self, item: Row) -> Action {
        match self {
            Self::Import | Self::ReplaceLocal => Action::Pull(vec![item]),
            Self::Create | Self::ExportTool | Self::ReplaceFile => Action::Publish(item),
        }
    }
}

fn names(scope: &Value, key: &str) -> Option<Vec<String>> {
    match scope.get(key) {
        None if scope.is_null() || scope.is_object() => Some(vec![]),
        Some(Value::Array(list)) => list
            .iter()
            .map(|s| {
                s.as_str()
                    .filter(|v| !v.trim().is_empty())
                    .map(str::to_owned)
            })
            .collect(),
        _ => None,
    }
}

fn audience(target: &ReviewedTarget, kind: Kind) -> (String, String) {
    let scope = &target.scope;
    if scope
        .as_object()
        .is_some_and(|m| m.keys().any(|key| key != "projects" && key != "agents"))
    {
        let note = ui("无法读取适用范围").to_owned();
        return (note.clone(), note);
    }
    let (Some(agents), Some(projects)) = (names(scope, "agents"), names(scope, "projects")) else {
        let note = ui("无法读取适用范围").to_owned();
        return (note.clone(), note);
    };
    let mut parts = Vec::new();
    if kind == Kind::Prompt {
        let mode = match target.activation.as_str() {
            _ if target.template => Some("手动"),
            Some("manual") => Some("手动"),
            Some("always") => Some("始终"),
            None if target.pinned => Some("始终"),
            Some("taskMatch") | None => Some("Agent 判断"),
            _ => None,
        };
        if let Some(mode) = mode {
            parts.push(format!("{}  {}", ui("启用方式"), ui(mode)));
        }
    }
    if let Some(groups) = target
        .trigger_groups
        .as_array()
        .filter(|groups| !groups.is_empty())
    {
        parts.push(format!("{}  {}", ui("触发分组"), groups.len()));
    }
    let mut full = parts.clone();
    let summary = |values: &[String], fallback: &'static str, label: &'static str| {
        if values.is_empty() {
            return ui(fallback).to_owned();
        }
        let mut names = values
            .iter()
            .take(2)
            .map(|s| s.rsplit(['/', '\\']).find(|v| !v.is_empty()).unwrap_or(s))
            .collect::<Vec<_>>()
            .join(", ");
        if values.len() > 2 {
            names.push_str(&format!(" +{}", values.len() - 2));
        }
        format!("{}  {names}", ui(label))
    };
    let clients = summary(&agents, "全部 Agent", "Agent");
    let folders = summary(&projects, "全部项目", "项目");
    if agents.is_empty() {
        full.push(clients.clone());
    } else {
        full.extend(agents);
    }
    if projects.is_empty() {
        full.push(folders.clone());
    } else {
        full.extend(projects);
    }
    parts.extend([clients, folders]);
    (parts.join("  ·  "), full.join("\n"))
}

impl FolderView {
    fn request_change(&mut self, confirmed: bool, c: &mut Context<Self>) {
        if self.busy || self.confirming != confirmed {
            return;
        }
        let Some(detail) = &self.detail else { return };
        let Some(change) = Change::for_entry(&detail.row) else {
            return;
        };
        if !confirmed && change.confirm_title().is_some() {
            self.confirming = true;
            self.focus_list = true;
            c.notify();
        } else {
            self.run(change.action(detail.row.clone()), c);
        }
    }

    fn open_local(&mut self, scope: bool, c: &mut Context<Self>) {
        if self.busy || self.confirming {
            return;
        }
        if let Some(detail) = &self.detail
            && detail.row.local.is_some()
        {
            let id = detail.row.id.clone();
            self.awaiting_editor = true;
            c.emit(if scope {
                OpenLocal::Scope(id)
            } else {
                OpenLocal::Edit(id)
            });
        }
    }

    fn preview_actions(&self, item: &Row, p: Palette, c: &mut Context<Self>) -> Div {
        let mut actions = row().gap(px(8.)).flex_shrink_0();
        if self.busy {
            return actions.child(label("处理中", 12., p.sub));
        }
        if self.confirming {
            return actions;
        }
        if item.state == State::Conflict {
            let item = item.clone();
            actions = actions.child(button(
                "folder-both",
                "保留两份",
                false,
                p,
                c.listener(move |s, _, _, c| s.run(Action::KeepBoth(item.clone()), c)),
            ));
        }
        if let Some(change) = Change::for_entry(item) {
            actions = actions.child(button(
                "folder-change-reviewed",
                change.title(),
                true,
                p,
                c.listener(|s, _, _, c| s.request_change(false, c)),
            ));
        }
        actions
    }
    fn document(&self, detail: &Preview, p: Palette) -> Div {
        let item = &detail.row;
        let same = item.state == State::Same && detail.comparison.is_empty();
        let two_versions = item.disk.is_some() && item.local.is_some() && !same;
        let head = if same {
            row().child(version_title("文件夹与本地版本一致", "circle-check", p))
        } else if two_versions && detail.comparison.is_empty() {
            row().child(version_title("可见内容相同", "file-diff", p))
        } else {
            row()
                .when(item.disk.is_some(), |v| {
                    v.child(version_title("文件夹版本", "path", p))
                })
                .when(item.local.is_some(), |v| {
                    v.child(version_title("本地版本", "library", p))
                })
        };
        let mut contents = column()
            .id("folder-version-content")
            .w_full()
            .min_h_0()
            .flex_1()
            .track_scroll(&self.version_scroll)
            .overflow_y_scroll();
        if !detail.comparison.is_empty() {
            let incoming = item.state != State::LocalEdit;
            if detail.comparison.iter().all(|part| part.equal) {
                contents = contents.child(
                    label("预览中的换行格式不同。", 13., p.sub)
                        .px(px(16.))
                        .py(px(10.)),
                );
            }
            contents = contents.children(
                detail
                    .comparison
                    .iter()
                    .map(|chunk| comparison_block(chunk, incoming, p)),
            );
        } else {
            let text = if item.disk.is_some() {
                &detail.disk
            } else {
                &detail.local
            };
            let body = if text.is_empty() {
                ui("版本内容为空").to_owned()
            } else {
                text.clone()
            };
            contents = contents
                .when(two_versions, |v| {
                    let changes = if detail.masked_changes.is_empty() {
                        ui("仅凭据或未显示的内容发生变化。").to_owned()
                    } else {
                        let names = detail
                            .masked_changes
                            .iter()
                            .map(|k| ui(k))
                            .collect::<Vec<_>>()
                            .join(" · ");
                        message("已更改 {fields}，实际值已隐藏。", &[("fields", &names)])
                    };
                    v.child(label(changes, 13., p.sub).px(px(16.)).pt(px(14.)))
                })
                .child(
                    label(body, 14., p.ink)
                        .w_full()
                        .flex_shrink_0()
                        .line_height(px(23.))
                        .p(px(16.)),
                );
        }
        column()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(head.rounded(px(9.)).overflow_hidden().flex_shrink_0())
            .child(scroll_region(&self.version_scroll, contents).id("folder-version-viewport"))
            .when(detail.truncated, |v| {
                v.child(label("显示前 4,000 个字符", 12., p.sub).pt(px(8.)))
            })
    }

    fn source(&self, detail: &Preview, p: Palette, c: &mut Context<Self>) -> Div {
        let item = &detail.row;
        let target = self.plan.config.root.join(&detail.path);
        let original = target.to_string_lossy().into_owned();
        let name = if detail.sharing > 1 {
            message(
                "{path}  ·  共 {count} 个服务",
                &[
                    ("path", &detail.path),
                    ("count", &detail.sharing.to_string()),
                ],
            )
        } else if item.state == State::Library {
            message("将写入 {path}", &[("path", &detail.path)])
        } else {
            detail.path.clone()
        };
        let mut path = row()
            .id("folder-preview-path")
            .w_full()
            .min_w_0()
            .gap(px(6.));
        if item.disk.is_some() {
            path = focusable_control(path, p)
                .rounded(px(5.))
                .cursor_pointer()
                .hover(move |v| v.bg(rgb(p.bg)))
                .focus(move |v| v.bg(rgb(p.selection)))
                .on_click(c.listener(move |s, _, _, c| {
                    let folder = target.parent();
                    if let Some(folder) = folder
                        && crate::skill_packages::pin_selected_directory(folder).is_ok()
                    {
                        c.open_with_system(folder);
                    } else {
                        s.failed = true;
                        s.message = ui("目录不可用，请检查路径和访问权限").into();
                        c.notify();
                    }
                }))
                .child(icon("folder-open", p.sub, 15.));
        }
        let caption = if item.disk.is_some() {
            format!("{} · {original}", ui("打开目录"))
        } else {
            original
        };
        let title = item.title.clone();
        row()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(kind_tile(item.kind.key(), p, 42.))
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(4.))
                    .child(
                        label(title.clone(), 20., p.ink)
                            .id("folder-preview-title")
                            .line_clamp(1)
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .tooltip(move |w, c| Tooltip::new(title.clone()).build(w, c)),
                    )
                    .child(
                        path.child(
                            label(name, 13., p.sub)
                                .flex_1()
                                .min_w_0()
                                .line_clamp(1)
                                .text_ellipsis(),
                        )
                        .tooltip(move |w, c| Tooltip::new(caption.clone()).build(w, c)),
                    ),
            )
            .child(status_view(item, p))
    }

    fn local_summary(
        &self,
        item: &Row,
        target: &ReviewedTarget,
        p: Palette,
        c: &mut Context<Self>,
    ) -> Div {
        let (audience, full) = audience(target, item.kind);
        let name = if target.title == item.title {
            ui("本地版本").to_owned()
        } else {
            format!("{} · {}", ui("本地版本"), target.title)
        };
        row()
            .w_full()
            .gap(px(9.))
            .min_w_0()
            .flex_shrink_0()
            .child(
                column()
                    .id("folder-local-summary")
                    .min_w_0()
                    .flex_1()
                    .gap(px(4.))
                    .child(
                        row()
                            .w_full()
                            .gap(px(9.))
                            .child(
                                label(
                                    if item.enabled {
                                        "已启用"
                                    } else {
                                        "已停用"
                                    },
                                    12.,
                                    if item.enabled { p.success } else { p.sub },
                                )
                                .flex_shrink_0()
                                .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                label(name.clone(), 13., p.ink)
                                    .flex_1()
                                    .min_w_0()
                                    .line_clamp(1)
                                    .text_ellipsis()
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(label(audience, 12., p.sub).line_clamp(1).text_ellipsis())
                    .tooltip(move |w, c| Tooltip::new(format!("{name}\n{full}")).build(w, c)),
            )
            .when(!self.busy && !self.confirming, |v| {
                v.child(action(
                    "folder-open-scope",
                    "connections",
                    "适用范围",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.open_local(true, c)),
                ))
                .child(action(
                    "folder-open-editor",
                    "edit",
                    "编辑本地",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.open_local(false, c)),
                ))
            })
    }

    fn notice(&self, detail: &Preview, p: Palette, c: &mut Context<Self>) -> Option<Div> {
        let item = &detail.row;
        let mode = Change::for_entry(item);
        let confirm = mode
            .and_then(Change::confirm_title)
            .filter(|_| self.confirming);
        let export = matches!(mode, Some(Change::ExportTool | Change::ReplaceFile));
        let mut messages = vec![];
        if detail.sharing > 1 && export {
            messages.push(message(
                "只更新 {name}，其余服务和设置保持不变。",
                &[("name", &item.key.member)],
            ));
        } else if matches!(mode, Some(Change::ReplaceFile)) {
            messages.push(ui("写回会覆盖源文件。").to_owned());
        }
        if matches!(mode, Some(Change::ReplaceLocal)) {
            messages.push(ui("替换本地内容后，启用状态和适用范围保持不变。").to_owned());
        }
        if mode == Some(Change::Import) {
            messages.push(ui("新资源将以停用状态导入。").to_owned());
        }
        if item.kind == Kind::Tool {
            messages.push(
                ui(if export {
                    "将写入完整凭据，请只存入可信的私有目录。"
                } else {
                    "预览已隐藏凭据。"
                })
                .to_owned(),
            );
        }
        if messages.is_empty() {
            return None;
        }
        let warning = mode.and_then(Change::confirm_title).is_some();
        let tint = if warning { p.danger } else { p.sub };
        Some(
            row()
                .w_full()
                .gap(px(8.))
                .flex_shrink_0()
                .when(warning, |v| v.child(icon("circle-alert", tint, 16.)))
                .child(
                    label(messages.join(" "), 13., tint)
                        .flex_1()
                        .min_w_0()
                        .line_height(px(20.)),
                )
                .when_some(confirm, |v, title| {
                    v.child(
                        button(
                            "folder-cancel-change",
                            "取消",
                            false,
                            p,
                            c.listener(|s, _, _, c| {
                                s.handle_escape(c);
                            }),
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        button(
                            "folder-confirm-change",
                            title,
                            true,
                            p.destructive(),
                            c.listener(|s, _, _, c| s.request_change(true, c)),
                        )
                        .flex_shrink_0(),
                    )
                }),
        )
    }

    pub(super) fn review_detail(&self, detail: &Preview, p: Palette, c: &mut Context<Self>) -> Div {
        let item = &detail.row;
        let bar = row()
            .w_full()
            .gap(px(8.))
            .flex_shrink_0()
            .child(action(
                "folder-back",
                "arrow-left",
                "返回文件夹",
                false,
                p,
                c.listener(|s, _, _, c| {
                    s.confirming = false;
                    s.handle_escape(c);
                }),
            ))
            .when(!self.confirming, |v| {
                v.child(tile(
                    "folder-preview-refresh",
                    "refresh",
                    "刷新",
                    p.sub,
                    p.surface,
                    p,
                    c.listener(|s, _, _, c| s.refresh(c)),
                ))
            })
            .child(div().flex_1())
            .child(self.preview_actions(item, p, c));
        column()
            .flex_1()
            .min_h_0()
            .gap(px(16.))
            .child(bar)
            .child(self.source(detail, p, c))
            .when_some(item.reviewed.as_deref(), |v, target| {
                v.child(self.local_summary(item, target, p, c))
            })
            .when(self.failed, |v| v.child(widgets::error(&self.message, p)))
            .when_some(self.notice(detail, p, c), |v, notice| v.child(notice))
            .child(self.document(detail, p))
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, Kind, ReviewedTarget, Row, State, audience};
    use serde_json::json;

    #[test]
    fn overwrites_and_tool_exports_require_explicit_confirmation() {
        for state in [
            State::Conflict,
            State::Changed,
            State::LocalEdit,
            State::Library,
        ] {
            for kind in Kind::ALL {
                let item = Row {
                    state,
                    kind,
                    ..Default::default()
                };
                let action = Change::for_entry(&item).unwrap();
                assert_eq!(
                    action.confirm_title().is_some(),
                    state != State::Library || kind == Kind::Tool
                );
            }
        }
        for state in [State::Same, State::Missing, State::Invalid] {
            assert_eq!(
                Change::for_entry(&Row {
                    state,
                    ..Default::default()
                }),
                None
            );
        }
    }

    #[test]
    fn scope_summary_keeps_the_full_list_and_both_platform_path_styles() {
        let doc =
            json!({"scope": {"agents":["Codex","Claude"],"projects":[r"T:\qa\rules","/qa/apps"]}});
        let (short, full) = audience(&ReviewedTarget::from_document(&doc), Kind::Tool);
        assert!(short.contains("Codex, Claude") && short.contains("rules, apps"));
        assert!(full.contains("Claude") && full.contains("/qa/apps"));
        for scope in [json!({"projects":42}), json!({"legacy":"path"})] {
            let target = ReviewedTarget::from_document(&json!({"scope":scope}));
            let (unsupported, _) = audience(&target, Kind::Prompt);
            assert_eq!(unsupported, super::ui("无法读取适用范围"));
        }
    }

    #[test]
    fn trigger_groups_and_template_mode_qualify_the_folder_scope() {
        let mut target = ReviewedTarget::from_document(&json!({
            "activation":"always",
            "triggerGroupIds":["qa-a","qa-b"],
        }));
        let (short, full) = audience(&target, Kind::Prompt);
        assert!(short.contains(super::ui("始终")));
        assert!(short.contains(super::ui("触发分组")) && short.contains('2'));
        assert!(full.contains(super::ui("触发分组")) && !full.contains("qa-a"));
        target.template = true;
        let (short, _) = audience(&target, Kind::Prompt);
        assert!(short.contains(super::ui("手动")) && !short.contains(super::ui("始终")));
    }
}
