//! Global desktop coordinates in points. AX's origin is the top left of
//! the primary screen, while AppKit's is the bottom left of that screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect(pub f64, pub f64, pub f64, pub f64);

impl Rect {
    fn usable(self) -> bool {
        let Self(x, y, w, h) = self;
        [x, y, x + w, y + h].iter().all(|v| v.is_finite()) && w > 0. && h > 0.
    }

    fn contains(self, (x, y): (f64, f64)) -> bool {
        x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
    }

    fn overlap(self, other: Rect) -> f64 {
        let dx = (self.0 + self.2).min(other.0 + other.2) - self.0.max(other.0);
        let dy = (self.1 + self.3).min(other.1 + other.3) - self.1.max(other.1);
        dx.max(0.) * dy.max(0.)
    }
}

pub(super) fn placement(
    screens: &[(Rect, Rect)],
    focused_ax: Option<Rect>,
    mouse: (f64, f64),
    panel: Rect,
) -> Option<Rect> {
    let primary = screens.first()?.0;
    let focus = focused_ax
        .filter(|r| r.usable())
        .map(|Rect(x, y, w, h)| Rect(primary.0 + x, primary.1 + primary.3 - y - h, w, h));
    let usable = || {
        screens
            .iter()
            .filter(|(bounds, visible)| bounds.usable() && visible.usable())
    };
    let active = focus
        .and_then(|target| {
            usable()
                .map(|(screen, work)| (screen.overlap(target), work))
                .filter(|(area, _)| *area > 0.)
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, work)| work)
        })
        .or_else(|| {
            usable()
                .find(|(screen, _)| screen.contains(mouse))
                .map(|v| &v.1)
        })
        .or_else(|| usable().next().map(|v| &v.1))?;
    if !panel.usable() {
        return None;
    }
    let w = panel.2.min(active.2);
    let h = panel.3.min(active.3);
    // Keep a user's positioning when already on the right display.
    let (x, y) = if active.contains((panel.0 + panel.2 / 2., panel.1 + panel.3 / 2.)) {
        (panel.0, panel.1)
    } else {
        (
            active.0 + (active.2 - w) / 2.,
            active.1 + (active.3 - h) / 2.,
        )
    };
    Some(Rect(
        x.clamp(active.0, active.0 + (active.2 - w)),
        y.clamp(active.1, active.1 + (active.3 - h)),
        w,
        h,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    const PRIMARY: (Rect, Rect) = (Rect(0., 0., 1440., 900.), Rect(0., 50., 1440., 825.));
    const LEFT: (Rect, Rect) = (
        Rect(-1920., -180., 1920., 1080.),
        Rect(-1920., -180., 1920., 1050.),
    );
    const ABOVE: (Rect, Rect) = (Rect(0., 900., 1200., 800.), Rect(0., 900., 1200., 770.));
    const PANEL: Rect = Rect(60., 80., 390., 725.);
    #[test]
    fn focus_beats_pointer_across_negative_and_vertical_screens() {
        let put = |ax| placement(&[PRIMARY, LEFT, ABOVE], Some(ax), (800., 600.), PANEL).unwrap();
        assert_eq!(
            put(Rect(-920., 10., 1000., 600.)),
            Rect(-1155., -17.5, 390., 725.)
        );
        assert_eq!(
            put(Rect(0., -800., 600., 800.)),
            Rect(405., 922.5, 390., 725.)
        );
        assert_eq!(put(Rect(0., 0., 1440., 900.)), PANEL);
    }
    #[test]
    fn missing_permission_or_unplugged_display_falls_back_and_clamps() {
        assert_eq!(
            placement(&[PRIMARY, LEFT], None, (-1., 200.), PANEL)
                .unwrap()
                .0,
            -1155.
        );
        let stale = Rect(-1400., -90., 2200., 1300.);
        assert_eq!(
            placement(
                &[PRIMARY],
                Some(Rect(-800., 30., 500., 200.)),
                (-40., 100.),
                stale
            ),
            Some(PRIMARY.1)
        );
        assert_eq!(placement(&[], None, (0., 0.), PANEL), None);
        assert_eq!(
            placement(
                &[PRIMARY],
                Some(Rect(f64::NAN, 0., 2., 3.)),
                (1., 1.),
                Rect(1200., 40., 390., 725.)
            ),
            Some(Rect(1050., 50., 390., 725.))
        );
    }
}
