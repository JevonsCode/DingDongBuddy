mod config;
mod native;
mod view;
use crate::{
    platform::Event,
    shortcuts::{
        host::GlobalHost,
        model::{Chord, Config},
    },
    store::Store,
};
use anyhow::{Result, anyhow, bail};
use async_channel::Sender;
pub(crate) use config::{KEY, conflicts};
pub(crate) fn import_config(value: &serde_json::Value) -> Result<String> {
    Settings::parse(&value.to_string())
        .ok_or_else(|| anyhow!("截图快捷键格式无效"))?
        .encode()
}
use config::Settings;
use std::{
    cell::Cell,
    sync::{Arc, Mutex},
    time::Duration,
};
pub(crate) use view::ScreenshotView;
pub(crate) fn on_input_desktop() -> bool {
    native::current_input_desktop()
}
const CONFLICT: &str = "这个快捷键已被占用，请换一个组合。";
const SAVE_ERROR: &str = "设置未能保存，已恢复原来的快捷键。";
const UNAVAILABLE: &str = "截图未能启动，请刷新状态或重新启用。";
const CAPTURE_ERROR: &str = "无法打开系统截图，请重试。";
const CAPTURING: &str = "正在打开系统截图…";
#[derive(Default)]
struct Dispatch {
    generation: u64,
    busy: bool,
    error: Option<&'static str>,
}
struct CaptureState(Mutex<Dispatch>);
impl CaptureState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Dispatch> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }
    fn reset(&self) {
        let mut state = self.lock();
        state.generation = state.generation.wrapping_add(1);
        state.busy = false;
        state.error = None;
    }
}
trait Binding {
    fn reserve(&mut self, chord: &Chord, save: impl FnOnce() -> Result<()>) -> Result<()>;
}
impl Binding for GlobalHost {
    fn reserve(&mut self, chord: &Chord, save: impl FnOnce() -> Result<()>) -> Result<()> {
        self.change(chord, save)
    }
}
fn apply_binding<H: Binding>(
    slot: &mut Option<H>,
    settings: &Settings,
    make: impl FnOnce() -> Result<H>,
    save: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if !settings.enabled {
        save()?;
        *slot = None;
        return Ok(());
    }
    if let Some(bound) = slot {
        return bound.reserve(&settings.shortcut, save);
    }
    let mut new_host = make()?;
    new_host.reserve(&settings.shortcut, save)?;
    *slot = Some(new_host);
    Ok(())
}
pub(crate) struct ScreenshotPlugin {
    settings: Settings,
    host: Option<GlobalHost>,
    sender: Sender<Event>,
    state: Arc<CaptureState>,
    error: Option<&'static str>,
}
impl ScreenshotPlugin {
    pub(crate) fn new(store: &Store, sender: Sender<Event>, shortcuts: &Config) -> Self {
        let settings = Settings::read(store);
        let mut plugin = Self {
            settings: settings.clone(),
            host: None,
            sender,
            state: Arc::new(CaptureState(Mutex::default())),
            error: None,
        };
        plugin.modules_changed(
            crate::clipboard_mode::Modules::load(store).plugins(),
            shortcuts,
        );
        plugin
    }
    pub(crate) fn modules_changed(&mut self, enabled: bool, shortcuts: &Config) {
        if enabled {
            let _ = self.apply(shortcuts, self.settings.clone(), || Ok(()));
        } else {
            self.state.reset();
            self.host = None;
        }
    }
    fn running(&self) -> bool {
        self.host.as_ref().and_then(GlobalHost::active).is_some()
    }
    fn capturing(&self) -> bool {
        self.state.lock().busy
    }
    fn error(&self) -> Option<&'static str> {
        self.error.or(self.state.lock().error)
    }
    fn apply(
        &mut self,
        shortcuts: &Config,
        next: Settings,
        save: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if next.conflicts_with(shortcuts) {
            self.error = Some(CONFLICT);
            bail!(CONFLICT);
        }
        let save_failed = Cell::new(false);
        let result = apply_binding(
            &mut self.host,
            &next,
            || GlobalHost::new_for(self.sender.clone(), || Event::Screenshot),
            || {
                let res = save();
                save_failed.set(res.is_err());
                res
            },
        );
        if let Err(error) = result {
            let occupied = error
                .chain()
                .filter_map(|e| e.downcast_ref::<std::io::Error>())
                .any(|e| e.raw_os_error() == Some(1409));
            let message = if save_failed.get() {
                SAVE_ERROR
            } else if occupied {
                CONFLICT
            } else {
                UNAVAILABLE
            };
            self.error = Some(message);
            return Err(error.context(message));
        }
        self.state.reset();
        self.settings = next;
        self.error = None;
        Ok(())
    }
    fn configure(&mut self, store: &Store, shortcuts: &Config, next: Settings) -> Result<()> {
        anyhow::ensure!(
            crate::clipboard_mode::Modules::load(store).plugins(),
            UNAVAILABLE
        );
        let data = next.encode()?;
        self.apply(shortcuts, next, || store.set_setting(KEY, &data))
    }
    fn refresh(&mut self) {
        if self.running() || !self.settings.enabled {
            self.error = None;
            self.state.lock().error = None;
        }
    }
    pub(crate) fn capture(&mut self) -> Result<()> {
        let Some(vk) = self
            .host
            .as_ref()
            .and_then(GlobalHost::active)
            .and_then(Chord::vk)
        else {
            self.error = Some(UNAVAILABLE);
            bail!(UNAVAILABLE);
        };
        if !native::current_input_desktop() {
            self.error = Some(CAPTURE_ERROR);
            bail!(CAPTURE_ERROR);
        }
        let current = Arc::clone(&self.state);
        let generation = {
            let mut status = current.lock();
            if status.busy {
                bail!(CAPTURING);
            }
            status.busy = true;
            status.error = None;
            status.generation
        };
        self.error = None;
        if std::thread::Builder::new()
            .name("screenshot-shortcut".into())
            .spawn(move || {
                let released = native::wait_for_release(
                    || current.lock().generation == generation,
                    || native::held(vk),
                    || std::thread::sleep(Duration::from_millis(20)),
                    250,
                );
                let mut status = current.lock();
                if status.generation != generation {
                    return;
                }
                let injected = released && native::send_chord();
                status.busy = false;
                status.error = (!injected).then_some(CAPTURE_ERROR);
            })
            .is_err()
        {
            self.state.reset();
            self.error = Some(CAPTURE_ERROR);
            return Err(anyhow!(CAPTURE_ERROR));
        }
        Ok(())
    }
}
impl Drop for ScreenshotPlugin {
    fn drop(&mut self) {
        self.state.reset();
    }
}
#[cfg(all(test, windows))]
mod windows_test;
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        active: Option<Chord>,
        reject: bool,
    }
    impl Binding for Fake {
        fn reserve(&mut self, chord: &Chord, save: impl FnOnce() -> Result<()>) -> Result<()> {
            if self.reject {
                bail!("fixture occupied");
            }
            save()?;
            self.active = Some(chord.clone());
            Ok(())
        }
    }
    #[test]
    fn held_binding_and_old_settings_survive_reservation_and_persistence_failures() -> Result<()> {
        let a = Settings {
            enabled: true,
            ..Settings::default()
        };
        let b = Settings {
            enabled: true,
            shortcut: Chord::record("F9", true, false, true, false)?,
        };
        let mut slot = None;
        apply_binding(&mut slot, &a, || Ok(Fake::default()), || Ok(()))?;
        slot.as_mut().unwrap().reject = true;
        assert!(apply_binding(&mut slot, &b, || panic!(), || panic!()).is_err());
        slot.as_mut().unwrap().reject = false;
        assert!(apply_binding(&mut slot, &b, || panic!(), || bail!("disk")).is_err());
        assert_eq!(slot.as_ref().unwrap().active.as_ref(), Some(&a.shortcut));
        let off = Settings::default();
        assert!(apply_binding(&mut slot, &off, || panic!(), || bail!("disk")).is_err());
        assert!(slot.is_some());
        apply_binding(&mut slot, &off, || panic!(), || Ok(()))?;
        assert!(slot.is_none());
        let mut other = None;
        assert!(apply_binding(&mut other, &b, || Ok(Fake::default()), || bail!("disk")).is_err());
        assert!(other.is_none());
        Ok(())
    }
    #[test]
    fn reset_invalidates_inflight_capture_and_discards_old_failure() {
        let shared = CaptureState(Mutex::default());
        let version = shared.lock().generation;
        {
            let mut state = shared.lock();
            state.busy = true;
            state.error = Some(CAPTURE_ERROR);
        }
        shared.reset();
        let now = shared.lock();
        assert_ne!(now.generation, version);
        assert!(!now.busy);
        assert!(now.error.is_none());
    }
}
