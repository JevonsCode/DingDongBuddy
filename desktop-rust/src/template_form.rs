use gpui::{prelude::*, *};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
};
use std::{collections::BTreeMap, rc::Rc};

use crate::design::{Appearance, Palette, button, column, icon, label, row, scroll_region, tile};
use crate::store::{Item, Store};
use crate::templates::{Preview, Template, Variable};

type BackAction = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(Default)]
enum Feedback {
    #[default]
    Idle,
    Copied,
    Warning(String),
    Stale,
}

impl Feedback {
    fn stale(&self) -> bool {
        matches!(self, Self::Stale)
    }

    fn edited(&mut self) {
        // Editing fields cannot restore the identity of the template
        // used to build this form. Only reopening it can do that.
        if !self.stale() {
            *self = Self::Idle;
        }
    }
}

pub struct TemplateForm {
    source: Item,
    store: Rc<Store>,
    template: Template,
    appearance: Appearance,
    on_back: BackAction,
    fields: Vec<(Variable, Entity<InputState>)>,
    scroll: ScrollHandle,
    last_field: Option<usize>,
    preview_focus: FocusHandle,
    feedback: Feedback,
}

impl TemplateForm {
    pub fn new(
        source: Item,
        store: Rc<Store>,
        template: Template,
        appearance: Appearance,
        on_back: impl Fn(bool, &mut Window, &mut App) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields: Vec<_> = template
            .fields()
            .into_iter()
            .enumerate()
            .map(|(index, field)| {
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(field.default_value.clone().unwrap_or_default())
                });
                cx.subscribe_in(&input, w, move |this, _, event: &InputEvent, win, c| {
                    match event {
                        InputEvent::Change => this.feedback.edited(),
                        InputEvent::Focus => {
                            this.last_field = Some(index);
                            this.scroll.scroll_to_item(index);
                        }
                        InputEvent::PressEnter { .. } => {
                            // Enter walks the form. No IME commit or key repeat
                            // should implicitly paste into another application.
                            let next = if index + 1 < this.fields.len() {
                                Some(index + 1)
                            } else {
                                this.fields.iter().position(|(f, input)| {
                                    f.required && input.read(c).value().trim().is_empty()
                                })
                            };
                            if let Some(next) = next {
                                this.focus_field(next, win, c);
                            } else {
                                this.show_preview(win);
                            }
                        }
                        InputEvent::Blur => return,
                    }
                    c.notify();
                })
                .detach();
                (field, input)
            })
            .collect();
        if let Some((_, first)) = fields.first() {
            first.update(cx, |state, c| state.focus(w, c));
        }
        Self {
            source,
            store,
            template,
            appearance,
            on_back: Rc::new(on_back),
            last_field: (!fields.is_empty()).then_some(0),
            preview_focus: cx.focus_handle().tab_stop(true),
            fields,
            scroll: ScrollHandle::default(),
            feedback: Feedback::Idle,
        }
    }
    pub(crate) fn resume(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // A different tab may have changed the clipboard or the source.
        self.feedback.edited();
        self.check_source();
        let target = resume_field(
            self.last_field,
            self.fields.len(),
            self.scroll.top_item(),
            self.scroll.bottom_item(),
        );
        if let Some(index) = target {
            self.focus_field(index, w, cx);
        } else {
            // Keep the original scroll offset, including halfway through a
            // long preview. Focusing an off-screen field would scroll it away.
            w.focus(&self.preview_focus);
        }
        cx.notify();
    }

    fn check_source(&mut self) -> bool {
        if self.feedback.stale() {
            return false;
        }
        match source_current(&self.store, &self.source, &self.template) {
            Ok(true) => return true,
            Ok(false) => self.feedback = Feedback::Stale,
            Err(error) => self.feedback = Feedback::Warning(error.to_string()),
        }
        false
    }

    fn focus_field(&self, index: usize, w: &mut Window, c: &mut Context<Self>) {
        if let Some((_, input)) = self.fields.get(index) {
            input.update(c, |v, c| v.focus(w, c));
            self.scroll.scroll_to_item(index);
        }
    }
    fn show_preview(&mut self, w: &mut Window) {
        self.last_field = None;
        w.focus(&self.preview_focus);
        let index = self.fields.len();
        if self
            .scroll
            .bounds_for_item(index)
            .is_some_and(|preview| preview.size.height > self.scroll.bounds().size.height)
        {
            self.scroll.scroll_to_top_of_item(index);
        } else {
            self.scroll.scroll_to_item(index);
        }
    }
    fn values(&self, cx: &App) -> BTreeMap<String, String> {
        self.fields
            .iter()
            .map(|(field, input)| (field.name.clone(), input.read(cx).value().to_string()))
            .collect()
    }
    fn submit(&mut self, paste: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.feedback.stale() {
            return;
        }
        self.feedback = Feedback::Idle;
        let text = match self.template.preview(&self.values(cx)).finish() {
            Ok(text) => text,
            Err(missing) => {
                if let Some(name) = missing.first() {
                    if let Some(i) = self.fields.iter().position(|(f, _)| f.name == *name) {
                        self.focus_field(i, w, cx);
                    }
                    self.feedback = Feedback::Warning(crate::locale::message(
                        "请填写「{name}」",
                        &[("name", name)],
                    ));
                }
                cx.notify();
                return;
            }
        };
        // A synced file may have changed after the form opened. Keep the
        // draft visible but never transfer an outdated or replaced template.
        if self.check_source() {
            match crate::clipboard::write_text(w, cx, &text) {
                Err(error) => self.feedback = Feedback::Warning(error.to_string()),
                Ok(()) if paste => (self.on_back)(true, w, cx),
                Ok(()) => self.feedback = Feedback::Copied,
            }
        }
        cx.notify();
    }
    fn preview(
        &self,
        p: Palette,
        cx: &App,
    ) -> (Preview, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
        let mut marks = Vec::new();
        let preview = self
            .template
            .preview_marked(&self.values(cx), |range, missing| {
                let (tint, fill) = if missing {
                    (p.attention, p.attention_bg)
                } else {
                    (p.accent_hover, p.match_bg)
                };
                marks.push((
                    range,
                    HighlightStyle {
                        color: Some(rgb(tint).into()),
                        background_color: Some(rgb(fill).into()),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    },
                ));
            });
        (preview, marks)
    }

    fn heading(&self, missing: usize, p: Palette, cx: &mut Context<Self>) -> Div {
        let title = self.source.title.clone();
        let stale = self.feedback.stale();
        let (status, tint) = if stale {
            (crate::locale::ui("旧版本").to_owned(), p.attention)
        } else if missing > 0 {
            (
                crate::locale::message("还需填写 {n} 项", &[("n", &missing.to_string())]),
                p.sub,
            )
        } else {
            (crate::locale::ui("已就绪").to_owned(), p.success)
        };
        row()
            .w_full()
            .h(px(44.))
            .flex_shrink_0()
            .gap(px(8.))
            .child(tile(
                "template-back",
                "arrow-left",
                "返回",
                p.sub,
                p.bg,
                p,
                cx.listener(|s, _, w, c| (s.on_back)(false, w, c)),
            ))
            .child(
                label(title.clone(), 16., p.ink)
                    .id("template-title")
                    .min_w_0()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .tooltip(move |w, c| {
                        Tooltip::element({
                            let title = title.clone();
                            move |_, _| title.clone()
                        })
                        .build(w, c)
                    }),
            )
            .child(
                row()
                    .gap(px(5.))
                    .flex_shrink_0()
                    .when(!stale && missing == 0, |v| {
                        v.child(icon("circle-check", p.success, 15.))
                    })
                    .child(label(status, 12., tint)),
            )
    }

    fn field(&self, variable: &Variable, input: &Entity<InputState>, p: Palette, cx: &App) -> Div {
        let filled = !input.read(cx).value().trim().is_empty();
        let name = variable.name.clone();
        let mut caption = row().min_w_0().w_full().gap(px(7.)).child(
            label(name, 14., p.ink)
                .min_w_0()
                .flex_1()
                .truncate()
                .font_weight(FontWeight::MEDIUM),
        );
        if variable.required && !self.feedback.stale() {
            caption = if filled {
                caption.child(icon("check", p.success, 16.))
            } else {
                caption.child(
                    label(
                        "必填",
                        12.,
                        if matches!(self.feedback, Feedback::Warning(_)) {
                            p.attention
                        } else {
                            p.dim
                        },
                    )
                    .flex_shrink_0(),
                )
            };
        }
        column()
            .w_full()
            .flex_shrink_0()
            .gap(px(5.))
            .child(caption)
            .child(Styled::h(Input::new(input).text_size(px(14.)), px(36.)))
    }
}

