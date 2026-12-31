use super::{hide, interrupt_panel, mac_paste, native};
use crate::platform::mac_space::{Rect, placement};
use gpui::Window;
use objc2::MainThreadOnly;
use objc2_app_kit::{
    NSApplication, NSEvent, NSNormalWindowLevel, NSScreen, NSStatusWindowLevel, NSWindow,
    NSWindowCollectionBehavior as Behavior, NSWindowLevel,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::cell::Cell;

thread_local! {
    static SAVED: Cell<Option<(Behavior, NSWindowLevel)>> = const { Cell::new(None) };
}

pub fn prepare_workspace_panel(w: &Window, show: bool) {
    let Some(panel) = native(w) else { return };
    panel.setHidesOnDeactivate(false);
    // GPUI's default popup joins every Space. Only use the current Space.
    panel.setCollectionBehavior(
        Behavior::MoveToActiveSpace | Behavior::FullScreenAuxiliary | Behavior::Transient,
    );
    panel.setLevel(NSNormalWindowLevel);
    if show {
        panel.makeKeyAndOrderFront(None);
    }
}

pub(super) fn restore(window: &NSWindow) {
    if let Some((behavior, level)) = SAVED.take() {
        window.setCollectionBehavior(behavior);
        window.setLevel(level);
    }
}

fn rect(frame: NSRect) -> Rect {
    Rect(
        frame.origin.x,
        frame.origin.y,
        frame.size.width,
        frame.size.height,
    )
}

pub fn shortcut_resigned(w: &Window) {
    if let Some(window) = native(w)
        && !window.isKeyWindow()
        && let Some((_, level)) = SAVED.get()
    {
        // Do not hide on blur. Changing Spaces policy while the panel is
        // still visible could move it back to another desktop.
        window.setLevel(level);
    }
}

pub fn toggle_shortcut(w: &Window) -> bool {
    let Some(window) = native(w) else {
        return false;
    };
    let app = NSApplication::sharedApplication(window.mtm());
    if window.isVisible()
        && !window.isMiniaturized()
        && window.isKeyWindow()
        && !app.isHidden()
        && window.isOnActiveSpace()
    {
        hide(w);
        return false;
    }

    // Capture the AX target before changing key windows, including when the
    // workspace was left visible on another Space. Never activate all windows.
    let focus = mac_paste::remember_shortcut();
    let screens = NSScreen::screens(window.mtm());
    let displays = (0..screens.count())
        .map(|index| screens.objectAtIndex(index))
        .map(|s| (rect(s.frame()), rect(s.visibleFrame())))
        .collect::<Vec<_>>();
    let mouse = NSEvent::mouseLocation();
    let frame = placement(&displays, focus, (mouse.x, mouse.y), rect(window.frame()));

    let current = window.collectionBehavior();
    if SAVED.get().is_none() {
        SAVED.set(Some((current, window.level())));
    }
    let mut flags = current;
    flags.remove(
        Behavior::CanJoinAllSpaces
            | Behavior::FullScreenPrimary
            | Behavior::FullScreenNone
            | Behavior::Managed
            | Behavior::Stationary,
    );
    flags.insert(Behavior::MoveToActiveSpace | Behavior::FullScreenAuxiliary | Behavior::Transient);
    if objc2::available!(macos = 14.0) {
        flags.remove(Behavior::Primary | Behavior::Auxiliary);
        flags.insert(Behavior::CanJoinAllApplications);
    }
    if window.isVisible() && !window.isOnActiveSpace() && !window.isMiniaturized() {
        interrupt_panel();
        window.orderOut(None);
    }
    window.setCollectionBehavior(flags);
    window.setLevel(window.level().max(NSStatusWindowLevel));
    let place = || {
        if let Some(Rect(x, y, width, height)) = frame {
            window.setFrame_display(
                NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)),
                false,
            );
        }
    };
    if app.isHidden() {
        app.unhideWithoutActivation();
    }
    if window.isMiniaturized() {
        window.deminiaturize(None);
        if !window.isOnActiveSpace() {
            window.orderOut(None);
        }
    }
    place();
    // The panel may own keyboard focus while the editor remains the
    // frontmost application. Activating our process also raises old windows.
    window.makeKeyAndOrderFront(None);
    true
}
