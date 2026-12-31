//! The status item lives on AppKit's main thread. Its callbacks only enqueue
//! actions; window and database access stays in the GPUI event loop.
mod badge;
mod shortcut;
use super::{Event, Monitoring, mac_paste, tray_menu};
use crate::store::tray::TrayState;
use gpui::Window;
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSCellImagePosition, NSEventMask, NSEventModifierFlags,
    NSEventType, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusBarButton,
    NSStatusItem, NSVariableStatusItemLength, NSView, NSWindow, NSWorkspace,
};
use objc2_foundation::{
    NSData, NSNotification, NSNotificationCenter, NSObject, NSObjectNSDelayedPerforming,
    NSObjectProtocol, NSSize, NSString,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
pub use shortcut::{prepare_workspace_panel, shortcut_resigned, toggle_shortcut};
use std::cell::{Cell, RefCell};

thread_local! {
    static WATCHED_PANEL: Cell<*const NSWindow> = const { Cell::new(std::ptr::null()) };
    static INTERRUPTIONS: Cell<u64> = const { Cell::new(0) };
    static STATUS: RefCell<Option<Status>> = const { RefCell::new(None) };
    // Initial reconciliation happens before the status bar is installed.
    static TRAY: RefCell<TrayState> = RefCell::default();
}

struct MenuState {
    events: async_channel::Sender<Event>,
    monitoring: Monitoring,
    mode: crate::clipboard_mode::Mode,
    shown_monitoring: Cell<bool>,
    menu: Retained<NSMenu>,
    scheduled: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing invariants. AppKit calls menu
    // delegates and target/action on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = MenuState]
    #[name = "DingDongStatusMenuTarget"]
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    unsafe impl NSMenuDelegate for MenuTarget {
        #[unsafe(method(menuNeedsUpdate:))]
        fn update_menu(&self, menu: &NSMenu) {
            self.populate(menu);
        }
    }

    impl MenuTarget {
        #[unsafe(method(dingDongPanelInterrupted:))]
        fn interrupted(&self, _: &NSNotification) {
            interrupt_panel();
        }

        #[unsafe(method(dingDongPanelClosed:))]
        fn panel_closed(&self, _: &NSNotification) {
            WATCHED_PANEL.set(std::ptr::null());
            interrupt_panel();
        }

        #[unsafe(method(dingDongTray:))]
        fn tray(&self, button: &NSStatusBarButton) {
            if let Some(event) = NSApplication::sharedApplication(self.mtm()).currentEvent()
                && (event.r#type() == NSEventType::RightMouseUp
                    || event.r#type() == NSEventType::LeftMouseUp
                        && event.modifierFlags().contains(NSEventModifierFlags::Control))
            {
                NSMenu::popUpContextMenu_withEvent_forView(&self.ivars().menu, &event, button);
            } else {
                let _ = self.ivars().events.try_send(Event::Toggle);
            }
        }

        #[unsafe(method(dingDongPulse:))]
        fn pulse(&self, _sender: Option<&NSObject>) {
            self.ivars().scheduled.set(false);
            STATUS.with_borrow(|slot| {
                if let Some(status) = slot
                    && std::ptr::eq(&*status.target, self)
                {
                    status.draw(!status.alternate.get());
                }
            });
        }

        #[unsafe(method(dingDongChoose:))]
        fn choose(&self, item: &NSMenuItem) {
            let state = self.ivars();
            let entries = tray_menu::mode_entries(state.shown_monitoring.get(), state.mode.get());
            if let Some(mut event) = tray_menu::selection(entries, item.tag() as i32) {
                if matches!(event, Event::Toggle) {
                    event = Event::ShowCurrent;
                }
                let _ = state.events.try_send(event);
            }
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker, state: MenuState) -> Retained<Self> {
        let target = Self::alloc(mtm).set_ivars(state);
        // SAFETY: NSObject -init is the designated initializer.
        unsafe { msg_send![super(target), init] }
    }

    fn populate(&self, menu: &NSMenu) {
        let mtm = self.mtm();
        let state = self.ivars();
        let monitoring = state.monitoring.get();
        state.shown_monitoring.set(monitoring);
        let count = TRAY.with_borrow(|state| state.pending);
        menu.removeAllItems();
        for (id, text, _) in tray_menu::mode_entries(monitoring, state.mode.get()) {
            if matches!(id, 5 | 2 | 3) {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            let text = crate::locale::ui(text);
            let title = if id == 9 && count > 0 {
                format!("{text}  ({count})")
            } else {
                text.to_owned()
            };
            let entry = NSMenuItem::new(mtm);
            entry.setTitle(&NSString::from_str(&title));
            entry.setTag(id as isize);
            // SAFETY: target remains owned by Status for the lifetime of its menu.
            // dingDongChoose: accepts precisely the sending NSMenuItem.
            unsafe {
                entry.setTarget(Some(self));
                entry.setAction(Some(sel!(dingDongChoose:)));
            }
            menu.addItem(&entry);
        }
    }
}

struct Status {
    item: Retained<NSStatusItem>,
    target: Retained<MenuTarget>,
    normal: Retained<NSImage>,
    waiting: Retained<NSImage>,
    second: Retained<NSImage>,
    frames: RefCell<Option<[Retained<NSImage>; 2]>>,
    alternate: Cell<bool>,
    shown: RefCell<Option<(TrayState, &'static str)>>,
}

fn image(bytes: &[u8]) -> Option<Retained<NSImage>> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))?;
    image.setSize(NSSize::new(22., 22.));
    Some(image)
}

impl Status {
    fn refresh(&self) {
        let state = if self.target.ivars().mode.get() {
            TrayState::default()
        } else {
            TRAY.with_borrow(Clone::clone)
        };
        let language = crate::locale::language_code();
        if self
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|(old, lang)| old == &state && *lang == language)
        {
            return;
        }
        let Some(button) = self.item.button(self.target.mtm()) else {
            return;
        };
        let mut name = tray_menu::mac_badge(state.badges.iter().map(|v| v.count).sum(), language).1;
        let frames = if state.badges.is_empty() {
            None
        } else {
            for b in &state.badges {
                name.push_str(&format!(" · {} {}", b.name, b.count));
            }
            let still = badge::frame(&self.waiting, &state.badges, false);
            let second = if state.badges.iter().any(|b| b.pulse) {
                Some(badge::frame(&self.second, &state.badges, true))
            } else {
                None
            };
            Some([still.clone(), second.unwrap_or(still)])
        };
        self.frames.replace(frames);
        self.shown.replace(Some((state, language)));
        button.setImagePosition(NSCellImagePosition::ImageOnly);
        let label = NSString::from_str(&name);
        button.setToolTip(Some(&label));
        button.setAccessibilityLabel(Some(&label));
        self.draw(false);
    }

    fn draw(&self, alternate: bool) {
        let frames = self.frames.borrow();
        let pulse = frames
            .as_ref()
            .is_some_and(|pair| !std::ptr::eq(&*pair[0], &*pair[1]))
            && motion_enabled();
        self.alternate.set(alternate && pulse);
        if let Some(button) = self.item.button(self.target.mtm()) {
            button.setImage(Some(
                frames
                    .as_ref()
                    .map_or(&*self.normal, |pair| &*pair[self.alternate.get() as usize]),
            ));
        }
        if pulse && !self.target.ivars().scheduled.replace(true) {
            // SAFETY: this main-thread NSObject implements dingDongPulse: with a nullable sender.
            // A final delayed call after shutdown checks the target identity and stops.
            unsafe {
                self.target
                    .as_super()
                    .performSelector_withObject_afterDelay(sel!(dingDongPulse:), None, 0.7);
            }
        }
    }
}

