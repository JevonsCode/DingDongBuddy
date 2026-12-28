//! The status item lives on AppKit's main thread. Its callbacks only enqueue
//! actions; window and database access stays in the GPUI event loop.
use super::{Event, Monitoring, mac_paste, tray_menu};
use gpui::Window;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSCellImagePosition, NSImage, NSMenu, NSMenuDelegate,
    NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength, NSView, NSWindow,
    NSWorkspace,
};
use objc2_foundation::{NSData, NSObject, NSObjectProtocol, NSSize, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::{Cell, RefCell};

thread_local! {
    static STATUS: RefCell<Option<Status>> = const { RefCell::new(None) };
    // Initial reconciliation happens before the status bar is installed.
    static PENDING: Cell<usize> = const { Cell::new(0) };
}

struct MenuState {
    events: async_channel::Sender<Event>,
    monitoring: Monitoring,
    mode: crate::clipboard_mode::Mode,
    shown_monitoring: Cell<bool>,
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
        let count = PENDING.get();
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
    shown: Cell<Option<(usize, &'static str)>>,
}

fn image(bytes: &[u8]) -> Option<Retained<NSImage>> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))?;
    image.setSize(NSSize::new(18., 18.));
    Some(image)
}

impl Status {
    fn refresh(&self) {
        let count = if self.target.ivars().mode.get() {
            0
        } else {
            PENDING.get()
        };
        let language = crate::locale::language_code();
        if self.shown.get() == Some((count, language)) {
            return;
        }
        let Some(button) = self.item.button(self.target.mtm()) else {
            return;
        };
        let (value, name) = tray_menu::mac_badge(count, language);
        button.setImage(Some(if count == 0 {
            &self.normal
        } else {
            &self.waiting
        }));
        button.setTitle(&NSString::from_str(&value));
        button.setImagePosition(if count == 0 {
            NSCellImagePosition::ImageOnly
        } else {
            NSCellImagePosition::ImageLeading
        });
        let label = NSString::from_str(&name);
        button.setToolTip(Some(&label));
        button.setAccessibilityLabel(Some(&label));
        self.shown.set(Some((count, language)));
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
    let (Some(normal), Some(waiting)) = (
        image(include_bytes!("../../assets/panda-wink.png")),
        image(include_bytes!("../../assets/symbols/notification.png")),
    ) else {
        return false;
    };
    shutdown();
    let bar = NSStatusBar::systemStatusBar();
    let item = bar.statusItemWithLength(NSVariableStatusItemLength);
    if item.button(mtm).is_none() {
        bar.removeStatusItem(&item);
        return false;
    }
    let target = MenuTarget::new(
        mtm,
        MenuState {
            events,
            monitoring,
            mode,
            shown_monitoring: Cell::new(false),
        },
    );
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    target.populate(&menu);
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    item.setMenu(Some(&menu));
    let status = Status {
        item,
        target,
        normal,
        waiting,
        shown: Cell::new(None),
    };
    status.refresh();
    STATUS.replace(Some(status));
    true
}

pub fn shutdown() {
    if let Some(status) = STATUS.take() {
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

pub fn set_pending_count(count: usize) {
    PENDING.set(count);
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

pub fn hide(w: &Window) {
    mac_paste::forget_window();
    if let Some(window) = native(w) {
        window.orderOut(None);
    } else {
        w.minimize_window();
    }
}

pub fn show(w: &Window) {
    mac_paste::remember_window();
    if let Some(window) = native(w) {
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

pub fn toggle(w: &Window) {
    if native(w).is_some_and(|v| {
        v.isVisible()
            && v.isKeyWindow()
            && !v.isMiniaturized()
            && NSApplication::sharedApplication(v.mtm()).isActive()
    }) {
        hide(w);
    } else {
        show(w);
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
