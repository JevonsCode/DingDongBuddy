//! One layout in logical pixels for rendering and hit testing.
use super::*;
use crate::design::{Palette, palette};
mod bitmap;
use bitmap::Bitmap;

#[derive(Clone, Copy)]
struct Area(i32, i32, i32, i32);

const OPEN: Area = Area(236, 96, 338, 128);
const LATER: Area = Area(124, 96, 228, 128);
const CLOSE: Area = Area(317, 16, 347, 46);
const UNDO: Area = Area(222, 22, 308, 54);

pub(super) struct Layout {
    position: POINT,
    scale: f32,
    size: SIZE,
    snoozed: bool,
}

impl Layout {
    pub fn new(card: &Card) -> Option<Self> {
        let snoozed = matches!(card.body, Body::Snoozed);
        let height = if snoozed { 76 } else { 150 };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut dpi_x = 96;
        let mut dpi_y = 96;
        unsafe {
            #[link(name = "shcore")]
            unsafe extern "system" {
                fn GetDpiForMonitor(monitor: HMONITOR, kind: i32, x: *mut u32, y: *mut u32) -> i32;
            }
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return None;
            }
            GetDpiForMonitor(monitor, 0, &mut dpi_x, &mut dpi_y);
        }
        let work = info.rcWork;
        let scale = (dpi_x as f32 / 96.)
            .clamp(1., 5.)
            .min((work.right - work.left) as f32 / 370.)
            .min((work.bottom - work.top) as f32 / (height + 8) as f32);
        if scale < 0.75 {
            return None;
        }
        let size = SIZE {
            cx: (362. * scale).round() as i32,
            cy: (height as f32 * scale).round() as i32,
        };
        let margin = (8. * scale).floor() as i32;
        let position = POINT {
            x: work.right - size.cx - margin,
            y: work.bottom - size.cy - margin,
        };
        Some(Self {
            position,
            scale,
            size,
            snoozed,
        })
    }

    fn close(&self) -> Area {
        if self.snoozed {
            Area(317, 23, 347, 53)
        } else {
            CLOSE
        }
    }

    pub fn hit(&self, pos: LPARAM) -> Option<Action> {
        let x = (pos as i16 as f32 / self.scale).floor() as i32;
        let y = ((pos >> 16) as i16 as f32 / self.scale).floor() as i32;
        let inside = |Area(l, t, r, b)| (l..r).contains(&x) && (t..b).contains(&y);
        if inside(self.close()) {
            Some(Action::Close)
        } else if self.snoozed {
            inside(UNDO).then_some(Action::Undo)
        } else if inside(OPEN) {
            Some(Action::Open)
        } else {
            inside(LATER).then_some(Action::Later)
        }
    }

    fn render(&self, card: &Card, hover: Option<Action>, dark: bool) -> Option<Bitmap> {
        let p = palette(dark);
        let mut canvas = Bitmap::new(self.size.cx, self.size.cy, self.scale)?;
        canvas.pixels().fill(p.surface);
        let close = self.close();
        if hover == Some(Action::Close) {
            canvas.fill(close, 15., p.field);
        }
        match &card.body {
            Body::Request {
                source, summary, ..
            } => {
                canvas.fill(
                    OPEN,
                    9.,
                    if hover == Some(Action::Open) {
                        p.accent_hover
                    } else {
                        p.accent
                    },
                );
                canvas.fill(
                    LATER,
                    9.,
                    if hover == Some(Action::Later) {
                        p.selection
                    } else {
                        p.field
                    },
                );
                let title = canvas.label(Area(66, 19, 186, 43), source, 15, p.ink, false);
                let x = 66 + title.min(120) + 12;
                canvas.fill(
                    Area(x, 28, x + 7, 35),
                    3.5,
                    if dark { 0xffac55 } else { 0xf47715 },
                );
                canvas.label(
                    Area(x + 14, 19, 315, 43),
                    copy("待处理", "Needs input", "Pendiente"),
                    12,
                    p.attention,
                    false,
                );
                canvas.summary(summary, p.ink);
                canvas.label(
                    LATER,
                    copy("10 分钟后", "In 10 min", "En 10 min"),
                    13,
                    p.sub,
                    true,
                );
                canvas.label(
                    OPEN,
                    copy("回到会话", "Return to chat", "Ir al chat"),
                    13,
                    p.on_accent,
                    true,
                );
            }
            Body::Snoozed => {
                if hover == Some(Action::Undo) {
                    canvas.fill(UNDO, 9., p.selection);
                }
                canvas.label(
                    Area(66, 24, 222, 52),
                    copy("已延后 10 分钟", "Snoozed for 10 min", "Pospuesto 10 min"),
                    14,
                    p.ink,
                    false,
                );
                canvas.label(UNDO, copy("撤销", "Undo", "Deshacer"), 13, p.accent, true);
            }
        }
        canvas.label(close, "×", 18, p.dim, true);
        let x = (20. * self.scale).round() as i32;
        let side = (36. * self.scale).round() as i32;
        unsafe {
            let icon = LoadImageW(
                GetModuleHandleW(null()),
                std::ptr::without_provenance(1),
                IMAGE_ICON,
                side,
                side,
                LR_DEFAULTCOLOR,
            );
            if !icon.is_null() {
                DrawIconEx(canvas.dc, x, x, icon, side, side, 0, null_mut(), DI_NORMAL);
                DestroyIcon(icon);
            }
            canvas.finish(p);
        }
        Some(canvas)
    }

    pub fn print(&self, dc: HDC, card: &Card, hover: Option<Action>, dark: bool) {
        if !dc.is_null()
            && let Some(canvas) = self.render(card, hover, dark)
        {
            unsafe {
                BitBlt(
                    dc,
                    0,
                    0,
                    self.size.cx,
                    self.size.cy,
                    canvas.dc,
                    0,
                    0,
                    SRCCOPY,
                );
            }
        }
    }

    pub fn paint(&self, hwnd: HWND, card: &Card, hover: Option<Action>, dark: bool) -> bool {
        let Some(canvas) = self.render(card, hover, dark) else {
            return false;
        };
        unsafe {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &self.position,
                &self.size,
                canvas.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

fn marked(icon: HICON) -> HICON {
    unsafe {
        let side = GetSystemMetrics(SM_CXSMICON);
        let Some(mut bitmap) = Bitmap::new(side, side, 1.) else {
            return null_mut();
        };
        if DrawIconEx(bitmap.dc, 0, 0, icon, side, side, 0, null_mut(), DI_NORMAL) == 0 {
            return null_mut();
        }
        let pixels = bitmap.pixels();
        let radius = (side as f32 * 0.175).max(3.);
        let center = side as f32 - radius - 1.;
        for y in 0..side {
            for x in 0..side {
                let d = (x as f32 + 0.5 - center).hypot(y as f32 + 0.5 - center);
                if d < radius + 1. {
                    let edge = ((d - radius + 0.5).clamp(0., 1.) * 255.).round() as u32;
                    let g = 119 + (136 * edge) / 255;
                    let b = 21 + (234 * edge) / 255;
                    pixels[(y * side + x) as usize] = 0xffff0000 | g << 8 | b;
                }
            }
        }
        bitmap.icon()
    }
}

pub(super) fn badge(host: HWND, count: usize) -> bool {
    let art = icons::TrayIcon::load();
    let name = if cfg!(feature = "preview") {
        "DingDong DEV"
    } else {
        "DingDong"
    };
    let tip = if count == 0 {
        wide(name)
    } else {
        wide(&format!(
            "{name} · {count} {}",
            copy("待处理", "pending", "pendientes")
        ))
    };
    let mark = if count > 0 {
        marked(art.small())
    } else {
        null_mut()
    };
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: host,
        uID: 1,
        uFlags: NIF_ICON | NIF_TIP,
        hIcon: if mark.is_null() { art.small() } else { mark },
        ..unsafe { std::mem::zeroed() }
    };
    data.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        let ok = Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
        if !mark.is_null() {
            DestroyIcon(mark);
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hit_targets_keep_their_meaning_at_each_scale() {
        for scale in [1., 1.25, 1.5, 2.] {
            let mut layout = Layout {
                position: POINT::default(),
                size: SIZE::default(),
                scale,
                snoozed: false,
            };
            let pos = |x: f32, y: f32| ((y * scale) as isize) << 16 | (x * scale) as isize;
            assert!(layout.hit(pos(176., 112.)) == Some(Action::Later));
            assert!(layout.hit(pos(287., 112.)) == Some(Action::Open));
            assert!(layout.hit(pos(332., 31.)) == Some(Action::Close));
            assert!(layout.hit(pos(74., 55.)).is_none());
            layout.snoozed = true;
            assert!(layout.hit(pos(265., 38.)) == Some(Action::Undo));
            assert!(layout.hit(pos(287., 112.)).is_none());
        }
    }
}
