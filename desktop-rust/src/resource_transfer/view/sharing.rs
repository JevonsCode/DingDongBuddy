use super::*;
use crate::device_panel::DeviceModel;
use crate::resource_transfer::{inbox, sharing};
use gpui_component::input::{Input, InputEvent, InputState};
impl TransferView {
    pub(super) fn link_form(
        &mut self,
        w: &mut Window,
        p: Palette,
        c: &mut Context<Self>,
    ) -> AnyElement {
        if self.link.is_none() {
            let field = c.new(|c| {
                InputState::new(w, c).placeholder("https://example.com/dingdong-resources.json")
            });
            c.subscribe_in(&field, w, |s, _, event: &InputEvent, _, c| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    s.load_link(c)
                }
            })
            .detach();
            field.focus_handle(c).focus(w);
            self.link = Some(field);
        }
        column()
            .gap(px(7.))
            .child(label("资源包链接", 12., p.sub))
            .child(Input::new(self.link.as_ref().unwrap()))
            .child(button(
                "resource-link-review",
                "获取并复核",
                true,
                p,
                c.listener(|s, _, _, c| s.load_link(c)),
            ))
            .into_any_element()
    }
    fn load_link(&mut self, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(field) = &self.link else { return };
        let value = field.read(c).value().trim().to_owned();
        if value.is_empty() {
            return;
        }
        let dir = self.dir.clone();
        self.busy = true;
        self.notice.clear();
        c.notify();
        let job = c.background_executor().spawn(async move {
            let origin = url::Url::parse(&value)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            sharing::prepare_link(&dir, &value).map(|plan| (plan, origin))
        });
        c.spawn(async move |this, c| {
            let r = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match r {
                    Ok((plan, label)) => {
                        s.opened = true;
                        s.plan = Some(Arc::new(plan));
                        s.origin = ("link".into(), label);
                    }
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify()
            });
        })
        .detach();
    }
    pub(crate) fn reload_inbox(&mut self, c: &mut Context<Self>) {
        if !matches!(self.action, TransferAction::Inbox) || self.opened {
            return;
        }
        self.arrivals = None;
        c.notify();
    }
    pub(super) fn inbox_list(&mut self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let entries = match self.arrivals.get_or_insert_with(|| {
            Store::reader(&self.dir)
                .and_then(|db| inbox::list(&db))
                .map_err(|e| e.to_string())
        }) {
            Ok(v) => v,
            Err(e) => return label(e.clone(), 13., p.danger).into_any_element(),
        };
        if entries.is_empty() {
            return label("暂无收到的资源包", 13., p.sub).into_any_element();
        }
        let mut list = column()
            .id("resource-bundle-inbox-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(5.));
        for (ix, entry) in entries.iter().enumerate() {
            let open = entry.clone();
            let id = entry.id.clone();
            let when = chrono::DateTime::from_timestamp_millis(entry.received)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            list = list.child(
                row()
                    .gap(px(7.))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .child(label(entry.sender.clone(), 13., p.ink).truncate())
                            .child(label(when, 11., p.sub)),
                    )
                    .child(button(
                        ("inbox-review", ix),
                        "选择资源",
                        false,
                        p,
                        c.listener(move |s, _, _, c| s.read_package(&open, c)),
                    ))
                    .child(button(
                        ("inbox-dismiss", ix),
                        "删除",
                        false,
                        p,
                        c.listener(move |s, _, _, c| {
                            match Store::open(&s.dir, false).and_then(|db| inbox::dismiss(&db, &id))
                            {
                                Ok(()) => s.arrivals = None,
                                Err(e) => s.notice = e.to_string(),
                            }
                            c.notify()
                        }),
                    )),
            );
        }
        list.into_any_element()
    }
    fn read_package(&mut self, entry: &inbox::Entry, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let dir = self.dir.clone();
        let id = entry.id.clone();
        let sender = entry.sender.clone();
        self.busy = true;
        self.notice.clear();
        c.notify();
        let job = c
            .background_executor()
            .spawn(async move { sharing::review_device(&dir, &id) });
        c.spawn(async move |this, c| {
            let res = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match res {
                    Ok((items, states)) => {
                        s.items = Arc::new(items);
                        s.outcomes = states;
                        s.selected = Selection::new(&s.items, false);
                        s.plan = None;
                        s.opened = true;
                        s.origin = ("device".into(), sender);
                    }
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify()
            });
        })
        .detach();
    }
    pub(super) fn target_list(&mut self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let TransferAction::Send(ids, devices) = &self.action else {
            unreachable!()
        };
        let devices = devices.clone();
        let ids = ids.clone();
        if !self.observing {
            c.observe(&devices, |_, _, c| c.notify()).detach();
            self.observing = true;
        }
        let mut v = column().gap(px(8.));
        let targets = devices.read(c).bundle_targets();
        if targets.is_empty() {
            return v
                .child(label("没有支持资源包的在线电脑", 13., p.sub))
                .into_any_element();
        }
        for (i, (id, name)) in targets.into_iter().enumerate() {
            let device = devices.clone();
            let ids = ids.clone();
            v = v.child(button(
                ("resource-send-target", i),
                name,
                false,
                p,
                c.listener(move |s, _, _, c| s.send_to(id.clone(), ids.clone(), device.clone(), c)),
            ));
        }
        v.into_any_element()
    }
    fn send_to(
        &mut self,
        id: String,
        ids: Vec<String>,
        device: Entity<DeviceModel>,
        c: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let dir = self.dir.clone();
        self.busy = true;
        self.notice.clear();
        c.notify();
        let job = c
            .background_executor()
            .spawn(async move { sharing::outbox(&Store::reader(&dir)?, &ids) });
        c.spawn(async move |this, c| {
            let path = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match path.and_then(|path| {
                    let result = device.read(c).send_bundle(id, path.clone());
                    if result.is_err() {
                        sharing::discard_outbox(&s.dir, &path)
                    }
                    result
                }) {
                    Ok(()) => {
                        s.notice = ui("已加入传输队列，可在设备页查看进度。").into();
                        s.opened = true;
                    }
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify()
            });
        })
        .detach();
    }
}
