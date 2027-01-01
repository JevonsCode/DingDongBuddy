//! Old Windows tray artwork and motion. Frames are owned by the tray
//! thread and built only when the visible state changes.
use super::*;
use crate::store::tray::{Badge, TrayState};
use image::{ImageFormat, RgbaImage, imageops};
use windows_sys::Win32::System::Registry::*;
mod capsule;
pub(in crate::platform::imp) use capsule::tray_pointer;

const NORMAL_LIGHT: &[u8] =
    include_bytes!("../../../../../../windows/runner/resources/tray_icon_on_light.ico");
const NORMAL_DARK: &[u8] =
    include_bytes!("../../../../../../windows/runner/resources/tray_icon_on_dark.ico");
const HOT: &[u8] =
    include_bytes!("../../../../../../windows/runner/resources/tray_icon_adaptive_unread.ico");
const ALTERNATE: &[u8] =
    include_bytes!("../../../../../../windows/runner/resources/tray_icon_adaptive_unread2.ico");
const TIMER_ID: usize = 0xd1d0;
const IDLE_FRAME_MS: u32 = 1_200;

fn idle_artwork(idle: TrayIdle, light: bool) -> (&'static [u8], Option<&'static [u8]>) {
    macro_rules! pair {
        ($stem:literal) => {
            (
                include_bytes!(concat!(
                    "../../../../../../windows/runner/resources/tray_icon_on_",
                    $stem,
                    ".ico"
                )),
                Some(include_bytes!(concat!(
                    "../../../../../../windows/runner/resources/tray_icon_on_",
                    $stem,
                    "2.ico"
                ))),
            )
        };
    }
    match (idle, light) {
        (TrayIdle::Awake, _) => (if light { NORMAL_LIGHT } else { NORMAL_DARK }, None),
        (TrayIdle::Resting, true) => pair!("light_rest"),
        (TrayIdle::Resting, false) => pair!("dark_rest"),
        (TrayIdle::Sleeping, true) => pair!("light_sleeping"),
        (TrayIdle::Sleeping, false) => pair!("dark_sleeping"),
    }
}

fn visible_idle(badges: &[Badge], idle: TrayIdle) -> TrayIdle {
    if badges.is_empty() {
        idle
    } else {
        TrayIdle::Awake
    }
}
const MOTION: [(f32, f32); 8] = [
    (-18., -1.),
    (18., 1.),
    (-18., -1.),
    (18., 1.),
    (-14., -0.8),
    (12., 0.8),
    (-8., -0.5),
    (5., 0.25),
];

fn system_light() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("SystemUsesLightTheme");
    let mut light = 0u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut light as *mut u32).cast(),
            &mut size,
        ) == ERROR_SUCCESS
            && light != 0
    }
}

// Each original ICO contains a 64px PNG. Premultiply before resampling to
// avoid dark fringes at the outline, particularly on light taskbars.
fn artwork(ico: &[u8]) -> Option<RgbaImage> {
    let count = u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?) as usize;
    let entry = ico
        .get(6..6 + count * 16)?
        .as_chunks::<16>()
        .0
        .iter()
        .find(|e| e[..2] == [64, 64])?;
    let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
    let start = u32::from_le_bytes(entry[12..].try_into().ok()?) as usize;
    let bytes = ico.get(start..start.checked_add(len)?)?;
    let mut img = image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .ok()?
        .into_rgba8();
    for [r, g, b, a] in img.pixels_mut().map(|px| &mut px.0) {
        for c in [r, g, b] {
            *c = ((*c as u16 * *a as u16 + 127) / 255) as u8;
        }
    }
    Some(img)
}

fn rotated(source: &RgbaImage, (angle, offset): (f32, f32)) -> RgbaImage {
    let (sin, cos) = angle.to_radians().sin_cos();
    let half = source.width() as f32 * 0.5;
    let shift = offset * half / 8.;
    // Fit the silhouette rather than the entire transparent square.
    let mut scale = 1f32;
    for (x, y, px) in source.enumerate_pixels() {
        if px[3] > 8 {
            let x = x as f32 + 0.5 - half;
            let y = y as f32 + 0.5 - half;
            scale = scale
                .max((x * cos - y * sin).abs() / (half - shift.abs() - 1.))
                .max((x * sin + y * cos).abs() / (half - 1.));
        }
    }
    RgbaImage::from_fn(source.width(), source.height(), |x, y| {
        let x = (x as f32 + 0.5 - half - shift) * scale;
        let y = (y as f32 + 0.5 - half) * scale;
        let u = (x * cos + y * sin + half).floor() as i32;
        let v = (y * cos - x * sin + half).floor() as i32;
        source
            .get_pixel_checked(u as u32, v as u32)
            .copied()
            .unwrap_or(image::Rgba([0; 4]))
    })
}

