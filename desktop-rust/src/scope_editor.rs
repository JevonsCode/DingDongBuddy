use crate::{
    design::*,
    locale::{message, ui},
    resource_manager::widgets::action,
    store::{Store, resources::LocalScope},
};
use gpui::{prelude::*, *};
use std::rc::Rc;

pub(crate) enum ScopeAction {
    Saved,
    Cancel,
}

fn expanded_scope(previous: &LocalScope, draft: &LocalScope) -> Option<&'static str> {
    match (
        !previous.agents.is_empty() && draft.agents.is_empty(),
        !previous.projects.is_empty() && draft.projects.is_empty(),
    ) {
        (true, true) => Some("保存后，这项资源将适用于全部 Agent 和全部项目。"),
        (true, false) => Some("保存后，这项资源将适用于全部 Agent。"),
        (false, true) => Some("保存后，这项资源将适用于全部项目。"),
        (false, false) => None,
    }
}

pub(crate) struct ScopeEditor {
    pub(crate) scroll: ScrollHandle,
    review_focus: FocusHandle,
    reviewing: bool,
    store: Rc<Store>,
    id: String,
    title: String,
    appearance: Appearance,
    base: LocalScope,
    draft: LocalScope,
    options: Vec<(String, String)>,
    notice: String,
}
impl EventEmitter<ScopeAction> for ScopeEditor {}
impl ScopeEditor {
    pub(crate) fn changed(&self) -> bool {
        self.draft != self.base
    }

    pub(crate) fn save(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.reviewing {
            return;
        }
        if expanded_scope(&self.base, &self.draft).is_some() {
            self.reviewing = true;
            w.focus(&self.review_focus);
            c.notify();
        } else {
            self.commit(w, c);
        }
    }

