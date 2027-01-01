use super::*;

impl Page {
    pub(crate) fn window_placement(&self, owner: &Window, cx: &App) -> WindowOptions {
        // Windows GPUI validates the requested center on display_id. Giving it
        // a secondary screen's coordinates without that id opens its 1536x864
        // fallback on the primary display instead.
        let display = owner.display(cx).or_else(|| cx.primary_display());
        let screen = display
            .as_ref()
            .map(|d| d.bounds())
            .unwrap_or_else(|| Bounds::centered(None, size(px(1280.), px(800.)), cx));
        #[cfg(windows)]
        let screen = work_area(owner, screen).unwrap_or(screen);
        let bounds = self.initial_bounds(screen, owner.bounds());
        WindowOptions {
            display_id: display.map(|d| d.id()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: self.minimum_size().map(|min| min.min(&bounds.size)),
            ..Default::default()
        }
    }

    fn minimum_size(&self) -> Option<Size<Pixels>> {
        let (width, height) = match self {
            p if p.editor_dialog() => return Some(p.editor_min_size()),
            Self::Detail(_) => (304., 360.),
            Self::ClipRecord(_) => (380., 360.),
            Self::Qr(..) => (260., 280.),
            Self::Agents | Self::AgentApi => (436., 470.),
            Self::AgentAdapters => (586., 460.),
            Self::Reminders | Self::Voice(_) => (378., 375.),
            Self::Settings => (560., 448.),
            Self::Development => (354., 360.),
            Self::Manager | Self::ManagerAt(_) => (772., 600.),
            Self::Devices => (440., 392.),
            _ => return None,
        };
        Some(size(px(width), px(height)))
    }

    fn initial_bounds(&self, area: Bounds<Pixels>, owner: Bounds<Pixels>) -> Bounds<Pixels> {
        let (width, height) = self.size();
        let size = size(
            px(width).min((area.size.width - px(32.)).max(px(1.))),
            px(height).min((area.size.height - px(32.)).max(px(1.))),
        );
        if !matches!(self, Self::Detail(_)) {
            return Bounds::centered_at(area.center(), size);
        }
        let right = owner.right() + px(8.);
        let x = if right + size.width <= area.right() {
            right
        } else {
            owner.left() - px(8.) - size.width
        };
        Bounds::new(
            point(
                x.clamp(area.left(), area.right() - size.width),
                owner.top().clamp(area.top(), area.bottom() - size.height),
            ),
            size,
        )
    }
}

#[cfg(windows)]
fn work_area(owner: &Window, screen: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let monitor =
        unsafe { MonitorFromWindow(crate::platform::hwnd(owner), MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    // WINDOWPLACEMENT uses workspace coordinates. Derive the usable extent
    // in logical pixels; retain GPUI's origin, including negative displays.
    let work = info.rcWork;
    let scale = owner.scale_factor();
    let available = size(
        px((work.right - work.left) as f32 / scale),
        px((work.bottom - work.top) as f32 / scale),
    );
    Some(Bounds::new(screen.origin, available.min(&screen.size)))
}

#[cfg(test)]
mod tests {
    use super::Page;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn auxiliary_windows_stay_on_the_owners_negative_coordinate_display() {
        let left = Bounds::new(point(px(-1920.), px(-300.)), size(px(1920.), px(1040.)));
        for page in [Page::Settings, Page::Devices, Page::Manager] {
            let bounds = page.initial_bounds(left, left);
            assert_eq!(bounds.center(), left.center());
            assert_eq!(bounds.size.width, px(page.size().0));
            assert_eq!(bounds.size.height, px(page.size().1));
            assert_eq!(
                page.minimum_size().unwrap().min(&bounds.size),
                page.minimum_size().unwrap()
            );
        }
        assert!(Page::Settings.size().0 < 900.);
        assert!(Page::Devices.size().0 < 600.);
    }

    #[test]
    fn low_resolution_work_area_keeps_room_for_frame_and_taskbar() {
        let screen = Bounds::new(point(px(1280.), px(0.)), size(px(768.), px(528.)));
        for page in [Page::Settings, Page::Devices, Page::Manager, Page::New] {
            let bounds = page.initial_bounds(screen, screen);
            assert!(bounds.left() >= screen.left() + px(16.));
            assert!(bounds.bottom() <= screen.bottom() - px(16.));
            assert!(bounds.right() <= screen.right() - px(16.));
            assert_eq!(bounds.center(), screen.center());
        }
    }
}