struct Frame(HICON);
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

fn render(source: &RgbaImage, side: u32, badges: &[Badge]) -> Option<Bitmap> {
    let mut bitmap = Bitmap::new(side as i32, side as i32, 1.)?;
    let scaled = imageops::resize(source, side, side, imageops::FilterType::Triangle);
    let pixels = bitmap.pixels();
    for (out, px) in pixels.iter_mut().zip(scaled.pixels()) {
        let [r, g, b, a] = px.0;
        *out = u32::from_be_bytes([a, r, g, b]);
    }
    // The hat leaves space at the upper left. Show the first two configured
    // colors there and keep the full per-profile counts in the hover text.
    let radius = (side as f32 * if badges.len() > 1 { 0.115 } else { 0.144 }).max(1.75);
    for (index, badge) in badges.iter().take(2).enumerate() {
        let cx = radius + 0.7 + index as f32 * (2. * radius + 0.65);
        let cy = radius + 0.7;
        for y in 0..side {
            for x in 0..side {
                let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                if d >= radius + 1.2 {
                    continue;
                }
                // Blend the white rim and colored disk with fractional
                // coverage in premultiplied ARGB, even at 16 physical pixels.
                let fill = (radius + 0.5 - d).clamp(0., 1.);
                let edge = (radius + 1.2 - d).min(1.) - fill;
                let pixel = &mut pixels[(y * side + x) as usize];
                let mut channels = pixel.to_be_bytes();
                for (out, color) in channels
                    .iter_mut()
                    .zip((0xff000000 | badge.rgb).to_be_bytes())
                {
                    *out = (*out as f32 * (1. - edge - fill) + color as f32 * fill + 255. * edge)
                        .round() as u8;
                }
                *pixel = u32::from_be_bytes(channels);
            }
        }
    }
    Some(bitmap)
}

fn frames(
    badges: &[Badge],
    idle: TrayIdle,
    side: u32,
    light: bool,
    animate: bool,
) -> Option<Vec<Frame>> {
    let (first, second) = if badges.is_empty() {
        idle_artwork(idle, light)
    } else {
        (HOT, None)
    };
    let source = artwork(first)?;
    let frame = |img: &RgbaImage| {
        let icon = render(img, side, badges)?.icon();
        if icon.is_null() {
            None
        } else {
            Some(Frame(icon))
        }
    };
    let mut out = vec![frame(&source)?];
    if animate && let Some(second) = second {
        out.push(frame(&artwork(second)?)?);
    } else if animate && badges.iter().any(|b| b.pulse) {
        let alternate = artwork(ALTERNATE)?;
        for (i, motion) in MOTION.iter().enumerate() {
            let img = if i % 2 == 0 { &source } else { &alternate };
            out.push(frame(&rotated(img, *motion))?);
        }
    }
    Some(out)
}

fn number(n: usize) -> String {
    if n > 99 { "99+".into() } else { n.to_string() }
}

// Unlike the accessible summary, Explorer's balloon must not duplicate
// reminders, including the single-group case with no hover window.
fn native_tip(badges: &[Badge]) -> [u16; 128] {
    if badges.is_empty() {
        tooltip(badges)
    } else {
        [0; 128]
    }
}

fn tooltip(badges: &[Badge]) -> [u16; 128] {
    let mut title = if cfg!(feature = "preview") {
        "DingDong DEV"
    } else {
        "DingDong"
    }
    .to_owned();
    if !badges.is_empty() {
        let n = badges
            .iter()
            .fold(0usize, |sum, b| sum.saturating_add(b.count));
        title.push_str(&format!(
            " · {} {}",
            number(n),
            copy("未读", "unread", "sin leer")
        ));
        for badge in badges {
            let name = match badge.id.as_str() {
                "completion" => copy("完成", "Completed", "Completadas"),
                "attention" => copy("待处理", "Pending", "Pendientes"),
                _ => badge.name.as_str(),
            };
            let clean: String = name.chars().filter(|c| !c.is_control()).take(25).collect();
            title.push_str(&format!("\n{} · {}", number(badge.count), clean));
            if title.len() > 384 {
                break;
            }
        }
    }
    let mut tip = [0u16; 128];
    let mut n = 0;
    for ch in title.chars() {
        if n + ch.len_utf16() >= tip.len() {
            break;
        }
        n += ch.encode_utf16(&mut tip[n..]).len();
    }
    tip
}

