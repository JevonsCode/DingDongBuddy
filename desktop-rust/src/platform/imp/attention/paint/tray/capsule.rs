//! Visual-only preview. Only an explicit click dispatches the normal tray action.
//! The hidden top-level window also receives broadcasts that the message-only
//! clipboard listener cannot receive, even when there is nothing to preview.
use super::*;
mod count;
mod motion;
use count::Count;
use motion::{Hover, spring};
const POLL: usize = 1;
const DWELL: Duration = Duration::from_millis(400);
const GRACE: Duration = Duration::from_millis(220);
const FADE: Duration = Duration::from_millis(140);
const MAX_ROWS: usize = 64;

thread_local! {
    static PREVIEW: RefCell<Preview> = RefCell::new(Preview::default());
}
static RESTART: OnceLock<u32> = OnceLock::new();

pub(super) fn sync(host: HWND, badges: &[Badge]) {
    PREVIEW.with_borrow_mut(|p| {
        if p.window.is_null() {
            p.window = create_preview();
        }
        if p.host != host || badges.len() < 2 {
            p.reset();
        }
        p.host = host;
        p.rows.clear();
        if p.window.is_null() {
            return;
        }
        unsafe {
            SetWindowTextW(p.window, tooltip(badges).as_ptr());
        }
        if badges.len() >= 2 {
            p.rows.extend(badges.iter().take(MAX_ROWS).cloned());
            // Reflow on the next tick, keeping the dwell time and scroll offset.
            p.relayout = p.shown.is_some();
        }
    })
}

pub(super) fn shutdown() {
    let mut p = PREVIEW.take();
    p.reset();
    if !p.window.is_null() {
        unsafe {
            DestroyWindow(p.window);
        }
    }
}

pub(in crate::platform::imp) fn tray_pointer(hover: bool) {
    PREVIEW.with(|cell| {
        let Ok(mut p) = cell.try_borrow_mut() else {
            return;
        };
        if !hover {
            p.dismiss();
        } else if p.rows.len() >= 2
            && p.entered.is_none()
            && unsafe { SetTimer(p.window, POLL, 50, None) != 0 }
        {
            p.entered = Some(Instant::now());
        }
    });
}

fn create_preview() -> HWND {
    unsafe {
        RESTART.get_or_init(|| RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let name = wide("DingDong.PureRust.TrayPreview");
        let wc = WNDCLASSW {
            hInstance: GetModuleHandleW(null()),
            lpfnWndProc: Some(preview_proc),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            name.as_ptr(),
            wide("DingDong").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            wc.hInstance,
            null(),
        )
    }
}

fn refresh_message(msg: u32, w: WPARAM) -> Option<u32> {
    if msg == WM_DPICHANGED {
        // Moving the layered window onto the new monitor may synchronously
        // report the DPI we just used. Recheck the icon size, but don't
        // invalidate the animation or the freshly measured hover layout.
        return Some(PREVIEW.with(|cell| {
            let Ok(p) = cell.try_borrow() else {
                return WAKE;
            };
            let reported = (w & 0xffff) as u32;
            if p.layout
                .as_ref()
                .is_some_and(|g| (g.scale * 96.).round() as u32 == reported)
            {
                WAKE
            } else {
                REBUILD
            }
        }));
    }
    (matches!(msg, WM_THEMECHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE)
        || (msg != 0 && RESTART.get() == Some(&msg)))
    .then_some(REBUILD)
}

unsafe extern "system" fn preview_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(request) = refresh_message(msg, w) {
        let host = TRAY_HOST.load(Ordering::Acquire) as HWND;
        if !host.is_null() {
            unsafe {
                PostMessageW(host, request, 0, 0);
            }
        }
        return 0;
    }
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as isize;
    }
    PREVIEW.with(|cell| {
        if let Ok(mut p) = cell.try_borrow_mut()
            && window == p.window
        {
            match msg {
                WM_TIMER if w == POLL => {
                    if !p.poll() {
                        p.reset();
                    }
                    return 0;
                }
                WM_NCHITTEST => {
                    let point = POINT {
                        x: l as i16 as i32,
                        y: (l >> 16) as i16 as i32,
                    };
                    return if p.layout.as_ref().is_some_and(|v| v.inside(point)) {
                        HTCLIENT as isize
                    } else {
                        HTTRANSPARENT as isize
                    };
                }
                WM_MOUSEWHEEL => {
                    p.wheel += (w >> 16) as i16 as i32;
                    let steps = p.wheel / 120;
                    p.wheel %= 120;
                    if let Some(layout) = &mut p.layout {
                        layout.first = (layout.first - steps).clamp(0, layout.max);
                        p.dirty = true;
                    }
                    return 0;
                }
                WM_LBUTTONDOWN if p.shown.is_some() => {
                    // A quick drag out and release may happen between polls.
                    // Track departure without capturing the desktop pointer.
                    let mut leave = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        TrackMouseEvent(&mut leave);
                    }
                    p.pressed = true;
                    return 0;
                }
                LEAVE | WM_CAPTURECHANGED => {
                    p.pressed = false;
                    return 0;
                }
                WM_LBUTTONUP if p.pressed => {
                    p.dismiss();
                    post(Event::Toggle);
                    return 0;
                }
                WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_CANCELMODE | WM_CLOSE => {
                    p.dismiss();
                    return 0;
                }
                _ => {}
            }
        }
        unsafe { DefWindowProcW(window, msg, w, l) }
    })
}

