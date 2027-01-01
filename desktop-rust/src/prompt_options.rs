use crate::{
    design::*,
    locale::{message, ui},
    resource_manager::{
        comparison::{DiffBlock, compare_text, comparison_block, version_title},
        widgets,
    },
    store::Store,
    templates::{Template, Variable},
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use std::{collections::BTreeMap, rc::Rc};

pub struct PromptOptions {
    versions: UniformListScrollHandle,
    review_focus: FocusHandle,
    body: Entity<InputState>,
    preview_body: Entity<InputState>,
    previewing: bool,
    confirm_restore: bool,
    store: Rc<Store>,
    id: Option<String>,
    appearance: Appearance,
    activation: String,
    manual: bool,
    revision: Option<u64>,
    rows: Vec<OptionRow>,
    history: Option<RevisionList>,
    chosen: Option<u64>,
    notice: String,
}

struct RevisionList {
    latest: u64,
    current: Template,
    selected_manual: bool,
    same_text: bool,
    comparison: Vec<DiffBlock>,
    variable_changes: Vec<crate::templates::VariableChange>,
}
struct OptionRow {
    name: String,
    required: bool,
    default: Entity<InputState>,
}

impl PromptOptions {
    pub fn new(
        store: Rc<Store>,
        id: Option<String>,
        body: Entity<InputState>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = PromptOptions {
            versions: Default::default(),
            review_focus: cx.focus_handle(),
            body: body.clone(),
            preview_body: cx.new(|c| InputState::new(w, c).multi_line(true)),
            previewing: false,
            confirm_restore: false,
            store,
            id,
            appearance,
            activation: "taskMatch".to_owned(),
            manual: false,
            revision: None,
            rows: Vec::new(),
            history: None,
            chosen: None,
            notice: String::new(),
        };

        if let Some(id) = this.id.as_deref() {
            match this.store.prompt_state(id) {
                Ok(Some(state)) => {
                    this.activation = state.activation;
                    this.manual = state.template.manual;
                    this.revision = Some(state.revision);
                    this.reset_rows(state.template.variables, w, cx);
                }
                Ok(None) => this.notice = "没有找到提示词".into(),
                Err(e) => this.notice = e.to_string(),
            }
        }
        cx.subscribe_in(&body, w, |s, _, event: &InputEvent, w, c| {
            if matches!(event, InputEvent::Change) {
                s.sync_rows(w, c);
                c.notify();
            }
        })
        .detach();

        this
    }

    fn default_input(value: String, w: &mut Window, c: &mut Context<Self>) -> Entity<InputState> {
        let input = c.new(|c| {
            InputState::new(w, c)
                .placeholder(ui("默认值（可选）"))
                .default_value(value)
        });
        c.subscribe(&input, |_, _, ev: &InputEvent, c| {
            if matches!(ev, InputEvent::Change) {
                c.notify();
            }
        })
        .detach();
        input
    }

    fn reset_rows(&mut self, vars: Vec<Variable>, w: &mut Window, cx: &mut Context<Self>) {
        self.rows = vars
            .into_iter()
            .map(|v| OptionRow {
                name: v.name,
                required: v.required,
                default: Self::default_input(v.default_value.unwrap_or_default(), w, cx),
            })
            .collect();
        self.sync_rows(w, cx);
    }

    fn sync_rows(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.manual {
            return;
        }

        let fields = Template {
            body: self.body.read(cx).value().to_string(),
            manual: true,
            variables: vec![],
        }
        .fields();

        let mut old: BTreeMap<String, OptionRow> = std::mem::take(&mut self.rows)
            .into_iter()
            .map(|r| (r.name.clone(), r))
            .collect();

        self.rows = fields
            .into_iter()
            .map(|f| {
                old.remove(&f.name).unwrap_or_else(|| OptionRow {
                    name: f.name,
                    required: true,
                    default: Self::default_input(String::new(), w, cx),
                })
            })
            .collect();
    }
    pub(crate) fn adopt_source_revision(&mut self, number: u64, c: &mut Context<Self>) {
        self.confirm_restore = false;
        self.revision = Some(number);
        self.history = None;
        self.chosen = None;
        c.notify();
    }
    pub(crate) fn has_input(&self, cx: &App) -> bool {
        self.manual || self.activation != "taskMatch" || self.body.read(cx).text().len() > 0
    }
    pub fn settings(&self, cx: &App) -> (Template, String, Option<u64>) {
        let body_text = self.body.read(cx).value().to_string();

        let variables: Vec<Variable> = self
            .rows
            .iter()
            .map(|row| {
                let default_text = row.default.read(cx).value().to_string();
                Variable {
                    name: row.name.clone(),
                    required: row.required,
                    default_value: if default_text.is_empty() {
                        None
                    } else {
                        Some(default_text)
                    },
                }
            })
            .collect();

        let template = Template {
            body: body_text,
            manual: self.manual,
            variables: if self.manual { variables } else { Vec::new() },
        };

        (
            template,
            if self.manual {
                "manual".to_owned()
            } else {
                self.activation.clone()
            },
            self.revision,
        )
    }
}

impl PromptOptions {
    pub(crate) fn set_history(&mut self, open: bool, w: &mut Window, c: &mut Context<Self>) {
        self.confirm_restore = false;
        if open != self.history.is_some() {
            self.show_history(c);
        }
        if open && self.history.is_some() {
            self.versions.scroll_to_item_strict(0, ScrollStrategy::Top);
            w.focus(&self.review_focus);
        }
    }

    fn version_key(&mut self, e: &KeyDownEvent, w: &mut Window, c: &mut Context<Self>) {
        if e.keystroke.modifiers.modified() || self.confirm_restore {
            return;
        }
        let (Some(versions), Some(chosen)) = (&self.history, self.chosen) else {
            return;
        };
        let latest = versions.latest;
        let next = match e.keystroke.key.as_str() {
            "up" => chosen.saturating_add(1),
            "down" => chosen.saturating_sub(1),
            "pageup" => chosen.saturating_add(3),
            "pagedown" => chosen.saturating_sub(3),
            "home" => latest,
            "end" => 1,
            _ => return,
        }
        .clamp(1, latest);
        if next != chosen {
            self.select_version(next, c);
        }
        w.focus(&self.review_focus);
        self.versions
            .scroll_to_item((latest - next) as usize, ScrollStrategy::Center);
        c.stop_propagation();
        c.notify();
    }

    pub(crate) fn dismiss(&mut self, history: bool, c: &mut Context<Self>) -> bool {
        if history && self.confirm_restore {
            self.confirm_restore = false;
        } else if !history && self.previewing {
            self.previewing = false;
        } else {
            return false;
        }
        c.notify();
        true
    }

    fn show_history(&mut self, cx: &mut Context<Self>) {
        if self.history.is_some() {
            self.history = None;
            self.chosen = None;
            cx.notify();
            return;
        }
        let Some(id) = self.id.clone() else { return };
        match self.store.prompt_state(&id) {
            Ok(Some(state)) => {
                let latest = state.revision.max(1);
                self.history = Some(RevisionList {
                    latest,
                    selected_manual: state.template.manual,
                    same_text: true,
                    current: state.template,
                    comparison: vec![],
                    variable_changes: vec![],
                });
                self.select_version(latest.saturating_sub(1).max(1), cx);
            }
            Ok(None) => self.notice = "没有找到提示词".into(),
            Err(e) => self.notice = e.to_string(),
        }
        cx.notify();
    }
    fn select_version(&mut self, number: u64, cx: &mut Context<Self>) {
        self.confirm_restore = false;
        let (Some(id), Some(history)) = (&self.id, &mut self.history) else {
            return;
        };
        match self.store.prompt_version(id, number) {
            Ok(template) => {
                let diff = template.diff(&history.current);
                history.selected_manual = template.manual;
                history.same_text = diff.old_body == diff.new_body;
                history.comparison = if history.same_text {
                    Vec::new()
                } else {
                    compare_text(&diff.old_body, &diff.new_body)
                };
                history.variable_changes = diff.variable_changes;
                self.chosen = Some(number);
                self.notice.clear();
            }
            Err(e) => self.notice = e.to_string(),
        }
        cx.notify();
    }

    fn restore_selected(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.review_focus);
        self.confirm_restore = false;
        let Some(id) = self.id.clone() else { return };
        let Some(chosen) = self.chosen else { return };
        let Some(revision) = self.revision else {
            return;
        };

        if let Err(err) = self.store.restore_prompt(&id, chosen, revision) {
            self.notice = err.to_string();
            cx.notify();
            return;
        }

        match self.store.prompt_state(&id) {
            Ok(Some(state)) => {
                self.revision = Some(state.revision);
                self.manual = state.template.manual;
                self.previewing = false;
                self.activation = state.activation;
                self.body.update(cx, |input, c| {
                    input.set_value(state.template.body.clone(), w, c);
                    input.focus(w, c);
                });
                self.reset_rows(state.template.variables, w, cx);
                self.history = None;
                self.chosen = None;
                self.notice = "已恢复为新版本".into();
                cx.emit(Restored);
                cx.notify();
            }
            Ok(None) => {
                self.notice = "没有找到提示词".into();
                cx.notify();
            }
            Err(err) => {
                self.notice = err.to_string();
                cx.notify();
            }
        }
    }
}