#[derive(Default)]
pub(in crate::platform::imp::attention) struct Indicator {
    host: HWND,
    state: Option<(TrayState, &'static str, TrayIdle, u32)>,
    icons: Vec<Frame>,
    index: usize,
    tip: Option<[u16; 128]>,
    tip_sent: bool,
}

impl Indicator {
    pub(in crate::platform::imp::attention) fn installed(&self) -> bool {
        self.state.is_some()
    }

    pub(in crate::platform::imp::attention) fn shutdown(&mut self) {
        self.stop();
        capsule::shutdown();
    }

    pub(in crate::platform::imp::attention) fn stop(&mut self) {
        if !self.host.is_null() && self.icons.len() > 1 {
            unsafe {
                KillTimer(self.host, TIMER_ID);
            }
        }
        self.index = 0;
        self.icons.clear();
        self.state = None;
        self.host = null_mut();
    }

    pub(in crate::platform::imp::attention) fn refresh(
        &mut self,
        host: HWND,
        tray: TrayState,
        idle: TrayIdle,
    ) {
        let idle = visible_idle(&tray.badges, idle);
        let side = dpi::icon_side(host);
        let next = (tray, crate::locale::language_code(), idle, side);
        if self.host == host && self.state.as_ref() == Some(&next) {
            return;
        }
        let badges = &next.0.badges;
        let Some(icons) = frames(
            badges,
            idle,
            side,
            badges.is_empty() && system_light(),
            motion_enabled(),
        ) else {
            return;
        };
        // A move can change just the icon's pixel size. The hover surface
        // already laid itself out at the anchor before posting WAKE. Forced
        // system refreshes clear state first and must still resync both.
        if self.host != host
            || self
                .state
                .as_ref()
                .is_none_or(|(old, lang, _, _)| old.badges != *badges || *lang != next.1)
        {
            capsule::sync(host, badges);
        }
        self.stop();
        self.host = host;
        self.icons = icons;
        self.tip_sent = false;
        self.tip = Some(native_tip(badges));
        self.state = Some(next);
        if self.icons.len() > 1 {
            // Idle poses start on their first frame. Attention keeps its
            // immediate first movement followed by the original long pause.
            if idle == TrayIdle::Awake {
                self.advance();
            } else {
                self.show_timed(IDLE_FRAME_MS);
            }
        } else if !self.show() {
            self.stop();
        }
    }

    fn show(&self) -> bool {
        let Some(icon) = self.icons.get(self.index) else {
            return false;
        };
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.host,
            uID: 1,
            uFlags: NIF_ICON,
            hIcon: icon.0,
            ..unsafe { std::mem::zeroed() }
        };
        if let Some(tip) = self.tip {
            if !self.tip_sent {
                data.uFlags |= NIF_TIP;
            }
            data.szTip = tip;
        }
        // Explorer recreates its notification area on restart. Try modify
        // first so a theme change cannot duplicate an existing icon.
        notify(&mut data, |op, icon| {
            let ok = unsafe { Shell_NotifyIconW(op, icon) } != 0;
            // Only a successful registration makes the icon rect available.
            // Recheck once; the size key prevents rebuilding unchanged frames.
            if ok && op == NIM_ADD {
                unsafe { PostMessageW(self.host, WAKE, 0, 0) };
            }
            ok
        })
    }

    fn advance(&mut self) {
        if self.icons.len() <= 1 {
            return;
        }
        self.index = (self.index + 1) % self.icons.len();
        let delay = if self
            .state
            .as_ref()
            .is_some_and(|(_, _, idle, _)| *idle != TrayIdle::Awake)
        {
            IDLE_FRAME_MS
        } else if self.index == 0 {
            1500
        } else {
            80
        };
        self.show_timed(delay);
    }

    fn show_timed(&mut self, delay: u32) {
        if motion_enabled()
            && self.show()
            && unsafe { SetTimer(self.host, TIMER_ID, delay, Some(tick)) != 0 }
        {
            self.tip_sent = true;
            return;
        }
        unsafe {
            KillTimer(self.host, TIMER_ID);
        }
        self.index = 0;
        self.icons.truncate(1);
        if !self.show() {
            self.stop();
        }
    }
}

fn notify(
    data: &mut NOTIFYICONDATAW,
    mut shell: impl FnMut(u32, &NOTIFYICONDATAW) -> bool,
) -> bool {
    if shell(NIM_MODIFY, data) {
        return true;
    }
    // A pulse frame normally only updates the icon. On re-registration
    // Explorer also needs the cached text and callback.
    data.uFlags |= NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = TRAY;
    shell(NIM_ADD, data)
}

