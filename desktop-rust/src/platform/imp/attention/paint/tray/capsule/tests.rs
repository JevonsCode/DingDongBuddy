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
            let mut c = g.render(&rows, 1., &Hover::default()).unwrap();
            save(&mut c, &format!("tray-{light}-{dpi}"));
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
        let mut hover = Hover::default();
        hover.update(Some(g.first as usize), 1., false);
        let c = g.render(&rows, 1., &hover).unwrap();
        assert!(
            g.origin.y >= 0
                && g.origin.x >= 0
                && g.origin.x + c.w <= 800
                && g.origin.y + c.h <= 600
        );
    }
}

#[test]
fn hover_reverses_without_jumps_and_respects_reduced_motion() {
    let mut hover = Hover::default();
    assert!(hover.update(Some(0), 1., true));
    assert_eq!(hover.scale(0, 1.), 1.);
    let midway = hover.scale(0, 1.05);
    assert!((1.01..1.12).contains(&midway));
    assert!(hover.update(Some(1), 1.05, true));
    assert_eq!(hover.scale(0, 1.05), midway);
    assert_eq!(hover.scale(1, 1.05), 1.);
    assert!(!hover.update(Some(1), 1.1, true));
    assert!(hover.moving(1.4));
    assert!(!hover.moving(1.52));
    assert_eq!(hover.scale(0, 1.52), 1.);
    assert_eq!(hover.scale(1, 1.52), 1.12);
    let mut still = Hover::default();
    still.update(Some(2), 1., false);
    assert_eq!(still.scale(2, 1.), 1.12);
    assert!(!still.moving(1.));
    still.update(None, 1., false);
    assert_eq!(still.scale(2, 1.), 1.);
    assert_eq!(spring(0.), 0.);
    assert!((spring(0.244) - 1.041).abs() < 0.001);
    assert_eq!(spring(1.), 1.);
}

/// Render the very same premultiplied pixels sent to Explorer at common DPIs.
#[test]
fn tray_idle_contact_sheet() {
    use super::super::{artwork, idle_artwork, render};
    use TrayIdle::*;
    for light in [false, true] {
        let mut sheet = Bitmap::new(400, 400, 1.).unwrap();
        let bg = if light { 244 } else { 29 };
        sheet.pixels().fill(u32::from_be_bytes([255, bg, bg, bg]));
        let mut column = 0;
        for pose in [Awake, Resting, Sleeping] {
            let (first, second) = idle_artwork(pose, light);
            for data in [Some(first), second].into_iter().flatten() {
                let image = artwork(data).unwrap();
                for (row, side) in [16, 20, 24, 32, 64].into_iter().enumerate() {
                    let mut icon = render(&image, side, &[]).unwrap();
                    assert!(icon.pixels().iter().any(|pixel| pixel >> 24 > 192));
                    let side = side as usize;
                    let inset = (80 - side) / 2;
                    for (i, px) in icon.pixels().iter().enumerate() {
                        let [a, r, g, b] = px.to_be_bytes();
                        let blend =
                            |v: u8| v.saturating_add(((255 - a as u16) * bg as u16 / 255) as u8);
                        let x = column * 80 + inset + i % side;
                        let y = row * 80 + inset + i / side;
                        sheet.pixels()[y * 400 + x] =
                            u32::from_be_bytes([255, blend(r), blend(g), blend(b)]);
                    }
                }
                column += 1;
            }
        }
        assert_eq!(column, 5);
        save(&mut sheet, if light { "idle-light" } else { "idle-dark" });
    }
}

fn save(c: &mut Bitmap, name: &str) {
    if let Some(dir) = std::env::var_os("DINGDONG_TRAY_QA_DIR") {
        let (w, h) = (c.w as u32, c.h as u32);
        let raw = c.pixels();
        let png = RgbaImage::from_fn(w, h, |x, y| {
            let [a, r, g, b] = raw[(y * w + x) as usize].to_be_bytes();
            let straight = |v: u8| ((v as u32 * 255) / (a as u32).max(1)).min(255) as u8;
            image::Rgba([straight(r), straight(g), straight(b), a])
        });
        png.save(std::path::PathBuf::from(dir).join(format!("{name}.png")))
            .unwrap();
    }
}

