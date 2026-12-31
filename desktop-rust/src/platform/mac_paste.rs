//! A paste belongs to the app, window and focused control that invoked us.
//! An activation request is asynchronous. Never inject an untargeted key event.
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    InPanel,
    Activating,
    Finished,
}

#[derive(Clone, Copy)]
enum Foreground {
    Panel,
    EditorWithKeyPanel,
    Destination,
    Other,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Activate,
    ReleasePanel,
    Verify,
    Manual,
    Changed,
}

const DEADLINE: Duration = Duration::from_millis(700);

// The first AX request to an editor can take tens of milliseconds. Give just
// that read a bounded cold start budget, then keep paste checks responsive.
fn capture_focused_window<T>(
    shortcut: bool,
    mut set_timeout: impl FnMut(Duration) -> bool,
    read: impl FnOnce() -> Option<T>,
) -> Option<T> {
    const QUICK: Duration = Duration::from_millis(15);
    let initial = if shortcut {
        Duration::from_millis(100)
    } else {
        QUICK
    };
    if !set_timeout(initial) {
        return None;
    }
    let window = read()?;
    if shortcut && !set_timeout(QUICK) {
        return None;
    }
    Some(window)
}

fn decide(
    stage: Stage,
    foreground: Foreground,
    unchanged: bool,
    allowed: bool,
    modifiers: bool,
    elapsed: Duration,
) -> Step {
    if !unchanged {
        return Step::Changed;
    }
    if !allowed || elapsed >= DEADLINE {
        return Step::Manual;
    }
    match (stage, foreground) {
        (Stage::InPanel, Foreground::EditorWithKeyPanel) if !modifiers => Step::ReleasePanel,
        (Stage::InPanel | Stage::Activating, Foreground::EditorWithKeyPanel) => Step::Wait,
        (Stage::InPanel, Foreground::Panel) if !modifiers => Step::Activate,
        (Stage::InPanel | Stage::Activating, Foreground::Panel) => Step::Wait,
        (Stage::Activating, Foreground::Destination) if modifiers => Step::Wait,
        (Stage::Activating, Foreground::Destination) => Step::Verify,
        _ => Step::Manual,
    }
}

#[cfg(target_os = "macos")]
pub use native::PasteAttempt;
#[cfg(target_os = "macos")]
pub(crate) use native::{
    forget_window, next_paste_marker, record_paste_write, remember_shortcut, remember_window,
};