    fn commit(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.reviewing = false;
        match self
            .store
            .save_local_scope(&self.id, &self.base, &self.draft)
        {
            Ok(()) => {
                c.emit(ScopeAction::Saved);
                w.remove_window();
            }
            Err(e) => {
                w.focus(&self.review_focus);
                let note = e.to_string();
                self.notice = crate::locale::search_term(&note)
                    .unwrap_or(&note)
                    .to_owned();
                c.notify();
            }
        }
    }
    pub(crate) fn new(
        store: Rc<Store>,
        id: String,
        title: String,
        appearance: Appearance,
        base: LocalScope,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = base.agents.iter().map(|a| (a.clone(), a.clone())).collect();
        let profile = store.dir.clone();
        cx.spawn(async move |this, c| {
            let clients = c
                .background_executor()
                .spawn(async move { crate::agent_adapters::discover(&profile) })
                .await;
            let _ = this.update(c, |s, c| {
                let clients = match clients {
                    Ok(rows) => rows,
                    Err(error) => {
                        s.notice = error.to_string();
                        c.notify();
                        return;
                    }
                };
                for client in clients.into_iter().filter(|v| v.supported) {
                    s.options.retain(|(id, _)| id != &client.id);
                    s.options.push((client.id, client.name));
                }
                s.options.sort_by(|a, b| a.1.cmp(&b.1));
                c.notify();
            });
        })
        .detach();
        Self {
            store,
            scroll: Default::default(),
            review_focus: cx.focus_handle(),
            reviewing: false,
            id,
            title,
            appearance,
            draft: base.clone(),
            base,
            options,
            notice: String::new(),
        }
    }
    fn pick(&mut self, cx: &mut Context<Self>) {
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(ui("选择适用项目").into()),
        });
        cx.spawn(async move |this, c| {
            let result = async { dialog.await? }.await;
            let _ = this.update(c, |s, c| {
                match result {
                    Ok(Some(paths)) => {
                        for path in paths {
                            if let Some(name) = path.to_str()
                                && !s.draft.projects.iter().any(|v| v == name)
                            {
                                s.draft.projects.push(name.to_owned());
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }
}
impl ScopeEditor {
    fn agent_option(
        &self,
        agent: String,
        name: String,
        p: Palette,
        c: &mut Context<Self>,
    ) -> Stateful<Div> {
        let all = agent.is_empty();
        let selected = if all {
            self.draft.agents.is_empty()
        } else {
            self.draft.agents.contains(&agent)
        };
        focusable_control(
            row().id(SharedString::from(format!("scope-agent-{agent}"))),
            p,
        )
        .flex_1()
        .min_w_0()
        .h(px(36.))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .when(selected, |v| v.bg(rgb(p.selection)))
        .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.bg))))
        .child(check_mark(selected, p))
        .child(
            label(name.clone(), 13., if selected { p.accent } else { p.ink })
                .flex_1()
                .min_w_0()
                .line_clamp(1)
                .text_ellipsis(),
        )
        .tooltip(move |w, c| gpui_component::tooltip::Tooltip::new(name.clone()).build(w, c))
        .on_click(c.listener(move |s, _, _, c| {
            if all {
                s.draft.agents.clear();
            } else if selected {
                s.draft.agents.retain(|id| id != &agent);
            } else {
                s.draft.agents.push(agent.clone());
            }
            c.notify();
        }))
    }
}

impl Render for ScopeEditor {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        if self.reviewing
            && let Some(warning) = expanded_scope(&self.base, &self.draft)
        {
            return column()
                .size_full()
                .bg(rgb(p.surface))
                .px(px(24.))
                .gap(px(14.))
                .justify_center()
                .track_focus(&self.review_focus)
                .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                    if e.keystroke.key == "escape" {
                        s.reviewing = false;
                        w.focus(&s.review_focus);
                        c.stop_propagation();
                        c.notify();
                    }
                }))
                .child(
                    row()
                        .gap(px(10.))
                        .child(icon("connections", p.accent, 21.))
                        .child(
                            label("扩大适用范围？", 18., p.ink).font_weight(FontWeight::SEMIBOLD),
                        ),
                )
                .child(
                    label(self.title.clone(), 14., p.ink)
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(2)
                        .text_ellipsis(),
                )
                .child(label(warning, 14., p.ink).line_height(px(21.)))
                .child(
                    label("仅更改本地范围。启用状态和源文件保持不变。", 13., p.sub)
                        .line_height(px(20.)),
                )
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(8.))
                        .mt(px(6.))
                        .child(button(
                            "scope-return",
                            "继续编辑",
                            false,
                            p,
                            c.listener(|s, _, w, c| {
                                s.reviewing = false;
                                w.focus(&s.review_focus);
                                c.notify();
                            }),
                        ))
                        .child(button(
                            "scope-confirm",
                            "确认扩大范围",
                            true,
                            p,
                            c.listener(|s, _, w, c| {
                                if s.reviewing {
                                    s.commit(w, c);
                                }
                            }),
                        )),
                );
        }
        let compact = w.viewport_size().height < px(500.);
        let mut projects = column().w_full().gap(px(4.)).flex_shrink_0();
        if self.draft.projects.is_empty() {
            projects = projects.child(
                row()
                    .gap(px(9.))
                    .min_h(px(32.))
                    .child(icon("folder-open", p.sub, 17.))
                    .child(label("全部项目", 13., p.sub)),
            );
        }
        for (index, path) in self.draft.projects.iter().enumerate() {
            let target = path.clone();
            let full = path.clone();
            let short = path.trim_end_matches(['/', '\\']);
            let (parent, leaf) = short
                .rsplit_once(['/', '\\'])
                .filter(|(parent, leaf)| !parent.is_empty() && !leaf.is_empty())
                .unwrap_or(("", path.as_str()));
            projects = projects.child(
                row()
                    .w_full()
                    .gap(px(9.))
                    .child(icon("folder-open", p.accent, 17.))
                    .child(
                        row()
                            .id(("scope-project", index))
                            .flex_1()
                            .min_w_0()
                            .gap(px(10.))
                            .child(
                                label(leaf.to_owned(), 13., p.ink)
                                    .flex_shrink_0()
                                    .max_w(relative(0.65))
                                    .font_weight(FontWeight::MEDIUM)
                                    .line_clamp(1)
                                    .text_ellipsis(),
                            )
                            .when(!parent.is_empty(), |v| {
                                v.child(
                                    label(parent.to_owned(), 12., p.sub)
                                        .flex_1()
                                        .min_w_0()
                                        .line_clamp(1)
                                        .text_ellipsis(),
                                )
                            })
                            .tooltip(move |w, c| {
                                gpui_component::tooltip::Tooltip::new(full.clone()).build(w, c)
                            }),
                    )
                    .child(tile(
                        ("scope-remove", index),
                        "close",
                        "移除",
                        p.sub,
                        p.surface,
                        p,
                        c.listener(move |s, _, w, c| {
                            // The removed row owned the focus. Keep the save and
                            // escape shortcuts routed through the live editor.
                            w.focus(&s.review_focus);
                            s.draft.projects.retain(|v| v != &target);
                            c.notify();
                        }),
                    )),
            );
        }
        let choices = std::iter::once((String::new(), ui("全部 Agent").to_owned()))
            .chain(self.options.iter().cloned())
            .collect::<Vec<_>>();
        let wide = w.viewport_size().width >= px(366.);
        let mut agents = column().gap(px(4.)).w_full().flex_shrink_0();
        for pair in choices.chunks(if wide { 2 } else { 1 }) {
            let mut line = row().w_full().gap(px(8.));
            for (agent, name) in pair {
                line = line.child(self.agent_option(agent.clone(), name.clone(), p, c));
            }
            if wide && pair.len() == 1 {
                line = line.child(div().flex_1());
            }
            agents = agents.child(line);
        }
        let summary = if self.draft.agents.is_empty() {
            ui("全部 Agent").to_owned()
        } else {
            message(
                "已选 {count} 项",
                &[("count", &self.draft.agents.len().to_string())],
            )
        };
        column()
            .size_full()
            .track_focus(&self.review_focus)
            .bg(rgb(p.surface))
            .p(px(if compact { 14. } else { 20. }))
            .gap(px(if compact { 10. } else { 16. }))
            .child(
                row()
                    .gap(px(10.))
                    .flex_shrink_0()
                    .min_w_0()
                    .child(icon("connections", p.accent, 22.))
                    .child(
                        label(self.title.clone(), 18., p.ink)
                            .flex_1()
                            .min_w_0()
                            .line_clamp(1)
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(
                scroll_region(
                    &self.scroll,
                    column()
                        .id("scope-content")
                        .track_scroll(&self.scroll)
                        .pr(px(16.))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap(px(10.))
                        .child(
                            row()
                                .justify_between()
                                .flex_shrink_0()
                                .child(label("项目", 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                                .child(action(
                                    "scope-project-add",
                                    "plus",
                                    "选择目录…",
                                    false,
                                    p,
                                    c.listener(|s, _, _, c| s.pick(c)),
                                )),
                        )
                        .child(projects)
                        .child(
                            row()
                                .gap(px(9.))
                                .mt(px(5.))
                                .pt(px(16.))
                                .border_t_1()
                                .border_color(rgb(p.divider))
                                .flex_shrink_0()
                                .child(label("Agent", 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                                .child(label(summary, 12., p.sub)),
                        )
                        .child(agents),
                )
                .id("scope-content-viewport"),
            )
            .when(!self.notice.is_empty(), |v| {
                v.child(label(self.notice.clone(), 13., p.danger))
            })
            .child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(rgb(p.divider))
                    .justify_end()
                    .child(button(
                        "scope-cancel",
                        "取消",
                        false,
                        p,
                        c.listener(|_, _, _, c| c.emit(ScopeAction::Cancel)),
                    ))
                    .child(
                        button(
                            "scope-save",
                            "保存范围",
                            true,
                            p,
                            c.listener(|s, _, w, c| s.save(w, c)),
                        )
                        .tooltip(|w, c| {
                            gpui_component::tooltip::Tooltip::new("Ctrl + S").build(w, c)
                        }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalScope, expanded_scope};

    #[test]
    fn only_clearing_an_existing_restriction_prompts_for_expansion() {
        let current = LocalScope {
            agents: vec!["codex".into(), "claude-code".into()],
            projects: vec!["project".into()],
        };
        let mut draft = current.clone();
        draft.agents.pop();
        assert!(expanded_scope(&current, &draft).is_none());
        draft.agents.clear();
        let agents = expanded_scope(&current, &draft).unwrap();
        draft.projects.clear();
        let all = expanded_scope(&current, &draft).unwrap();
        assert_ne!(all, agents);
        assert!(expanded_scope(&draft, &current).is_none());
        draft.agents = current.agents.clone();
        let projects = expanded_scope(&current, &draft).unwrap();
        assert_ne!(projects, agents);
        assert_ne!(projects, all);
        assert!(expanded_scope(&current, &current).is_none());
    }
}
