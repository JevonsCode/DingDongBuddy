#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum Pose {
    Normal,
    Reminder,
    Resting,
    Sleeping,
    Thinking,
}

pub(super) const SHAKE_MS: u64 = 420;
const TAP_WINDOW: u64 = 5_000;
const THINKING: u64 = 2_000;
const REST: u64 = 180_000;
const SLEEP: u64 = 300_000;

pub(super) struct State {
    last_wake: u64,
    latest_agent: Option<i64>,
    sampled_agent: bool,
    unseen: bool,
    last_tap: Option<u64>,
    tap_window_ends: u64,
    taps: u8,
    thinking_ends: u64,
    #[cfg(windows)]
    preview_until: u64,
}
impl State {
    pub(super) fn new(now: u64) -> Self {
        Self {
            last_wake: now,
            latest_agent: None,
            sampled_agent: false,
            unseen: false,
            last_tap: None,
            tap_window_ends: 0,
            taps: 0,
            thinking_ends: 0,
            #[cfg(windows)]
            preview_until: 0,
        }
    }
    pub(super) fn tap(&mut self, now: u64) {
        if self.taps == 0 || now >= self.tap_window_ends {
            self.taps = 0;
            self.tap_window_ends = now.saturating_add(TAP_WINDOW);
        }
        self.last_tap = Some(now);
        self.taps += 1;
        if self.taps == 3 {
            self.taps = 0;
            self.thinking_ends = now.saturating_add(THINKING);
        }
    }
    pub(super) fn captured(&mut self, now: u64) {
        self.last_wake = now;
    }
    pub(super) fn agent(&mut self, now: u64, latest: Option<i64>, unseen: bool) {
        if (self.sampled_agent && latest.is_some() && latest > self.latest_agent)
            || (self.unseen && !unseen)
        {
            self.last_wake = now;
        }
        if latest > self.latest_agent {
            self.latest_agent = latest;
        }
        self.sampled_agent = true;
        self.unseen = unseen;
    }
    pub(super) fn pose(&self, now: u64) -> Pose {
        if now < self.thinking_ends {
            return Pose::Thinking;
        }
        self.base_pose(now)
    }
    fn base_pose(&self, now: u64) -> Pose {
        if self.unseen {
            return Pose::Reminder;
        }
        match now.saturating_sub(self.last_wake) {
            SLEEP.. => Pose::Sleeping,
            REST.. => Pose::Resting,
            _ => Pose::Normal,
        }
    }
    #[cfg(windows)]
    pub(super) fn preview_sleep(&mut self, now: u64) {
        self.preview_until = now.saturating_add(2_000);
    }
    #[cfg(windows)]
    pub(super) fn tray_idle(&self, now: u64) -> crate::platform::TrayIdle {
        use crate::platform::TrayIdle;
        if now < self.preview_until {
            return TrayIdle::Sleeping;
        }
        // Popup taps are local. Only delivered, unacknowledged notifications
        // may light the tray, not unread history left in the activity list.
        match self.base_pose(now) {
            Pose::Resting => TrayIdle::Resting,
            Pose::Sleeping => TrayIdle::Sleeping,
            _ => TrayIdle::Awake,
        }
    }
    pub(super) fn next_wake(&self, now: u64) -> Option<u64> {
        let thinking = self.thinking_ends.checked_sub(now).filter(|&ms| ms > 0);
        #[cfg(windows)]
        let preview = self.preview_until.checked_sub(now).filter(|&ms| ms > 0);
        #[cfg(not(windows))]
        let preview = None;
        [thinking, preview, self.next_idle(now)]
            .into_iter()
            .flatten()
            .min()
    }
    fn next_idle(&self, now: u64) -> Option<u64> {
        if self.unseen {
            return None;
        }
        let elapsed = now.saturating_sub(self.last_wake);
        [REST, SLEEP]
            .into_iter()
            .find(|&x| x > elapsed)
            .map(|next| next - elapsed)
    }
    pub(super) fn shake_frame(&self, now: u64) -> Option<usize> {
        let elapsed = now.saturating_sub(self.last_tap?);
        if elapsed >= SHAKE_MS {
            return None;
        }
        // Flutter applies Curves.easeOut to the entire weighted sequence. Its cubic
        // has control points (0,0), (0.58,1); solve time along x before reading y.
        let x = elapsed as f32 / SHAKE_MS as f32;
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..14 {
            let t = (lo + hi) * 0.5;
            if 3.0 * (1.0 - t) * t * t * 0.58 + t * t * t < x {
                lo = t;
            } else {
                hi = t;
            }
        }
        let t = (lo + hi) * 0.5;
        let pos = (3.0 * (1.0 - t) * t * t + t * t * t) * 100.0;
        let mut previous = (0.0, 0.0);
        for (end, to) in [
            (18.0, -0.13f32),
            (42.0, 0.12),
            (64.0, -0.08),
            (82.0, 0.05),
            (100.0, 0.0),
        ] {
            if pos <= end {
                let radians =
                    previous.1 + (to - previous.1) * (pos - previous.0) / (end - previous.0);
                return Some((radians.to_degrees().round() as i32 + 8).clamp(0, 16) as usize);
            }
            previous = (end, to);
        }
        Some(8)
    }
}
#[cfg(test)]
mod tests {
    use super::{Pose, State};
    #[cfg(windows)]
    #[test]
    fn tray_uses_real_idle_time_during_taps_and_temporary_previews() {
        use crate::platform::TrayIdle::*;
        let mut state = State::new(0);
        state.agent(2, Some(1000), false);
        for at in [179_100, 179_200, 179_300] {
            state.tap(at);
        }
        assert_eq!(state.pose(179_500), Pose::Thinking);
        assert_eq!(state.tray_idle(179_500), Awake);
        assert_eq!(state.next_wake(179_500), Some(500));
        assert_eq!(state.tray_idle(180_000), Resting);
        assert_eq!(state.next_wake(180_000), Some(1300));
        state.preview_sleep(200_000);
        assert_eq!(state.tray_idle(200_000), Sleeping);
        assert_eq!(state.pose(200_000), Pose::Resting);
        state.preview_sleep(201_000);
        assert_eq!(state.next_wake(202_000), Some(1000));
        assert_eq!(state.tray_idle(202_999), Sleeping);
        assert_eq!(state.tray_idle(203_000), Resting);
        assert_eq!(state.tray_idle(300_000), Sleeping);
        assert_eq!(state.next_wake(300_000), None);
        state.captured(301_000);
        assert_eq!(state.tray_idle(301_000), Awake);
        state.preview_sleep(481_000);
        state.agent(481_010, Some(1001), true);
        assert_eq!(state.next_wake(481_010), Some(1990));
        assert_eq!(state.tray_idle(483_000), Awake);
        assert_eq!(state.next_wake(483_000), None);
        state.agent(890_000, Some(1001), false);
        assert_eq!(state.tray_idle(890_000), Awake);
        assert_eq!(state.next_wake(890_000), Some(180_000));
    }
    #[test]
    fn idle_transitions_share_the_wake_baseline_and_old_history_does_not_wake() {
        let mut s = State::new(0);
        s.agent(30, Some(123456789), false);
        assert_eq!(s.next_wake(30), Some(179970));
        assert_eq!(s.pose(179999), Pose::Normal);
        assert_eq!(s.pose(180000), Pose::Resting);
        s.agent(240000, Some(123456789), false);
        assert_eq!(s.pose(300000), Pose::Sleeping);
        s.captured(350000);
        assert_eq!(s.pose(350000), Pose::Normal);
        s.agent(600000, Some(123456790), false);
        assert_eq!(s.pose(600000), Pose::Normal);
    }
    #[test]
    fn reminder_wins_idle_and_clear_starts_fresh_deadlines() {
        let mut s = State::new(10);
        s.agent(30, Some(44), true);
        assert_eq!(s.pose(440000), Pose::Reminder);
        assert!(s.next_wake(440000).is_none());
        s.agent(440001, Some(44), false);
        assert_eq!(s.pose(440002), Pose::Normal);
        assert_eq!(s.next_wake(440002), Some(179999));
    }
    #[test]
    fn third_tap_uses_a_fixed_window_and_thinking_is_temporary() {
        let mut s = State::new(0);
        s.tap(100);
        s.tap(4900);
        s.tap(5100);
        assert_eq!(s.pose(5100), Pose::Normal);
        s.tap(5200);
        s.tap(5300);
        assert_eq!(s.pose(5300), Pose::Thinking);
        assert_ne!(s.shake_frame(5370), Some(8));
        assert!(s.shake_frame(5720).is_none());
        assert_eq!(s.next_wake(5700), Some(1600));
        assert_eq!(s.pose(7300), Pose::Normal);
    }
}
