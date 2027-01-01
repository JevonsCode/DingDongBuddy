//! Overlay shared by the two virtual lists. Animation advances only on
//! rendered frames, and a wheel, drag or keyboard scroll takes precedence.
use super::*;
use gpui_component::scroll::ScrollbarHandle;
use std::time::{Duration, Instant};

const DURATION: Duration = Duration::from_millis(180);

#[derive(Default)]
pub(crate) struct BackToTop(Option<Flight>);

struct Flight {
    start: Instant,
    distance: Pixels,
    last: Pixels,
}

fn visible(distance: Pixels, viewport: Pixels) -> bool {
    viewport > px(0.) && distance > viewport
}
fn remaining(distance: Pixels, elapsed: Duration) -> Pixels {
    let left = 1. - (elapsed.as_secs_f32() / DURATION.as_secs_f32()).min(1.);
    distance * left * left * left
}

impl BackToTop {
    pub fn is_returning(&self) -> bool {
        self.0.is_some()
    }

    pub fn cancel(&mut self) {
        self.0 = None;
    }

    pub fn start(&mut self, handle: &impl ScrollbarHandle) {
        self.begin(handle, crate::platform::motion_enabled(), Instant::now());
    }

    fn begin(&mut self, handle: &impl ScrollbarHandle, animate: bool, now: Instant) {
        let offset = handle.offset();
        let distance = -offset.y;
        self.cancel();
        if animate && distance > px(0.) {
            self.0 = Some(Flight {
                start: now,
                distance,
                last: distance,
            });
        } else {
            handle.set_offset(point(offset.x, px(0.)));
        }
    }

    fn advance(&mut self, handle: &impl ScrollbarHandle, now: Instant) {
        let Some(flight) = self.0.as_mut() else {
            return;
        };
        let offset = handle.offset();
        if (offset.y + flight.last).abs() > px(1.) {
            self.cancel();
            return;
        }
        let distance = remaining(flight.distance, now.saturating_duration_since(flight.start));
        let distance = if distance < px(0.5) { px(0.) } else { distance };
        handle.set_offset(point(offset.x, -distance));
        flight.last = distance;
        if distance == px(0.) {
            self.cancel();
        }
    }

    pub fn show(
        &mut self,
        handle: &impl ScrollbarHandle,
        viewport: Pixels,
        w: &mut Window,
    ) -> bool {
        self.advance(handle, Instant::now());
        if self.is_returning() {
            w.request_animation_frame();
        }
        visible(-handle.offset().y, viewport)
    }
}

pub(crate) fn top_button<T: 'static>(
    p: Palette,
    cx: &mut Context<T>,
    activate: fn(&mut T, &mut Window, &mut Context<T>),
) -> impl IntoElement {
    icon_control("back-to-top", p)
        .absolute()
        // Leave the trailing timestamp and action column usable under the overlay.
        .right(px(96.))
        .bottom(px(12.))
        .size(px(32.))
        .bg(rgb(p.surface))
        .border_1()
        .shadow_sm()
        .border_color(rgb(p.border))
        .occlude()
        .tooltip(|w, c| Tooltip::element(|_, _| crate::locale::ui("返回顶部")).build(w, c))
        .child(
            svg()
                .path(symbol_path("arrow-down-to-line"))
                .size(px(18.))
                .text_color(rgb(p.sub))
                .with_transformation(Transformation::rotate(percentage(0.5))),
        )
        .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
            if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                c.stop_propagation();
                if !e.is_held && !e.keystroke.modifiers.modified() {
                    activate(s, w, c);
                }
            }
        }))
        .on_click(cx.listener(move |s, _, w, c| {
            c.stop_propagation();
            activate(s, w, c);
        }))
}

#[cfg(test)]
mod tests {
    use super::{BackToTop, DURATION, remaining, visible};
    use gpui::{Pixels, Point, Size, point, px, size};
    use gpui_component::scroll::ScrollbarHandle;
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };

    struct Mock(Cell<Point<Pixels>>);
    impl ScrollbarHandle for Mock {
        fn offset(&self) -> Point<Pixels> {
            self.0.get()
        }
        fn set_offset(&self, p: Point<Pixels>) {
            self.0.set(p)
        }
        fn content_size(&self) -> Size<Pixels> {
            size(px(320.), px(2400.))
        }
    }

    #[test]
    fn appears_only_beyond_one_measured_viewport() {
        assert!(!visible(px(1.), px(0.)));
        assert!(!visible(px(390.), px(390.)));
        assert!(visible(px(390.25), px(390.)));
        assert!(!visible(px(-1.), px(390.)));
    }

    #[test]
    fn ease_out_and_reduced_motion_finish_at_the_real_origin() {
        let mut control = BackToTop::default();
        let now = Instant::now();
        let list = Mock(Cell::new(point(px(-3.), px(-1600.))));
        control.begin(&list, true, now);
        assert!(control.is_returning());
        control.advance(&list, now + DURATION / 2);
        assert_eq!(list.offset(), point(px(-3.), px(-200.)));
        control.advance(&list, now + DURATION);
        assert_eq!(list.offset(), point(px(-3.), px(0.)));
        assert!(!control.is_returning());
        assert_eq!(remaining(px(1600.), Duration::from_secs(1)), px(0.));
        list.set_offset(point(px(0.), px(-1100.)));
        control.begin(&list, false, now);
        assert_eq!(list.offset().y, px(0.));
        assert!(!control.is_returning());
    }

    #[test]
    fn manual_scroll_cancels_the_remaining_frames() {
        let mut control = BackToTop::default();
        let now = Instant::now();
        let list = Mock(Cell::new(point(px(0.), px(-1200.))));
        control.begin(&list, true, now);
        control.advance(&list, now + DURATION / 3);
        list.set_offset(point(px(0.), px(-583.)));
        control.advance(&list, now + DURATION);
        assert_eq!(list.offset().y, px(-583.));
        assert!(!control.is_returning());
    }
}
