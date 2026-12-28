use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Default)]
enum Gesture {
    #[default]
    Idle,
    Pressed {
        start: Point<Pixels>,
        zoom: bool,
        text: bool,
    },
    Moving,
}

#[derive(Clone, Default)]
pub(crate) struct HeaderDrag {
    state: Rc<Cell<Gesture>>,
}

impl HeaderDrag {
    fn cancel(&self) {
        self.state.set(Gesture::Idle);
    }

    pub(crate) fn press(&self, position: Point<Pixels>) {
        self.state.set(Gesture::Pressed {
            start: position,
            zoom: false,
            text: false,
        });
    }

    #[cfg(any(windows, test))]
    fn title_press(&self, start: Point<Pixels>, clicks: usize) {
        // GPUI counts consecutive clicks (1, 2, 3, 4) across a resize.
        let zoom = clicks > 0 && clicks.is_multiple_of(2);
        self.state.set(Gesture::Pressed {
            start,
            zoom,
            text: false,
        });
    }

    fn finish(&self, end: Point<Pixels>) -> bool {
        let zoom = matches!(self.state.get(), Gesture::Pressed { start, zoom: true, .. }
            if (end - start).magnitude() < 4.);
        self.release();
        zoom
    }

    pub(crate) fn moved(&self) -> bool {
        matches!(self.state.get(), Gesture::Moving)
    }

    pub(crate) fn track(&self, position: Point<Pixels>, left: bool) -> Option<Point<Pixels>> {
        let Gesture::Pressed { start, text, .. } = self.state.get() else {
            return None;
        };
        if !left {
            self.cancel();
            return None;
        }
        if (position - start).magnitude() < 4. {
            return None;
        }
        // Once a horizontal selection starts, crossing the text bounds or
        // moving to another line must never convert it to a window move.
        let delta = position - start;
        if text {
            if delta.x.abs() >= delta.y.abs() {
                self.state.set(Gesture::Idle);
                return None;
            }
            // A few pixels of vertical jitter often precede text selection.
            if delta.y.abs() < px(8.) {
                return None;
            }
        }
        self.state.set(Gesture::Moving);
        Some(delta)
    }

    pub(crate) fn release(&self) {
        if !self.moved() {
            self.state.set(Gesture::Idle);
        }
    }

    // Preserve the native editor's mouse-down and double-click handling.
    // Only an editor with text needs a separate selection threshold.
    pub(crate) fn over_text(&self) {
        if let Gesture::Pressed { start, zoom, .. } = self.state.get() {
            self.state.set(Gesture::Pressed {
                start,
                zoom,
                text: true,
            });
        }
    }

    pub(crate) fn bind(&self, region: Div) -> impl IntoElement {
        let header = self.clone();
        let outside = self.clone();
        let drag = self.clone();
        region
            .id("popup-drag-region")
            // Observe the entire row before any input stops the bubble phase.
            // Leave the original events intact for focus, IME and double clicks.
            .capture_any_mouse_down(move |e, _, _| {
                if e.button == MouseButton::Left {
                    header.press(e.position);
                } else {
                    header.cancel();
                }
            })
            .on_mouse_down_out(move |_, _, _| outside.cancel())
            // Registered last so GPUI clears its pending button presses during
            // capture before we consume a post-move release during bubbling.
            .child(canvas(|_, _, _| (), move |_, _, w, _| drag.listen(w, true)).absolute())
    }

    // Listen on the whole window. The first move may already be outside
    // the header, and Windows only grants capture after the initial press.
    fn listen(self, window: &mut Window, toolbar: bool) {
        // An earlier press may have lost capture to another window.
        if !toolbar {
            let reset = self.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    reset.cancel();
                }
            });
        }
        let release = self.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
            // On Windows, GPUI releases mouse capture before MouseUp. While
            // captured, the OS can ignore SC_MAXIMIZE and SC_RESTORE.
            if phase == DispatchPhase::Capture
                && e.button == MouseButton::Left
                && release.finish(e.position)
            {
                cx.stop_propagation();
                toggle_zoom(w);
            }
            if toolbar
                && phase == DispatchPhase::Bubble
                && e.button == MouseButton::Left
                && release.moved()
            {
                // Consume just the release that belongs to this move.
                release.cancel();
                cx.stop_propagation();
            }
        });
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let left = e.pressed_button == Some(MouseButton::Left);
            if let Some(delta) = self.track(e.position, left) {
                if toolbar {
                    cx.stop_propagation();
                }
                crate::platform::start_window_move(w, delta);
            }
        });
    }
}