fn monitor() -> (RECT, RECT) {
    (
        RECT {
            left: 664,
            top: 602,
            right: 690,
            bottom: 630,
        },
        RECT {
            left: 0,
            top: 0,
            right: 760,
            bottom: 600,
        },
    )
}

#[test]
fn count_ink_is_centered_and_not_capped_at_99() {
    let mut rows = fixture();
    let (anchor, work) = monitor();
    for scale in [1., 1.25, 1.5, 2.] {
        let mut previous = None;
        for n in [1, 2, 3, 4, 0, 8, 10, 99, 100, 109, 12345] {
            rows[0].count = n;
            let g = Geometry::place(anchor, work, scale, &rows, true).unwrap();
            if n == 12345 {
                assert_eq!(g.diameter, 48);
            }
            let mut c = g.render(&rows, 1., &Hover::default()).unwrap();
            let cx = (12 + g.width() / 2) as f32 * scale;
            let cy = (10 + g.width() / 2) as f32 * scale;
            let radius = g.diameter as f32 * scale / 2. - 1.;
            let mut ink = Vec::new();
            let w = c.w as usize;
            for (i, px) in c.pixels().iter().enumerate() {
                let x = (i % w) as f32 + 0.5 - cx;
                let y = (i / w) as f32 + 0.5 - cy;
                if x.hypot(y) < radius && ((*px >> 8) & 255) > 135 {
                    ink.push((x, y));
                }
            }
            assert!(!ink.is_empty(), "no ink for {n}");
            for axis in [0, 1] {
                let mut l = f32::MAX;
                let mut r = f32::MIN;
                for &(x, y) in &ink {
                    let pos = if axis == 0 { x } else { y };
                    l = l.min(pos);
                    r = r.max(pos);
                }
                assert!(
                    (l + r).abs() <= 2.,
                    "off center count={n}, dpi={scale}, bounds={l}..{r}"
                );
                if axis == 0 && n == 12345 {
                    assert!(r - l > scale * 25.);
                }
            }
            if n == 100 {
                previous = Some(c.pixels().to_vec());
            }
            if n == 109 {
                assert_ne!(Some(c.pixels().to_vec()), previous);
            }
            if n == 12345 {
                save(&mut c, &format!("wide-{scale}"));
                let mut hover = Hover::default();
                hover.update(Some(0), 1., false);
                let mut over = g.render(&rows, 1., &hover).unwrap();
                assert_ne!(c.pixels(), over.pixels());
                save(&mut over, &format!("over-{scale}"));
            }
        }
    }
}

