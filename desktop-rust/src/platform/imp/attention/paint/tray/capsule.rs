//! Visual-only preview. Only an explicit click dispatches the normal tray action.
//! The hidden top-level window also receives broadcasts that the message-only
//! clipboard listener cannot receive, even when there is nothing to preview.
use super::*;
const POLL: usize = 1;
const DWELL: Duration = Duration::from_millis(400);
const GRACE: Duration = Duration::from_millis(220);
const FADE: Duration = Duration::from_millis(140);
const MAX_ROWS: usize = 64;

thread_local! {
    static PREVIEW: RefCell<Preview> = RefCell::new(Preview::default());
}
static RESTART: OnceLock<u32> = OnceLock::new();

pub(super) fn sync(host: HWND, badges: &[Badge]) -> bool {
    PREVIEW.with_borrow_mut(|p| {
        if p.window.is_null() {
            p.window = create_preview();
        }
        p.host = host;
        p.reset();
        p.rows.clear();
        if p.window.is_null() || badges.len() < 2 {
            return false;
        }
        p.rows.extend(badges.iter().take(MAX_ROWS).cloned());
        unsafe {
            SetWindowTextW(p.window, tooltip(badges).as_ptr());
        }
        true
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
            p.reset();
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

fn rebuild(msg: u32) -> bool {
    matches!(msg, WM_THEMECHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE)
        || (msg != 0 && RESTART.get() == Some(&msg))
}

unsafe extern "system" fn preview_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if rebuild(msg) {
        let host = TRAY_HOST.load(Ordering::Acquire) as HWND;
        if !host.is_null() {
            unsafe {
                PostMessageW(host, REBUILD, 0, 0);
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
                WM_LBUTTONDOWN => {
                    p.pressed = true;
                    return 0;
                }
                WM_LBUTTONUP if p.pressed => {
                    p.reset();
                    post(Event::Toggle);
                    return 0;
                }
                WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_CANCELMODE | WM_CLOSE => {
                    p.reset();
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
    pressed: bool,
    motion: bool,
    dirty: bool,
    hovered: Option<i32>,
    wheel: i32,
}
impl Preview {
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
        self.pressed = false;
        self.hovered = None;
        self.wheel = 0;
    }

    fn poll(&mut self) -> bool {
        let Some(entered) = self.entered else {
            return false;
        };
        let mut anchor = RECT::default();
        let mut pt = POINT::default();
        let key = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.host,
            uID: 1,
            ..Default::default()
        };
        if unsafe { Shell_NotifyIconGetRect(&key, &mut anchor) < 0 || GetCursorPos(&mut pt) == 0 } {
            return false;
        }
        let now = Instant::now();
        let on_icon = unsafe { PtInRect(&anchor, pt) != 0 };
        let inside = self.layout.as_ref().is_some_and(|g| g.inside(pt));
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
        if opening {
            self.layout = Geometry::on_monitor(anchor, &self.rows);
            self.motion = motion_enabled();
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
        let hovered = if inside { g.ball(pt) } else { None };
        let moving = age < 0.75 || opacity < 1.;
        if self.dirty || moving || hovered != self.hovered {
            self.hovered = hovered;
            self.dirty = false;
            let Some(canvas) = g.render(&self.rows, age, hovered) else {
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
fn spring(t: f32) -> f32 {
    if t >= 1. {
        1.
    } else {
        let t = t.max(0.);
        1. - (-12. * t).exp() * (12. * t).cos()
    }
}

struct Geometry {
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
        #[link(name = "shcore")]
        unsafe extern "system" {
            fn GetDpiForMonitor(monitor: HMONITOR, kind: i32, x: *mut u32, y: *mut u32) -> i32;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut x, mut y) = (96, 96);
        unsafe {
            let m = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(m, &mut info) == 0 {
                return None;
            }
            GetDpiForMonitor(m, 0, &mut x, &mut y);
        }
        Self::place(
            anchor,
            info.rcWork,
            (x as f32 / 96.).clamp(1., 5.),
            rows,
            system_light(),
        )
    }

    fn place(a: RECT, w: RECT, scale: f32, rows: &[Badge], light: bool) -> Option<Self> {
        let diameter = if rows.iter().any(|b| b.count > 99) {
            32
        } else {
            24
        };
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

    fn render(&self, rows: &[Badge], age: f32, hover: Option<i32>) -> Option<Bitmap> {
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
            let badge = rows.get((self.first + i) as usize)?;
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
            let size = (0.8 + 0.2 * t) * if hover == Some(i) { 1.12 } else { 1. };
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
            c.label(
                bounds,
                &number(badge.count),
                (12. * size).round() as i32,
                bitmap::mix(bg, ink, alpha),
                true,
            );
        }
        // GDI text overwrites alpha. Restore the capsule mask and its shadow.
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
mod tests {
    use super::*;
    fn fixture() -> Vec<Badge> {
        [
            ("completion", 2, 0xe85991),
            ("attention", 1, 0x966500),
            ("extra", 109, 0x3b7ddd),
        ]
        .into_iter()
        .map(|(id, count, rgb)| Badge {
            id: id.into(),
            name: id.into(),
            count,
            rgb,
            pulse: false,
        })
        .collect()
    }
    #[test]
    fn capsule_is_offscreen_renderable_in_both_themes_and_high_dpi() {
        let rows = fixture();
        let anchor = RECT {
            left: 806,
            right: 830,
            top: 802,
            bottom: 825,
        };
        let work = RECT {
            left: 0,
            right: 960,
            top: 0,
            bottom: 800,
        };
        for light in [false, true] {
            for dpi in [1., 1.25, 1.5, 2.] {
                let g = Geometry::place(anchor, work, dpi, &rows, light).unwrap();
                let mut c = g.render(&rows, 1., None).unwrap();
                if let Some(dir) = std::env::var_os("DINGDONG_TRAY_QA_DIR") {
                    let (w, h) = (c.w as u32, c.h as u32);
                    let raw = c.pixels();
                    let png = RgbaImage::from_fn(w, h, |x, y| {
                        let [a, r, g, b] = raw[(y * w + x) as usize].to_be_bytes();
                        let straight =
                            |v: u8| ((v as u32 * 255) / (a as u32).max(1)).min(255) as u8;
                        image::Rgba([straight(r), straight(g), straight(b), a])
                    });
                    png.save(std::path::PathBuf::from(dir).join(format!("tray-{light}-{dpi}.png")))
                        .unwrap();
                }
                assert!(g.origin.y + c.h < anchor.top);
                assert_eq!(g.max, 0);
                let raw = c.pixels();
                assert_eq!(raw[0], 0);
                assert!(raw.contains(&(if light { 0xffffffff } else { 0xff293840 })));
                for badge in &rows {
                    assert!(raw.contains(&(0xff000000 | badge.rgb)));
                }
                assert!(raw.iter().all(|px| {
                    let [a, r, g, b] = px.to_be_bytes();
                    a >= r.max(g).max(b)
                }));
            }
        }
    }
    #[test]
    fn capsule_keeps_overflow_scrollable_on_all_edges() {
        let rows: Vec<_> = fixture().into_iter().cycle().take(64).collect();
        let work = RECT {
            left: 0,
            right: 800,
            top: 0,
            bottom: 600,
        };
        for (x, y, dx, dy) in [
            (-30, 300, -1, 0),
            (810, 200, 1, 0),
            (240, -32, 0, -1),
            (240, 602, 0, 1),
        ] {
            let a = RECT {
                left: x,
                right: x + 20,
                top: y,
                bottom: y + 20,
            };
            let mut g = Geometry::place(a, work, 1., &rows, true).unwrap();
            assert_eq!((g.slide.x, g.slide.y), (dx, dy));
            assert!(g.max > 0);
            let center = |row: i32| POINT {
                x: g.origin.x + 12 + g.width() / 2,
                y: g.origin.y + 10 + g.width() / 2 + row * (g.diameter + 6),
            };
            assert_eq!(g.ball(center(-1)), None);
            assert_eq!(g.ball(center(0)), Some(0));
            assert_eq!(g.ball(center(g.visible)), None);
            g.first = g.max;
            assert_eq!(g.first + g.visible, 64);
            let c = g.render(&rows, 1., Some(0)).unwrap();
            assert!(
                g.origin.y >= 0
                    && g.origin.x >= 0
                    && g.origin.x + c.w <= 800
                    && g.origin.y + c.h <= 600
            );
        }
    }
}