fn resume_field(last: Option<usize>, fields: usize, top: usize, bottom: usize) -> Option<usize> {
    // The mouse wheel may have scrolled into the preview without a click.
    last.filter(|&index| index < fields && (bottom < fields || index >= top))
}

fn source_current(store: &Store, source: &Item, template: &Template) -> anyhow::Result<bool> {
    let tx = store.db.unchecked_transaction()?;
    let current = store.matches_card(source)?
        && store
            .prompt_state(&source.id)?
            .is_some_and(|state| state.template.same_definition(template));
    tx.commit()?;
    Ok(current)
}

impl Render for TemplateForm {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let (preview, marks) = self.preview(p, cx);
        let mut content = column()
            .id("template-fields")
            .w_full()
            .min_h_0()
            .flex_1()
            .gap(px(13.))
            .px(px(3.))
            .py(px(5.))
            .track_scroll(&self.scroll)
            .overflow_y_scroll();
        for (field, input) in &self.fields {
            content = content.child(self.field(field, input, p, cx));
        }
        let count = crate::locale::message(
            "{n} 字符",
            &[("n", &preview.text.chars().count().to_string())],
        );
        let title = self.heading(preview.missing.len(), p, cx);
        content = content.child(
            column()
                .w_full()
                .flex_shrink_0()
                .rounded(px(14.))
                .bg(rgb(p.surface))
                .gap(px(9.))
                .p(px(14.))
                .child(
                    row()
                        .gap(px(7.))
                        .w_full()
                        .child(icon("eye", p.sub, 16.))
                        .child(label("预览", 13., p.sub).font_weight(FontWeight::SEMIBOLD))
                        .child(div().flex_1())
                        .child(label(count, 12., p.dim)),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(14.))
                        .line_height(px(23.))
                        .text_color(rgb(p.ink))
                        .child(StyledText::new(preview.text).with_highlights(marks)),
                ),
        );
        let preview_button = button(
            "template-preview",
            "预览",
            false,
            p,
            cx.listener(|s, _, w, c| {
                s.show_preview(w);
                c.notify();
            }),
        )
        .track_focus(&self.preview_focus)
        .on_key_down(cx.listener(|s, event, _, c| {
            if crate::design::scroll_page(&s.scroll, event) {
                c.stop_propagation();
                c.notify();
            }
        }));
        let foot = row().gap(px(8.)).h(px(48.)).w_full().flex_shrink_0();
        let foot = if self.feedback.stale() {
            // Keep the exit away from the old Copy/Paste targets so a
            // double-click cannot accidentally throw away the draft.
            foot.child(button(
                "template-return",
                "返回资源库",
                true,
                p,
                cx.listener(|s, _, w, c| (s.on_back)(false, w, c)),
            ))
            .child(div().flex_1())
            .child(preview_button)
        } else {
            foot.child(preview_button)
                .child(div().flex_1())
                .child(button(
                    "template-paste",
                    "粘贴",
                    false,
                    p,
                    cx.listener(|s, _, w, c| s.submit(true, w, c)),
                ))
                .child(button(
                    "template-copy",
                    if matches!(self.feedback, Feedback::Copied) {
                        "已复制"
                    } else {
                        "复制"
                    },
                    true,
                    p,
                    cx.listener(|s, _, w, c| s.submit(false, w, c)),
                ))
        };
        let warning = match &self.feedback {
            Feedback::Stale => Some((
                crate::locale::ui("模板已更改或删除。返回后将清空已填内容。"),
                p.attention,
            )),
            Feedback::Warning(message) => Some((message.as_str(), p.danger)),
            _ => None,
        };
        column()
            .size_full()
            .min_h_0()
            .px(px(14.))
            .pb(px(4.))
            .bg(rgb(p.bg))
            .child(title)
            .child(
                scroll_region(&self.scroll, content)
                    .w_auto()
                    .mr(px(-12.))
                    .pr(px(12.)),
            )
            .when_some(warning, |el, (message, tint)| {
                el.child(
                    label(message.to_owned(), 12., tint)
                        .w_full()
                        .flex_shrink_0()
                        .line_clamp(2)
                        .text_ellipsis(),
                )
            })
            .child(foot)
    }
}

