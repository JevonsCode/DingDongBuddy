use super::*;
use crate::{
    locale::{message, ui},
    resource_manager::widgets,
};

#[derive(PartialEq, Eq, Copy, Clone, Default)]
pub(super) enum PackageTab {
    #[default]
    Files,
    Targets,
    History,
}

fn subhead(text: &'static str, p: Palette) -> Div {
    label(text, 15., p.ink).font_weight(FontWeight::SEMIBOLD)
}

impl Render for SkillDetail {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let mut page = column()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap(px(14.))
            .bg(rgb(p.surface));
        if self.busy {
            return page
                .items_center()
                .justify_center()
                .child(icon("folder-sync", p.accent, 28.))
                .child(label("正在处理…", 14., p.sub));
        }
        if self.text.is_some() {
            page = page.child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .justify_between()
                    .child(subhead("版本历史", p))
                    .child(widgets::action(
                        "pick-source",
                        "folder-open",
                        "选择 Skill 文件夹",
                        false,
                        p,
                        c.listener(|s, _, _, c| s.pick(Pick::Source, c)),
                    )),
            );
            if let Some(history) = &self.history {
                page = page.child(history.clone());
            }
        } else if let Some(doc) = &self.record {
            let mut tabs = segment_strip(p);
            for (key, caption, tab) in [
                ("package-files", "当前文件", PackageTab::Files),
                ("package-targets", "交付目标", PackageTab::Targets),
                ("package-history", "版本历史", PackageTab::History),
            ] {
                tabs = tabs.child(segment(
                    key,
                    caption,
                    self.tab == tab,
                    p,
                    c.listener(move |s, _, _, c| {
                        if s.tab != tab {
                            s.history = None;
                            s.tab = tab;
                            if tab == PackageTab::History {
                                s.open_history(c);
                            }
                            c.notify();
                        }
                    }),
                ));
            }
            let mut toolbar = row()
                .gap(px(10.))
                .flex_wrap()
                .flex_shrink_0()
                .child(tabs)
                .child(div().min_w_0().flex_1());
            if self.tab == PackageTab::Files {
                toolbar = toolbar.child(widgets::action(
                    "pick-source",
                    "folder-open",
                    "选择 Skill 文件夹",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.pick(Pick::Source, c)),
                ));
                if doc.version > 0 {
                    let source = doc.source.clone();
                    toolbar = toolbar.child(widgets::action(
                        "skill-check",
                        "refresh",
                        "检查更新",
                        false,
                        p,
                        c.listener(move |s, _, _, c| s.read_source(source.clone(), c)),
                    ));
                }
            }
            page = page.child(toolbar);
            if let Some(history) = &self.history {
                page = page.child(history.clone());
            } else {
                let body = match self.tab {
                    PackageTab::Files => self.render_files(doc, p, c),
                    PackageTab::Targets => self.render_targets(p, c),
                    PackageTab::History => div().into_any_element(),
                };
                let scroll = &self.scroll[self.tab as usize];
                page = page.child(
                    scroll_region(
                        scroll,
                        column()
                            .id(("package-body", self.tab as usize))
                            .track_scroll(scroll)
                            .pr(px(14.))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(body),
                    )
                    .id("package-body-viewport"),
                );
            }
        } else {
            let title = if self.item.is_some() {
                "尚未关联本地技能包"
            } else {
                "导入 Skill"
            };
            page = page.child(
                widgets::empty_state("package", title, p.accent, p.selection, p)
                    .child(
                        label(
                            "选择包含 SKILL.md 的目录，一并导入脚本、参考和附件。",
                            13.,
                            p.sub,
                        )
                        .text_center(),
                    )
                    .child(widgets::action(
                        "pick-source",
                        "folder-open",
                        "选择 Skill 文件夹",
                        true,
                        p,
                        c.listener(|s, _, _, c| s.pick(Pick::Source, c)),
                    )),
            );
        }
        if self.native_pending && self.record.is_some() {
            page = page.child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(10.))
                    .child(icon("folder-sync", p.accent, 16.))
                    .child(
                        label("原生副本尚未同步，请检查安装目录。", 13., p.ink)
                            .min_w_0()
                            .flex_1(),
                    )
                    .child(button(
                        "retry-native",
                        "重试",
                        false,
                        p,
                        c.listener(|s, _, _, c| s.retry_native(c)),
                    )),
            );
        }
        if !self.notice.is_empty() {
            page = page.child(label(
                crate::locale::search_term(&self.notice)
                    .unwrap_or(&self.notice)
                    .to_owned(),
                13.,
                p.sub,
            ));
        }
        if let Some(doc) = &self.record
            && self.tab != PackageTab::History
        {
            let has_targets = !doc.bindings.is_empty();
            page = page.child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(10.))
                    .flex_wrap()
                    .border_t_1()
                    .border_color(rgb(p.divider))
                    .pt(px(12.))
                    .child(
                        label(doc.title.clone(), 13., p.sub)
                            .min_w_0()
                            .flex_1()
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .child(button(
                        "save",
                        "仅保存到资源库",
                        !has_targets,
                        p,
                        c.listener(|s, _, _, c| s.save_doc(WriteAction::Save, c)),
                    ))
                    .when(has_targets, |v| {
                        v.child(button(
                            "deliver",
                            "保存并交付",
                            true,
                            p,
                            c.listener(|s, _, _, c| s.save_doc(WriteAction::Deliver, c)),
                        ))
                    }),
            );
        }
        page
    }
}

