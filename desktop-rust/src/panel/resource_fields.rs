mod actions;
mod delivery;
mod editor;
pub(in crate::panel) mod mcp;
pub(in crate::panel) mod skill;
pub(super) mod storage;
mod sync;
pub(in crate::panel) mod trigger_picker;
use super::{App, Context, Entity, Input, InputState, Panel, Window};
use crate::design::{Palette, button, column, icon, label, row, switch_control};
use gpui::{prelude::*, *};
use gpui_component::input::InputEvent;
use storage::Fields;

#[derive(Default, PartialEq, Eq, Copy, Clone)]
pub(in crate::panel) enum EditorTab {
    #[default]
    Content,
    Settings,
    History,
}
pub(super) struct Draft {
    pub baseline: Fields,
    delivery: delivery::Settings,
    agents: delivery::Options,
    delivering: bool,
    alias: Entity<InputState>,
    link: Entity<InputState>,
    note: Entity<InputState>,
    hide: bool,
    pinned: bool,
    enabled: bool,
    selected: Vec<String>,
    choices: Vec<(String, String)>,
    pub(in crate::panel) tab: EditorTab,
    scroll: [ScrollHandle; 3],
    pub(in crate::panel) picker: Option<Entity<trigger_picker::Picker>>,
    // Keep the original placeholder even if the app language changes mid-edit.
    masked_url: Option<&'static str>,
    fetching: bool,
}
const ORIGINAL_URL: &str = "〈保留现有更新链接〉";
impl Draft {
    pub(super) fn new(
        base: Fields,
        choices: Vec<(String, String)>,
        kind: &str,
        target: Option<(&crate::store::Store, &crate::store::Item)>,
        w: &mut Window,
        cx: &mut Context<Panel>,
    ) -> Self {
        let masked_url =
            (kind == "mcp" && !base.update_url.is_empty()).then(|| crate::locale::ui(ORIGINAL_URL));
        let mut input = |text: &str, placeholder: &'static str| {
            cx.new(|c| {
                InputState::new(w, c)
                    .placeholder(crate::locale::ui(placeholder))
                    .default_value(text.to_owned())
            })
        };
        let alias = input(&base.alias, "最多 7 个字符");
        let link = input(
            if let Some(mask) = masked_url {
                mask
            } else {
                &base.update_url
            },
            "HTTPS 或 GitHub 文件地址",
        );
        let note = input(&base.note, "备注");
        for field in [&link, &note] {
            cx.subscribe(field, |_, _, ev: &InputEvent, c| {
                if matches!(ev, InputEvent::Change) {
                    c.notify()
                }
            })
            .detach();
        }
        cx.subscribe_in(
            &alias,
            w,
            |_: &mut Panel, field, event: &InputEvent, w, c| {
                if matches!(event, InputEvent::Change) {
                    c.notify();
                    let value = field.read(c).value();
                    let capped = storage::input_alias(value.as_ref());
                    if capped.as_str() != value.as_ref() {
                        let field = field.clone();
                        c.defer_in(w, move |_, w, c| {
                            if field.read(c).value() == value {
                                field.update(c, |s, c| s.set_value(capped, w, c));
                            }
                        });
                    }
                }
            },
        )
        .detach();
        Self {
            delivery: base.delivery.clone(),
            agents: target
                .filter(|_| kind == "skill")
                .map(|(store, id)| delivery::Options::load(store, id, &base.delivery))
                .unwrap_or_default(),
            delivering: false,
            hide: base.hide,
            pinned: base.pinned,
            enabled: base.enabled,
            selected: base.groups.clone(),
            baseline: base,
            alias,
            link,
            note,
            choices,
            tab: EditorTab::Content,
            scroll: Default::default(),
            picker: None,
            masked_url,
            fetching: false,
        }
    }
    pub(super) fn values(&self, c: &App) -> Fields {
        let url = self.link.read(c).value();
        Fields {
            delivery: self.delivery.clone(),
            alias: storage::normalized_alias(self.alias.read(c).value().as_ref()),
            hide: self.hide,
            pinned: self.pinned,
            enabled: self.enabled,
            groups: self.selected.clone(),
            note: self.note.read(c).value().trim().into(),
            update_url: if self.masked_url.is_some_and(|mask| url.as_ref() == mask) {
                self.baseline.update_url.clone()
            } else {
                url.trim().into()
            },
        }
    }
    pub(super) fn render(
        &self,
        kind: &str,
        existing: bool,
        online_skill: bool,
        p: Palette,
        c: &mut Context<Panel>,
    ) -> AnyElement {
        let switch = |id: &'static str, l: &'static str, on: bool, set: fn(&mut Draft, bool)| {
            row()
                .w_full()
                .gap(px(8.))
                .child(label(l, 13., p.ink).flex_1())
                .child(switch_control(
                    id,
                    on,
                    p,
                    c.listener(move |s, _, _, c| {
                        if let Some(f) = s.form.as_mut() {
                            set(&mut f.extra, !on);
                        }
                        c.notify()
                    }),
                ))
        };
        let heading = if self.selected.is_empty() {
            crate::locale::ui("选择触发分组").to_owned()
        } else {
            let names = self
                .choices
                .iter()
                .filter(|(id, _)| self.selected.contains(id))
                .map(|(_, name)| name.as_str())
                .take(3)
                .collect::<Vec<_>>()
                .join("、");
            crate::locale::message(
                "已选 {count} 个触发分组 · {names}",
                &[
                    ("count", &self.selected.len().to_string()),
                    ("names", &names),
                ],
            )
        };
        let line = || {
            row()
                .w_full()
                .min_h(px(54.))
                .gap(px(16.))
                .py(px(8.))
                .border_b_1()
                .border_color(rgb(p.divider))
        };
        let title = |caption| {
            label(caption, 13., p.ink)
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
        };
        let mut view = column()
            .w_full()
            .flex_shrink_0()
            .child(
                line()
                    .child(title("会话简称"))
                    .child(div().w(px(192.)).child(Input::new(&self.alias))),
            )
            .child(
                line().child(title("触发分组")).child(
                    crate::design::focusable_control(row().id("resource-edit-triggers"), p)
                        .h(px(34.))
                        .max_w(relative(0.68))
                        .min_w_0()
                        .gap(px(6.))
                        .rounded(px(8.))
                        .px(px(8.))
                        .cursor_pointer()
                        .hover(move |v| v.bg(rgb(p.bg)))
                        .child(
                            label(heading, 13., p.accent)
                                .line_clamp(1)
                                .text_ellipsis()
                                .min_w_0(),
                        )
                        .child(icon("chevron-right", p.sub, 16.))
                        .on_click(c.listener(|s, _, w, c| s.show_trigger_picker(w, c))),
                ),
            )
            .child(line().child(switch(
                "resource-enabled",
                "对已接入的 Agent 可用",
                self.enabled,
                |s, v| s.enabled = v,
            )))
            .child(line().child(switch(
                "resource-hide",
                "在 Agent 会话中隐藏",
                self.hide,
                |s, v| s.hide = v,
            )))
            .child(
                line().child(switch("resource-pinned", "置顶", self.pinned, |s, v| {
                    s.pinned = v
                })),
            );
        if kind == "skill" && online_skill {
            view = view.child(
                column()
                    .mt(px(18.))
                    .gap(px(8.))
                    .child(title("备注"))
                    .child(Input::new(&self.note)),
            );
        }
        if kind != "skill" {
            view = view.child(
                column()
                    .mt(px(18.))
                    .gap(px(8.))
                    .child(title("更新链接"))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(div().min_w_0().flex_1().child(Input::new(&self.link)))
                            .when(existing, |v| {
                                v.child(
                                    button(
                                        "resource-sync-update",
                                        if self.fetching {
                                            "正在获取…"
                                        } else {
                                            "获取最新内容"
                                        },
                                        false,
                                        p,
                                        c.listener(|s, _, w, c| s.sync_resource(w, c)),
                                    )
                                    .flex_shrink_0(),
                                )
                            }),
                    ),
            );
        }
        view.into_any_element()
    }
}