#[cfg(test)]
mod tests {
    use super::{Feedback, Store, Template, resume_field, source_current};
    use crate::store::Section;
    use anyhow::Result;
    use std::collections::BTreeMap;

    #[test]
    fn preview_styles_only_expanded_fields_with_original_unicode_offsets() {
        let template = Template {
            body: r"蓝莓 · \{{项目}} · {{项目}} / {{内容}} / {{项目}}".into(),
            manual: true,
            variables: vec![],
        };
        let values = BTreeMap::from([("项目".to_owned(), "蓝莓🌐".to_owned())]);
        let mut spans = vec![];
        let preview =
            template.preview_marked(&values, |range, missing| spans.push((range, missing)));
        let pieces = spans
            .iter()
            .map(|(range, missing)| (&preview.text[range.clone()], *missing))
            .collect::<Vec<_>>();
        assert_eq!(
            pieces,
            vec![("蓝莓🌐", false), ("{{内容}}", true), ("蓝莓🌐", false)]
        );
        assert_eq!(preview, template.preview(&values));
        assert_eq!(preview.missing, vec!["内容"]);
    }

    #[test]
    fn returning_to_a_form_preserves_input_or_a_scrolled_preview() {
        assert_eq!(resume_field(Some(4), 10, 3, 6), Some(4));
        assert_eq!(resume_field(Some(1), 3, 0, 3), Some(1));
        assert_eq!(resume_field(Some(1), 10, 8, 10), None);
        assert_eq!(resume_field(Some(0), 3, 3, 3), None);
        assert_eq!(resume_field(None, 3, 0, 3), None);
        assert_eq!(resume_field(None, 0, 0, 0), None);
    }

