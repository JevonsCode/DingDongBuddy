//! Tray icons and their hover surface must use the same physical monitor.
use super::*;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI,
};

pub(super) fn monitor_dpi(monitor: HMONITOR) -> Option<u32> {
    let (mut x, mut y) = (0, 0);
    if monitor.is_null()
        || unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) } < 0
    {
        return None;
    }
    (x != 0).then_some(x)
}

pub(super) fn icon_anchor(host: HWND) -> Option<RECT> {
    let key = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: host,
        uID: 1,
        ..Default::default()
    };
    let mut rect = RECT::default();
    let ok = unsafe { Shell_NotifyIconGetRect(&key, &mut rect) } >= 0;
    (ok && rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
}

// Prefer the notification area's window when it's on the right display.
// An icon in overflow can be on another monitor. Never use the foreground
// app or the message-only tray host as a proxy for that monitor.
fn select_dpi(
    anchor: Option<HMONITOR>,
    bar: Option<(HMONITOR, u32)>,
    fallback: impl FnOnce(HMONITOR) -> Option<u32>,
) -> Option<u32> {
    if let Some((monitor, dpi)) = bar
        && dpi != 0
        && anchor.is_none_or(|m| m == monitor)
    {
        return Some(dpi);
    }
    anchor.or_else(|| bar.map(|(m, _)| m)).and_then(fallback)
}

pub(super) fn tray_dpi(anchor: Option<HMONITOR>) -> Option<u32> {
    let bar = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), null()) };
    let window = (!bar.is_null()).then(|| unsafe {
        (
            MonitorFromWindow(bar, MONITOR_DEFAULTTONULL),
            GetDpiForWindow(bar),
        )
    });
    select_dpi(anchor, window, monitor_dpi)
}

pub(super) fn icon_side(host: HWND) -> u32 {
    let monitor =
        icon_anchor(host).map(|rect| unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) });
    metric(tray_dpi(monitor))
}

fn metric(dpi: Option<u32>) -> u32 {
    dpi.filter(|&dpi| dpi > 0)
        .map(|dpi| unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) })
        .filter(|&size| size > 0)
        .unwrap_or_else(|| unsafe { GetSystemMetrics(SM_CXSMICON) })
        .clamp(16, 128) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_icon_beats_taskbar_and_startup_uses_taskbar() {
        let first = std::ptr::without_provenance_mut(1);
        let second = std::ptr::without_provenance_mut(2);
        let bar = Some((first, 120));
        let lookup = |m| if m == second { Some(192) } else { Some(120) };
        assert_eq!(
            select_dpi(None, bar, |_| panic!("should use taskbar")),
            Some(120)
        );
        assert_eq!(
            select_dpi(Some(first), bar, |_| panic!("matching monitor")),
            Some(120)
        );
        assert_eq!(select_dpi(Some(second), bar, lookup), Some(192));
        assert_eq!(select_dpi(Some(second), None, lookup), Some(192));
        assert_eq!(select_dpi(None, Some((first, 0)), lookup), Some(120));
        assert_eq!(select_dpi(None, None, lookup), None);
        assert_eq!(select_dpi(Some(second), bar, |_| None), None);
    }

    #[test]
    fn native_small_icon_metrics_follow_the_requested_display() {
        for (dpi, pixels) in [
            (96, 16),
            (120, 20),
            (144, 24),
            (168, 28),
            (192, 32),
            (240, 40),
            (288, 48),
            (384, 64),
        ] {
            assert_eq!(metric(Some(dpi)), pixels, "DPI {dpi}");
        }
        assert_eq!(metric(None), metric(Some(0)));
        assert!((16..=128).contains(&metric(None)));
    }
}
