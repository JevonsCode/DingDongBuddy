#[cfg(any(windows, test))]
mod balloon_ids;
mod tray_menu;
#[cfg(not(target_os = "macos"))]
use gpui::Window;
pub(crate) use tray_menu::Monitoring;
#[cfg(windows)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TrayIdle {
    #[default]
    Awake,
    Resting,
    Sleeping,
}
#[derive(Debug)]
pub enum Event {
    Toggle,
    ShowCurrent,
    DevPanel,
    DevAction(crate::panel::development::Action),
    GlobalShortcut,
    Screenshot,
    Changed,
    Settings,
    Clipboard,
    Devices,
    ResourceManager,
    Plugins,
    AgentApi,
    SetMonitoring(bool),
    ClipboardModeChanged,
    ClipboardIo(crate::store::clipboard_api::DesktopCommand),
    ContentChanged,
    ClipboardCaptured,
    ShowWorkspace(usize),
    Voice(u32),
    Resources,
    RemindersChanged,
    AgentProgress,
    ConversationOpened,
    Reminder(crate::store::reminders::Delivered),
    OpenActivity(i64),
    PendingRequests,
    SnoozeActivity(i64),
    UndoSnoozeActivity(i64),
    Quit,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PasteOutcome {
    Waiting,
    Sent,
    Manual,
    Changed,
}

#[cfg(windows)]
mod imp {
    mod attention;
    mod icons;
    mod paste;
    use super::*;
    pub(crate) use attention::set_tray_idle;
    pub use attention::{
        dismiss_activity, pending_undo_id, set_card_dark, set_tray_state, snoozed_activity,
    };
    pub use paste::PasteAttempt;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{
        ptr::{null, null_mut},
        sync::{
            OnceLock,
            atomic::{AtomicIsize, Ordering},
        },
        thread,
    };
    use windows_sys::Win32::{
        Foundation::*,
        System::{
            DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener},
            LibraryLoader::GetModuleHandleW,
            Threading::GetCurrentProcessId,
        },
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    };