pub struct Restored;

impl EventEmitter<Restored> for PromptOptions {}
// A repeated variable with a long default can expand a short draft many times.
// Bound only this on-screen sample. Keep all values intact for saving and running.
fn preview_sample(mut template: Template) -> (crate::templates::Preview, bool) {
    const SAMPLE: usize = 4_000;
    fn trim(text: &mut String, n: usize) -> bool {
        if let Some((at, _)) = text.char_indices().nth(n) {
            text.truncate(at);
            text.push('…');
            true
        } else {
            false
        }
    }
    let mut clipped = trim(&mut template.body, SAMPLE);
    let max_default = (128_000 / template.body.matches("{{").count().max(1)).min(SAMPLE);
    for variable in &mut template.variables {
        if let Some(value) = &mut variable.default_value {
            clipped |= trim(value, max_default);
        }
    }
    let mut preview = template.preview(&BTreeMap::new());
    clipped |= trim(&mut preview.text, SAMPLE);
    (preview, clipped)
}

impl PromptOptions {
    fn controls(&self, w: &mut Window, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let modes = segment_strip(p)
            .child(segment(
                "plain-mode",
                "普通文本",
                !self.manual,
                p,
                c.listener(|s, _, _, c| {
                    s.manual = false;
                    s.previewing = false;
                    c.notify();
                }),
            ))
            .child(segment(
                "template-mode",
                "作为模板使用",
                self.manual,
                p,
                c.listener(|s, _, w, c| {
                    if !s.manual {
                        s.manual = true;
                        s.sync_rows(w, c);
                    }
                    c.notify();
                }),
            ));
        let length = self.body.read(c).value().chars().count();
        let mut section = column()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(9.))
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(modes)
                    .child(div().flex_1())
                    .child(label(
                        message("{count} 个字符", &[("count", &length.to_string())]),
                        12.,
                        p.sub,
                    ))
                    .when(self.manual, |v| {
                        v.child(widgets::action(
                            "template-preview",
                            if self.previewing { "edit" } else { "eye" },
                            if self.previewing {
                                "返回编辑"
                            } else {
                                "预览模板"
                            },
                            false,
                            p,
                            c.listener(|s, _, w, c| {
                                s.previewing = !s.previewing;
                                if !s.previewing {
                                    s.body.update(c, |i, c| i.focus(w, c));
                                }
                                c.notify();
                            }),
                        ))
                    }),
            );
        let previewing = self.manual && self.previewing;
        if previewing {
            let (preview, clipped) = preview_sample(self.settings(c).0);
            let text = preview.text;
            if self.preview_body.read(c).value().as_ref() != text {
                self.preview_body
                    .update(c, |input, c| input.set_value(text, w, c));
            }
            if !preview.missing.is_empty() {
                section = section.child(label(
                    message(
                        "调用时需填写 {names}",
                        &[("names", &preview.missing.join(", "))],
                    ),
                    13.,
                    p.sub,
                ));
            }
            if clipped {
                section = section.child(label("预览已截短，保存时保留全文。", 12., p.sub));
            }
        }
        let viewport = f32::from(w.viewport_size().height);
        let height = if viewport < 530. {
            (viewport - 308.).clamp(100., 154.)
        } else {
            (viewport - if self.manual { 510. } else { 430. }).clamp(170., 340.)
        };
        let editor = if previewing {
            &self.preview_body
        } else {
            &self.body
        };
        section = section.child(wrapped_field(editor, |input| {
            input
                .disabled(previewing)
                .h(px(height))
                .text_size(px(14.))
                .when(previewing, |v| v.bg(rgb(p.bg)))
        }));
        if self.manual {
            section = section.child(
                row()
                    .mt(px(6.))
                    .gap(px(10.))
                    .flex_wrap()
                    .child(label("模板变量", 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(label("在正文里写 {{变量名}}，手动调用时填写。", 12., p.sub)),
            );
            for (i, field) in self.rows.iter().enumerate() {
                let name = field.name.clone();
                section = section.child(
                    row()
                        .min_h(px(40.))
                        .gap(px(12.))
                        .child(
                            label(name.clone(), 13., p.ink)
                                .id(("template-variable", i))
                                .w(relative(0.25))
                                .min_w_0()
                                .line_clamp(1)
                                .text_ellipsis()
                                .tooltip(move |w, c| {
                                    gpui_component::tooltip::Tooltip::new(name.clone()).build(w, c)
                                }),
                        )
                        .child(div().flex_1().min_w_0().child(Input::new(&field.default)))
                        .child(
                            focusable_control(row().id(("var-required", i)), p)
                                .gap(px(7.))
                                .rounded(px(7.))
                                .h(px(32.))
                                .px(px(6.))
                                .cursor_pointer()
                                .hover(move |v| v.bg(rgb(p.bg)))
                                .child(check_mark(field.required, p))
                                .child(label("必填", 13., p.ink))
                                .on_click(c.listener(move |s, _, _, c| {
                                    if let Some(row) = s.rows.get_mut(i) {
                                        row.required = !row.required;
                                    }
                                    c.notify();
                                })),
                        ),
                );
            }
        } else {
            let mut activation = segment_strip(p);
            for (key, text) in [
                ("always", "始终"),
                ("taskMatch", "Agent 判断"),
                ("manual", "手动"),
            ] {
                activation = activation.child(segment(
                    key,
                    text,
                    self.activation == key,
                    p,
                    c.listener(move |s, _, _, c| {
                        s.activation = key.to_owned();
                        c.notify();
                    }),
                ));
            }
            section = section.child(
                row()
                    .mt(px(10.))
                    .gap(px(16.))
                    .flex_wrap()
                    .child(label("启用方式", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(activation),
            );
        }
        section.into_any_element()
    }

    fn history_view(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let Some(history) = &self.history else {
            return div().into_any_element();
        };
        let count = usize::try_from(history.latest).unwrap_or(usize::MAX);
        let chosen = self.chosen;
        let list = uniform_list(
            "prompt-version-list",
            count,
            c.processor(move |_, range: std::ops::Range<usize>, _, c| {
                range
                    .map(|ix| {
                        let n = (count - ix) as u64;
                        let active = chosen == Some(n);
                        focusable_control(row().id(("revision", ix)), p)
                            .w_full()
                            .h(px(34.))
                            .gap(px(8.))
                            .px(px(9.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |v| v.bg(rgb(p.selection)))
                            .when(!active, |v| v.hover(move |v| v.bg(rgb(p.bg))))
                            .child(icon("history", if active { p.accent } else { p.sub }, 15.))
                            .child(label(
                                message("版本 {number}", &[("number", &n.to_string())]),
                                13.,
                                if active { p.accent } else { p.ink },
                            ))
                            .when(ix == 0, |v| v.child(label("当前版本", 12., p.sub)))
                            .on_click(c.listener(move |s, _, w, c| {
                                w.focus(&s.review_focus);
                                s.select_version(n, c);
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.versions.clone())
        .h_full()
        .w_full();
        // The form scrolls vertically. Give its nested list a definite height,
        // so the viewport's flex basis cannot collapse the revision picker.
        let list = column()
            .w_full()
            .h(px((count.min(4) * 34) as f32))
            .flex_shrink_0()
            .child(
                scroll_region(&self.versions, list)
                    .id("prompt-versions-viewport")
                    .track_focus(&self.review_focus)
                    .on_key_down(c.listener(Self::version_key)),
            );
        let mut block = column()
            .w_full()
            .min_w_0()
            .gap(px(16.))
            .flex_shrink_0()
            .child(list);
        if let Some(n) = self.chosen {
            if n == history.latest {
                return block
                    .child(label("当前正文", 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(label(history.current.body.clone(), 14., p.ink).line_height(px(23.)))
                    .into_any_element();
            }
            let mut head = row()
                .w_full()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    label(
                        message("版本 {number}", &[("number", &n.to_string())]),
                        16.,
                        p.ink,
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(div().flex_1());
            if self.confirm_restore {
                head = head.child(button(
                    "cancel-restore",
                    "取消",
                    false,
                    p,
                    c.listener(|s, _, w, c| {
                        w.focus(&s.review_focus);
                        s.confirm_restore = false;
                        c.notify();
                    }),
                ));
            } else {
                head = head.child(button(
                    "restore-prompt",
                    "恢复此版本",
                    false,
                    p,
                    c.listener(|s, _, w, c| {
                        w.focus(&s.review_focus);
                        s.confirm_restore = true;
                        c.notify();
                    }),
                ));
            }
            block = block.child(head).when(self.confirm_restore, |v| {
                // Keep confirmation off the first button's hit area. A double
                // click must never replace the draft before this line is read.
                v.child(
                    row()
                        .w_full()
                        .gap(px(12.))
                        .child(
                            label(
                                "恢复会创建新版本，并覆盖尚未保存的正文和变量。",
                                13.,
                                p.danger,
                            )
                            .min_w_0()
                            .flex_1()
                            .line_height(px(20.)),
                        )
                        .child(button(
                            "confirm-restore",
                            "恢复此版本",
                            true,
                            p,
                            c.listener(|s, _, w, c| s.restore_selected(w, c)),
                        )),
                )
            });
            let mut comparison = column()
                .w_full()
                .flex_shrink_0()
                .rounded(px(10.))
                .overflow_hidden()
                .child(
                    row()
                        .child(version_title("所选版本", "history", p))
                        .child(version_title("当前版本", "text", p)),
                );
            let pair = |before: String, after: String| {
                let half = |text: String, ink| {
                    label(text, 13., ink)
                        .flex_1()
                        .min_w_0()
                        .px(px(14.))
                        .py(px(9.))
                };
                row()
                    .w_full()
                    .border_b_1()
                    .border_color(rgb(p.divider))
                    .child(half(before, p.ink))
                    .child(half(after, p.ink))
            };
            if history.selected_manual != history.current.manual {
                let mode = |manual| {
                    ui(if manual {
                        "作为模板使用"
                    } else {
                        "普通文本"
                    })
                    .to_owned()
                };
                comparison = comparison.child(pair(
                    mode(history.selected_manual),
                    mode(history.current.manual),
                ));
            }
            for change in &history.variable_changes {
                let summary = |var: Option<&Variable>| match var {
                    Some(v) => format!(
                        "{}  ·  {}  ·  {}",
                        v.name,
                        ui(if v.required { "必填" } else { "选填" }),
                        v.default_value.as_deref().unwrap_or_else(|| ui("无"))
                    ),
                    None => "—".into(),
                };
                comparison = comparison.child(pair(
                    summary(change.before.as_ref()),
                    summary(change.after.as_ref()),
                ));
            }
            if history.same_text {
                comparison = comparison
                    .child(
                        row()
                            .gap(px(7.))
                            .mt(px(16.))
                            .child(icon("circle-check", p.success, 16.))
                            .child(label("两个版本的正文相同", 13., p.sub)),
                    )
                    .child(
                        label(history.current.body.clone(), 14., p.ink)
                            .line_height(px(23.))
                            .mt(px(10.)),
                    );
            } else {
                comparison = comparison.children(
                    history
                        .comparison
                        .iter()
                        .map(|chunk| comparison_block(chunk, true, p)),
                );
            }
            block = block.child(comparison);
        }
        block.into_any_element()
    }
}
impl Render for PromptOptions {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let mut block = column().w_full().min_w_0().flex_shrink_0().gap(px(8.));
        if !self.notice.is_empty() {
            let text = crate::locale::search_term(&self.notice)
                .unwrap_or(&self.notice)
                .to_owned();
            block = block.child(label(text, 13., p.sub));
        }
        if self.history.is_some() {
            block.child(self.history_view(p, c))
        } else {
            block.child(self.controls(w, p, c))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Template, Variable, preview_sample};
    #[test]
    fn preview_shows_defaults_and_the_unfilled_fields_in_their_original_order() {
        let template = Template {
            body: "{{project}} / {{owner}} · {{task}}".into(),
            manual: true,
            variables: vec![Variable {
                name: "project".into(),
                required: true,
                default_value: Some("叮咚".into()),
            }],
        };
        let (sample, truncated) = preview_sample(template);
        assert_eq!(sample.text, "叮咚 / {{owner}} · {{task}}");
        assert_eq!(sample.missing, vec!["owner", "task"]);
        assert!(!truncated);
    }
    #[test]
    fn repeated_defaults_are_bounded_without_mutating_the_saved_template() {
        let template = Template {
            body: "{{project}}".repeat(500),
            manual: true,
            variables: vec![Variable {
                name: "project".into(),
                required: true,
                default_value: Some("会".repeat(9000)),
            }],
        };
        let (sample, truncated) = preview_sample(template.clone());
        assert!(truncated);
        assert_eq!(sample.text.chars().count(), 4001);
        assert_eq!(
            template.variables[0]
                .default_value
                .as_ref()
                .unwrap()
                .chars()
                .count(),
            9000
        );
    }
}