/// Secondary windows rebuild their header when focus, text or layout changes.
/// Hold the gesture in window-local state across frames, retaining Div hit tests
/// so buttons laid over the header and modal scrims never become drag handles.
pub(crate) fn drag_surface(region: Div) -> Div {
    #[cfg(windows)]
    {
        title_surface(region, false)
    }
    #[cfg(not(windows))]
    {
        region.window_control_area(WindowControlArea::Drag)
    }
}

#[cfg(windows)]
fn title_surface(region: Div, zoomable: bool) -> Div {
    let painted = Rc::new(std::cell::OnceCell::<HeaderDrag>::new());
    let press = painted.clone();
    region
        .on_mouse_down(MouseButton::Left, move |e, _, _| {
            if let Some(drag) = press.get() {
                if zoomable {
                    drag.title_press(e.position, e.click_count);
                } else {
                    drag.press(e.position);
                }
            }
        })
        .child(
            canvas(
                |_, w, c| {
                    w.use_keyed_state("dingdong-inert-drag", c, |_, _| HeaderDrag::default())
                        .read(c)
                        .clone()
                },
                move |_, drag, w, _| {
                    let _ = painted.set(drag.clone());
                    drag.listen(w, false);
                },
            )
            .absolute(),
        )
}

/// Only attach this to inert title regions. A search, close or navigation
/// control must never hand its double-click to the window.
pub(crate) fn zoomable_title(region: Div) -> Div {
    #[cfg(windows)]
    {
        title_surface(region, true)
    }
    #[cfg(not(windows))]
    {
        region
    }
}

pub(crate) fn toggle_zoom(w: &Window) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsZoomed, PostMessageW, SC_MAXIMIZE, SC_RESTORE, WM_SYSCOMMAND,
        };
        let hwnd = crate::platform::hwnd(w);
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let command = if IsZoomed(hwnd) != 0 {
                SC_RESTORE
            } else {
                SC_MAXIMIZE
            };
            PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0);
        }
    }
    #[cfg(not(windows))]
    w.zoom_window();
}

#[cfg(test)]
mod tests {
    use super::HeaderDrag;
    use gpui::{point, px};

    #[test]
    fn double_click_zooms_once_on_release() {
        let drag = HeaderDrag::default();
        let pos = point(px(72.), px(16.));
        for n in 1..=6 {
            drag.title_press(pos, n);
            assert_eq!(drag.finish(pos), n % 2 == 0);
            assert!(!drag.finish(pos));
        }
    }

    #[test]
    fn text_drag_commits_to_selection_or_window_move_once() {
        let drag = HeaderDrag::default();
        let origin = point(px(120.), px(32.));
        let horizontal = point(px(103.), px(31.));
        let vertical = point(px(122.), px(50.));
        drag.press(origin);
        drag.over_text();
        assert_eq!(drag.track(point(px(122.), px(36.)), true), None);
        assert_eq!(drag.track(horizontal, true), None);
        assert_eq!(drag.track(vertical, true), None);
        assert!(!drag.moved());
        drag.press(origin);
        drag.over_text();
        assert_eq!(drag.track(point(px(122.), px(36.)), true), None);
        assert_eq!(drag.track(vertical, true), Some(vertical - origin));
        assert!(drag.moved());
        drag.press(origin);
        assert_eq!(drag.track(horizontal, true), Some(horizontal - origin));
    }

    #[test]
    fn never_zoom_after_drag_cancel_or_plain_header_press() {
        let drag = HeaderDrag::default();
        let pos = point(px(72.), px(16.));
        let far = point(px(78.), px(16.));
        drag.title_press(pos, 2);
        assert!(drag.track(far, true).is_some());
        assert!(!drag.finish(pos));
        drag.title_press(pos, 2);
        assert!(!drag.finish(far));
        drag.title_press(pos, 2);
        drag.track(pos, false);
        assert!(!drag.finish(pos));
        drag.press(pos);
        assert!(!drag.finish(pos));
    }
}
