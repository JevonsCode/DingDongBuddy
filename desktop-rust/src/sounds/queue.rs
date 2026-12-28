//! Keep one replaceable audition slot, separate from the real alert FIFO.
//! A busy sound picker must never crowd an incoming reminder out of the queue.
use super::Playback;
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, OnceLock},
};

const CAPACITY: usize = 8;
static PLAYER: OnceLock<Player> = OnceLock::new();

// Exactly one worker calls next(), only after the previous sound finishes.
// Keep its audition state separate from the replaceable pending slot.
#[cfg(any(target_os = "macos", test))]
#[derive(Default, Debug, PartialEq, Eq)]
enum Audition {
    #[default]
    Idle,
    Playing,
    Interrupted,
}

#[derive(Default)]
struct Pending {
    alerts: VecDeque<Playback>,
    audition: Option<Playback>,
    #[cfg(any(target_os = "macos", test))]
    active: Audition,
}

impl Pending {
    fn preview(&mut self, playback: Option<Playback>) {
        self.audition = playback;
        #[cfg(any(target_os = "macos", test))]
        if self.active == Audition::Playing {
            self.active = Audition::Interrupted;
        }
    }
    fn alert(&mut self, playback: Playback) {
        // Never play an outdated preview immediately after a real alert.
        self.preview(None);
        if self.alerts.len() == CAPACITY {
            self.alerts.pop_front();
        }
        self.alerts.push_back(playback);
    }
    fn next(&mut self) -> Option<Playback> {
        #[cfg(any(target_os = "macos", test))]
        {
            self.active = if self.alerts.is_empty() && self.audition.is_some() {
                Audition::Playing
            } else {
                Audition::Idle
            };
        }
        self.alerts.pop_front().or_else(|| self.audition.take())
    }
}

#[derive(Default)]
struct Player {
    state: Mutex<Pending>,
    available: Condvar,
}

impl Player {
    fn take(&self) -> Playback {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(next) = state.next() {
                return next;
            }
            state = self
                .available
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn interrupted() -> bool {
    PLAYER.get().is_some_and(|player| {
        let state = player.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active == Audition::Interrupted
    })
}

fn enqueue(update: impl FnOnce(&mut Pending)) {
    static STARTED: OnceLock<bool> = OnceLock::new();
    let player = PLAYER.get_or_init(Player::default);
    if !STARTED.get_or_init(|| {
        std::thread::Builder::new()
            .name("DingDong reminder audio".into())
            .spawn(move || {
                loop {
                    // Never hold the mutex while opening the output device.
                    let item = player.take();
                    super::play_one(item);
                }
            })
            .is_ok()
    }) {
        return;
    }
    let mut state = player.state.lock().unwrap_or_else(|e| e.into_inner());
    update(&mut state);
    player.available.notify_one();
}

pub(super) fn alert(playback: Playback) {
    enqueue(|s| s.alert(playback));
}

pub(super) fn preview(playback: Option<Playback>) {
    enqueue(|s| s.preview(playback));
}

#[cfg(test)]
mod tests {
    use super::{Audition, CAPACITY, Pending, Playback};
    fn cue(id: i64) -> Playback {
        Playback::Tone {
            sound: "dingWood".to_string(),
            id,
            custom: None,
        }
    }
    fn id(p: &mut Pending) -> Option<i64> {
        p.next().map(|item| match item {
            Playback::Tone { id, .. } => id,
            Playback::Wav(_) => -1,
        })
    }
    #[test]
    fn fast_auditions_cannot_displace_an_alert() {
        let mut pending = Pending::default();
        for i in 0..500 {
            pending.preview(Some(cue(i)));
        }
        pending.alert(cue(124));
        pending.alert(cue(125));
        assert_eq!(id(&mut pending), Some(124));
        assert_eq!(id(&mut pending), Some(125));
        assert_eq!(id(&mut pending), None);
        pending.alert(cue(126));
        for i in 0..500 {
            pending.preview(Some(cue(i)));
        }
        assert_eq!(id(&mut pending), Some(126));
        assert_eq!(id(&mut pending), Some(499));
        assert!(pending.next().is_none());
    }
    #[test]
    fn queued_recordings_use_the_same_replaceable_slot_and_muting_leaves_alerts_alone() {
        let mut pending = Pending::default();
        for i in 0..(CAPACITY + 2) {
            pending.alert(cue(i as i64));
        }
        pending.preview(Some(Playback::Wav(vec![])));
        assert_eq!(id(&mut pending), Some(2));
        pending.preview(None);
        for i in 3..CAPACITY + 2 {
            assert_eq!(id(&mut pending), Some(i as i64));
        }
        assert!(pending.next().is_none());
    }

    #[test]
    fn replacing_or_muting_an_active_audition_interrupts_it() {
        let mut pending = Pending::default();
        pending.preview(Some(Playback::Wav(vec![])));
        assert_eq!(id(&mut pending), Some(-1));
        assert_eq!(pending.active, Audition::Playing);
        pending.preview(Some(cue(1)));
        pending.preview(Some(cue(2)));
        assert_eq!(pending.active, Audition::Interrupted);
        assert_eq!(id(&mut pending), Some(2));
        assert_eq!(pending.active, Audition::Playing);
        pending.preview(super::super::request("muted", 0, None));
        assert_eq!(pending.active, Audition::Interrupted);
        assert!(pending.next().is_none());
        assert_eq!(pending.active, Audition::Idle);
    }

    #[test]
    fn alerts_interrupt_auditions_but_auditions_never_interrupt_alerts() {
        let mut pending = Pending::default();
        pending.preview(Some(cue(1)));
        assert_eq!(id(&mut pending), Some(1));
        pending.alert(cue(42));
        pending.alert(cue(43));
        assert_eq!(pending.active, Audition::Interrupted);
        assert_eq!(id(&mut pending), Some(42));
        pending.preview(Some(cue(2)));
        pending.preview(None);
        assert_eq!(pending.active, Audition::Idle);
        assert_eq!(id(&mut pending), Some(43));
        pending.preview(Some(cue(3)));
        assert_eq!(pending.active, Audition::Idle);
        assert_eq!(id(&mut pending), Some(3));
        assert_eq!(pending.active, Audition::Playing);
    }
}
