use crate::{
    design::*,
    panel::DialogRequest,
    store::{
        Store,
        reminder_timing::{MINIMUM_CHOICES, ReminderTiming, format_minute, parse_minute},
    },
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::rc::Rc;

pub(crate) struct TimingDone;
pub(crate) struct TimingEditor {
    pub(crate) scroll: ScrollHandle,
    store: Rc<Store>,
    appearance: Appearance,
    embedded: bool,
    attention_only: bool,
    base: ReminderTiming,
    draft: ReminderTiming,
    start: Entity<InputState>,
    end: Entity<InputState>,
    notice: String,
    conflict: bool,
}
impl EventEmitter<TimingDone> for TimingEditor {}
impl EventEmitter<DialogRequest> for TimingEditor {}

impl TimingEditor {
    pub(crate) fn new(
        store: Rc<Store>,
        appearance: Appearance,
        base: ReminderTiming,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let start = cx.new(|c| {
            InputState::new(w, c).default_value(format_minute(base.quiet_hours.start_minute))
        });
        let end = cx.new(|c| {
            InputState::new(w, c).default_value(format_minute(base.quiet_hours.end_minute))
        });
        Self {
            scroll: Default::default(),
            attention_only: store.attention_only().unwrap_or(true),
            store,
            appearance,
            embedded: false,
            draft: base.clone(),
            base,
            start,
            end,
            notice: String::new(),
            conflict: false,
        }
    }
    pub(crate) fn set_attention_only(&mut self, value: bool, cx: &mut Context<Self>) {
        self.attention_only = value;
        cx.notify();
    }
    pub(crate) fn embed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.embedded = true;
        for field in [&self.start, &self.end] {
            cx.subscribe_in(
                field,
                w,
                |s, _, e: &gpui_component::input::InputEvent, _, c| {
                    if matches!(
                        e,
                        gpui_component::input::InputEvent::Blur
                            | gpui_component::input::InputEvent::PressEnter { .. }
                    ) {
                        s.save(c);
                    }
                },
            )
            .detach();
        }
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.embedded {
            self.save(cx);
        } else {
            cx.notify();
        }
    }
    pub(crate) fn dirty(&self, c: &App) -> bool {
        self.draft != self.base
            || self.draft.quiet_hours.enabled
                && (parse_minute(&self.start.read(c).value()).ok()
                    != Some(self.base.quiet_hours.start_minute)
                    || parse_minute(&self.end.read(c).value()).ok()
                        != Some(self.base.quiet_hours.end_minute))
    }
    pub(crate) fn reload(&mut self, discard: bool, w: &mut Window, cx: &mut Context<Self>) {
        let current = match self.store.reminder_timing() {
            Ok(value) => value,
            Err(error) => {
                self.notice = error.to_string();
                cx.notify();
                return;
            }
        };
        if !discard && current == self.base {
            if self.conflict {
                self.conflict = false;
                self.notice.clear();
                cx.notify();
            }
            return;
        }
        if !discard && self.dirty(cx) {
            self.conflict = true;
            self.notice.clear();
            cx.notify();
            return;
        }
        self.base = current.clone();
        self.draft = current;
        self.restore_times(w, cx);
        self.notice.clear();
        self.conflict = false;
        cx.notify();
    }
    fn restore_times(&self, w: &mut Window, cx: &mut Context<Self>) {
        for (input, minutes) in [
            (&self.start, self.base.quiet_hours.start_minute),
            (&self.end, self.base.quiet_hours.end_minute),
        ] {
            let next = format_minute(minutes);
            if input.read(cx).value().as_ref() != next {
                input.update(cx, |v, c| v.set_value(next, w, c));
            }
        }
    }
    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        if self.conflict {
            cx.notify();
            return;
        }
        let result = (|| {
            let mut value = self.draft.clone();
            if value.quiet_hours.enabled {
                value.quiet_hours.start_minute =
                    parse_minute(self.start.read(cx).value().as_ref())?;
                value.quiet_hours.end_minute = parse_minute(self.end.read(cx).value().as_ref())?;
            }
            if self.embedded && self.base == value {
                return Ok(false);
            }
            self.store.save_reminder_timing(&self.base, &value)?;
            // Keep the saved times in the draft too. Disabling quiet hours after a
            // successful edit must not write the original times back to storage.
            self.draft = value.clone();
            self.base = value;
            Ok::<bool, anyhow::Error>(true)
        })();
        match result {
            Ok(saved) => {
                self.notice.clear();
                if saved {
                    cx.emit(TimingDone);
                }
                cx.notify();
            }
            Err(error) => {
                self.conflict = self
                    .store
                    .reminder_timing()
                    .is_ok_and(|current| current != self.base);
                self.notice = if self.conflict {
                    String::new()
                } else {
                    let message = error.to_string();
                    crate::locale::search_term(&message).map_or(message, str::to_owned)
                };
                cx.notify();
            }
        }
    }
}

fn time_hint(start: &str, end: &str) -> Option<&'static str> {
    let (start, end) = (parse_minute(start).ok()?, parse_minute(end).ok()?);
    match start.cmp(&end) {
        std::cmp::Ordering::Greater => Some("次日"),
        std::cmp::Ordering::Equal => Some("起止时间相同，全天静默。"),
        std::cmp::Ordering::Less => None,
    }
}