#[derive(Default)]
struct Preview {
    host: HWND,
    window: HWND,
    rows: Vec<Badge>,
    entered: Option<Instant>,
    left: Option<Instant>,
    shown: Option<Instant>,
    layout: Option<Geometry>,
    anchor: Option<[i32; 4]>,
    pressed: bool,
    motion: bool,
    dirty: bool,
    hover: Hover,
    relayout: bool,
    dismissed: bool,
    wheel: i32,
}
impl Preview {
    fn dismiss(&mut self) {
        if self.entered.is_some() {
            self.dismissed = true;
            self.pressed = false;
            self.shown = None;
            self.layout = None;
            unsafe {
                ShowWindow(self.window, SW_HIDE);
            }
        }
    }
    fn reset(&mut self) {
        if self.entered.take().is_some() {
            unsafe {
                KillTimer(self.window, POLL);
                ShowWindow(self.window, SW_HIDE);
            }
        }
        self.left = None;
        self.shown = None;
        self.layout = None;
        self.anchor = None;
        self.pressed = false;
        self.hover = Hover::default();
        self.relayout = false;
        self.dismissed = false;
        self.dirty = false;
        self.wheel = 0;
    }

    fn poll(&mut self) -> bool {
        let Some(anchor) = dpi::icon_anchor(self.host) else {
            return false;
        };
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) == 0 } {
            return false;
        }
        let pressed = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .into_iter()
            .any(|key| unsafe { GetAsyncKeyState(key as i32) } < 0);
        self.update(Instant::now(), anchor, pt, pressed, |a, rows| {
            Some((Geometry::on_monitor(a, rows)?, motion_enabled()))
        })
    }

    fn update(
        &mut self,
        now: Instant,
        anchor: RECT,
        pt: POINT,
        pressed: bool,
        layout: impl FnOnce(RECT, &[Badge]) -> Option<(Geometry, bool)>,
    ) -> bool {
        let Some(entered) = self.entered else {
            return false;
        };
        let on_icon = unsafe { PtInRect(&anchor, pt) != 0 };
        let inside = self.layout.as_ref().is_some_and(|g| g.inside(pt));
        if !inside {
            self.pressed = false;
        }
        if !inside && pressed && !self.dismissed {
            self.dismiss();
        }
        if self.dismissed {
            return on_icon;
        }
        let mut opacity = 1.;
        if !inside && !on_icon {
            if self.shown.is_none() {
                return false;
            }
            let away = now.duration_since(*self.left.get_or_insert(now));
            if away >= GRACE {
                if !self.motion || away >= GRACE + FADE {
                    return false;
                }
                opacity = 1. - (away - GRACE).as_secs_f32() / FADE.as_secs_f32();
                self.dirty = true;
            }
        } else if self.left.take().is_some() {
            self.dirty = true;
        }
        if now.duration_since(entered) < DWELL {
            return true;
        }
        let opening = self.shown.is_none();
        let rect = [anchor.left, anchor.top, anchor.right, anchor.bottom];
        let moved = self.anchor != Some(rect);
        if opening || self.relayout || moved {
            let first = self.layout.as_ref().map_or(0, |g| g.first);
            let Some((mut geo, motion)) = layout(anchor, &self.rows) else {
                return false;
            };
            geo.first = first.min(geo.max);
            if moved && !self.host.is_null() {
                unsafe { PostMessageW(self.host, WAKE, 0, 0) };
            }
            self.anchor = Some(rect);
            self.layout = Some(geo);
            // A new count invalidates the glyph cache, not pointer motion.
            if opening || motion != self.motion {
                self.hover = Hover::default();
            }
            self.relayout = false;
            self.motion = motion;
            self.dirty = true;
        }
        let Some(g) = &self.layout else {
            return false;
        };
        let age = if self.motion {
            now.duration_since(*self.shown.get_or_insert(now))
                .as_secs_f32()
        } else {
            self.shown = Some(now);
            1.
        };
        let hovered = g.ball(pt).map(|i| (g.first + i) as usize);
        let changed = self.hover.update(hovered, age, self.motion);
        let moving = age < 0.75 || opacity < 1. || self.hover.moving(age);
        if self.dirty || moving || changed {
            self.dirty = false;
            let Some(canvas) = g.render(&self.rows, age, &self.hover) else {
                return false;
            };
            let alpha = (255. * opacity * ease(age / 0.14)).round() as u8;
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let size = SIZE {
                cx: canvas.w,
                cy: canvas.h,
            };
            let mut position = g.origin;
            let slide = (8. * g.scale * (1. - spring(age / 0.46))).round() as i32;
            position.x += g.slide.x * slide;
            position.y += g.slide.y * slide;
            unsafe {
                if UpdateLayeredWindow(
                    self.window,
                    null_mut(),
                    &position,
                    &size,
                    canvas.dc,
                    &POINT::default(),
                    0,
                    &blend,
                    ULW_ALPHA,
                ) == 0
                {
                    return false;
                }
                if opening {
                    ShowWindow(self.window, SW_SHOWNOACTIVATE);
                }
                if SetTimer(self.window, POLL, if moving { 16 } else { 50 }, None) == 0 {
                    return false;
                }
            }
            // One final draw settles every ball and restores the idle 50 ms
            // pointer poll, even when a busy thread skipped the final frame.
            self.dirty = moving;
        }
        true
    }
}

fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

struct Geometry {
    counts: Vec<std::cell::OnceCell<Option<Count>>>,
    origin: POINT,
    slide: POINT,
    scale: f32,
    diameter: i32,
    visible: i32,
    first: i32,
    max: i32,
    light: bool,
}
impl Geometry {
    fn on_monitor(anchor: RECT, rows: &[Badge]) -> Option<Self> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let m = unsafe { MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST) };
        if unsafe { GetMonitorInfoW(m, &mut info) } == 0 {
            return None;
        }
        let x = dpi::tray_dpi(Some(m)).unwrap_or(96);
        Self::place(
            anchor,
            info.rcWork,
            (x as f32 / 96.).clamp(1., 5.),
            rows,
            system_light(),
        )
    }

    fn place(a: RECT, w: RECT, scale: f32, rows: &[Badge], light: bool) -> Option<Self> {
        let digits = rows
            .iter()
            .map(|b| b.count.checked_ilog10().unwrap_or(0) as i32 + 1)
            .max()
            .unwrap_or(1);
        let diameter = 24.max(digits * 8 + 8);
        let pitch = diameter + 6;
        let max_view = (((w.bottom - w.top) as f32 / scale) as i32 - 46) / pitch;
        let visible = max_view.min(rows.len() as i32);
        if visible < 1 {
            return None;
        }
        let px = |v: i32| (v as f32 * scale).round() as i32;
        let (width, height, gap) = (px(diameter + 40), px(34 + visible * pitch), px(6));
        if width + 2 * gap > w.right - w.left || height + 2 * gap > w.bottom - w.top {
            return None;
        }
        let (cx, cy) = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
        let (x, y, dx, dy) = if cx < w.left {
            (a.right + gap, cy - height / 2, -1, 0)
        } else if cx >= w.right {
            (a.left - gap - width, cy - height / 2, 1, 0)
        } else if cy < w.top
            || (a.top - height - gap < w.top + gap && a.bottom + height + 2 * gap <= w.bottom)
        {
            (a.right - width, a.bottom + gap, 0, -1)
        } else {
            (a.right - width, a.top - gap - height, 0, 1)
        };
        let origin = POINT {
            x: x.clamp(w.left + gap, w.right - width - gap),
            y: y.clamp(w.top + gap, w.bottom - height - gap),
        };
        Some(Self {
            counts: (0..rows.len())
                .map(|_| std::cell::OnceCell::new())
                .collect(),
            origin,
            slide: POINT { x: dx, y: dy },
            scale,
            diameter,
            visible,
            first: 0,
            max: rows.len() as i32 - visible,
            light,
        })
    }
    fn width(&self) -> i32 {
        self.diameter + 16
    }
    fn height(&self) -> i32 {
        10 + self.visible * (self.diameter + 6)
    }
    fn inside(&self, p: POINT) -> bool {
        let x = (p.x - self.origin.x) as f32 / self.scale - 12.;
        let y = (p.y - self.origin.y) as f32 / self.scale - 10.;
        let r = self.width() as f32 / 2.;
        (x - r).hypot(y - y.clamp(r, self.height() as f32 - r)) <= r
    }
    fn ball(&self, p: POINT) -> Option<i32> {
        let x = (p.x - self.origin.x) as f32 / self.scale - 12. - self.width() as f32 / 2.;
        let y = (p.y - self.origin.y) as f32 / self.scale - 10. - self.width() as f32 / 2.;
        let pitch = (self.diameter + 6) as f32;
        let row = (y / pitch).round();
        ((0..self.visible).contains(&(row as i32))
            && x.hypot(y - row * pitch) <= self.diameter as f32 / 2.)
            .then_some(row as i32)
    }

    fn render(&self, rows: &[Badge], age: f32, hover: &Hover) -> Option<Bitmap> {
        let px = |v: i32| (v as f32 * self.scale).round() as i32;
        let (w, h) = (self.width(), self.height());
        let mut c = Bitmap::new(px(w + 24), px(h + 24), self.scale)?;
        let (bg, edge) = if self.light {
            (0xffffff, 0xd0d0cc)
        } else {
            (0x293840, 0x445761)
        };
        // The final pass clips the full background to a capsule; an inset
        // square fill would leave a seam when the DPI rounds the bounds.
        c.pixels().fill(bg);
        let pitch = self.diameter + 6;
        for i in 0..self.visible {
            let index = (self.first + i) as usize;
            let badge = rows.get(index)?;
            let rank = if self.slide.y > 0 {
                self.visible - 1 - i
            } else {
                i
            };
            let since = age - 0.035 * rank.min(8) as f32;
            if since <= 0. {
                continue;
            }
            let t = spring(since / 0.46);
            let offset = (10. * (1. - t)).round() as i32;
            let cx = 12 + w / 2 + self.slide.x * offset;
            let cy = 10 + w / 2 + i * pitch + self.slide.y * offset;
            // Even two transitioning rows share only six logical pixels of gap.
            let size =
                ((0.8 + 0.2 * t) * hover.scale(index, age)).min(1. + 6. / self.diameter as f32);
            let r = (self.diameter as f32 * size / 2.).round() as i32;
            let bounds = Area(cx - r, cy - r, cx + r, cy + r);
            let alpha = ease(since / 0.14);
            c.fill(bounds, r as f32, bitmap::mix(bg, badge.rgb, alpha));
            let [_, r, g, b] = badge.rgb.to_be_bytes();
            let ink = if 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32 >= 155. {
                0x181c20
            } else {
                0xffffff
            };
            let count = self
                .counts
                .get(index)?
                .get_or_init(|| Count::new(badge.count, self.scale))
                .as_ref()?;
            count.draw(&mut c, (cx, cy), size, bitmap::mix(bg, ink, alpha));
        }
        // Apply the capsule mask and its shadow.
        let r = w as f32 / 2.;
        let width = c.w as usize;
        for (i, pixel) in c.pixels().iter_mut().enumerate() {
            let x = ((i % width) as f32 + 0.5) / self.scale - 12. - r;
            let y = ((i / width) as f32 + 0.5) / self.scale - 10.;
            let d = x.hypot(y - y.clamp(r, h as f32 - r)) - r;
            if d <= -1. {
                *pixel |= 0xff000000;
                continue;
            }
            let color = bitmap::mix(*pixel, edge, (d + 1.).clamp(0., 1.));
            let opacity = (0.5 - d * self.scale).clamp(0., 1.);
            let shadow = 0.15 * (1. - d.max(0.) / 6.).max(0.).powi(2);
            let alpha = ((opacity + (1. - opacity) * shadow) * 255.).round() as u32;
            *pixel = alpha << 24 | bitmap::mix(0, color, opacity);
        }
        Some(c)
    }
}

#[cfg(test)]
mod tests;
