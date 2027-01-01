use super::{EditorTab, mcp::McpForm, skill::SkillForm};
use crate::{
    design::*,
    panel::{Form, Page, Panel},
};
use gpui::{prelude::*, *};
use gpui_component::input::Input;

impl Panel {
    pub(in crate::panel) fn resource_paging(&self, e: &KeyDownEvent, c: &App) -> bool {
        if let Some(scope) = &self.scope_editor {
            return scroll_page(&scope.read(c).scroll, e);
        }
        let Some(form) = &self.form else {
            return false;
        };
        if let Some(picker) = &form.extra.picker {
            return picker.read(c).paging(e);
        }
        form.confirm_remove.is_none()
            && !form.skill.as_ref().is_some_and(|v| v.busy)
            && scroll_page(&form.extra.scroll[form.extra.tab as usize], e)
    }

    pub(in crate::panel) fn editor_can_save(&self) -> bool {
        matches!(self.page, Page::New | Page::Edit(_) | Page::SavePrompt(_))
            && self.form.as_ref().is_some_and(|form| {
                form.confirm_remove.is_none()
                    && form.extra.picker.is_none()
                    && !form.extra.fetching
                    && !form.skill.as_ref().is_some_and(|skill| skill.busy)
            })
    }

    // The type picker preserves each editor. Returning to the first type
    // should only look clean if the other editors still have no input.
    pub(in crate::panel) fn hidden_resource_draft(&self, form: &Form, cx: &App) -> bool {
        (form.kind != "mcp" && form.mcp.as_ref().is_some_and(|v| v.has_input(cx)))
            || (form.kind != "skill" && form.skill.as_ref().is_some_and(|v| v.has_input(cx)))
            || (form.kind != "prompt"
                && self
                    .prompt_options
                    .as_ref()
                    .is_some_and(|v| v.read(cx).has_input(cx)))
    }

    pub(crate) fn edit_kind(&mut self, kind: &'static str, w: &mut Window, c: &mut Context<Self>) {
        if !matches!(self.page, Page::New) || !matches!(kind, "prompt" | "skill" | "mcp") {
            return;
        }
        let Some(form) = &mut self.form else { return };
        if form.kind == kind {
            return;
        }
        if kind == "skill" && form.skill.is_none() {
            form.skill = Some(SkillForm::new(
                &form.title.read(c).value(),
                "",
                "",
                false,
                w,
                c,
            ));
        }
        if kind == "mcp" && form.mcp.is_none() {
            form.mcp = Some(McpForm::empty(super::mcp::Mode::Stdio, w, c));
        }
        form.kind = kind.into();
        form.extra.tab = EditorTab::Content;
        self.error.clear();
        form.title.update(c, |s, c| s.focus(w, c));
        c.notify();
    }

    fn editor_tabs(&self, form: &Form, p: Palette, c: &mut Context<Self>) -> Div {
        let mut line = row()
            .w_full()
            .flex_shrink_0()
            .gap(px(20.))
            .min_h(px(44.))
            .border_b_1()
            .border_color(rgb(p.divider));
        let prompt = form.kind == "prompt";
        for (tab, id, glyph, text) in [
            (
                EditorTab::Content,
                "editor-content",
                kind_icon(&form.kind),
                if form.kind == "mcp" {
                    "配置"
                } else {
                    "内容"
                },
            ),
            (
                EditorTab::Settings,
                "editor-settings",
                "settings-2",
                "使用设置",
            ),
            (EditorTab::History, "editor-history", "history", "版本历史"),
        ] {
            if tab == EditorTab::History && !(prompt && matches!(self.page, Page::Edit(_))) {
                continue;
            }
            let selected = form.extra.tab == tab;
            let color = if selected { p.accent } else { p.sub };
            line = line.child(
                focusable_control(row().id(id), p)
                    .h(px(42.))
                    .gap(px(7.))
                    .px(px(4.))
                    .cursor_pointer()
                    .when(selected, |v| v.border_b_2().border_color(rgb(p.accent)))
                    .hover(move |v| v.bg(rgb(p.bg)))
                    .child(icon(glyph, color, 16.))
                    .child(label(text, 13., color).font_weight(FontWeight::SEMIBOLD))
                    .on_click(c.listener(move |s, _, w, c| {
                        if selected {
                            return;
                        }
                        if let Some(f) = &mut s.form {
                            f.extra.tab = tab;
                        }
                        if let Some(options) = &s.prompt_options {
                            options
                                .update(c, |o, c| o.set_history(tab == EditorTab::History, w, c));
                        }
                        c.notify();
                    })),
            );
        }
        if matches!(self.page, Page::New) {
            let mut types = segment_strip(p);
            for (kind, title) in [("prompt", "Prompt"), ("skill", "Skill"), ("mcp", "MCP")] {
                types = types.child(segment(
                    kind,
                    title,
                    form.kind == kind,
                    p,
                    c.listener(move |s, _, w, c| s.edit_kind(kind, w, c)),
                ));
            }
            line = line.child(div().flex_1()).child(types);
        }
        line
    }

