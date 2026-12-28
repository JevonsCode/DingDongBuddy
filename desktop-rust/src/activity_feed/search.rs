use super::*;
use gpui_component::input::{InputEvent, InputState};
use std::time::Duration;

pub(super) struct Lookup {
    pub(super) input: Entity<InputState>,
    pub(super) text: String,
    pub(super) index: usize,
    delay: Option<Task<()>>,
}

impl ActivityFeed {
    pub(crate) fn find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.lookup.is_none() {
            // During editing the trailing Cancel occupies a full tool target.
            let prompt = if crate::locale::language_code() == "zh" {
                "搜索通知"
            } else {
                "搜索"
            };
            let input = cx.new(|c| InputState::new(w, c).placeholder(crate::locale::ui(prompt)));
            cx.subscribe(&input, |s, field, event: &InputEvent, c| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let Some(lookup) = &mut s.lookup else { return };
                if lookup.input != field {
                    return;
                }
                let text = field.read(c).value().trim().to_string();
                if lookup.text == text {
                    return;
                }
                lookup.text = text;
                lookup.index = 0;
                lookup.delay = Some(c.spawn(async move |feed, c| {
                    c.background_executor()
                        .timer(Duration::from_millis(90))
                        .await;
                    let _ = feed.update(c, |s, c| s.refresh(c));
                }));
                // Never dispatch Enter against an old page while input is settling.
                s.clear_results();
                s.refreshing = true;
                c.notify();
            })
            .detach();
            self.lookup = Some(Lookup {
                input,
                text: String::new(),
                index: 0,
                delay: None,
            });
            self.clear_results();
            self.refreshing = false;
        }
        if let Some(lookup) = &self.lookup {
            lookup.input.update(cx, |f, c| f.focus(w, c));
        }
        cx.notify();
    }

    pub(crate) fn end_find(&mut self, cx: &mut Context<Self>) -> bool {
        if self.lookup.take().is_none() {
            return false;
        }
        self.clear_results();
        self.refresh(cx);
        cx.notify();
        true
    }

    fn clear_results(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.error = None;
        self.expanded = None;
        self.pending.clear();
        self.pages.clear();
        self.len = 0;
        self.more = false;
        self.state.reset(0);
    }

    fn ready_for_key(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.lookup.as_ref().is_some_and(|l| {
            l.input.read(cx).focus_handle(cx).is_focused(w)
                && !l
                    .input
                    .update(cx, |state, c| state.marked_text_range(w, c).is_some())
        })
    }
    fn step(&mut self, up: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_for_key(w, cx) {
            return;
        }
        cx.stop_propagation();
        if self.len == 0 || self.refreshing {
            return;
        }
        if let Some(lookup) = &mut self.lookup {
            lookup.index = if up {
                lookup.index.saturating_sub(1)
            } else {
                (lookup.index + 1).min(self.len - 1)
            };
            self.state.scroll_to_reveal_item(lookup.index);
            cx.notify();
        }
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            cx.stop_propagation();
            if !e.is_held && self.ready_for_key(w, cx) {
                if let Some(lookup) = &self.lookup
                    && !lookup.text.is_empty()
                {
                    lookup.input.update(cx, |f, c| f.set_value("", w, c));
                } else {
                    self.end_find(cx);
                }
            }
        } else if key == "enter" && self.ready_for_key(w, cx) {
            cx.stop_propagation();
            if e.is_held || self.refreshing {
                return;
            }
            let Some(ix) = self.lookup.as_ref().map(|v| v.index) else {
                return;
            };
            if let Some(entry) = self
                .pages
                .get(&(ix / PAGE))
                .and_then(|rows| rows.get(ix % PAGE))
            {
                self.toggle(entry.id, ix, cx);
            }
        }
    }
    pub(crate) fn header_search(
        &self,
        p: Palette,
        w: &Window,
        drag: &HeaderDrag,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A lookup is an explicit read-only history session. Creating one
        // when drawing the idle field would hide the normal, actionable inbox.
        let Some(lookup) = &self.lookup else {
            return search_capsule(p, false)
                .tab_index(0)
                .focus(move |v| v.border_color(rgb(p.accent)))
                .pl(px(11.))
                .gap(px(7.))
                .cursor(CursorStyle::IBeam)
                .on_click(cx.listener(|s, _, w, c| s.find(w, c)))
                .child(icon("search", p.dim, 17.))
                .child(label("搜索通知", 14., p.sub).min_w_0().truncate())
                .into_any_element();
        };
        let focused = lookup.input.read(cx).focus_handle(cx).is_focused(w);
        search_capsule(p, focused)
            .on_key_down(cx.listener(Self::key))
            .capture_action(
                cx.listener(|s, _: &gpui_component::input::MoveUp, w, c| s.step(true, w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &gpui_component::input::MoveDown, w, c| s.step(false, w, c)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(search_editor(&lookup.input, p, drag, cx)),
            )
            // The editor already supplies Clear while it contains text.
            .when(lookup.input.read(cx).text().len() == 0, |v| {
                v.child(tile(
                    "exit-inbox-search",
                    "close",
                    "取消",
                    p.sub,
                    p.surface,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.end_find(c);
                    }),
                ))
            })
            .into_any_element()
    }
    pub(super) fn lookup_empty(&self, p: Palette) -> Div {
        let initial = self.lookup.as_ref().is_some_and(|q| q.text.is_empty());
        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(12.))
            .gap(px(6.))
            .items_center()
            .justify_center()
            .child(icon("search", p.accent, 22.))
            .child(
                label(
                    if initial {
                        "查找单条通知"
                    } else {
                        "没有匹配的通知"
                    },
                    15.,
                    p.ink,
                )
                .font_weight(FontWeight::NORMAL),
            )
            .child(
                label(
                    if initial {
                        "展开搜索结果不会改变未读状态"
                    } else {
                        "试试应用名称或消息里的词"
                    },
                    12.,
                    p.sub,
                )
                .text_center()
                .line_clamp(2)
                .text_ellipsis(),
            )
    }
}
