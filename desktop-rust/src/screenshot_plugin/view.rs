use super::{CAPTURING, Settings, UNAVAILABLE};
use crate::{design::*, shortcuts::model::Chord, store::Store, workspace::WorkspaceStatus};
use gpui::{prelude::*, *};
use std::{rc::Rc, time::Duration};
pub(crate) struct ScreenshotView {
    scroll: ScrollHandle,
    store: Rc<Store>,
    status: Rc<WorkspaceStatus>,
    appearance: Appearance,
    recording: bool,
    focus: FocusHandle,
    key_error: Option<&'static str>,
    refresh: Option<Task<()>>,
}

impl ScreenshotView {
    pub(crate) fn paging(&self, e: &KeyDownEvent) -> bool {
        !self.recording && scroll_page(&self.scroll, e)
    }

    pub(crate) fn new(
        store: Rc<Store>,
        status: Rc<WorkspaceStatus>,
        appearance: Appearance,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            store,
            status,
            appearance,
            scroll: Default::default(),
            recording: false,
            focus: cx.focus_handle(),
            key_error: None,
            refresh: None,
        }
    }
    fn change(&mut self, next: Settings, c: &mut Context<Self>) {
        self.key_error = None;
        self.recording = false;
        let config = &self.status.shortcuts.borrow().config;
        let _ = self
            .status
            .screenshot
            .borrow_mut()
            .configure(&self.store, config, next);
        c.notify();
    }
    fn watch_completion(&mut self, c: &mut Context<Self>) {
        if self.refresh.is_some() {
            return;
        }
        self.refresh = Some(c.spawn(async move |view, c| {
            loop {
                c.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                let pending = view
                    .update(c, |this, c| {
                        let busy = this.status.screenshot.borrow().capturing();
                        if !busy {
                            this.refresh.take();
                        }
                        c.notify();
                        busy
                    })
                    .unwrap_or(false);
                if !pending {
                    break;
                }
            }
        }));
    }
    fn record(&mut self, e: &KeyDownEvent, _: &mut Window, c: &mut Context<Self>) {
        if !self.recording {
            return;
        }
        c.stop_propagation();
        if e.is_held {
            return;
        }
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        if key == "escape" {
            self.recording = false;
            self.key_error = None;
            c.notify();
            return;
        }
        if matches!(
            key,
            "control"
                | "ctrl"
                | "alt"
                | "shift"
                | "super"
                | "windows"
                | "cmd"
                | "win"
                | "meta"
                | "platform"
        ) {
            return;
        }
        match Chord::from_physical(key, mods.control, mods.platform, mods.alt, mods.shift) {
            Ok(chord) => {
                let mut next = self.status.screenshot.borrow().settings.clone();
                next.shortcut = chord;
                self.change(next, c);
            }
            Err(_) => {
                self.key_error = Some("请至少包含一个修饰键。");
                c.notify();
            }
        }
    }
    pub(crate) fn cancel_recording(&mut self, c: &mut Context<Self>) -> bool {
        if !self.recording {
            return false;
        }
        self.recording = false;
        self.key_error = None;
        c.notify();
        true
    }
}
impl Render for ScreenshotView {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let (settings, running, capturing, error) = {
            let service = self.status.screenshot.borrow();
            (
                service.settings.clone(),
                service.running(),
                service.capturing(),
                service.error(),
            )
        };
        if capturing {
            self.watch_completion(c);
        }
        let caption = if capturing {
            CAPTURING
        } else if running {
            "已就绪 · 快捷键已注册"
        } else if settings.enabled {
            UNAVAILABLE
        } else {
            "未启用 · 快捷键已释放"
        };
        let key_caption = if self.recording {
            crate::locale::ui("请按下快捷键…").to_string()
        } else {
            settings.shortcut.label()
        };
        let when_capture = running && !capturing;
        let content = column()
            .id("screenshot-settings")
            .track_scroll(&self.scroll)
            .pr(px(14.))
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_focus(&self.focus)
            .on_key_down(c.listener(Self::record))
            .gap(px(20.))
            .child(row().w_full().gap(px(14.)).py(px(10.)).flex_shrink_0()
                .child(row().size(px(42.)).rounded(px(12.)).bg(rgb(p.selection)).justify_center().flex_shrink_0()
                     .child(icon("image", p.accent,21.)))
                .child(column().flex_1().min_w_0().gap(px(6.))
                   .child(label("启用截图",16.,p.ink).font_weight(FontWeight::SEMIBOLD))
                   .child(label("DingDong 运行时可通过全局快捷键截图。",13.,p.sub)))
                .child(switch_control(
                            "screenshot-enabled",
                            settings.enabled,
                            p,
                            c.listener(|s, _, _, c| {
                                let mut next = s.status.screenshot.borrow().settings.clone();
                                next.enabled = !next.enabled;
                                s.change(next, c);
                            }),
                        )))
            .child(row().w_full().gap(px(12.)).pt(px(20.)).pb(px(20.)).flex_shrink_0()
                 .border_t_1().border_b_1().border_color(rgb(p.divider))
                 .child(column().min_w_0().flex_1().gap(px(6.))
                      .child(label("截图快捷键",14.,p.ink).font_weight(FontWeight::SEMIBOLD))
                      .child(label("将所设快捷键映射到 Win+Shift+S，截图、复制和保存由系统工具处理。",13.,p.sub).line_height(px(20.))))
                 .child(button(
                        "screenshot-record",
                        key_caption,
                        self.recording,
                        p,
                        c.listener(|s, _, w, c| {
                            s.recording = !s.recording;
                            s.key_error = None;
                            w.focus(&s.focus);
                            c.notify();
                        }),
                    ))
                    .child(button(
                        "screenshot-default",
                        "恢复默认",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            let next = Settings {
                                enabled: s.status.screenshot.borrow().settings.enabled,
                                ..Settings::default()
                            };
                            s.change(next, c);
                        }),
                    )),
            )
            .child(
                row()
                    .gap(px(8.))
                    .w_full().flex_shrink_0().flex_wrap()
                    .child(row().gap(px(8.)).min_w_0().flex_1()
                        .child(div().size(px(7.)).rounded_full().bg(rgb(if running{p.success}else{p.sub})))
                        .child(label(caption,13.,if running{p.success}else{p.sub}).flex_1().min_w_0()))
                    .child(if when_capture {
                        button(
                            "screenshot-now",
                            "立即截图",
                            true,
                            p,
                            c.listener(|s, _, _, c| {
                                let started = s.status.screenshot.borrow_mut().capture().is_ok();
                                if started {
                                    s.watch_completion(c);
                                }
                                c.notify();
                            }),
                        )
                        .into_any_element()
                    } else {
                        row()
                            .h(px(32.))
                            .px(px(11.))
                            .rounded(px(8.))
                            .bg(rgb(p.field))
                            .child(label("立即截图", 13., p.dim))
                            .into_any_element()
                    })
                    .child(button(
                        "screenshot-refresh",
                        "刷新状态",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            s.status.screenshot.borrow_mut().refresh();
                            s.key_error = None;
                            c.notify();
                        }),
                    )),
            )
            .when_some(
                self.key_error.or(error).filter(|err| err != &caption),
                |v, err| v.child(label(err, 12., p.danger)),
            );
        scroll_region(&self.scroll, content).id("screenshot-settings-viewport")
    }
}