#[cfg(target_os = "macos")]
mod native {
    use super::super::{PasteOutcome, hide, mac_space::Rect};
    use super::{DEADLINE, Foreground, Stage, Step, decide};
    use gpui::Window;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSApplicationActivationOptions, NSPasteboard, NSRunningApplication, NSWorkspace,
    };
    use objc2_foundation::NSString;
    use std::{
        cell::{Cell, RefCell},
        ffi::c_void,
        ptr::{self, NonNull},
        sync::atomic::{AtomicU64, Ordering},
        time::Instant,
    };

    type Handle = *mut c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXUIElementCreateApplication(pid: i32) -> Handle;
        fn AXUIElementSetMessagingTimeout(element: Handle, seconds: f32) -> i32;
        fn AXUIElementCopyAttributeValue(
            element: Handle,
            attribute: *const c_void,
            value: *mut Handle,
        ) -> i32;
        fn AXUIElementGetTypeID() -> usize;
        fn AXValueGetTypeID() -> usize;
        fn AXValueGetType(value: Handle) -> u32;
        fn AXValueGetValue(value: Handle, kind: u32, out: *mut c_void) -> bool;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(value: Handle);
        fn CFGetTypeID(value: Handle) -> usize;
        fn CFEqual(a: Handle, b: Handle) -> bool;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightPostEventAccess() -> bool;
        fn CGEventSourceFlagsState(state: i32) -> u64;
        fn CGEventCreateKeyboardEvent(source: Handle, key: u16, down: bool) -> Handle;
        fn CGEventSetFlags(event: Handle, flags: u64);
        fn CGEventPostToPid(pid: i32, event: Handle);
    }

    // Sole owner of one Create/Copy reference from AX or Core Graphics.
    struct Owned(NonNull<c_void>);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: Created with a +1 retain count and never cloned.
            unsafe { CFRelease(self.0.as_ptr()) }
        }
    }

    fn permitted() -> bool {
        // SAFETY: Both are preflight queries. Neither requests access.
        unsafe { AXIsProcessTrusted() && CGPreflightPostEventAccess() }
    }

    const COMMAND: u64 = 1 << 20;
    fn held() -> bool {
        const HID_SYSTEM_STATE: i32 = 1;
        const MODIFIERS: u64 = COMMAND | (1 << 17) | (1 << 18) | (1 << 19) | (1 << 23);
        // SAFETY: Query only modifier flags, not a keyboard stream.
        unsafe { CGEventSourceFlagsState(HID_SYSTEM_STATE) & MODIFIERS != 0 }
    }

    fn attribute(app: &Owned, name: &str) -> Option<Owned> {
        let key = NSString::from_str(name);
        let mut value = ptr::null_mut();
        // SAFETY: The NSString is toll-free bridged to CFString and stays live
        // through the call. The returned +1 value is checked before use.
        unsafe {
            if AXUIElementCopyAttributeValue(
                app.0.as_ptr(),
                ptr::from_ref(&*key).cast(),
                &mut value,
            ) != 0
            {
                return None;
            }
            Some(Owned(NonNull::new(value)?))
        }
    }

    fn focused_attribute(app: &Owned, name: &str) -> Option<Owned> {
        let value = attribute(app, name)?;
        // SAFETY: a successful Copy result owns a live CF object.
        unsafe { (CFGetTypeID(value.0.as_ptr()) == AXUIElementGetTypeID()).then_some(value) }
    }

    fn window_bounds(window: &Owned) -> Option<Rect> {
        fn pair(element: &Owned, name: &str, kind: u32) -> Option<[f64; 2]> {
            let value = attribute(element, name)?;
            let ptr = value.0.as_ptr();
            let mut out = [0f64; 2];
            // SAFETY: both 64-bit CGPoint and CGSize contain two CGFloats.
            // Only read a matching AXValue and keep it retained during copy.
            unsafe {
                (CFGetTypeID(ptr) == AXValueGetTypeID()
                    && AXValueGetType(ptr) == kind
                    && AXValueGetValue(ptr, kind, out.as_mut_ptr().cast()))
                .then_some(out)
            }
        }
        let [x, y] = pair(window, "AXPosition", 1)?;
        let [width, height] = pair(window, "AXSize", 2)?;
        Some(Rect(x, y, width, height))
    }

    fn trusted() -> bool {
        // SAFETY: a read-only query, with no permission prompt.
        unsafe { AXIsProcessTrusted() }
    }

    struct Target {
        app: Retained<NSRunningApplication>,
        pid: i32,
        access: Owned,
        window: Owned,
        field: Owned,
    }

    fn frontmost() -> Option<Retained<NSRunningApplication>> {
        NSWorkspace::sharedWorkspace().frontmostApplication()
    }

    impl Target {
        fn capture(bounds: Option<&mut Option<Rect>>) -> Option<Self> {
            let app = frontmost()?;
            let pid = app.processIdentifier();
            if pid <= 0 || pid as u32 == std::process::id() || !app.isActive() || !trusted() {
                return None;
            }
            // SAFETY: The PID is an existing external application. Keep the
            // timeout local to our own AX reference, never system-wide.
            let access = unsafe { Owned(NonNull::new(AXUIElementCreateApplication(pid))?) };
            let window = super::capture_focused_window(
                bounds.is_some(),
                // SAFETY: access owns this live application reference for both calls.
                |timeout| unsafe {
                    AXUIElementSetMessagingTimeout(access.0.as_ptr(), timeout.as_secs_f32()) == 0
                },
                || focused_attribute(&access, "AXFocusedWindow"),
            )?;
            if let Some(bounds) = bounds {
                if !app.isActive() || frontmost().as_deref() != Some(&*app) {
                    return None;
                }
                *bounds = window_bounds(&window);
            }
            if !permitted() {
                return None;
            }
            let field = focused_attribute(&access, "AXFocusedUIElement")?;
            if frontmost().as_deref() != Some(&*app) || app.isTerminated() {
                return None;
            }
            Some(Self {
                app,
                pid,
                access,
                window,
                field,
            })
        }

        fn foreground(&self, w: &Window, stage: Stage) -> Foreground {
            let Some(current) = frontmost() else {
                return Foreground::Other;
            };
            if current == self.app && self.app.isActive() {
                if w.is_window_active() {
                    Foreground::EditorWithKeyPanel
                } else {
                    Foreground::Destination
                }
            } else if current.processIdentifier() as u32 == std::process::id()
                && (stage == Stage::Activating || w.is_window_active())
            {
                Foreground::Panel
            } else {
                Foreground::Other
            }
        }

        fn valid(&self) -> bool {
            !self.app.isTerminated() && self.app.processIdentifier() == self.pid
        }

        fn same_focus(&self) -> bool {
            [
                ("AXFocusedWindow", &self.window),
                ("AXFocusedUIElement", &self.field),
            ]
            .into_iter()
            .all(|(name, expected)| {
                focused_attribute(&self.access, name).is_some_and(|actual| {
                    // SAFETY: Both references are retained AXUIElements.
                    unsafe { CFEqual(expected.0.as_ptr(), actual.0.as_ptr()) }
                })
            })
        }
    }

    struct Receipt {
        stamp: isize,
        marker: String,
        time: Instant,
    }

    impl Receipt {
        fn matches(&self) -> bool {
            let board = NSPasteboard::generalPasteboard();
            if board.changeCount() != self.stamp {
                return false;
            }
            let key = NSString::from_str(crate::macos_clipboard::OWN_TYPE);
            board.stringForType(&key).is_some_and(|value| {
                value == NSString::from_str(&self.marker) && board.changeCount() == self.stamp
            })
        }
    }

    thread_local! {
        static TARGET: RefCell<Option<Target>> = const { RefCell::new(None) };
        static WRITE: RefCell<Option<Receipt>> = const { RefCell::new(None) };
        static LAUNCH: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn remember_window() {
        LAUNCH.set(LAUNCH.get().wrapping_add(1));
        let target = Target::capture(None);
        TARGET.replace(target);
    }

    pub(crate) fn remember_shortcut() -> Option<Rect> {
        LAUNCH.set(LAUNCH.get().wrapping_add(1));
        let mut bounds = None;
        TARGET.replace(Target::capture(Some(&mut bounds)));
        bounds
    }

    pub(crate) fn forget_window() {
        TARGET.take();
    }

    pub(crate) fn next_paste_marker() -> String {
        static SEQUENCE: AtomicU64 = AtomicU64::new(1);
        WRITE.take();
        format!(
            "{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )
    }

    pub(crate) fn record_paste_write(stamp: isize, marker: String) {
        WRITE.replace(Some(Receipt {
            stamp,
            marker,
            time: Instant::now(),
        }));
    }

    fn key_v(down: bool) -> Option<Owned> {
        const ANSI_V: u16 = 0x09;
        // SAFETY: A null source requests the default event source. Allocate
        // both events before posting either one. No modifier key stays down.
        unsafe {
            let key = Owned(NonNull::new(CGEventCreateKeyboardEvent(
                ptr::null_mut(),
                ANSI_V,
                down,
            ))?);
            CGEventSetFlags(key.0.as_ptr(), COMMAND);
            Some(key)
        }
    }

    pub struct PasteAttempt {
        target: Option<Target>,
        receipt: Option<Receipt>,
        launch: u64,
        stage: Cell<Stage>,
    }

    impl PasteAttempt {
        pub fn new() -> Self {
            Self {
                target: TARGET.take(),
                receipt: WRITE.take(),
                launch: LAUNCH.get(),
                stage: Cell::new(Stage::InPanel),
            }
        }

        pub fn poll(&self, w: &Window) -> PasteOutcome {
            use PasteOutcome::*;
            // Fail closed on every early return. Only explicit waits can retry.
            let stage = self.stage.replace(Stage::Finished);
            let (Some(target), Some(receipt)) = (&self.target, &self.receipt) else {
                return Manual;
            };
            match decide(
                stage,
                target.foreground(w, stage),
                receipt.matches(),
                target.valid() && self.launch == LAUNCH.get() && permitted(),
                held(),
                receipt.time.elapsed(),
            ) {
                Step::Changed => return Changed,
                Step::Manual => return Manual,
                Step::Wait => {
                    self.stage.set(stage);
                    return Waiting;
                }
                Step::ReleasePanel => {
                    // The editor never stopped being frontmost. Relinquish
                    // keyboard focus, then recheck the receipt, PID, original
                    // window and field on a later poll before sending paste.
                    hide(w);
                    self.stage.set(Stage::Activating);
                    return Waiting;
                }
                Step::Activate => {
                    if !target
                        .app
                        .activateWithOptions(NSApplicationActivationOptions::empty())
                    {
                        return Manual;
                    }
                    self.stage.set(Stage::Activating);
                    return Waiting;
                }
                Step::Verify => {}
            }
            let (Some(down), Some(up)) = (key_v(true), key_v(false)) else {
                return Manual;
            };
            if !target.same_focus() || !target.valid() || !permitted() {
                return Manual;
            }
            if !receipt.matches() {
                return Changed;
            }
            if self.launch != LAUNCH.get()
                || held()
                || receipt.time.elapsed() >= DEADLINE
                || !matches!(target.foreground(w, stage), Foreground::Destination)
            {
                return Manual;
            }
            // SAFETY: Still the same live app, window, focus and pasteboard.
            // Post to the captured PID, never to the global event stream.
            unsafe {
                CGEventPostToPid(target.pid, down.0.as_ptr());
                CGEventPostToPid(target.pid, up.0.as_ptr());
            }
            hide(w);
            Sent
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DEADLINE, Duration, Foreground::*, Stage::*, Step::*, decide};

    #[test]
    fn cold_editor_window_is_found_before_falling_back_to_the_pointer() {
        let budget = std::cell::Cell::new(Duration::ZERO);
        let read = || (budget.get() >= Duration::from_millis(29)).then_some("editor");
        let set = |timeout| {
            budget.set(timeout);
            true
        };
        assert_eq!(
            super::capture_focused_window(true, set, read),
            Some("editor")
        );
        assert_eq!(budget.get(), Duration::from_millis(15));
        assert_eq!(super::capture_focused_window(false, set, read), None);
    }

    #[test]
    fn unavailable_window_or_timeout_does_not_bind_a_paste_target() {
        assert_eq!(
            super::capture_focused_window::<()>(true, |_| false, || panic!("no timeout")),
            None
        );
        assert_eq!(
            super::capture_focused_window::<()>(true, |_| true, || None),
            None
        );
        let mut calls = 0;
        let set = |_| {
            calls += 1;
            calls == 1
        };
        assert_eq!(super::capture_focused_window(true, set, || Some(())), None);
    }

    #[test]
    fn waits_for_modifiers_and_asynchronous_activation() {
        let tick = Duration::from_millis(24);
        assert_eq!(decide(InPanel, Panel, true, true, true, tick), Wait);
        assert_eq!(decide(InPanel, Panel, true, true, false, tick), Activate);
        assert_eq!(decide(Activating, Panel, true, true, false, tick), Wait);
        assert_eq!(
            decide(Activating, Destination, true, true, true, tick),
            Wait
        );
        assert_eq!(
            decide(Activating, Destination, true, true, false, tick),
            Verify
        );
    }

    #[test]
    fn nonactivating_panel_must_release_keyboard_before_pasting() {
        let tick = Duration::from_millis(24);
        assert_eq!(
            decide(InPanel, EditorWithKeyPanel, true, true, true, tick),
            Wait
        );
        assert_eq!(
            decide(InPanel, EditorWithKeyPanel, true, true, false, tick),
            ReleasePanel
        );
        assert_eq!(
            decide(Activating, EditorWithKeyPanel, true, true, false, tick),
            Wait
        );
        assert_eq!(
            decide(Activating, Destination, true, true, false, tick),
            Verify
        );
        assert_eq!(decide(Activating, Other, true, true, false, tick), Manual);
    }

    #[test]
    fn changed_clipboard_lost_permission_or_external_switch_never_dispatch() {
        let tick = Duration::from_millis(24);
        for stage in [InPanel, Activating, Finished] {
            for front in [Panel, EditorWithKeyPanel, Destination, Other] {
                assert_eq!(decide(stage, front, false, true, false, tick), Changed);
                assert_eq!(decide(stage, front, true, false, false, tick), Manual);
                assert_eq!(decide(stage, front, true, true, false, DEADLINE), Manual);
            }
            assert_eq!(decide(stage, Other, true, true, false, tick), Manual);
        }
        assert_eq!(
            decide(InPanel, Destination, true, true, false, tick),
            Manual
        );
        assert_eq!(
            decide(Finished, Destination, true, true, false, tick),
            Manual
        );
    }
}