pub fn start(
    events: async_channel::Sender<Event>,
    monitoring: Monitoring,
    mode: crate::clipboard_mode::Mode,
) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let (Some(normal), Some(waiting), Some(second)) = (
        image(include_bytes!(
            "../../../Assets/DingDongIP/AgentToolIcon-w.png"
        )),
        image(include_bytes!("../../../Assets/DingDongIP/ding-w.png")),
        image(include_bytes!("../../../Assets/DingDongIP/ding-w2.png")),
    ) else {
        return false;
    };
    // The idle icon is a monochrome mask. Let AppKit choose its contrast
    // against the menu bar while keeping notification badges in full color.
    normal.setTemplate(true);
    shutdown();
    let bar = NSStatusBar::systemStatusBar();
    let item = bar.statusItemWithLength(NSVariableStatusItemLength);
    let Some(button) = item.button(mtm) else {
        bar.removeStatusItem(&item);
        return false;
    };
    let menu = NSMenu::new(mtm);
    let target = MenuTarget::new(
        mtm,
        MenuState {
            events,
            monitoring,
            mode,
            shown_monitoring: Cell::new(false),
            menu: menu.clone(),
            scheduled: Cell::new(false),
        },
    );
    menu.setAutoenablesItems(false);
    target.populate(&menu);
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    // SAFETY: Status owns target while its button can send dingDongTray:.
    unsafe {
        button.setTarget(Some(&target));
        button.setAction(Some(sel!(dingDongTray:)));
    }
    button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
    let status = Status {
        item,
        target,
        normal,
        waiting,
        second,
        frames: RefCell::new(None),
        alternate: Cell::new(false),
        shown: RefCell::new(None),
    };
    status.refresh();
    STATUS.replace(Some(status));
    true
}

pub fn shutdown() {
    if let Some(status) = STATUS.take() {
        WATCHED_PANEL.set(std::ptr::null());
        interrupt_panel();
        remove_panel_observers(&status.target);
        status.item.setMenu(None);
        NSStatusBar::systemStatusBar().removeStatusItem(&status.item);
    }
}

pub fn reopen() {
    STATUS.with_borrow(|s| {
        if let Some(status) = s {
            let _ = status.target.ivars().events.try_send(Event::ShowCurrent);
        }
    });
}

