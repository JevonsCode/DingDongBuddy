//! One notification window on the existing Win32 tray thread. Producers only
//! update the latest snapshot and wake that thread. No second desktop alert.
use super::*;
use state::{Action, Body, Card, STATE, State};
use std::{
    cell::RefCell,
    sync::MutexGuard,
    time::{Duration, Instant},
};
use windows_sys::Win32::Graphics::Gdi::*;

mod paint;
mod state;
pub(super) use paint::tray::tray_pointer;

pub(super) const WAKE: u32 = WM_APP + 22;
pub(super) const REBUILD: u32 = WM_APP + 23;
const LEAVE: u32 = 0x02a3; // WM_MOUSELEAVE
const TIMER: usize = 1;
const LIFETIME: Duration = Duration::from_secs(9);
const UNDO_LIFETIME: Duration = Duration::from_secs(6);

fn copy(zh: &'static str, en: &'static str, es: &'static str) -> &'static str {
    match crate::locale::language_code() {
        "zh" => zh,
        "es" => es,
        _ => en,
    }
}

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn update(edit: impl FnOnce(&mut State) -> bool) {
    let changed = edit(&mut state());
    let host = TRAY_HOST.load(Ordering::Acquire) as HWND;
    if changed && !host.is_null() {
        unsafe { PostMessageW(host, WAKE, 0, 0) };
    }
}

pub(crate) fn set_tray_idle(value: TrayIdle) {
    update(|s| {
        let changed = std::mem::replace(&mut s.idle, value) != value;
        // Store the latest fallback even while a notification owns the icon.
        changed && s.tray.badges.is_empty()
    });
}

pub fn set_tray_state(value: crate::store::tray::TrayState) {
    update(|s| {
        if s.tray == value {
            return false;
        }
        s.tray = value;
        true
    });
}

pub fn set_card_dark(dark: bool) {
    update(|s| std::mem::replace(&mut s.dark, dark) != dark && s.card.is_some());
}

pub fn dismiss_activity(id: i64) {
    update(|s| s.dismiss(id));
}

pub fn snoozed_activity(id: i64) {
    update(|s| s.snoozed(id));
}

pub fn pending_undo_id() -> Option<i64> {
    state()
        .card
        .as_ref()
        .filter(|card| matches!(card.body, Body::Snoozed))
        .map(|card| card.id)
}

pub(super) fn deliver(event: &crate::store::reminders::Delivered) {
    update(|s| s.present(event));
}

thread_local! {
    static SURFACE: RefCell<Surface> = RefCell::new(Surface::default());
}

pub(super) fn refresh(host: HWND, rebuild: bool) -> bool {
    SURFACE.with(|ui| {
        if let Ok(mut ui) = ui.try_borrow_mut() {
            if rebuild {
                ui.tray.stop();
            }
            ui.refresh(host);
            return ui.tray.installed();
        }
        false
    })
}

pub(super) fn shutdown() {
    SURFACE.with(|ui| {
        let hwnd = {
            let mut surface = ui.borrow_mut();
            surface.tray.shutdown();
            surface.hwnd
        };
        if !hwnd.is_null() {
            unsafe { DestroyWindow(hwnd) };
        }
    });
}

#[derive(Default)]
struct Surface {
    hwnd: HWND,
    layout: Option<paint::Layout>,
    revision: u64,
    tray: paint::tray::Indicator,
    dark: bool,
    deadline: Option<Instant>,
    hover: Option<Action>,
    pressed: Option<Action>,
}

impl Surface {
    fn refresh(&mut self, host: HWND) {
        let (tray, idle, revision, card, dark) = {
            let s = state();
            (s.tray.clone(), s.idle, s.revision, s.card.clone(), s.dark)
        };
        self.tray.refresh(host, tray, idle);
        if self.revision == revision && self.dark == dark {
            return;
        }
        let replacement = self.revision != revision;
        self.revision = revision;
        self.dark = dark;
        self.pressed = None;
        self.hover = None;
        let Some(card) = card else {
            self.hide();
            return;
        };
        if self.hwnd.is_null() {
            self.hwnd = create();
        }
        if self.hwnd.is_null() {
            return;
        }
        if replacement {
            let ttl = if matches!(card.body, Body::Snoozed) {
                UNDO_LIFETIME
            } else {
                LIFETIME
            };
            if self.deadline.is_none() || !card.silent_update {
                self.deadline = Some(Instant::now() + ttl);
            }
            self.layout = paint::Layout::new(&card);
        }
        if !self.draw(&card) {
            self.expire();
            return;
        }
        unsafe {
            // Show without stealing the application the person is typing in.
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if SetTimer(self.hwnd, TIMER, 300, None) == 0 {
                self.expire();
            }
        }
    }

    fn draw(&self, card: &Card) -> bool {
        self.layout
            .as_ref()
            .is_some_and(|layout| layout.paint(self.hwnd, card, self.hover, self.dark))
    }

    fn hide(&mut self) {
        self.layout = None;
        self.deadline = None;
        self.hover = None;
        self.pressed = None;
        if !self.hwnd.is_null() {
            unsafe {
                KillTimer(self.hwnd, TIMER);
                ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn expire(&mut self) {
        state().activate(self.revision, Action::Close);
        self.hide();
    }

    fn mouse(&mut self, msg: u32, pos: LPARAM) {
        let Some(layout) = self.layout.as_ref() else {
            return;
        };
        if self.deadline.is_some_and(|at| Instant::now() >= at) {
            self.expire();
            return;
        }
        let target = layout.hit(pos);
        match msg {
            WM_LBUTTONDOWN => self.pressed = target,
            WM_LBUTTONUP => {
                let Some(action) = self.pressed.take().filter(|a| Some(*a) == target) else {
                    return;
                };
                let result = state().activate(self.revision, action);
                self.hide();
                if let Some(event) = result {
                    post(event);
                }
            }
            WM_MOUSEMOVE | LEAVE => {
                let next = if msg == LEAVE {
                    self.pressed = None;
                    None
                } else {
                    target
                };
                if next == self.hover {
                    return;
                }
                self.hover = next;
                if next.is_some() {
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut tracking) };
                }
                let s = state();
                let card = s.card.clone().filter(|_| s.revision == self.revision);
                drop(s);
                if let Some(card) = card {
                    self.draw(&card);
                }
            }
            _ => {}
        }
    }
}

fn create() -> HWND {
    unsafe {
        let class = wide("DingDong.PureRust.Attention");
        let module = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            class.as_ptr(),
            wide("DingDong").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    }
}

unsafe extern "system" fn window_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | LEAVE | WM_CLOSE | WM_TIMER | WM_PRINT
        | WM_PRINTCLIENT => {
            SURFACE.with(|ui| {
                // Window APIs can send synchronous messages during a repaint.
                let Ok(mut ui) = ui.try_borrow_mut() else {
                    return;
                };
                if ui.hwnd != h {
                    return;
                }
                match msg {
                    WM_CLOSE => ui.expire(),
                    WM_PRINT | WM_PRINTCLIENT => {
                        let s = state();
                        let card = s.card.clone().filter(|_| s.revision == ui.revision);
                        drop(s);
                        if let (Some(layout), Some(card)) = (&ui.layout, card) {
                            layout.print(w as HDC, &card, ui.hover, ui.dark);
                        }
                    }
                    WM_TIMER
                        if w == TIMER && ui.deadline.is_some_and(|at| Instant::now() >= at) =>
                    {
                        ui.expire()
                    }
                    WM_TIMER => {}
                    _ => ui.mouse(msg, l),
                }
            });
            0
        }
        _ => unsafe { DefWindowProcW(h, msg, w, l) },
    }
}