    fn editor_content(&self, form: &Form, p: Palette, c: &mut Context<Self>) -> Div {
        let mut content = column().flex_shrink_0().w_full().gap(px(18.));
        if form.kind != "skill" || !form.skill.as_ref().is_some_and(|s| s.installed) {
            content = content.child(
                column()
                    .gap(px(7.))
                    .child(label("标题", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(Input::new(&form.title).h(px(38.)).text_size(px(15.))),
            );
        }
        match form.kind.as_str() {
            "mcp" => content.children(form.mcp.iter().map(|f| f.render(p, c))),
            "skill" => content
                .children(
                    form.skill
                        .iter()
                        .map(|s| s.render(&form.title.read(c).value(), p, c)),
                )
                .children(self.delivery_view(form, p, c)),
            _ => content.children(self.prompt_options.iter().cloned()),
        }
    }

    pub(in crate::panel) fn inline_editor_error(&self) -> bool {
        self.embedded_editor
            && !self.error.is_empty()
            && self.editor_can_save()
            && !self.error.contains('\n')
            && self.error.chars().count() <= 80
    }

    fn editor_footer(&self, p: Palette, c: &mut Context<Self>) -> Div {
        row()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(p.divider))
            .pt(px(12.))
            .gap(px(8.))
            .justify_end()
            .when(matches!(self.page, Page::Edit(_)), |line| {
                line.child(button(
                    "delete-edited-resource",
                    "删除",
                    false,
                    p.destructive(),
                    c.listener(|s, _, w, c| s.review_removal(w, c)),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(self.inline_editor_error(), |v| {
                        v.child(crate::resource_manager::widgets::error(&self.error, p))
                    }),
            )
            .child(button(
                "reset-edited-resource",
                "重置",
                false,
                p,
                c.listener(|s, _, w, c| {
                    if matches!(s.page, Page::SavePrompt(_)) {
                        s.request_replace(s.page.clone(), w, c)
                    } else {
                        s.reset_resource(w, c)
                    }
                }),
            ))
            .child(button(
                "cancel",
                "取消",
                false,
                p,
                c.listener(|s, _, w, c| s.exit_editor(false, w, c)),
            ))
            .child(
                button(
                    "save",
                    "保存",
                    true,
                    p,
                    c.listener(|s, _, w, c| {
                        if s.editor_can_save() {
                            s.save(w, c);
                        }
                    }),
                )
                .min_w(px(80.))
                .tooltip(|w, c| gpui_component::tooltip::Tooltip::new("Ctrl + S").build(w, c)),
            )
    }

    pub(in crate::panel) fn resource_editor(
        &self,
        p: Palette,
        w: &Window,
        c: &mut Context<Self>,
    ) -> AnyElement {
        let Some(f) = self.form.as_ref() else {
            return label("无法加载资源编辑器", 13., p.danger).into_any_element();
        };
        if f.confirm_remove.is_some() {
            return self.delete_prompt(p, c);
        }
        if let Some(picker) = &f.extra.picker {
            return picker.clone().into_any_element();
        }
        if f.kind == "skill" && f.skill.as_ref().is_some_and(|v| v.busy) {
            return column()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(14.))
                .child(icon("folder-sync", p.accent, 30.))
                .child(label(
                    if f.extra.delivering {
                        "正在保存投递设置…"
                    } else {
                        "正在获取完整 Skill 文件夹…"
                    },
                    14.,
                    p.ink,
                ))
                .into_any_element();
        }
        let compact = !self.embedded_editor && w.viewport_size().height < px(530.);
        let scroll = &f.extra.scroll[f.extra.tab as usize];
        let mut fields = column()
            .id(("resource-editor-scroll", f.extra.tab as usize))
            .track_scroll(scroll)
            .pr(px(14.))
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(px(if compact { 10. } else { 18. }))
            .gap(px(16.));
        fields = match f.extra.tab {
            EditorTab::Content => fields.child(self.editor_content(f, p, c)),
            EditorTab::Settings => fields.child(f.extra.render(
                &f.kind,
                matches!(self.page, Page::Edit(_)),
                f.skill.as_ref().is_some_and(|v| v.online),
                p,
                c,
            )),
            EditorTab::History => fields.children(self.prompt_options.iter().cloned()),
        };
        column()
            .size_full()
            .min_h_0()
            .bg(rgb(p.surface))
            .when(!self.embedded_editor, |v| {
                v.p(px(if compact { 14. } else { 20. }))
            })
            .child(self.editor_tabs(f, p, c))
            .child(scroll_region(scroll, fields).id("editor-fields-viewport"))
            .child(self.editor_footer(p, c))
            .into_any_element()
    }
}