impl SkillDetail {
    fn render_files(&self, doc: &SkillRecord, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let files = doc.history.current().files();
        let mut body = column().w_full().flex_shrink_0().gap(px(14.)).pt(px(6.));
        if let Some(review) = &self.review {
            body = body.child(self.change_list(doc, review, p, c));
        }
        body = body.child(
            row()
                .gap(px(10.))
                .min_w_0()
                .child(icon("folder-open", p.accent, 18.))
                .child(
                    label(doc.source.display().to_string(), 13., p.ink)
                        .min_w_0()
                        .flex_1(),
                )
                .child(
                    label(
                        message("{count} 个文件", &[("count", &files.len().to_string())]),
                        13.,
                        p.sub,
                    )
                    .flex_shrink_0(),
                ),
        );
        let mut list = column().w_full().flex_shrink_0();
        for (path, entry) in files
            .iter()
            .take(if self.show_files { usize::MAX } else { 8 })
        {
            list = list.child(
                row()
                    .min_h(px(36.))
                    .gap(px(9.))
                    .py(px(5.))
                    .px(px(6.))
                    .border_b_1()
                    .border_color(rgb(p.divider))
                    .child(icon(
                        if path == "SKILL.md" {
                            "file-text"
                        } else {
                            "file"
                        },
                        p.sub,
                        16.,
                    ))
                    .child(label(path.clone(), 13., p.ink).min_w_0().flex_1())
                    .child(label(format!("{} B", entry.bytes), 12., p.sub).flex_shrink_0()),
            );
        }
        body = body.child(list);
        if files.len() > 8 {
            body = body.child(row().child(widgets::action(
                "skill-show-files",
                if self.show_files {
                    "chevron-up"
                } else {
                    "chevron-down"
                },
                if self.show_files {
                    "收起文件"
                } else {
                    "全部文件"
                },
                false,
                p,
                c.listener(|s, _, _, c| {
                    s.show_files = !s.show_files;
                    c.notify();
                }),
            )));
        }
        let sample = doc.body.chars().take(4000).collect::<String>();
        body.child(
            row()
                .gap(px(9.))
                .child(subhead("当前 SKILL.md", p))
                .when(sample.len() < doc.body.len(), |v| {
                    v.child(label("显示前 4,000 个字符", 12., p.sub))
                }),
        )
        .child(
            label(sample, 14., p.ink)
                .line_height(px(23.))
                .p(px(14.))
                .rounded(px(10.))
                .bg(rgb(p.bg)),
        )
        .into_any_element()
    }

