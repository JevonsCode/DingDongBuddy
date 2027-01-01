use crate::{
    design::*,
    devices::{Command, Controller, Snapshot, allows_peer},
    store::{Item, Store},
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::{path::PathBuf, sync::Arc};
mod view;

pub struct ReceivedText;
pub struct PhoneActivityChanged;
pub struct ReceivedBundle;
pub struct DeviceModel {
    desktop: crate::devices::DesktopClipboard,
    modules: crate::clipboard_mode::Modules,
    dir: PathBuf,
    controller: Option<Controller>,
    deferred_links: bool,
    current: Snapshot,
    qr: Option<Arc<qrcode::QrCode>>,
}
impl EventEmitter<ReceivedText> for DeviceModel {}
impl EventEmitter<PhoneActivityChanged> for DeviceModel {}
impl EventEmitter<ReceivedBundle> for DeviceModel {}
impl DeviceModel {
    pub(crate) fn peers(&self) -> &[crate::devices::Card] {
        &self.current.peers
    }
    pub(crate) fn bundle_targets(&self) -> Vec<(String, String)> {
        if !self.modules.library {
            return vec![];
        }
        self.current
            .peers
            .iter()
            .filter(|p| p.connected && p.bundles)
            .map(|p| {
                (
                    p.id.clone(),
                    if p.remark.is_empty() {
                        p.name.clone()
                    } else {
                        p.remark.clone()
                    },
                )
            })
            .collect()
    }
    pub(crate) fn send_bundle(&self, id: String, path: PathBuf) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.bundle_targets().iter().any(|(p, _)| p == &id),
            "该电脑尚未就绪，无法接收资源包"
        );
        self.controller
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("设备当前离线"))?
            .send(Command::SendBundle(id, path))
    }
    pub(crate) fn connected_count(&self) -> usize {
        self.current
            .peers
            .iter()
            .filter(|peer| peer.connected && allows_peer(self.modules, peer.computer))
            .count()
    }

    pub fn new(
        store: &Store,
        events: async_channel::Sender<crate::platform::Event>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut model = Self {
            desktop: crate::devices::DesktopClipboard::for_window(store, events),
            modules: crate::clipboard_mode::Modules::load(store),
            dir: store.dir.clone(),
            controller: None,
            deferred_links: false,
            current: Snapshot::default(),
            qr: None,
        };
        let reconnect = store
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM phone_devices WHERE paused=0)",
                [],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or_default();
        let computers = store
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM computer_devices WHERE paused=0)",
                [],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false);
        if reconnect || computers {
            model.deferred_links = true;
            model.open(cx);
        }
        model
    }
    fn open(&mut self, cx: &mut Context<Self>) {
        if self.controller.is_some() || self.modules.count() == 0 {
            return;
        }
        let (handle, recv) = match Controller::start(self.dir.clone(), self.desktop.clone()) {
            Ok(result) => result,
            Err(e) => {
                self.current.notice = e.to_string();
                cx.notify();
                return;
            }
        };
        self.controller = Some(handle);
        self.deferred_links = false;
        cx.spawn(async move |weak, c| {
            while recv.recv().await.is_ok() {
                let alive = weak.update(c, |model, c| {
                    let Some(controller) = &model.controller else {
                        return;
                    };
                    let next = controller.snapshot();
                    if model.current.pairing != next.pairing {
                        model.qr = next
                            .pairing
                            .as_ref()
                            .and_then(|value| qrcode::QrCode::new(value.as_bytes()).ok())
                            .map(Arc::new);
                    }
                    let received = model.current.history_revision != next.history_revision;
                    let seen = model.current.activity_revision != next.activity_revision;
                    let bundle = model.current.bundle_revision != next.bundle_revision;
                    model.current = next;
                    if seen && model.modules.notifications {
                        c.emit(PhoneActivityChanged);
                    }
                    if bundle && model.modules.library {
                        c.emit(ReceivedBundle);
                    }
                    if received && model.modules.clipboard {
                        c.emit(ReceivedText);
                    }
                    c.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    pub fn activity(&self, command: Command) {
        if !self.modules.notifications {
            return;
        }
        // The relay worker owns live handshake and sharing state. The UI
        // snapshot can lag one frame behind a reconnect or settings change.
        if let Some(handle) = &self.controller {
            let _ = handle.send(command);
        }
    }
    pub(crate) fn shares_captures(&self) -> bool {
        self.modules.clipboard
            && self
                .current
                .peers
                .iter()
                .any(|peer| peer.connected && peer.auto)
    }
    pub(crate) fn captured(&self, id: String) {
        if self.shares_captures()
            && let Some(controller) = &self.controller
        {
            let _ = controller.send(Command::NewClipboard(id));
        }
    }
    pub(crate) fn clipboard_mode_changed(
        &mut self,
        modules: crate::clipboard_mode::Modules,
        cx: &mut Context<Self>,
    ) {
        self.modules = modules;
        if let Some(controller) = &self.controller {
            let _ = controller.send(Command::ClipboardModeChanged);
        } else if self.deferred_links {
            self.open(cx);
        }
        cx.notify();
    }
    pub(crate) fn imported(&mut self, cx: &mut Context<Self>) {
        if self.modules.count() == 0 && self.controller.is_none() {
            self.deferred_links = true;
        } else {
            self.command(Command::Imported, cx);
        }
    }
    fn command(&mut self, command: Command, cx: &mut Context<Self>) {
        self.open(cx);
        if let Some(handle) = &self.controller
            && let Err(e) = handle.send(command)
        {
            self.current.notice = e.to_string();
            cx.notify();
        }
    }
}

pub(crate) struct ManageDevices;
impl EventEmitter<ManageDevices> for DeviceScreen {}
impl EventEmitter<crate::panel::DialogRequest> for DeviceScreen {}

pub struct DeviceScreen {
    pub(crate) scroll: ScrollHandle,
    model: Entity<DeviceModel>,
    purpose: Option<Item>,
    appearance: Appearance,
    confirm: Option<String>,
    editor: Option<(view::Edit, Entity<InputState>, String)>,
    computer_form: Option<(Entity<InputState>, Entity<InputState>)>,
    nearby: Option<String>,
    history: bool,
    confirm_clear: bool,
    expanded: Option<String>,
    paired_revision: u64,
}
impl DeviceScreen {
    pub fn new(
        model: Entity<DeviceModel>,
        purpose: Option<Item>,
        appearance: Appearance,
        cx: &mut Context<Self>,
    ) -> Self {
        let paired_revision = model
            .read(cx)
            .current
            .paired
            .as_ref()
            .map_or(0, |(n, _)| *n);
        let mut previous = model.read(cx).modules;
        cx.observe(&model, move |s, model, c| {
            let modules = model.read(c).modules;
            if previous != modules {
                previous = modules;
                s.confirm = None;
                s.confirm_clear = false;
                if !allows_peer(modules, true) {
                    s.computer_form = None;
                    s.nearby = None;
                    s.history = false;
                }
            }
            if let Some((revision, id)) = &model.read(c).current.paired
                && *revision != s.paired_revision
            {
                s.paired_revision = *revision;
                s.computer_form = None;
                s.nearby = None;
                s.expanded = Some(id.clone());
            }
            c.notify();
        })
        .detach();
        model.update(cx, |s, c| s.open(c));
        Self {
            scroll: Default::default(),
            model,
            purpose,
            appearance,
            confirm: None,
            editor: None,
            computer_form: None,
            nearby: None,
            history: false,
            confirm_clear: false,
            expanded: None,
            paired_revision,
        }
    }
    fn send(&self, command: Command, cx: &mut Context<Self>) {
        self.model.update(cx, |s, c| s.command(command, c));
    }
}