#[derive(Clone)]
pub(crate) struct Removed(pub String);
impl EventEmitter<Removed> for Panel {}
impl Panel {
    pub(crate) fn editor_overlay_escape(&mut self, c: &mut Context<Self>) -> bool {
        // A retry can have no unsaved input while it is still writing files.
        // Keep Escape from detaching the editor before it receives the result.
        if self.form.as_ref().is_some_and(|f| f.extra.delivering) {
            return true;
        }
        if let Some(f) = &mut self.form
            && f.confirm_remove.is_some()
        {
            f.confirm_remove = None;
            c.notify();
            return true;
        }
        if let Some(p) = self.form.as_ref().and_then(|f| f.extra.picker.clone()) {
            p.update(c, |s, c| s.back(c));
            true
        } else if let Some(f) = &self.form
            && f.kind == "prompt"
            && f.extra.tab != EditorTab::Settings
            && let Some(options) = &self.prompt_options
        {
            let history = f.extra.tab == EditorTab::History;
            options.update(c, |s, c| s.dismiss(history, c))
        } else {
            false
        }
    }
    fn show_trigger_picker(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let Some(f) = &mut self.form else { return };
        if f.extra.picker.is_some() {
            return;
        }
        let exact = f.kind == "skill" && f.extra.delivery.project();
        let picker = c.new(|p| {
            trigger_picker::Picker::new(
                self.store.clone(),
                f.extra.selected.clone(),
                exact,
                self.appearance.clone(),
                w,
                p,
            )
        });
        c.observe(&picker, |_, _, c| c.notify()).detach();
        c.subscribe_in(&picker, w, |s, _, ev: &trigger_picker::Event, w, c| {
            let Some(f) = s.form.as_mut() else { return };
            match ev {
                trigger_picker::Event::Done(selection) => {
                    if let Some(ids) = selection {
                        f.extra.selected = ids.clone();
                    }
                    f.extra.picker = None;
                    w.focus(&s.focus);
                }
                trigger_picker::Event::Changed(deleted) => {
                    if let Some(id) = deleted {
                        f.extra.selected.retain(|v| v != id);
                        if f.extra.baseline.detach_group(id) {
                            f.extra.enabled = false;
                        }
                        if !s.embedded_editor
                            && let Some(baseline) = s.dialog.baseline.as_mut()
                        {
                            baseline.remove_group(id);
                        }
                        c.emit(Removed(id.clone()));
                    }
                    match storage::group_choices(&s.store) {
                        Ok(g) => f.extra.choices = g,
                        Err(e) => s.error = e.to_string(),
                    }
                    s.changed(c);
                }
            }
            c.notify();
        })
        .detach();
        f.extra.picker = Some(picker);
        c.notify();
    }
}