    const TRAY: u32 = WM_APP + 21;
    static EVENTS: OnceLock<(
        async_channel::Sender<Event>,
        Monitoring,
        crate::clipboard_mode::Mode,
    )> = OnceLock::new();
    static TRAY_HOST: AtomicIsize = AtomicIsize::new(0);
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    pub fn hwnd(w: &Window) -> HWND {
        w.window_handle_native().unwrap_or(null_mut())
    }
    trait NativeHandle {
        fn window_handle_native(&self) -> Option<HWND>;
    }
    impl NativeHandle for Window {
        fn window_handle_native(&self) -> Option<HWND> {
            match HasWindowHandle::window_handle(self).ok()?.as_raw() {
                RawWindowHandle::Win32(raw) => Some(raw.hwnd.get() as HWND),
                _ => None,
            }
        }
    }
    pub fn motion_enabled() -> bool {
        let mut enabled: i32 = 1;
        unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                &mut enabled as *mut _ as _,
                0,
            );
        }
        enabled != 0
    }
    pub fn set_opacity(w: &Window, percent: u8) -> std::io::Result<()> {
        let handle = hwnd(w);
        unsafe {
            let style = GetWindowLongW(handle, GWL_EXSTYLE);
            SetWindowLongW(handle, GWL_EXSTYLE, style | WS_EX_LAYERED as i32);
            if SetLayeredWindowAttributes(
                handle,
                0,
                (u16::from(percent) * 255 / 100) as u8,
                LWA_ALPHA,
            ) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }
    pub fn start_window_move(w: &Window, delta: gpui::Point<gpui::Pixels>) {
        let handle = hwnd(w);
        unsafe {
            if handle.is_null() || GetCapture() != handle {
                return;
            }
            // SC_MOVE anchors to the current cursor, not the original press.
            // Apply the distance already travelled while distinguishing a tap
            // from a drag. Leave restoration of maximized windows to Windows.
            let mut frame = RECT::default();
            if delta != gpui::Point::default()
                && IsZoomed(handle) == 0
                && GetWindowRect(handle, &mut frame) != 0
            {
                let scale = w.scale_factor();
                SetWindowPos(
                    handle,
                    null_mut(),
                    frame.left + (f32::from(delta.x) * scale).round() as i32,
                    frame.top + (f32::from(delta.y) * scale).round() as i32,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            // Start the native move loop once GPUI has finished this event.
            // A synthetic WM_NCLBUTTONDOWN would re-enter our click handlers.
            ReleaseCapture();
            PostMessageW(handle, WM_SYSCOMMAND, (SC_MOVE | HTCAPTION) as usize, 0);
        }
    }
    pub fn hide(w: &Window) {
        unsafe {
            ShowWindow(hwnd(w), SW_HIDE);
        }
    }
    pub fn panel_visible(w: &Window) -> bool {
        unsafe { IsWindowVisible(hwnd(w)) != 0 && IsIconic(hwnd(w)) == 0 }
    }
    thread_local! {
        static PANEL_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static INTERRUPTIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    unsafe extern "system" fn observe_panel(
        h: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        // SWP_HIDEWINDOW can bypass WM_SHOWWINDOW. Only a transition to
        // hidden counts, not a layout change while waiting for activation.
        // Only the main workspace calls watch_panel. Other windows never
        // receive this subclass, even when sharing its event thread.
        if msg == WM_SHOWWINDOW {
            PANEL_SHOWN.set(wp != 0);
        }
        let hidden = if msg == WM_WINDOWPOSCHANGED {
            // SAFETY: this callback runs on the thread owning this HWND.
            let visible = unsafe { IsWindowVisible(h) != 0 };
            PANEL_SHOWN.replace(visible) && !visible
        } else {
            false
        };
        if hidden
            || msg == WM_CLOSE
            || (msg == WM_SHOWWINDOW && wp == 0)
            || (msg == WM_SIZE && wp == SIZE_MINIMIZED as usize)
        {
            INTERRUPTIONS.set(INTERRUPTIONS.get().wrapping_add(1));
        }
        // SAFETY: this subclass holds no pointers. Always chain to GPUI.
        unsafe {
            if msg == WM_NCDESTROY {
                RemoveWindowSubclass(h, Some(observe_panel), id);
            }
            DefSubclassProc(h, msg, wp, lp)
        }
    }
    pub fn watch_panel(w: &Window) -> Option<u64> {
        // SAFETY: on the owning thread, repeated registrations with the
        // same callback/id update one entry. Never acknowledge on failure.
        let installed = unsafe {
            let h = hwnd(w);
            PANEL_SHOWN.set(IsWindowVisible(h) != 0);
            SetWindowSubclass(h, Some(observe_panel), 1, 0)
        };
        (installed != 0).then(panel_epoch)
    }
    pub fn panel_epoch() -> u64 {
        INTERRUPTIONS.get()
    }
    pub fn toggle(w: &Window) -> bool {
        let owned = hwnd(w);
        unsafe {
            let fore = GetForegroundWindow();
            if IsWindowVisible(owned) != 0 && IsIconic(owned) == 0 && fore == owned {
                ShowWindow(owned, SW_HIDE);
                return false;
            }
        }
        show(w);
        true
    }
    pub fn show(w: &Window) {
        let owned = hwnd(w);
        unsafe {
            let fore = GetForegroundWindow();
            paste::remember_window(fore);
            ShowWindow(owned, SW_RESTORE);
            SetForegroundWindow(owned);
        }
    }
    fn balloon_ids() -> &'static std::sync::Mutex<super::balloon_ids::BalloonIds> {
        static LOCK: std::sync::OnceLock<std::sync::Mutex<super::balloon_ids::BalloonIds>> =
            std::sync::OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(super::balloon_ids::BalloonIds::default()))
    }

    fn delete_balloon(h: HWND, token: u32) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: h,
            uID: token,
            ..unsafe { std::mem::zeroed() }
        };
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    fn retire(h: HWND, token: u32, clicked: bool) {
        if token < 2 {
            return;
        }
        let Some(id) = ({
            let mut map = balloon_ids().lock().unwrap_or_else(|p| p.into_inner());
            map.finish(token, true)
        }) else {
            return;
        };

        delete_balloon(h, token);

        if clicked {
            post(Event::OpenActivity(id));
        }
    }

    fn reserve_balloon(h: HWND, id: i64) -> Option<u32> {
        let token = {
            let mut map = balloon_ids().lock().unwrap_or_else(|p| p.into_inner());
            map.reserve(id)
        };

        let (new, retired) = token?;
        if let Some(old) = retired {
            delete_balloon(h, old);
        }
        Some(new)
    }
    #[cfg(test)]
    #[test]
    fn exact_native_callbacks_never_fall_through_to_latest() {
        unsafe {
            let cls = wide("DingDong.SessionReturn.QATray");
            let inst = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst,
                lpszClassName: cls.as_ptr(),
                ..std::mem::zeroed()
            };
            assert_ne!(RegisterClassW(&wc), 0);
            let h = CreateWindowExW(
                0,
                cls.as_ptr(),
                cls.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                inst,
                null(),
            );
            assert!(!h.is_null());
            let (tx, rx) = async_channel::unbounded();
            assert!(
                EVENTS
                    .set((tx, Monitoring::new(false), Default::default()))
                    .is_ok()
            );
            let reserve = |id| balloon_ids().lock().unwrap().reserve(id).unwrap().0;
            let a = reserve(121);
            let b = reserve(987);
            let stale = reserve(654);
            let send = |t: u32, msg: u32| {
                SendMessageW(h, TRAY, t as usize, msg as isize);
            };
            send(b, NIN_BALLOONUSERCLICK);
            send(a, NIN_BALLOONUSERCLICK);
            send(a, NIN_BALLOONUSERCLICK);
            send(stale, NIN_BALLOONTIMEOUT);
            send(stale, NIN_BALLOONUSERCLICK);
            send(1234567, NIN_BALLOONUSERCLICK);
            assert!(matches!(rx.try_recv(), Ok(Event::OpenActivity(987))));
            assert!(matches!(rx.try_recv(), Ok(Event::OpenActivity(121))));
            assert!(rx.try_recv().is_err());
            DestroyWindow(h);
            UnregisterClassW(cls.as_ptr(), inst);
        }
    }
    pub fn deliver(reminder: &crate::store::reminders::Delivered) {
        if reminder.attention {
            attention::deliver(reminder);
            if reminder.alert_desktop {
                crate::sounds::play(&reminder.sound, reminder.id, reminder.custom_sound.clone());
            }
            return;
        }
        if !reminder.alert_desktop {
            return;
        }
        let host = TRAY_HOST.load(Ordering::Acquire) as HWND;
        let notify = |target: &mut [u16], text: &str| {
            let n = target.len().saturating_sub(1);
            for (place, ch) in target.iter_mut().take(n).zip(text.encode_utf16()) {
                *place = ch;
            }
        };
        if !host.is_null()
            && let Some(token) = reserve_balloon(host, reminder.id)
        {
            unsafe {
                let mut icon: NOTIFYICONDATAW = std::mem::zeroed();
                icon.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                icon.hWnd = host;
                icon.uID = token;
                icon.uFlags = NIF_INFO | NIF_MESSAGE | NIF_ICON;
                icon.uCallbackMessage = TRAY;
                let artwork = icons::TrayIcon::load();
                icon.hIcon = artwork.small();
                icon.hBalloonIcon = artwork.balloon();
                icon.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_NOSOUND;
                notify(&mut icon.szInfoTitle, &reminder.source);
                notify(&mut icon.szInfo, &reminder.message);
                if Shell_NotifyIconW(NIM_ADD, &icon) == 0 {
                    let _ = balloon_ids().lock().map(|mut s| s.finish(token, false));
                }
            }
        }
        crate::sounds::play(&reminder.sound, reminder.id, reminder.custom_sound.clone());
    }
    pub fn start(
        tx: async_channel::Sender<Event>,
        monitoring: Monitoring,
        mode: crate::clipboard_mode::Mode,
    ) -> bool {
        if EVENTS.set((tx, monitoring, mode)).is_err() {
            return false;
        }
        let (ready, rx) = std::sync::mpsc::sync_channel(1);
        thread::spawn(move || unsafe {
            // Keep Explorer's physical icon coordinates and the native popup
            // in the same space. This thread owns only the tray and alerts.
            use windows_sys::Win32::UI::HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
            };
            if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE);
            }
            let instance = GetModuleHandleW(null());
            let name = wide("DingDong.PureRust.Tray");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                ..std::mem::zeroed()
            };
            if RegisterClassW(&wc) == 0 {
                let _ = ready.send(false);
                return;
            }
            let host = CreateWindowExW(
                0,
                name.as_ptr(),
                name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            );
            if host.is_null() {
                let _ = ready.send(false);
                return;
            }
            let mut icon: NOTIFYICONDATAW = std::mem::zeroed();
            icon.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            icon.hWnd = host;
            icon.uID = 1;
            // The message-only window still owns the clipboard listener and
            // notification surface when Explorer has no tray on this desktop.
            TRAY_HOST.store(host as isize, Ordering::Release);
            let tray_ok = attention::refresh(host, true);
            AddClipboardFormatListener(host);
            let _ = ready.send(tray_ok);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            TRAY_HOST.store(0, Ordering::Release);
            attention::shutdown();
            RemoveClipboardFormatListener(host);
            Shell_NotifyIconW(NIM_DELETE, &icon);
            let tokens = balloon_ids()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .drain();
            for token in tokens {
                delete_balloon(host, token);
            }
            DestroyWindow(host);
        });
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or(false)
    }
    fn post(event: Event) {
        if let Some((q, _, _)) = EVENTS.get() {
            let _ = q.try_send(event);
        }
    }
    unsafe fn build_tray_menu(entries: &[(usize, &'static str, Event)]) -> HMENU {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return null_mut();
            }
            for (id, label, _) in entries {
                if *id == 3 && AppendMenuW(menu, MF_SEPARATOR, 0, null()) == 0 {
                    DestroyMenu(menu);
                    return null_mut();
                }
                let item = wide(crate::locale::ui(label));
                if AppendMenuW(menu, MF_STRING, *id, item.as_ptr()) == 0 {
                    DestroyMenu(menu);
                    return null_mut();
                }
            }
            menu
        }
    }
    #[cfg(test)]
    #[test]
    fn actual_win32_popup_matches_monitoring_without_showing_a_window() {
        for enabled in [true, false] {
            let entries = tray_menu::entries(enabled);
            let menu = unsafe { build_tray_menu(&entries) };
            assert!(!menu.is_null());

            unsafe {
                let expected_count = if cfg!(feature = "preview") { 10 } else { 9 };
                assert_eq!(GetMenuItemCount(menu), expected_count);
                assert_eq!(GetMenuItemID(menu, 1), 9);
                if cfg!(feature = "preview") {
                    assert_eq!(GetMenuItemID(menu, 7), 8);
                }

                let mut buffer = [0u16; 128];
                let n = GetMenuStringW(menu, 6, buffer.as_mut_ptr(), 128, MF_BYCOMMAND);
                assert!(n > 0);
                let decoded = String::from_utf16_lossy(&buffer[..n as usize]);
                let expected = if enabled {
                    "暂停剪贴板监听（监听中）"
                } else {
                    "恢复剪贴板监听（已暂停）"
                };
                assert_eq!(decoded, crate::locale::ui(expected));

                assert_eq!(GetMenuItemID(menu, 0), 1);
                assert_eq!(GetMenuItemID(menu, expected_count - 1), 3);

                assert!(DestroyMenu(menu) != 0);
            }
        }
    }

    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            match m {
                attention::WAKE | attention::REBUILD => {
                    attention::refresh(h, m == attention::REBUILD);
                    0
                }
                WM_CLIPBOARDUPDATE => {
                    if EVENTS.get().is_some_and(|(_, monitoring, mode)| {
                        monitoring.get() && mode.modules().clipboard
                    }) {
                        post(Event::Changed);
                    }
                    0
                }
                TRAY if w > 1 => {
                    let t = w as u32;
                    match l as u32 {
                        NIN_BALLOONUSERCLICK => retire(h, t, true),
                        NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => retire(h, t, false),
                        _ => {}
                    };
                    0
                }
                TRAY if l as u32 == WM_MOUSEMOVE => {
                    attention::tray_pointer(true);
                    0
                }
                TRAY if matches!(l as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) => {
                    attention::tray_pointer(false);
                    0
                }
                TRAY if l as u32 == WM_LBUTTONUP => {
                    post(Event::Toggle);
                    0
                }
                TRAY if l as u32 == WM_RBUTTONUP => {
                    let (monitoring, modules) = EVENTS
                        .get()
                        .map(|(_, monitor, mode)| (monitor.get(), mode.modules()))
                        .unwrap_or_default();
                    let items = tray_menu::mode_entries(monitoring, modules);
                    let menu = build_tray_menu(&items);
                    if menu.is_null() {
                        return 0;
                    }
                    let mut p: POINT = std::mem::zeroed();
                    GetCursorPos(&mut p);
                    SetForegroundWindow(h);
                    let picked = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_RIGHTBUTTON,
                        p.x,
                        p.y,
                        0,
                        h,
                        null(),
                    );
                    DestroyMenu(menu);
                    if let Some(event) = tray_menu::selection(items, picked) {
                        let quit = matches!(event, Event::Quit);
                        post(event);
                        if quit {
                            PostQuitMessage(0);
                        }
                    }
                    0
                }
                _ => DefWindowProcW(h, m, w, l),
            }
        }
    }
}
#[cfg(windows)]
pub(crate) use imp::set_tray_idle;
#[cfg(windows)]
pub use imp::{
    PasteAttempt, deliver, dismiss_activity, hide, hwnd, motion_enabled, panel_epoch,
    panel_visible, pending_undo_id, set_card_dark, set_opacity, set_tray_state, show,
    snoozed_activity, start, start_window_move, toggle, watch_panel,
};
#[cfg(any(target_os = "macos", test))]
mod mac_paste;
#[cfg(any(target_os = "macos", test))]
mod mac_space;
#[cfg(target_os = "macos")]
pub use mac_paste::PasteAttempt;
#[cfg(target_os = "macos")]
pub(crate) use mac_paste::{forget_window, next_paste_marker, record_paste_write};
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(not(any(windows, target_os = "macos")))]
mod other {
    use super::*;
    pub fn set_opacity(_: &Window, _: u8) -> std::io::Result<()> {
        Ok(())
    }
    pub fn motion_enabled() -> bool {
        true
    }
    pub fn start_window_move(w: &Window, _: gpui::Point<gpui::Pixels>) {
        w.start_window_move();
    }
    pub fn hide(w: &Window) {
        w.minimize_window();
    }
    pub struct PasteAttempt;
    impl PasteAttempt {
        pub fn new() -> Self {
            Self
        }
        pub fn poll(&self, _: &Window) -> PasteOutcome {
            PasteOutcome::Manual
        }
    }
    pub fn show(w: &Window) {
        w.activate_window();
    }
    pub fn panel_visible(_: &Window) -> bool {
        false
    }
    pub fn watch_panel(_: &Window) -> Option<u64> {
        None
    }
    pub fn panel_epoch() -> u64 {
        0
    }
    pub fn toggle(w: &Window) -> bool {
        w.activate_window();
        true
    }
    pub fn deliver(_: &crate::store::reminders::Delivered) {}
    pub fn set_tray_state(_: crate::store::tray::TrayState) {}
    pub fn set_card_dark(_: bool) {}
    pub fn dismiss_activity(_: i64) {}
    pub fn snoozed_activity(_: i64) {}
    pub fn pending_undo_id() -> Option<i64> {
        None
    }
    pub fn start(
        _: async_channel::Sender<Event>,
        _: Monitoring,
        _: crate::clipboard_mode::Mode,
    ) -> bool {
        false
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
pub use other::*;