impl Render for TimingEditor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let quiet = &self.draft.quiet_hours;
        let mut choices = row().flex_wrap().gap(px(3.));
        for value in MINIMUM_CHOICES {
            let caption = if value == 0 {
                crate::locale::ui("全部").to_owned()
            } else {
                crate::locale::message("{n} 分钟", &[("n", &value.to_string())])
            };
            choices = choices.child(choice(
                SharedString::from(format!("threshold-{value}")),
                caption,
                self.draft.completion_minimum_minutes == value,
                p,
                cx.listener(move |s, _, _, c| {
                    s.draft.completion_minimum_minutes = value;
                    s.changed(c);
                }),
            ));
        }
        let schedule = form_card(p)
            .child(described_form_row(
                p,
                "静默时段",
                "静默时段内的提醒仍会记录在动态中。",
                false,
                switch_control(
                    "quiet-hours",
                    quiet.enabled,
                    p,
                    cx.listener(|s, _, w, c| {
                        // Disabling saves the last valid times. Do not let an
                        // invalid, now hidden input block re-enabling them.
                        if s.embedded && !s.draft.quiet_hours.enabled && !s.conflict {
                            s.restore_times(w, c);
                        }
                        s.draft.quiet_hours.enabled = !s.draft.quiet_hours.enabled;
                        s.changed(c);
                    }),
                ),
            ))
            .when(quiet.enabled, |v| {
                let hint = time_hint(&self.start.read(cx).value(), &self.end.read(cx).value());
                v.child(
                    row()
                        .px(px(16.))
                        .pb(px(14.))
                        .gap(px(10.))
                        .flex_wrap()
                        .child(label("从", 13., p.sub))
                        .child(div().w(px(86.)).child(Input::new(&self.start)))
                        .child(label("至", 13., p.sub))
                        .child(div().w(px(86.)).child(Input::new(&self.end)))
                        .when_some(hint, |r, hint| r.child(label(hint, 12., p.accent))),
                )
                .child(form_row(
                    p,
                    "允许需要处理的提醒",
                    true,
                    switch_control(
                        "quiet-exception",
                        quiet.allow_attention,
                        p,
                        cx.listener(|s, _, _, c| {
                            s.draft.quiet_hours.allow_attention =
                                !s.draft.quiet_hours.allow_attention;
                            s.changed(c);
                        }),
                    ),
                ))
            });
        column()
            .when(!self.embedded, |v| {
                v.size_full().px(px(18.)).pb(px(16.)).child(
                    crate::panel::secondary_header(
                        "提醒时段",
                        div(),
                        p,
                        cx.listener(|_, _, _, c| c.emit(DialogRequest::Close)),
                    )
                    .w(w.viewport_size().width - px(36.)),
                )
            })
            .gap(px(14.))
            .when(self.embedded, |v| {
                v.child(label("提醒时段", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
            })
            .child({
                let fields = column()
                    .id("timing-fields")
                    .when(!self.embedded, |v| {
                        v.flex_1()
                            .min_h_0()
                            .pr(px(10.))
                            .track_scroll(&self.scroll)
                            .overflow_y_scroll()
                    })
                    .gap(px(12.))
                    .child(schedule)
                    .when(!self.attention_only, |v| {
                        v.child(
                            form_card(p)
                                .gap(px(9.))
                                .p(px(16.))
                                .child(label("完成提醒的最短任务时长", 14., p.ink))
                                .child(choices)
                                .child(label(
                                    "短于所选时长的任务只记录在动态中。仅限已知开始时间的任务。",
                                    12.,
                                    p.sub,
                                )),
                        )
                    });
                if self.embedded {
                    fields.into_any_element()
                } else {
                    scroll_region(&self.scroll, fields)
                        .w(w.viewport_size().width - px(26.))
                        .into_any_element()
                }
            })
            .when(self.conflict, |v| {
                v.child(
                    row()
                        .flex_none()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(label("其他窗口已更新时段。当前草稿未保存。", 12., p.danger))
                        .child(button(
                            "reload-timing",
                            "放弃草稿并重新读取",
                            false,
                            p,
                            cx.listener(|s, _, w, c| s.reload(true, w, c)),
                        )),
                )
            })
            .when(!self.notice.is_empty(), |v| {
                v.child(label(self.notice.clone(), 12., p.danger))
            })
            .when(!self.embedded, |v| {
                v.child(
                    row()
                        .justify_end()
                        .gap(px(8.))
                        .flex_none()
                        .child(choice(
                            "cancel-timing",
                            "取消",
                            false,
                            p,
                            cx.listener(|_, _, _, c| c.emit(DialogRequest::Cancel)),
                        ))
                        .when(self.conflict, |r| {
                            r.child(
                                row()
                                    .h(px(32.))
                                    .px(px(11.))
                                    .rounded(px(9.))
                                    .bg(rgb(p.field))
                                    .child(label("保存", 13., p.dim)),
                            )
                        })
                        .when(!self.conflict, |r| {
                            r.child(button(
                                "save-timing",
                                "保存",
                                true,
                                p,
                                cx.listener(|s, _, _, c| s.save(c)),
                            ))
                        }),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::time_hint;
    #[test]
    fn quiet_hours_presentation_distinguishes_all_day_and_overnight() {
        assert_eq!(time_hint("22:00", "8:00"), Some("次日"));
        assert_eq!(time_hint("8:00", "08:00"), Some("起止时间相同，全天静默。"));
        assert_eq!(time_hint("08:00", "22:00"), None);
        assert_eq!(time_hint("24:00", "08:00"), None);
    }
}
