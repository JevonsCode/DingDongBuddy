use anyhow::{Result, anyhow, bail};
use async_channel::Sender;
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Area {
    pub fn point(x: i32, y: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x.saturating_add(1),
            bottom: y.saturating_add(1),
        }
    }
    pub fn fit(self, work: Self, width: i32, height: i32, gap: i32) -> Self {
        let width = width.min(work.right.saturating_sub(work.left)).max(0);
        let height = height.min(work.bottom.saturating_sub(work.top)).max(0);
        let left = self.left.clamp(work.left, work.right - width);
        let below = self.bottom.saturating_add(gap);
        let y = if below.saturating_add(height) <= work.bottom {
            below
        } else {
            self.top.saturating_sub(height).saturating_sub(gap)
        };
        let top = y.clamp(work.top, work.bottom - height);
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }
}
#[derive(Clone)]
pub(super) struct Selected {
    pub text: String,
    pub anchor: Area,
    pub work: Area,
    pub dpi: u32,
}
pub(super) enum Event {
    Selected {
        monitor: u64,
        version: u64,
        item: Selected,
    },
    Dismiss(u64),
}
#[derive(Clone)]
pub(super) struct Request {
    pub hwnd: isize,
    pub pid: u32,
    pub anchor: Area,
    created: Instant,
    version: u64,
}
#[cfg(all(test, windows))]
impl Request {
    pub(super) fn fixture(hwnd: isize, pid: u32) -> Self {
        Self {
            hwnd,
            pid,
            anchor: Area::point(120, 90),
            created: Instant::now(),
            version: 1,
        }
    }
}
static NEXT_MONITOR: AtomicU64 = AtomicU64::new(1);
struct Shared {
    id: u64,
    stopped: AtomicBool,
    version: AtomicU64,
    shown: AtomicBool,
    request: Mutex<Option<Request>>,
    wake: Condvar,
    tx: Sender<Event>,
}
impl Shared {
    fn new(tx: Sender<Event>) -> Self {
        Self {
            id: NEXT_MONITOR.fetch_add(1, Ordering::Relaxed),
            stopped: AtomicBool::new(false),
            version: AtomicU64::new(0),
            shown: AtomicBool::new(false),
            request: Mutex::new(None),
            wake: Condvar::new(),
            tx,
        }
    }
    fn accepts(&self, event: &Event) -> bool {
        if self.stopped.load(Ordering::Acquire) {
            return false;
        }
        match event {
            Event::Selected {
                monitor, version, ..
            } => {
                *monitor == self.id
                    && *version == self.version.load(Ordering::Acquire)
                    && self.shown.load(Ordering::Acquire)
            }
            Event::Dismiss(monitor) => *monitor == self.id && !self.shown.load(Ordering::Acquire),
        }
    }
    fn valid(&self, req: &Request) -> bool {
        !self.stopped.load(Ordering::Acquire)
            && self.version.load(Ordering::Acquire) == req.version
            && req.created.elapsed() < Duration::from_secs(2)
    }
    fn invalidate(&self, dismiss: bool) {
        let Ok(mut pending) = self.request.lock() else {
            return;
        };
        *pending = None;
        self.version.fetch_add(1, Ordering::AcqRel);
        if dismiss && self.shown.swap(false, Ordering::AcqRel) {
            let _ = self.tx.force_send(Event::Dismiss(self.id));
        }
    }
    fn request(&self, hwnd: isize, pid: u32, anchor: Area) {
        if let Ok(mut slot) = self.request.lock() {
            let version = self.version.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            *slot = Some(Request {
                hwnd,
                pid,
                anchor,
                created: Instant::now(),
                version,
            });
            self.wake.notify_one();
        }
    }
    fn cancel(&self) {
        self.stopped.store(true, Ordering::Release);
        self.invalidate(true);
        let _guard = self.request.lock();
        self.wake.notify_all();
    }
}
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetDoubleClickTime, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
            VK_LSHIFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_RSHIFT, VK_SHIFT, VK_UP,
        },
        WindowsAndMessaging::*,
    },
};
#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        cell::RefCell,
        ptr::{null, null_mut},
    };
    thread_local! {static HOOKS:RefCell<Option<Hooks>>=const{RefCell::new(None)};}
    struct Hooks {
        shared: Arc<Shared>,
        down: Option<(POINT, HWND)>,
        last_click: Option<(POINT, u32, HWND)>,
        shift_navigation: bool,
    }
    fn pid_of(hwnd: HWND) -> u32 {
        let mut pid = 0;
        if !hwnd.is_null() {
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
            }
        }
        pid
    }
    fn root_at(p: POINT) -> HWND {
        unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) }
    }
    fn own(hwnd: HWND) -> bool {
        pid_of(hwnd) == std::process::id()
    }
    fn foreground() -> HWND {
        unsafe { GetForegroundWindow() }
    }
    fn work_area(area: Area) -> Option<Area> {
        let r = RECT {
            left: area.left,
            top: area.top,
            right: area.right,
            bottom: area.bottom,
        };
        let monitor = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
        let mut m: MONITORINFO = unsafe { std::mem::zeroed() };
        m.cbSize = std::mem::size_of_val(&m) as _;
        if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut m) } == 0 {
            return None;
        }
        let r = m.rcWork;
        (r.left < r.right && r.top < r.bottom).then_some(Area {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    }
    impl Hooks {
        fn request(&self, hwnd: HWND, p: POINT) {
            let pid = pid_of(hwnd);
            if pid != 0 && pid != std::process::id() {
                self.shared
                    .request(hwnd as isize, pid, Area::point(p.x, p.y));
            }
        }
        fn mouse(&mut self, msg: u32, e: &MSLLHOOKSTRUCT) {
            match msg {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL => {
                    let hwnd = root_at(e.pt);
                    let own = own(hwnd);
                    self.shared.invalidate(!own);
                    self.down = (msg == WM_LBUTTONDOWN && !own).then_some((e.pt, hwnd));
                }
                WM_LBUTTONUP => {
                    let Some((p, hwnd)) = self.down.take() else {
                        return;
                    };
                    let drag = (p.x - e.pt.x).abs() >= unsafe { GetSystemMetrics(SM_CXDRAG) }
                        || (p.y - e.pt.y).abs() >= unsafe { GetSystemMetrics(SM_CYDRAG) };
                    let twice = self.last_click.is_some_and(|(prev, when, old)| {
                        old == hwnd
                            && e.time.wrapping_sub(when) <= unsafe { GetDoubleClickTime() }
                            && (prev.x - e.pt.x).abs()
                                <= unsafe { GetSystemMetrics(SM_CXDOUBLECLK) }
                            && (prev.y - e.pt.y).abs()
                                <= unsafe { GetSystemMetrics(SM_CYDOUBLECLK) }
                    });
                    self.last_click = (!drag).then_some((e.pt, e.time, hwnd));
                    if drag || twice || unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) } < 0 {
                        self.request(hwnd, e.pt);
                    }
                }
                _ => (),
            }
        }
        fn key(&mut self, msg: u32, vk: u16) {
            let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
            if down && vk == VK_ESCAPE {
                self.shared.invalidate(true);
                return;
            }
            let hwnd = foreground();
            if own(hwnd) {
                self.shift_navigation = false;
                return;
            }
            if down {
                self.shared.invalidate(true);
                if matches!(
                    vk,
                    VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
                ) && unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) } < 0
                {
                    self.shift_navigation = true;
                }
            } else if matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT) && self.shift_navigation {
                self.shift_navigation = false;
                let mut p = POINT::default();
                if unsafe { GetCursorPos(&mut p) } != 0 {
                    self.request(hwnd, p);
                }
            }
        }
    }
    unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && l != 0 {
            HOOKS.with_borrow_mut(|s| {
                if let Some(s) = s {
                    s.mouse(w as _, unsafe { &*(l as *const MSLLHOOKSTRUCT) });
                }
            });
        }
        unsafe { CallNextHookEx(null_mut(), code, w, l) }
    }
    unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && l != 0 {
            HOOKS.with_borrow_mut(|s| {
                if let Some(s) = s {
                    s.key(w as _, unsafe {
                        (*(l as *const KBDLLHOOKSTRUCT)).vkCode as u16
                    });
                }
            });
        }
        unsafe { CallNextHookEx(null_mut(), code, w, l) }
    }
    fn hook_loop(shared: Arc<Shared>, ready: mpsc::Sender<Result<u32>>, done: mpsc::Sender<()>) {
        let instance = unsafe { GetModuleHandleW(null()) };
        let a = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), instance, 0) };
        let b = if a.is_null() {
            null_mut()
        } else {
            unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0) }
        };
        if a.is_null() || b.is_null() {
            if !a.is_null() {
                unsafe {
                    UnhookWindowsHookEx(a);
                }
            }
            let _ = ready.send(Err(anyhow!("无法启用系统划词监听。")));
            return;
        }
        HOOKS.with_borrow_mut(|s| {
            *s = Some(Hooks {
                shared: shared.clone(),
                down: None,
                last_click: None,
                shift_navigation: false,
            })
        });
        let mut msg = MSG::default();
        unsafe {
            PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        }
        if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_ok() {
            while !shared.stopped.load(Ordering::Acquire)
                && unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0
            {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        unsafe {
            UnhookWindowsHookEx(a);
            UnhookWindowsHookEx(b);
        }
        HOOKS.with_borrow_mut(|s| *s = None);
        let _ = done.send(());
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDpiForWindow(hwnd: HWND) -> u32;
    }
    fn worker(shared: Arc<Shared>, ready: mpsc::Sender<Result<()>>) {
        let reader = match super::super::uia::Reader::new() {
            Ok(r) => r,
            Err(_) => {
                let _ = ready.send(Err(anyhow!("Windows 无法启动辅助功能服务。")));
                return;
            }
        };
        if ready.send(Ok(())).is_err() {
            return;
        }
        loop {
            let Ok(slot) = shared.request.lock() else {
                return;
            };
            let Ok(mut slot) = shared.wake.wait_while(slot, |v| {
                v.is_none() && !shared.stopped.load(Ordering::Acquire)
            }) else {
                return;
            };
            if shared.stopped.load(Ordering::Acquire) {
                return;
            }
            let Some(req) = slot.take() else { continue };
            drop(slot);
            std::thread::sleep(Duration::from_millis(70).saturating_sub(req.created.elapsed()));
            if !crate::screenshot_plugin::on_input_desktop() {
                continue;
            }
            let current = || {
                shared.valid(&req)
                    && foreground() as isize == req.hwnd
                    && pid_of(req.hwnd as HWND) == req.pid
            };
            if !current() {
                continue;
            }
            let found = reader.read(&req, current);
            let item = found.and_then(|(text, anchor)| {
                Some(Selected {
                    text,
                    anchor,
                    work: work_area(anchor)?,
                    dpi: unsafe { GetDpiForWindow(req.hwnd as HWND) }.max(96),
                })
            });
            let Ok(_gate) = shared.request.lock() else {
                return;
            };
            if !current() {
                continue;
            }
            if let Some(item) = item {
                shared.shown.store(true, Ordering::Release);
                let _ = shared.tx.force_send(Event::Selected {
                    monitor: shared.id,
                    version: req.version,
                    item,
                });
            } else if shared.shown.swap(false, Ordering::AcqRel) {
                let _ = shared.tx.force_send(Event::Dismiss(shared.id));
            }
        }
    }
    pub(in super::super) struct Monitor {
        shared: Arc<Shared>,
        thread: u32,
        done: mpsc::Receiver<()>,
    }
    impl Monitor {
        pub(in super::super) fn start(tx: Sender<Event>) -> Result<Self> {
            let shared = Arc::new(Shared::new(tx));
            let (ready, rx) = mpsc::channel();
            let state = shared.clone();
            std::thread::Builder::new()
                .name("selection-accessibility".into())
                .spawn(move || worker(state, ready))?;
            if !rx
                .recv_timeout(Duration::from_secs(3))
                .is_ok_and(|r| r.is_ok())
            {
                shared.cancel();
                bail!("Windows 无法启动辅助功能服务。");
            }
            let (ready, rx) = mpsc::channel();
            let (end, done) = mpsc::channel();
            let state = shared.clone();
            if std::thread::Builder::new()
                .name("selection-gestures".into())
                .spawn(move || hook_loop(state, ready, end))
                .is_err()
            {
                shared.cancel();
                bail!("无法启用系统划词监听。");
            }
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(Ok(thread)) => Ok(Self {
                    shared,
                    thread,
                    done,
                }),
                _ => {
                    shared.cancel();
                    bail!("无法启用系统划词监听。");
                }
            }
        }
        pub(in super::super) fn accepts(&self, event: &Event) -> bool {
            self.shared.accepts(event)
        }
    }
    impl Drop for Monitor {
        fn drop(&mut self) {
            self.shared.cancel();
            unsafe {
                PostThreadMessageW(self.thread, WM_QUIT, 0, 0);
            }
            let _ = self.done.recv_timeout(Duration::from_millis(400));
        }
    }
}
#[cfg(windows)]
pub(super) use windows::Monitor;
#[cfg(not(windows))]
pub(super) struct Monitor;
#[cfg(not(windows))]
impl Monitor {
    pub fn start(_: Sender<Event>) -> Result<Self> {
        bail!("此平台暂不支持系统划词。")
    }
    pub fn accepts(&self, _: &Event) -> bool {
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn outside_events_close_only_their_current_popup() {
        let (tx, rx) = async_channel::bounded(1);
        let state = Shared::new(tx.clone());
        state.shown.store(true, Ordering::Release);
        state.invalidate(true);
        state.invalidate(true);
        let pending = rx.try_recv().unwrap();
        assert!(state.accepts(&pending));
        let next = Shared::new(tx);
        assert!(!next.accepts(&pending));
        state.shown.store(true, Ordering::Release);
        assert!(!state.accepts(&pending));
        let item = Selected {
            text: "fixture".into(),
            anchor: Area::point(0, 0),
            work: Area::point(0, 0),
            dpi: 96,
        };
        let selection = Event::Selected {
            monitor: state.id,
            version: state.version.load(Ordering::Acquire),
            item,
        };
        assert!(state.accepts(&selection));
        state.invalidate(true);
        assert!(!state.accepts(&selection));
    }
    #[test]
    fn toolbar_stays_inside_negative_monitor_on_both_sides() {
        let work = Area {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 972,
        };
        let near = Area::point(-42, 950);
        let bounds = near.fit(work, 394, 58, 8);
        assert_eq!(bounds.right, 0);
        assert_eq!(bounds.bottom, 942);
        assert_eq!(Area::point(-2000, -109).fit(work, 480, 460, 8).left, -1920);
    }
}
