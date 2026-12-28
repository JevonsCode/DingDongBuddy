//! Return a chosen entry only to the same window that had focus when
//! DingDong was invoked. Waiting for a shortcut to be released may span frames.
use super::*;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Destination {
    hwnd: isize,
    pid: u32,
    thread: u32,
}

thread_local! {
    static PREVIOUS:Cell<Option<Destination>>=const{Cell::new(None)};
}

fn external_window(handle: HWND) -> Option<Destination> {
    let mut pid = 0;
    if handle.is_null() {
        return None;
    }
    unsafe {
        let thread = GetWindowThreadProcessId(handle, &mut pid);
        if pid == 0 || thread == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        Some(Destination {
            hwnd: handle as isize,
            pid,
            thread,
        })
    }
}

pub(super) fn remember_window(fore: HWND) {
    if let Some(destination) = external_window(fore) {
        PREVIOUS.set(Some(destination));
    } else if fore.is_null() {
        PREVIOUS.set(None);
    }
}

pub struct PasteAttempt {
    target: Option<Destination>,
    sequence: u32,
    start: Instant,
}

#[derive(PartialEq, Eq, Debug)]
enum Decision {
    Ready,
    Wait,
    Manual,
    Changed,
}

fn decide(
    sequence_matches: bool,
    destination_matches: bool,
    focused: bool,
    pressed: bool,
    elapsed: Duration,
) -> Decision {
    if !sequence_matches {
        return Decision::Changed;
    }
    if !destination_matches || !focused || elapsed > Duration::from_millis(700) {
        return Decision::Manual;
    }
    if pressed {
        Decision::Wait
    } else {
        Decision::Ready
    }
}

impl PasteAttempt {
    pub fn new() -> Self {
        Self {
            target: PREVIOUS.get(),
            sequence: crate::windows_clipboard::last_written(),
            start: Instant::now(),
        }
    }

    fn unchanged(&self) -> bool {
        self.sequence != 0 && crate::windows_clipboard::sequence() == self.sequence
    }

    pub fn poll(&self, w: &Window) -> super::super::PasteOutcome {
        use super::super::PasteOutcome::*;
        let Some(expected) = self.target else {
            return Manual;
        };
        let target = expected.hwnd as HWND;
        let matches = PREVIOUS.get() == Some(expected) && external_window(target) == Some(expected);
        unsafe {
            let owned = hwnd(w);
            // Do not combine an outstanding Shift, Alt or launcher chord
            // with the paste shortcut in the receiving app.
            let held = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
                .into_iter()
                .any(|k| GetKeyState(i32::from(k)) < 0);
            match decide(
                self.unchanged(),
                matches
                    && IsWindowVisible(target) != 0
                    && IsWindowEnabled(target) != 0
                    && IsIconic(target) == 0,
                !owned.is_null() && GetForegroundWindow() == owned,
                held,
                self.start.elapsed(),
            ) {
                Decision::Changed => return Changed,
                Decision::Wait => return Waiting,
                Decision::Manual => return Manual,
                Decision::Ready => {}
            }
            if SetForegroundWindow(target) == 0
                || GetForegroundWindow() != target
                || external_window(target) != Some(expected)
            {
                return Manual;
            }
            if !self.unchanged() {
                return Changed;
            }
            let key = |code, flags| {
                let mut e: INPUT = std::mem::zeroed();
                e.r#type = INPUT_KEYBOARD;
                e.Anonymous.ki.wVk = code;
                e.Anonymous.ki.dwFlags = flags;
                e
            };
            let events = [
                key(VK_CONTROL, 0),
                key(0x56, 0),
                key(0x56, KEYEVENTF_KEYUP),
                key(VK_CONTROL, KEYEVENTF_KEYUP),
            ];
            if GetForegroundWindow() != target
                || SendInput(
                    events.len() as u32,
                    events.as_ptr(),
                    std::mem::size_of::<INPUT>() as i32,
                ) != events.len() as u32
            {
                return Manual;
            }
            ShowWindow(owned, SW_HIDE);
            Sent
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Decision, Duration, decide};
    #[test]
    fn waiting_for_modifiers_never_authorizes_a_changed_clipboard_or_window() {
        let now = Duration::from_millis(24);
        assert_eq!(decide(true, true, true, true, now), Decision::Wait);
        assert_eq!(decide(true, true, true, false, now), Decision::Ready);
        for pressed in [false, true] {
            assert_eq!(decide(false, true, true, pressed, now), Decision::Changed);
            assert_eq!(decide(true, false, true, pressed, now), Decision::Manual);
            assert_eq!(decide(true, true, false, pressed, now), Decision::Manual);
            assert_eq!(
                decide(true, true, true, pressed, Duration::from_secs(1)),
                Decision::Manual
            );
        }
    }
}
