use super::{model::Source, scan};
use anyhow::{Result, anyhow};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

type Roots = Vec<(Source, Vec<PathBuf>)>;
struct Flight {
    cancel: Arc<AtomicBool>,
    complete: Mutex<Option<bool>>,
    wake: Condvar,
}
struct State {
    enabled: bool,
    flight: Option<Arc<Flight>>,
}
struct Control {
    roots: Roots,
    state: Mutex<State>,
}
static REGISTERED: LazyLock<Mutex<BTreeMap<PathBuf, Weak<Control>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|v| v.into_inner())
}

pub(super) fn refresh(profile: &Path, cancel: &Arc<AtomicBool>) -> Result<()> {
    let control = lock(&REGISTERED).get(profile).and_then(Weak::upgrade);
    let Some(control) = control else {
        return Ok(());
    };
    run(&control, profile, cancel)
}
fn run(control: &Control, profile: &Path, cancel: &Arc<AtomicBool>) -> Result<()> {
    let (flight, owner) = {
        let mut state = lock(&control.state);
        if !state.enabled || control.roots.is_empty() || cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(flight) = &state.flight {
            (flight.clone(), false)
        } else {
            let flight = Arc::new(Flight {
                cancel: cancel.clone(),
                complete: Mutex::new(None),
                wake: Condvar::new(),
            });
            state.flight = Some(flight.clone());
            (flight, true)
        }
    };
    if owner {
        let result = scan::refresh(profile, &control.roots, &flight.cancel);
        *lock(&flight.complete) = Some(result.is_ok());
        flight.wake.notify_all();
        let mut state = lock(&control.state);
        if state
            .flight
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(v, &flight))
        {
            state.flight = None;
        }
        result
    } else {
        let mut status = lock(&flight.complete);
        while status.is_none()
            && !cancel.load(Ordering::Acquire)
            && !flight.cancel.load(Ordering::Acquire)
        {
            status = flight
                .wake
                .wait_timeout(status, Duration::from_millis(100))
                .unwrap_or_else(|v| v.into_inner())
                .0;
        }
        match *status {
            Some(true) => Ok(()),
            _ => Err(anyhow!("计量刷新已中断")),
        }
    }
}
struct Worker {
    stop: Arc<AtomicBool>,
    thread: thread::Thread,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

pub(crate) struct TokenUsageBackground {
    profile: PathBuf,
    control: Arc<Control>,
    interval: Duration,
    worker: Option<Worker>,
}
impl TokenUsageBackground {
    pub(crate) fn start(profile: PathBuf, explicit_profile: bool, clipboard_only: bool) -> Self {
        let roots = scan::roots_for(&profile, explicit_profile, |k| std::env::var_os(k));
        Self::with_roots(profile, roots, clipboard_only, Duration::from_secs(300))
    }
    pub(super) fn with_roots(
        profile: PathBuf,
        roots: Roots,
        clipboard_only: bool,
        interval: Duration,
    ) -> Self {
        let control = Arc::new(Control {
            roots,
            state: Mutex::new(State {
                enabled: false,
                flight: None,
            }),
        });
        lock(&REGISTERED).insert(profile.clone(), Arc::downgrade(&control));
        let mut runtime = Self {
            profile,
            control,
            interval,
            worker: None,
        };
        runtime.set_clipboard_only(clipboard_only);
        runtime
    }
    pub(crate) fn set_clipboard_only(&mut self, clipboard_only: bool) {
        let enabled = !clipboard_only && !self.control.roots.is_empty();
        {
            let mut state = lock(&self.control.state);
            state.enabled = enabled;
            if !enabled {
                if let Some(flight) = state.flight.take() {
                    flight.cancel.store(true, Ordering::Release);
                    flight.wake.notify_all();
                }
                self.worker = None;
                return;
            }
        }
        if self.worker.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        let dir = self.profile.clone();
        let control = self.control.clone();
        let interval = self.interval;
        if let Ok(task) = thread::Builder::new()
            .name("dingdong-token-metering".into())
            .spawn(move || {
                while !quit.load(Ordering::Acquire) {
                    let _ = run(&control, &dir, &quit);
                    if !quit.load(Ordering::Acquire) {
                        thread::park_timeout(interval);
                    }
                }
            })
        {
            self.worker = Some(Worker {
                stop,
                thread: task.thread().clone(),
            });
        }
    }
}
impl Drop for TokenUsageBackground {
    fn drop(&mut self) {
        self.set_clipboard_only(true);
        let mut entries = lock(&REGISTERED);
        if entries
            .get(&self.profile)
            .and_then(Weak::upgrade)
            .is_some_and(|v| Arc::ptr_eq(&v, &self.control))
        {
            entries.remove(&self.profile);
        }
    }
}
