//! A reversible transition per badge. Scroll offsets refer to the original list.
const DURATION: f32 = 0.46;

// Normalized timing of the desktop pin-stack motion, including its small overshoot.
pub(super) fn spring(t: f32) -> f32 {
    const STOPS: [(f32, f32); 12] = [
        (0., 0.),
        (0.0105, 0.009),
        (0.021, 0.035),
        (0.044, 0.141),
        (0.129, 0.723),
        (0.167, 0.938),
        (0.204, 1.017),
        (0.244, 1.041),
        (0.286, 1.036),
        (0.372, 1.013),
        (0.454, 0.998),
        (1., 1.),
    ];
    if t <= 0. {
        return 0.;
    }
    for &[(x, y), (end, target)] in STOPS.array_windows() {
        if t <= end {
            return y + (target - y) * ((t - x) / (end - x));
        }
    }
    1.
}

#[derive(Clone, Copy, Default)]
struct Transition {
    from: f32,
    to: f32,
    start: f32,
}
impl Transition {
    fn value(self, age: f32) -> f32 {
        if self.from == self.to || age >= self.start + DURATION {
            self.to
        } else {
            self.from + (self.to - self.from) * spring((age - self.start) / DURATION)
        }
    }
}

#[derive(Default)]
pub(super) struct Hover {
    active: Option<usize>,
    transitions: Vec<Transition>,
    until: f32,
}

impl Hover {
    pub(super) fn update(&mut self, target: Option<usize>, age: f32, motion: bool) -> bool {
        if self.active == target {
            return false;
        }
        for i in [self.active, target].into_iter().flatten() {
            if i >= self.transitions.len() {
                self.transitions.resize(i + 1, Transition::default());
            }
            let item = &mut self.transitions[i];
            let to = if target == Some(i) { 1. } else { 0. };
            *item = Transition {
                from: if motion { item.value(age) } else { to },
                to,
                start: age,
            };
        }
        self.active = target;
        self.until = if motion { age + DURATION } else { 0. };
        true
    }
    pub(super) fn moving(&self, age: f32) -> bool {
        age < self.until
    }
    pub(super) fn scale(&self, index: usize, age: f32) -> f32 {
        self.transitions
            .get(index)
            .map_or(1., |t| 1. + 0.12 * t.value(age))
    }
}
