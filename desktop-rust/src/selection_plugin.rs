pub(crate) mod config;
mod licenses;
mod model;
mod monitor;
mod overlay;
#[cfg(windows)]
mod uia;
mod view;
#[cfg(all(test, windows))]
mod windows_test;
use crate::{design::Appearance, store::Store};
use config::Config;
use gpui::{prelude::*, *};
use gpui_component::Root;
use monitor::{Event, Monitor, Selected};
use overlay::{Overlay, position};
use std::rc::Rc;
pub(crate) use view::SelectionSettings;
pub(crate) struct SelectionPlugin {
    store: Rc<Store>,
    appearance: Appearance,
    settings: Config,
    monitor: Option<Monitor>,
    sender: async_channel::Sender<Event>,
    popup: Option<(WindowHandle<Root>, Entity<Overlay>)>,
    error: String,
}
impl SelectionPlugin {
    pub(crate) fn new(store: Rc<Store>, appearance: Appearance, c: &mut Context<Self>) -> Self {
        let settings = Config::read(&store);
        let (sender, recv) = async_channel::bounded(1);
        let (monitor, error) =
            if settings.enabled && crate::clipboard_mode::Modules::load(&store).plugins() {
                match Monitor::start(sender.clone()) {
                    Ok(m) => (Some(m), String::new()),
                    Err(e) => (None, e.to_string()),
                }
            } else {
                (None, String::new())
            };
        c.spawn(async move |v, c| {
            while let Ok(event) = recv.recv().await {
                if v.update(c, |s, c| s.receive(event, c)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            store,
            appearance,
            settings,
            monitor,
            sender,
            popup: None,
            error,
        }
    }
    pub(crate) fn modules_changed(&mut self, enabled: bool, c: &mut Context<Self>) {
        if !enabled {
            self.monitor = None;
            self.hide(true, c);
        } else if self.settings.enabled && self.monitor.is_none() {
            match Monitor::start(self.sender.clone()) {
                Ok(m) => {
                    self.monitor = Some(m);
                    self.error.clear();
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        c.notify();
    }
    fn receive(&mut self, ev: Event, c: &mut Context<Self>) {
        let Some(m) = &self.monitor else {
            return;
        };
        if m.accepts(&ev) {
            match ev {
                Event::Selected { item, .. } => self.present(item, c),
                Event::Dismiss(_) => self.hide(false, c),
            }
        }
    }
    fn hide(&mut self, remove: bool, c: &mut Context<Self>) {
        if let Some((win, view)) = self.popup.as_ref() {
            let _ = win.update(c, |_, w, c| {
                view.update(c, |s, c| s.dismiss(w, c));
                if remove {
                    w.remove_window();
                }
            });
        }
        if remove {
            self.popup = None;
        }
    }
    fn configure(&mut self, next: Config, c: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(
            crate::clipboard_mode::Modules::load(&self.store).plugins(),
            "Module disabled"
        );
        let next = next.validate()?;
        let pending = if next.enabled && self.monitor.is_none() {
            Some(Monitor::start(self.sender.clone())?)
        } else {
            None
        };
        next.save(&self.store)?;
        self.hide(!next.enabled, c);
        if !next.enabled {
            self.monitor = None;
        } else if pending.is_some() {
            self.monitor = pending;
        }
        self.settings = next;
        self.error.clear();
        c.notify();
        Ok(())
    }
    fn present(&mut self, sel: Selected, c: &mut Context<Self>) {
        if let Some((win, view)) = &self.popup {
            let conf = self.settings.clone();
            let store = self.store.clone();
            if win
                .update(c, |_, w, c| {
                    view.update(c, |s, c| s.present(sel.clone(), conf, store, w, c));
                })
                .is_ok()
            {
                return;
            }
        }
        let a = self.appearance.clone();
        let conf = self.settings.clone();
        let store = self.store.clone();
        let initial = sel.clone();
        let mut child = None;
        let opts = WindowOptions {
            kind: WindowKind::PopUp,
            titlebar: None,
            focus: false,
            show: false,
            is_resizable: false,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(394.), px(58.)),
                c,
            ))),
            ..Default::default()
        };
        let opened = c.open_window(opts, |w, c| {
            w.set_window_title("DingDong · 划词");
            let v = c.new(|cx| Overlay::new(sel, conf, store, a, w, cx));
            child = Some(v.clone());
            c.new(|cx| Root::new(v, w, cx))
        });
        if let (Ok(win), Some(v)) = (opened, child) {
            let _ = win.update(c, |_, w, _| position(w, &initial, false));
            self.popup = Some((win, v));
        }
    }
}