// Only the Explorer icon rectangle, pointer, motion setting and clock are
// simulated. Exercise the same HWND, timer, scroll and layered presentation.
#[test]
#[ignore = "creates a private Win32 desktop, run separately"]
fn private_tray_window() {
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    let unique = tempfile::tempdir().unwrap();
    let name = wide(&format!(
        "DingDongHover-{}",
        unique.path().file_name().unwrap().to_string_lossy()
    ));
    let desk = unsafe {
        CreateDesktopW(
            name.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            null(),
        )
    };
    assert!(!desk.is_null(), "{:?}", std::io::Error::last_os_error());
    let handle = desk as usize;
    let result = std::thread::spawn(move || {
        let private = handle as HDESK;
        assert_ne!(unsafe { SetThreadDesktop(private) }, 0);
        assert_eq!(unsafe { GetThreadDesktop(GetCurrentThreadId()) }, private);
        let focus = unsafe { GetForegroundWindow() };
        sync(null_mut(), &[]);
        sync(null_mut(), &fixture()[..1]);
        let broadcast = PREVIEW.with_borrow(|p| p.window);
        assert!(!broadcast.is_null());
        assert!(PREVIEW.with_borrow(|p| p.rows.is_empty()));
        // Route refresh requests back to this isolated test window only. No
        // Explorer, global settings changes or real notification icons.
        let restart = *RESTART.get().unwrap();
        assert_ne!(restart, 0);
        let messages = [
            WM_THEMECHANGED,
            WM_SETTINGCHANGE,
            WM_DISPLAYCHANGE,
            WM_DPICHANGED,
            restart,
        ];
        let mut suggested = RECT {
            left: 5,
            top: 5,
            right: 65,
            bottom: 145,
        };
        let mut msg = MSG::default();
        for event in messages {
            assert_eq!(
                TRAY_HOST.compare_exchange(
                    0,
                    broadcast as isize,
                    Ordering::AcqRel,
                    Ordering::Acquire
                ),
                Ok(0)
            );
            let (w, l) = if event == WM_DPICHANGED {
                ((144 << 16) | 144, (&mut suggested as *mut RECT) as isize)
            } else {
                (0, 0)
            };
            unsafe { SendMessageW(broadcast, event, w, l) };
            TRAY_HOST.store(0, Ordering::Release);
            assert_ne!(
                unsafe { PeekMessageW(&mut msg, broadcast, REBUILD, REBUILD, PM_REMOVE) },
                0
            );
            assert_eq!(msg.message, REBUILD);
            assert_eq!(
                unsafe { PeekMessageW(&mut msg, broadcast, REBUILD, REBUILD, PM_REMOVE) },
                0
            );
        }
        let (anchor, work) = monitor();
        let icon = POINT { x: 680, y: 614 };
        let outside = POINT { x: 5, y: 5 };
        let mut rows: Vec<_> = fixture().into_iter().cycle().take(64).collect();
        sync(null_mut(), &rows);
        let hwnd = PREVIEW.with_borrow(|p| p.window);
        assert_eq!(broadcast, hwnd);
        assert!(!hwnd.is_null());
        let visible = || unsafe { IsWindowVisible(hwnd) != 0 };
        let msg = |m, w| unsafe { SendMessageW(hwnd, m, w, 0) };
        assert_eq!(msg(WM_MOUSEACTIVATE, 0), MA_NOACTIVATE as isize);
        for motion in [false, true] {
            sync(null_mut(), &rows);
            tray_pointer(true);
            let start = PREVIEW.with_borrow(|p| p.entered.unwrap());
            let tick = |ms, pt, down| {
                PREVIEW.with_borrow_mut(|p| {
                    if !p.update(
                        start + Duration::from_millis(ms),
                        anchor,
                        pt,
                        down,
                        |a, r| Some((Geometry::place(a, work, 1., r, true)?, motion)),
                    ) {
                        p.reset();
                    }
                })
            };
            tick(399, icon, false);
            assert!(!visible());
            tick(400, icon, false);
            assert!(visible());
            tick(1200, icon, false);
            let ball = PREVIEW.with_borrow(|p| {
                let g = p.layout.as_ref().unwrap();
                POINT {
                    x: g.origin.x + 12 + g.width() / 2,
                    y: g.origin.y + 10 + g.width() / 2,
                }
            });
            tick(1250, ball, false);
            tick(1330, ball, false);
            let wheel = |n: i16| msg(WM_MOUSEWHEEL, (n as u16 as usize) << 16);
            let first = || PREVIEW.with_borrow(|p| p.layout.as_ref().unwrap().first);
            wheel(-60);
            assert_eq!(first(), 0);
            wheel(-60);
            assert_eq!(first(), 1);
            tick(1400, ball, false);
            rows[1].count += 1;
            sync(null_mut(), &rows);
            assert!(visible());
            tick(1450, ball, false);
            assert_eq!(first(), 1);
            // Updating a visible count must not restart the spring begun at 1400.
            assert!(PREVIEW.with_borrow(|p| p.hover.scale(1, 1.05)) > 1.06);
            // Move the still-open tray from a 100% display to one at 200%
            // with negative coordinates, without a separate settings event.
            let shifted = RECT {
                left: -156,
                top: 1200,
                right: -104,
                bottom: 1256,
            };
            let other = RECT {
                left: -1520,
                top: 0,
                right: 0,
                bottom: 1200,
            };
            let moved = POINT { x: -130, y: 1228 };
            let target = PREVIEW.with_borrow_mut(|p| {
                let since = p.shown;
                assert!(p.update(
                    start + Duration::from_millis(1460),
                    shifted,
                    moved,
                    false,
                    |a, r| { Some((Geometry::place(a, other, 2., r, true)?, motion)) }
                ));
                if motion {
                    assert_eq!(p.shown, since);
                }
                // The window procedure can run inside UpdateLayeredWindow.
                assert_eq!(refresh_message(WM_DPICHANGED, 192), Some(WAKE));
                assert!(p.update(
                    start + Duration::from_millis(1470),
                    shifted,
                    moved,
                    false,
                    |_, _| panic!("unchanged anchor remeasured")
                ));
                let g = p.layout.as_ref().unwrap();
                assert_eq!(g.first, 1);
                assert_eq!(g.scale, 2.);
                assert!(g.origin.x < 0);
                let point = POINT {
                    x: g.origin.x + 24 + g.width(),
                    y: g.origin.y + 20 + g.width(),
                };
                assert_eq!(g.ball(point), Some(0));
                point
            });
            assert_eq!(refresh_message(WM_DPICHANGED, 192), Some(WAKE));
            assert_eq!(refresh_message(WM_DPICHANGED, 144), Some(REBUILD));
            let hit = |pt: POINT| unsafe {
                SendMessageW(
                    hwnd,
                    WM_NCHITTEST,
                    0,
                    (((pt.y as u16 as u32) << 16) | pt.x as u16 as u32) as isize,
                )
            };
            assert_eq!(hit(target), HTCLIENT as isize);
            assert_eq!(hit(ball), HTTRANSPARENT as isize);
            tick(1480, icon, false);
            assert_eq!(first(), 1);
            assert_eq!(hit(target), HTTRANSPARENT as isize);
            assert_eq!(hit(ball), HTCLIENT as isize);
            msg(WM_LBUTTONDOWN, 0);
            assert!(PREVIEW.with_borrow(|p| p.pressed));
            msg(LEAVE, 0);
            assert!(!PREVIEW.with_borrow(|p| p.pressed));
            msg(WM_LBUTTONUP, 0);
            assert!(visible());
            sync(null_mut(), &rows[..2]);
            tick(1500, icon, false);
            assert_eq!(first(), 0);
            tick(1600, outside, false);
            tick(1819, outside, false);
            assert!(visible());
            tick(1821, outside, false);
            assert_eq!(visible(), motion);
            tick(2000, outside, false);
            assert!(!visible());
            tray_pointer(true);
            tick(2600, icon, false);
            assert!(visible());
            tick(2610, icon, true);
            assert!(!visible());
            tray_pointer(true);
            tick(3100, icon, false);
            assert!(!visible());
            tick(3110, outside, false);
            tray_pointer(true);
            tick(3600, icon, false);
            assert!(visible());
            msg(WM_LBUTTONDOWN, 0);
            msg(WM_LBUTTONUP, 0);
            assert!(!visible());
            tick(3610, outside, false);
            tray_pointer(true);
            tick(4200, icon, false);
            assert!(visible());
            sync(null_mut(), &rows[..1]);
            assert!(!visible());
            tray_pointer(true);
            assert!(PREVIEW.with_borrow(|p| p.entered.is_none()));
            assert_eq!(unsafe { GetForegroundWindow() }, focus);
        }
        shutdown();
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
    })
    .join();
    assert_ne!(unsafe { CloseDesktop(desk) }, 0);
    result.unwrap();
}