    fn change_list(
        &self,
        doc: &SkillRecord,
        review: &Review,
        p: Palette,
        c: &mut Context<Self>,
    ) -> Div {
        let changes = review.changes();
        if changes.is_empty() {
            return row()
                .gap(px(8.))
                .child(icon("circle-check", p.success, 16.))
                .child(label("来源与当前版本一致", 13., p.success));
        }
        let mut body = column().w_full().gap(px(8.)).flex_shrink_0().child(
            row()
                .gap(px(10.))
                .flex_wrap()
                .child(
                    label(
                        message("{count} 处变更", &[("count", &changes.len().to_string())]),
                        15.,
                        p.ink,
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label(
                    format!(
                        "{} → {}",
                        review.base_digest().chars().take(10).collect::<String>(),
                        review.digest().chars().take(16).collect::<String>()
                    ),
                    12.,
                    p.sub,
                ))
                .child(div().flex_1())
                .child(button(
                    "skill-discard-update",
                    "取消",
                    false,
                    p,
                    c.listener(|s, _, _, c| {
                        s.review = None;
                        s.review_source = None;
                        s.notice.clear();
                        c.notify();
                    }),
                ))
                .child(button(
                    "skill-apply",
                    "应用已审阅版本",
                    true,
                    p,
                    c.listener(|s, _, _, c| s.apply(c)),
                )),
        );
        body = body.child(label("同步已启用的原生副本，保留手动修改。", 12., p.sub));
        if !doc.bindings.is_empty() {
            let names = doc
                .bindings
                .iter()
                .map(|b| b.agent.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            body = body.child(label(
                message("影响 Agent · {names}", &[("names", &names)]),
                13.,
                p.sub,
            ));
        }
        use crate::skill_packages::{Category, ChangeKind};
        for change in changes {
            let (op, tint) = match change.change {
                ChangeKind::Added => ("新增", p.success),
                ChangeKind::Modified => ("修改", p.accent),
                ChangeKind::Removed => ("删除", p.danger),
            };
            let category = match change.category {
                Category::Body => "正文",
                Category::Script => "脚本",
                Category::Reference => "参考",
                Category::Asset => "附件",
                Category::Other => "文件",
            };
            let before = doc
                .history
                .current()
                .files()
                .get(&change.path)
                .map(|f| f.bytes);
            let after = review
                .staged_snapshot()
                .files()
                .get(&change.path)
                .map(|f| f.bytes);
            body = body.child(
                row()
                    .gap(px(10.))
                    .min_h(px(29.))
                    .child(label(op, 13., tint).font_weight(FontWeight::SEMIBOLD))
                    .child(label(category, 12., p.sub))
                    .child(label(change.path.clone(), 13., p.ink).min_w_0().flex_1())
                    .when(before.is_some() || after.is_some(), |v| {
                        v.child(label(
                            format!(
                                "{} → {} B",
                                before.unwrap_or_default(),
                                after.unwrap_or_default()
                            ),
                            12.,
                            p.sub,
                        ))
                    }),
            );
        }
        body.pb(px(14.)).border_b_1().border_color(rgb(p.divider))
    }

    fn render_targets(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let mut agents = segment_strip(p);
        for agent in ["Codex", "Claude Code", "OpenCode", "Cursor"] {
            agents = agents.child(segment(
                SharedString::from(format!("skill-agent-{agent}")),
                agent,
                self.agent == agent,
                p,
                c.listener(move |s, _, _, c| {
                    s.agent = agent;
                    c.notify();
                }),
            ));
        }
        let mut modes = segment_strip(p);
        for (mode, title) in [
            (DeliveryMode::OnDemand, "按需加载"),
            (DeliveryMode::NativeProject, "安装到项目"),
            (DeliveryMode::NativeGlobal, "Agent 全局"),
        ] {
            modes = modes.child(segment(
                SharedString::from(format!("skill-mode-{title}")),
                title,
                self.mode == mode,
                p,
                c.listener(move |s, _, _, c| {
                    s.mode = mode.clone();
                    s.folder = None;
                    c.notify();
                }),
            ));
        }
        let line = || {
            row()
                .w_full()
                .gap(px(12.))
                .min_h(px(50.))
                .py(px(7.))
                .border_b_1()
                .border_color(rgb(p.divider))
        };
        let mut body = column()
            .flex_shrink_0()
            .w_full()
            .child(
                line()
                    .child(label("Agent", 13., p.ink).flex_1())
                    .child(agents),
            )
            .child(
                line()
                    .child(label("交付方式", 13., p.ink).flex_1())
                    .child(modes),
            );
        for (id, pick, visible, text, path, none) in [
            (
                "skill-pick-project",
                Pick::Project,
                self.mode != DeliveryMode::NativeGlobal,
                "选择项目目录",
                &self.project,
                "尚未选择项目",
            ),
            (
                "skill-pick-folder",
                Pick::Folder,
                self.mode != DeliveryMode::OnDemand,
                "选择 Skills 目录",
                &self.folder,
                "尚未选择 Skills 目录",
            ),
        ] {
            if visible {
                let location = path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| ui(none).to_owned());
                body = body.child(
                    line()
                        .child(label(location, 13., p.sub).min_w_0().flex_1())
                        .child(widgets::action(
                            id,
                            "folder-open",
                            text,
                            false,
                            p,
                            c.listener(move |s, _, _, c| s.pick(pick, c)),
                        )),
                );
            }
        }
        body.child(
            row().justify_end().mt(px(12.)).child(
                widgets::action(
                    "skill-add-target",
                    "plus",
                    "加入交付目标",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.bind(c)),
                )
                .bg(rgb(p.field)),
            ),
        )
        .child(self.binding_rows(p, c))
        .into_any_element()
    }