unsafe extern "system" fn tick(host: HWND, _: u32, id: usize, _: u32) {
    // KillTimer does not remove messages already posted to the thread.
    SURFACE.with(|ui| {
        if let Ok(mut surface) = ui.try_borrow_mut()
            && id == TIMER_ID
            && surface.tray.host == host
        {
            surface.tray.advance();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_install_and_explorer_restart_restore_the_callback_without_duplicates() {
        for missing in [false, true] {
            let mut data = NOTIFYICONDATAW {
                uID: 1,
                uFlags: if missing {
                    NIF_ICON
                } else {
                    NIF_TIP | NIF_ICON
                },
                szTip: tooltip(&[]),
                ..Default::default()
            };
            let mut calls = vec![];
            assert!(notify(&mut data, |op, icon| {
                calls.push(op);
                if op == NIM_MODIFY {
                    return !missing;
                }
                assert_eq!(icon.uCallbackMessage, TRAY);
                assert_eq!(icon.uFlags, NIF_MESSAGE | NIF_TIP | NIF_ICON);
                assert_eq!(icon.szTip, tooltip(&[]));
                true
            }));
            assert_eq!(
                calls,
                if missing {
                    vec![NIM_MODIFY, NIM_ADD]
                } else {
                    vec![NIM_MODIFY]
                }
            );
        }
    }

    fn badge(id: &str, count: usize, rgb: u32, pulse: bool) -> Badge {
        Badge {
            id: id.to_owned(),
            name: "熊猫 🔔".to_owned(),
            count,
            rgb,
            pulse,
        }
    }

    #[test]
    fn tray_surfaces_preserve_the_original_art_and_per_profile_colors() {
        let badges = [
            badge("completion", 2, 0xe85991, false),
            badge("attention", 1, 0x966500, true),
        ];
        let normal = artwork(NORMAL_LIGHT).unwrap();
        let dark = artwork(NORMAL_DARK).unwrap();
        let hot = artwork(HOT).unwrap();
        assert_ne!(normal, dark);
        assert_ne!(hot, artwork(ALTERNATE).unwrap());
        for side in [16, 20, 24, 32, 48, 64] {
            let mut marked = render(&hot, side, &badges).unwrap();
            for b in &badges {
                assert!(marked.pixels().contains(&(0xff000000 | b.rgb)));
            }
            assert_eq!(
                frames(&badges, TrayIdle::Resting, side, false, true)
                    .unwrap()
                    .len(),
                9
            );
            assert_eq!(
                frames(&badges, TrayIdle::Sleeping, side, false, false)
                    .unwrap()
                    .len(),
                1
            );
            assert_eq!(
                frames(&badges[..1], TrayIdle::Sleeping, side, false, true)
                    .unwrap()
                    .len(),
                1
            );
            assert_eq!(
                frames(&[], TrayIdle::Awake, side, true, true)
                    .unwrap()
                    .len(),
                1
            );
        }
    }

    #[test]
    fn idle_poses_use_both_original_frames_and_yield_to_real_notifications() {
        use TrayIdle::*;
        let alerts = [badge("attention", 1, 0x966500, true)];
        for idle in [Resting, Sleeping] {
            assert_eq!(visible_idle(&[], idle), idle);
            assert_eq!(visible_idle(&alerts, idle), Awake);
            assert_ne!(idle_artwork(idle, true), idle_artwork(idle, false));
            for light in [true, false] {
                let (first, second) = idle_artwork(idle, light);
                let one = artwork(first).unwrap();
                let two = artwork(second.unwrap()).unwrap();
                assert_ne!(one, two);
                assert_ne!(one, artwork(idle_artwork(Awake, light).0).unwrap());
                for side in [16, 20, 24, 32, 48, 64] {
                    assert_eq!(frames(&[], idle, side, light, true).unwrap().len(), 2);
                    assert_eq!(frames(&[], idle, side, light, false).unwrap().len(), 1);
                    let mut a = render(&one, side, &[]).unwrap();
                    let mut b = render(&two, side, &[]).unwrap();
                    assert_ne!(a.pixels(), b.pixels());
                }
            }
        }
    }

    #[test]
    fn tray_summary_caps_counts_and_fits_utf16_with_no_split_surrogates() {
        let mut badges = vec![
            badge("completion", 100, 0, true),
            badge("attention", 2, 0, false),
        ];
        badges.extend((0..20).map(|_| badge("custom", 1, 0, false)));
        let tip = tooltip(&badges);
        assert_eq!(native_tip(&[]), tooltip(&[]));
        assert_eq!(native_tip(&badges[..1]), [0; 128]);
        assert_eq!(native_tip(&badges), [0; 128]);
        let text = String::from_utf16(&tip[..tip.iter().position(|v| *v == 0).unwrap()]).unwrap();
        assert!(text.contains("99+") && text.contains("\n2 · "));
        assert!(!String::from_utf16(&tooltip(&[])).unwrap().contains("99+"));
    }
}
