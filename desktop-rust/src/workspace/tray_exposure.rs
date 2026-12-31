use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Wait(Duration),
    Cancel,
    Confirm,
}

pub(super) struct Exposure {
    epoch: u64,
    visible_since: Option<Duration>,
}

impl Exposure {
    pub(super) fn new(epoch: u64) -> Self {
        Self {
            epoch,
            visible_since: None,
        }
    }

    pub(super) fn sample(&mut self, elapsed: Duration, visible: bool, epoch: u64) -> Step {
        const DWELL: Duration = Duration::from_millis(500);
        const ACTIVATION: Duration = Duration::from_secs(2);
        if epoch != self.epoch || (self.visible_since.is_none() && elapsed >= ACTIVATION) {
            return Step::Cancel;
        }
        if !visible {
            return if self.visible_since.is_some() {
                Step::Cancel
            } else {
                Step::Wait(Duration::from_millis(20))
            };
        }
        let since = *self.visible_since.get_or_insert(elapsed);
        let remaining = DWELL.saturating_sub(elapsed.saturating_sub(since));
        if remaining.is_zero() {
            Step::Confirm
        } else {
            Step::Wait(remaining)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Exposure, Step::*};
    fn ms(n: u64) -> std::time::Duration {
        std::time::Duration::from_millis(n)
    }

    #[test]
    fn async_show_counts_from_first_visible_sample() {
        let mut view = Exposure::new(2);
        assert_eq!(view.sample(ms(0), false, 2), Wait(ms(20)));
        assert_eq!(view.sample(ms(271), true, 2), Wait(ms(500)));
        assert_eq!(view.sample(ms(770), true, 2), Wait(ms(1)));
        assert_eq!(view.sample(ms(771), true, 2), Confirm);
    }

    #[test]
    fn even_a_brief_hide_or_minimize_cancels_the_original_click() {
        let mut view = Exposure::new(1);
        assert_eq!(view.sample(ms(0), true, 1), Wait(ms(500)));
        assert_eq!(view.sample(ms(500), true, 3), Cancel);
        assert_eq!(view.sample(ms(500), false, 1), Cancel);
        assert_eq!(Exposure::new(1).sample(ms(100), true, 2), Cancel);
    }

    #[test]
    fn a_failed_activation_does_not_acknowledge_an_unrelated_open() {
        assert_eq!(Exposure::new(0).sample(ms(2000), false, 0), Cancel);
        assert_eq!(Exposure::new(0).sample(ms(3000), true, 0), Cancel);
    }
}