    fn binding_rows(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let mut list = column().gap(px(6.)).mt(px(10.));
        let Some(doc) = &self.record else {
            return list;
        };
        for binding in &doc.bindings {
            let id = binding.id();
            let remove_id = id.clone();
            let mode = match binding.mode {
                DeliveryMode::NativeProject => "项目",
                DeliveryMode::NativeGlobal => "全局",
                DeliveryMode::OnDemand => "按需",
            };
            let outcome = doc.ledger.rows().get(&id);
            let (status, tint) = match outcome.map(|o| &o.status) {
                Some(DeliveryStatus::AwaitingMatch) => ("等待任务匹配", p.accent),
                Some(DeliveryStatus::Installed) => ("已安装", p.success),
                Some(DeliveryStatus::Conflict) => ("内容冲突", p.danger),
                Some(DeliveryStatus::Failed) => ("交付失败", p.danger),
                None => ("尚未交付", p.sub),
            };
            let mut entry = column()
                .gap(px(5.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(p.divider))
                .child(
                    row()
                        .gap(px(10.))
                        .flex_wrap()
                        .child(
                            label(format!("{} · {}", binding.agent, ui(mode)), 14., p.ink)
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(label(status, 13., tint))
                        .child(div().flex_1())
                        .child(button(
                            SharedString::from(format!("skill-remove-{id}")),
                            "移除目标",
                            false,
                            p.destructive(),
                            c.listener(move |s, _, _, c| s.unbind(&remove_id, c)),
                        )),
                );
            for path in [&binding.project, &binding.folder].into_iter().flatten() {
                entry = entry.child(label(path.display().to_string(), 13., p.sub));
            }
            if let Some(o) = outcome {
                if let Some(location) = &o.location {
                    entry = entry.child(label(location.display().to_string(), 13., p.sub));
                }
                if !o.detail.is_empty() {
                    entry = entry.child(label(o.detail.clone(), 13., p.sub));
                }
                if let Some(digest) = &o.installed_digest {
                    entry = entry.child(label(
                        digest.chars().take(12).collect::<String>(),
                        12.,
                        p.sub,
                    ));
                }
                if o.requested_digest == doc.history.current_digest()
                    && matches!(o.status, DeliveryStatus::Failed | DeliveryStatus::Conflict)
                {
                    entry = entry.child(row().child(button(
                        SharedString::from(format!("skill-retry-{id}")),
                        "重试此目标",
                        false,
                        p,
                        c.listener(move |s, _, _, c| s.save_doc(WriteAction::Retry(id.clone()), c)),
                    )));
                }
            }
            list = list.child(entry);
        }
        list
    }
}