pub fn set_tray_state(state: TrayState) {
    TRAY.replace(state);
    STATUS.with_borrow(|s| {
        if let Some(status) = s {
            status.refresh();
        }
    });
}

fn native(w: &Window) -> Option<Retained<NSWindow>> {
    let _mtm = MainThreadMarker::new()?;
    let handle = HasWindowHandle::window_handle(w).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI's borrowed AppKit handle points to the NSView for this
    // window. The borrow and all AppKit calls stay on its main thread.
    let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    view.window()
}

fn remove_panel_observers(target: &MenuTarget) {
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the target is alive. Leave unrelated notifications untouched.
    unsafe {
        for name in [
            objc2_app_kit::NSWindowWillMiniaturizeNotification,
            objc2_app_kit::NSWindowWillCloseNotification,
            objc2_app_kit::NSApplicationWillHideNotification,
        ] {
            center.removeObserver_name_object(target, Some(name), None);
        }
    }
}

fn interrupt_panel() {
    INTERRUPTIONS.set(INTERRUPTIONS.get().wrapping_add(1));
}

// Observe only the workspace. Hiding a transient selection window must not
// interrupt the countdown. AppKit may hide and restore between timer samples.
pub fn watch_panel(w: &Window) -> Option<u64> {
    let window = native(w)?;
    let ptr = Retained::as_ptr(&window);
    if WATCHED_PANEL.get() != ptr {
        STATUS.with_borrow(|slot| {
            let target = &slot.as_ref()?.target;
            let center = NSNotificationCenter::defaultCenter();
            let app = NSApplication::sharedApplication(window.mtm());
            let selector = sel!(dingDongPanelInterrupted:);
            remove_panel_observers(target);
            // SAFETY: both main-thread selectors take one notification.
            // Scope each AppKit event to its actual sender until shutdown.
            unsafe {
                center.addObserver_selector_name_object(
                    target,
                    sel!(dingDongPanelClosed:),
                    Some(objc2_app_kit::NSWindowWillCloseNotification),
                    Some(&window),
                );
                center.addObserver_selector_name_object(
                    target,
                    selector,
                    Some(objc2_app_kit::NSWindowWillMiniaturizeNotification),
                    Some(&window),
                );
                center.addObserver_selector_name_object(
                    target,
                    selector,
                    Some(objc2_app_kit::NSApplicationWillHideNotification),
                    Some(&app),
                );
            }
            Some(())
        })?;
        WATCHED_PANEL.set(ptr);
        interrupt_panel();
    }
    Some(panel_epoch())
}

pub fn panel_epoch() -> u64 {
    INTERRUPTIONS.get()
}

pub fn hide(w: &Window) {
    mac_paste::forget_window();
    if let Some(window) = native(w) {
        if WATCHED_PANEL.get() == Retained::as_ptr(&window) {
            interrupt_panel();
        }
        window.orderOut(None);
        shortcut::restore(&window);
    } else {
        w.minimize_window();
    }
}

pub fn show(w: &Window) {
    mac_paste::remember_window();
    if let Some(window) = native(w) {
        shortcut::restore(&window);
        let app = NSApplication::sharedApplication(window.mtm());
        if app.isHidden() {
            app.unhideWithoutActivation();
        }
        if window.isMiniaturized() {
            window.deminiaturize(None);
        }
        // The unbundled preview may not yet have an active Dock application.
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
    w.activate_window();
}

pub fn panel_visible(w: &Window) -> bool {
    native(w).is_some_and(|v| {
        v.isVisible()
            && v.isOnActiveSpace()
            && !v.isMiniaturized()
            && !NSApplication::sharedApplication(v.mtm()).isHidden()
    })
}
pub fn toggle(w: &Window) -> bool {
    if native(w).is_some_and(|v| {
        v.isVisible()
            && v.isOnActiveSpace()
            && v.isKeyWindow()
            && !v.isMiniaturized()
            && !NSApplication::sharedApplication(v.mtm()).isHidden()
    }) {
        hide(w);
        false
    } else {
        show(w);
        true
    }
}

pub fn motion_enabled() -> bool {
    !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

pub fn set_opacity(w: &Window, percent: u8) -> std::io::Result<()> {
    let win = native(w).ok_or_else(|| std::io::Error::other("AppKit window unavailable"))?;
    win.setAlphaValue(f64::from(percent.clamp(20, 100)) / 100.);
    Ok(())
}

pub fn start_window_move(w: &Window, _: gpui::Point<gpui::Pixels>) {
    w.start_window_move();
}

pub fn deliver(reminder: &crate::store::reminders::Delivered) {
    if reminder.alert_desktop {
        crate::sounds::play(&reminder.sound, reminder.id, reminder.custom_sound.clone());
    }
}
pub fn set_card_dark(_: bool) {}
pub fn dismiss_activity(_: i64) {}
pub fn snoozed_activity(_: i64) {}
pub fn pending_undo_id() -> Option<i64> {
    None
}
