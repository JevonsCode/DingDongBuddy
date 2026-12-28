use super::{
    config::Config,
    model::{self, Action, Message},
    monitor::Selected,
};
use crate::{design::*, store::Store};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use std::rc::Rc;
pub(super) struct Overlay {
    sel: Option<Selected>,
    conf: Config,
    store: Rc<Store>,
    appearance: Appearance,
    follow: Entity<InputState>,
    result: String,
    history: Vec<Message>,
    last_prompt: String,
    error: String,
    job: u64,
    agent: Option<ureq::Agent>,
    expanded: bool,
}
pub(super) fn position(w: &mut Window, sel: &Selected, expanded: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_STYLE, GetWindowLongPtrW, HWND_TOPMOST, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_CAPTION, WS_POPUP,
            WS_THICKFRAME,
        };
        let scale = sel.dpi.max(96) as f64 / 96.;
        let (width, height) = if expanded { (480., 460.) } else { (394., 58.) };
        let box_at = sel.anchor.fit(
            sel.work,
            (width * scale).round() as _,
            (height * scale).round() as _,
            (8. * scale).round() as _,
        );
        let hwnd = crate::platform::hwnd(w);
        if !hwnd.is_null() {
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                let borderless = (style & !(WS_CAPTION | WS_THICKFRAME)) | WS_POPUP;
                if style != borderless {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, borderless as isize);
                }
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    box_at.left,
                    box_at.top,
                    box_at.right - box_at.left,
                    box_at.bottom - box_at.top,
                    SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                if expanded {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (w, sel, expanded);
}
impl Overlay {
    pub fn new(
        sel: Selected,
        conf: Config,
        store: Rc<Store>,
        appearance: Appearance,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Self {
        let follow = c.new(|cx| InputState::new(w, cx).placeholder(crate::locale::ui("继续追问…")));
        c.subscribe_in(&follow, w, |s, _, event: &InputEvent, w, c| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                s.follow_up(w, c);
            }
        })
        .detach();
        Self {
            sel: Some(sel),
            conf,
            store,
            appearance,
            follow,
            result: String::new(),
            history: Vec::new(),
            last_prompt: String::new(),
            error: String::new(),
            job: 0,
            agent: None,
            expanded: false,
        }
    }
    fn cancel(&mut self) {
        self.job = self.job.wrapping_add(1);
        if let Some(agent) = self.agent.take() {
            agent.shutdown();
        }
    }
    pub fn clear(&mut self, c: &mut Context<Self>) {
        self.cancel();
        self.sel = None;
        self.result.clear();
        self.history.clear();
        self.error.clear();
        self.last_prompt.clear();
        self.expanded = false;
        c.notify();
    }
    pub fn present(
        &mut self,
        sel: Selected,
        conf: Config,
        store: Rc<Store>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        self.clear(c);
        self.follow.update(c, |input, c| input.set_value("", w, c));
        self.conf = conf;
        self.store = store;
        position(w, &sel, false);
        self.sel = Some(sel);
        c.notify();
    }
    pub(super) fn dismiss(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.clear(c);
        self.follow.update(c, |s, c| s.set_value("", w, c));
        crate::platform::hide(w);
    }
    fn action(&mut self, action: Action, w: &mut Window, c: &mut Context<Self>) {
        let Some(sel) = &self.sel else {
            return;
        };
        if self.agent.is_some() {
            return;
        }
        let prompt = action.prompt(&sel.text, &self.conf.target_language);
        self.history.clear();
        self.result.clear();
        self.request(prompt, w, c);
    }
    fn follow_up(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.agent.is_some() || self.result.is_empty() {
            return;
        }
        let prompt = self.follow.read(c).value().trim().to_owned();
        if prompt.is_empty() || prompt.chars().count() > 4000 {
            return;
        }
        self.follow.update(c, |input, c| input.set_value("", w, c));
        self.request(prompt, w, c);
    }
    fn request(&mut self, prompt: String, w: &mut Window, c: &mut Context<Self>) {
        self.cancel();
        let Some(sel) = &self.sel else {
            return;
        };
        self.expanded = true;
        self.last_prompt = prompt.clone();
        self.error.clear();
        position(w, sel, true);
        let conf = self.conf.clone();
        let token = match conf.token(&self.store) {
            Ok(t) => t,
            Err(_) => {
                self.error = "无法读取已保存的 API Token。".into();
                c.notify();
                return;
            }
        };
        let history = self.history.clone();
        let agent = model::agent(&conf);
        self.agent = Some(agent.clone());
        let job = self.job;
        c.spawn(async move |v, c| {
            let result = c
                .background_executor()
                .spawn(async move { model::complete(agent, &conf, token, &history, &prompt) })
                .await;
            let _ = v.update(c, |s, c| {
                if s.job != job {
                    return;
                }
                s.agent = None;
                match result {
                    Ok(txt) => {
                        model::remember(&mut s.history, &s.last_prompt, &txt);
                        s.result = txt;
                    }
                    Err(e) => {
                        s.error = e.to_string();
                    }
                }
                c.notify();
            });
        })
        .detach();
        c.notify();
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl Render for Overlay {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let active = self.sel.is_some();
        let busy = self.agent.is_some();
        let dpi = w.scale_factor().max(1.0);
        #[cfg(windows)]
        let actual = {
            let mut r = windows_sys::Win32::Foundation::RECT::default();
            let hwnd = crate::platform::hwnd(w);
            if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut r) }
                != 0
            {
                Some((
                    (r.right - r.left) as f32 / dpi,
                    (r.bottom - r.top) as f32 / dpi,
                ))
            } else {
                None
            }
        };
        #[cfg(not(windows))]
        let actual: Option<(f32, f32)> = None;
        let preferred = if self.expanded {
            (480., 460.)
        } else {
            (394., 58.)
        };
        let (width, height) = actual.unwrap_or(preferred);
        let mut buttons = row().w_full().min_w_0().flex_none().gap(px(6.));
        buttons = buttons.child(
            button(
                "selection-copy",
                "复制",
                false,
                p,
                c.listener(|s, _, w, c| {
                    if s.agent.is_none()
                        && let Some(sel) = &s.sel
                    {
                        c.write_to_clipboard(ClipboardItem::new_string(sel.text.clone()));
                        s.dismiss(w, c);
                    }
                }),
            )
            .flex_1()
            .min_w_0()
            .when(busy, |b| b.opacity(0.45)),
        );
        for (id, title, action) in [
            ("translate", "翻译", Action::Translate),
            ("explain", "解释", Action::Explain),
            ("polish", "润色", Action::Polish),
        ] {
            buttons = buttons.child(
                button(
                    id,
                    title,
                    false,
                    p,
                    c.listener(move |s, _, w, c| s.action(action, w, c)),
                )
                .flex_1()
                .min_w_0()
                .when(busy, |b| b.opacity(0.45))
                .tooltip(|w, c| {
                    gpui_component::tooltip::Tooltip::new(crate::locale::ui(
                        "点击后将选中文本发送至已配置模型",
                    ))
                    .build(w, c)
                }),
            );
        }
        buttons = buttons.child(button(
            "selection-close",
            "×",
            false,
            p,
            c.listener(|s, _, w, c| s.dismiss(w, c)),
        ));
        let mut panel = column()
            .w(px(width.min(preferred.0)))
            .h(px(height.min(preferred.1)))
            .min_h_0()
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgb(p.border))
            .rounded(px(10.))
            .p(px(8.))
            .gap(px(8.))
            .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                if e.keystroke.key == "escape" {
                    c.stop_propagation();
                    s.dismiss(w, c);
                }
            }));
        if active {
            panel = panel.child(buttons);
        }
        if active && self.expanded {
            panel = panel.child(
                column()
                    .flex_none()
                    .gap(px(4.))
                    .px(px(6.))
                    .child(label(
                        if self.conf.local() {
                            "本机模型"
                        } else {
                            "已配置的云端模型"
                        },
                        11.,
                        p.sub,
                    ))
                    .child(
                        label(
                            SharedString::from(
                                self.sel
                                    .as_ref()
                                    .map(|sel| sel.text.clone())
                                    .unwrap_or_default(),
                            ),
                            12.,
                            p.sub,
                        )
                        .line_clamp(2),
                    ),
            );
            let status = if busy { "正在处理…" } else { "" };
            let mut result = column()
                .id("selection-result")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .gap(px(8.))
                .p(px(6.));
            if !status.is_empty() {
                result = result
                    .child(label(status, 13., p.sub))
                    .child(row().child(button(
                        "selection-cancel",
                        "取消",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            s.cancel();
                            c.notify();
                        }),
                    )));
            } else if self.error.is_empty()
                && self.result.is_empty()
                && !self.last_prompt.is_empty()
            {
                result = result.child(row().child(button(
                    "selection-retry-cancel",
                    "已取消 · 重试",
                    false,
                    p,
                    c.listener(|s, _, w, c| s.request(s.last_prompt.clone(), w, c)),
                )));
            }
            if !self.error.is_empty() {
                result = result
                    .child(label(self.error.clone(), 13., p.danger))
                    .child(button(
                        "selection-retry",
                        "重试",
                        false,
                        p,
                        c.listener(|s, _, w, c| s.request(s.last_prompt.clone(), w, c)),
                    ));
            }
            if !busy && self.error.is_empty() && !self.result.is_empty() {
                result = result.child(label(SharedString::from(self.result.clone()), 14., p.ink));
            }
            panel = panel.child(result);
            if !busy && !self.result.is_empty() {
                panel = panel
                    .child(row().child(button(
                        "selection-copy-output",
                        "复制结果",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            c.write_to_clipboard(ClipboardItem::new_string(s.result.clone()))
                        }),
                    )))
                    .child(
                        row()
                            .min_w_0()
                            .gap(px(6.))
                            .child(div().flex_1().child(Input::new(&self.follow)))
                            .child(button(
                                "selection-follow",
                                "发送",
                                true,
                                p,
                                c.listener(|s, _, w, c| s.follow_up(w, c)),
                            )),
                    );
            }
        }
        panel
    }
}