    #[test]
    fn editing_resets_transient_feedback_but_cannot_reenable_an_old_template() {
        for mut feedback in [Feedback::Copied, Feedback::Warning("missing".into())] {
            feedback.edited();
            assert!(matches!(feedback, Feedback::Idle));
        }
        let mut feedback = Feedback::Stale;
        feedback.edited();
        assert!(feedback.stale());
    }

    #[test]
    fn changed_template_is_never_submitted_even_if_external_edit_reuses_timestamp() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        store.db.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('library','tpl','prompt','Notes','{{name}}','[]','local',18)",[])?;
        store.db.execute("INSERT INTO item_meta(section,id,document) VALUES('library','tpl','{\"promptTemplateEnabled\":true}')",[])?;
        crate::store::refresh_search(&store.db)?;
        let source = store.list(Section::Library, "", "", 1)?.remove(0);
        let initial = store.prompt_state("tpl")?.unwrap().template;
        assert!(initial.manual);
        assert!(source_current(&store, &source, &initial)?);
        store.db.execute(
            "UPDATE items SET body='updated {{name}}' WHERE id='tpl'",
            [],
        )?;
        assert!(!source_current(&store, &source, &initial)?);
        store.db.execute("DELETE FROM items WHERE id='tpl'", [])?;
        assert!(!source_current(&store, &source, &initial)?);
        Ok(())
    }
}
