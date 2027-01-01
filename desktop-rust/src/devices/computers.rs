use super::*;
use anyhow::bail;
use rusqlite::params;
use std::net::SocketAddrV4;

impl Runtime {
    pub(super) fn format_address(&self, addr: SocketAddrV4) -> String {
        if addr.ip().is_unspecified() {
            String::new()
        } else if addr.ip().is_loopback() {
            addr.to_string()
        } else {
            addr.ip().to_string()
        }
    }
    pub(super) fn restore_imported_devices(&mut self) -> Result<()> {
        let local = storage::local(&self.store)?;
        if local.id != self.local.id {
            self.cancel();
            self.hub.take();
        }
        self.local = local;
        self.computers = storage::computers(&self.store.db)?;
        self.phones = host::phones(&self.store.db)?;
        self.details = storage::details(&self.store.db)?;
        if let Some(hub) = &self.hub {
            hub.rename(self.local.name.clone());
            for peer in self.computers.values() {
                hub.save(peer.clone());
            }
        }
        for peer in &self.phones {
            self.preferences.insert(
                peer.id.clone(),
                Preferences::read(&self.store.db, &peer.id)?,
            );
        }
        self.resume_devices(Modules::read(&self.store.db)?)
    }
    pub(super) fn open_hub(&mut self) -> Result<()> {
        if self.hub.is_some() {
            return Ok(());
        }
        let modules = Modules::read(&self.store.db)?;
        ensure!(allows_peer(modules, true), "电脑同步已关闭");
        let net = storage::network(&self.store)?;
        self.network = Some(net.clone());
        let post = self.events.clone();
        let directory = self.store.setting("device.discovery").or_else(|| {
            self.store.setting("device.loopback").is_none().then(|| {
                self.store
                    .setting("phone.relay")
                    .unwrap_or_else(|| "https://dingdong.xn--m8txu.com".into())
            })
        });
        self.hub = Some(Hub::with_directory(
            net,
            self.local.clone(),
            self.computers.values().cloned().collect(),
            directory.and_then(|url| Url::parse(&url).ok()),
            move |v| {
                let _ = post.send(Message::Computer(v));
            },
        )?);
        Ok(())
    }
    pub(super) fn pause_computer(&mut self, id: &str, paused: bool) -> Result<()> {
        if !paused {
            self.open_hub()?
        }
        self.store.db.execute(
            "UPDATE computer_devices SET paused=?2 WHERE id=?1",
            params![id, paused],
        )?;
        let peer = self.computers.get_mut(id).context("电脑已移除")?;
        peer.paused = paused;
        if let Some(hub) = &self.hub {
            hub.remove(id);
            hub.save(peer.clone());
        }
        if paused {
            self.online.remove(id);
            self.files.disconnect(&self.store, id, false)?;
            self.file_queue.retain(|f| f.peer != id);
        }
        Ok(())
    }
    pub(super) fn forget_computer(&mut self, id: &str) -> Result<()> {
        let tx = self.store.db.transaction()?;
        tx.execute("DELETE FROM computer_devices WHERE id=?", [id])?;
        tx.execute("DELETE FROM device_details WHERE id=?", [id])?;
        tx.execute("DELETE FROM device_receipts WHERE peer=?", [id])?;
        tx.commit()?;
        if let Some(hub) = &self.hub {
            hub.remove(id)
        }
        self.online.remove(id);
        self.computers.remove(id);
        self.details.remove(id);
        self.file_queue.retain(|f| f.peer != id);
        self.notice = "已解除配对".into();
        Ok(())
    }
    pub(super) fn address_computer(&mut self, id: &str, value: &str) -> Result<()> {
        let net = self.network.as_ref().context("没有可用的局域网接口")?;
        let addr = net
            .endpoint(value)
            .context("请输入对方电脑的局域网 IPv4 地址")?;
        ensure!(self.computers.contains_key(id), "电脑已移除");
        ensure!(
            !net.interfaces.iter().any(|i| i.address == *addr.ip()
                && self
                    .hub
                    .as_ref()
                    .is_none_or(|h| h.address.port() == addr.port())),
            "不能使用本机地址"
        );
        self.store.db.execute(
            "UPDATE computer_devices SET address=?2 WHERE id=?1",
            params![id, addr.to_string()],
        )?;
        let p = self.computers.get_mut(id).unwrap();
        p.address = addr;
        self.online.remove(id);
        if let Some(h) = &self.hub {
            h.remove(id);
            h.save(p.clone());
        }
        self.notice = "已保存连接地址".into();
        Ok(())
    }
    pub(super) fn computer_event(&mut self, event: lan::Event) -> Result<()> {
        if self.hub.is_none() {
            return Ok(());
        }
        match event {
            lan::Event::Changed => {}
            lan::Event::Notice(message) => self.notice = message,
            lan::Event::Paired {
                credential,
                address,
                epoch,
                saved,
            } => {
                let result = (|| -> Result<()> {
                    let hub = self
                        .hub
                        .as_ref()
                        .filter(|h| h.current(epoch))
                        .context("配对已取消")?;
                    storage::save_computer(&self.store, &credential, address)?;
                    let id = credential.peer.id.clone();
                    let peer = Saved {
                        credential,
                        address,
                        paused: false,
                    };
                    self.online.remove(&id);
                    hub.remove(&id);
                    hub.save(peer.clone());
                    self.paired = Some((
                        self.paired.as_ref().map_or(1, |(n, _)| n.wrapping_add(1)),
                        id.clone(),
                    ));
                    self.computers.insert(id, peer);
                    self.notice = "已与电脑配对，正在连接".into();
                    Ok(())
                })();
                let _ = saved.send(result.is_ok());
                result?;
            }
            lan::Event::Connected {
                id,
                room,
                ticket,
                verified_local,
                mut writer,
            } => {
                let peer = self
                    .computers
                    .get(&id)
                    .filter(|p| !p.paused && p.credential.room == room)
                    .context("设备已断开")?;
                if !peer.credential.host {
                    let mut identity = json!(self.local);
                    identity["kind"] = json!("computer");
                    writer.send(&json!({"type":"hello","device":identity,"fileTransferVersion":2,"libraryBundleVersion":1,"agentNotificationsEnabled":false,"vibrationEnabled":false}))?;
                }
                storage::seen(&self.store.db, &id)?;
                self.details = storage::details(&self.store.db)?;
                self.notice = format!("{} 已连接", peer.credential.peer.name);
                self.online.insert(
                    id,
                    ComputerConnection {
                        bundles: false,
                        ticket,
                        writer: *writer,
                        version: 1,
                        verified: verified_local,
                    },
                );
            }
            lan::Event::Closed { id, ticket } => {
                if self.online.get(&id).is_some_and(|p| p.ticket == ticket) {
                    self.online.remove(&id);
                    self.files.disconnect(&self.store, &id, false)?;
                    self.file_queue.retain(|f| f.peer != id);
                }
            }
            lan::Event::Message { id, ticket, body } => {
                if !self.online.get(&id).is_some_and(|p| p.ticket == ticket) {
                    return Ok(());
                }
                let pair = self.computers.get(&id).context("设备已移除")?;
                let kind = body["type"].as_str().unwrap_or("");
                match kind {
                    "hello" | "welcome" => {
                        let host = kind == "hello";
                        let remote = &body[if host { "device" } else { "host" }];
                        ensure!(
                            pair.credential.host == host
                                && remote["id"] == id
                                && remote["kind"] == "computer",
                            "对方电脑的身份已变化"
                        );
                        let link = self.online.get_mut(&id).unwrap();
                        link.bundles = body["libraryBundleVersion"] == 1;
                        link.version = if body["fileTransferVersion"] == 2 {
                            2
                        } else {
                            1
                        };
                        if host {
                            let mut me = json!(self.local);
                            me["kind"] = json!("computer");
                            link.writer.send(&json!({"type":"welcome","fileTransferVersion":2,"libraryBundleVersion":1,"host":me,"permissions":{"autoSendClipboard":Modules::read(&self.store.db)?.clipboard && self.details.get(&id).is_some_and(|d|d.auto),"receiveAgentNotifications":false,"transportPreference":"localNetwork"}}))?;
                        }
                        if let Some(name) = remote["name"]
                            .as_str()
                            .and_then(|n| storage::validate_name(n, false).ok())
                            && pair.credential.peer.name != name
                        {
                            let mut next = pair.clone();
                            next.credential.peer.name = name.into();
                            storage::save_computer(&self.store, &next.credential, next.address)?;
                            if let Some(h) = &self.hub {
                                h.save(next.clone());
                            }
                            self.computers.insert(id.clone(), next);
                        }
                        if link.version == 2 {
                            link.writer.send(&json!({"type":"file.capabilities","version":2,"lan":link.verified,"lanOnly":link.verified}))?;
                            self.file_queue.extend(self.files.retry(&self.store, &id)?);
                        }
                    }
                    "clipboard.create" => {
                        if Modules::read(&self.store.db)?.clipboard
                            && storage::receive_text(
                                &self.store,
                                &id,
                                &pair.credential.peer.name,
                                &body,
                            )?
                        {
                            self.revision = self.revision.wrapping_add(1);
                            self.notice = crate::locale::message(
                                "已收到来自 {name} 的文本",
                                &[("name", &pair.credential.peer.name)],
                            );
                            if Modules::read(&self.store.db)?.clipboard {
                                self.desktop.write(
                                    body["content"].as_str().context("对方文本为空")?,
                                    vec![],
                                )?;
                            }
                        }
                    }
                    "transfer.probe" => {
                        let link = self.online.get_mut(&id).unwrap();
                        if link.version == 2 {
                            link.writer.send(&json!({"type":"file.capabilities","version":2,"lan":link.verified,"lanOnly":link.verified}))?;
                        }
                    }
                    typ if typ.starts_with("file.") || typ.starts_with("transfer.") => {
                        let link = &self.online[&id];
                        if body["itemId"] == files::BUNDLE
                            && (!link.bundles
                                || link.version != 2
                                || !Modules::read(&self.store.db)?.library)
                        {
                            self.file_queue.push_back(files::Frame{peer:id,value:json!({"type":"transfer.reply","id":body["id"],"request":body["request"],"error":"item_unavailable"})});
                            return Ok(());
                        }
                        if !typ.starts_with("transfer.") || link.version == 2 {
                            let previous = self.files.received;
                            self.file_queue.extend(self.files.handle(
                                &self.store,
                                &id,
                                &pair.credential.peer.name,
                                link.verified,
                                &body,
                            )?);
                            if self.files.received != previous {
                                self.revision = self.revision.wrapping_add(1);
                                if let Some(path) = self.files.delivered_file.take()
                                    && Modules::read(&self.store.db)?.clipboard
                                {
                                    self.desktop.file(&path)?;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
    pub(super) fn send_file_frame(&mut self, f: files::Frame) -> Result<()> {
        if !self.files.can_send(
            &self.store,
            &f,
            self.online.get(&f.peer).is_some_and(|link| link.verified)
                || self.links.values().any(|link| {
                    link.connected()
                        && link.verified
                        && link.phone.as_ref().is_some_and(|p| p.id == f.peer)
                }),
        )? {
            return Ok(());
        }
        if let Some(link) = self.online.get_mut(&f.peer) {
            link.writer.send(&f.value)?;
            self.file_queue
                .extend(self.files.written(&self.store, &f.peer, &f.value)?);
        } else if let Some(link) = self
            .links
            .values_mut()
            .find(|l| l.connected() && l.phone.as_ref().is_some_and(|p| p.id == f.peer))
        {
            ensure!(link.pending.len() < 64, "设备连接繁忙");
            link.pending.push_back(Outbound::Frame(f.value));
            advance(&self.store, link)?;
        } else {
            self.files.disconnect(&self.store, &f.peer, false)?;
            bail!("设备当前离线");
        }
        Ok(())
    }
    pub(super) fn start_file(
        &mut self,
        id: &str,
        path: PathBuf,
        item: Option<String>,
        version: Option<u8>,
    ) -> Result<()> {
        let (name, v, lan) = if let Some(link) = self.online.get(id) {
            (
                &self.computers[id].credential.peer.name,
                link.version,
                link.verified,
            )
        } else if let Some(link) = self
            .links
            .values()
            .find(|l| l.connected() && l.phone.as_ref().is_some_and(|p| p.id == id))
        {
            (
                &link.phone.as_ref().unwrap().name,
                link.file_version,
                link.verified,
            )
        } else {
            bail!("设备当前离线")
        };
        self.file_queue.push_back(self.files.start(
            &self.store,
            files::Route {
                peer: id,
                device: name,
                version: version.unwrap_or(v),
                lan,
            },
            path,
            item,
        )?);
        Ok(())
    }
    pub(super) fn computer_item(
        &mut self,
        id: &str,
        section: Section,
        item: &str,
        manual: bool,
    ) -> Result<()> {
        ensure!(Modules::read(&self.store.db)?.clipboard, "剪贴板已关闭");
        ensure!(self.online.contains_key(id), "设备当前离线");
        if let Some(path) = storage::item_file(&self.store, section, item)? {
            return self.start_file(id, path, Some(item.into()), None);
        }
        let entry = self.store.phone_item(section, item)?;
        ensure!(entry["sensitive"] != true, "敏感内容不能发送到电脑");
        self.online.get_mut(id).unwrap().writer.send(&json!({"type":"clipboard.create","requestId":format!("desktop-{}",self.store.new_id()?),
            "content":entry["content"],"title":entry["title"],"manual":manual}))?;
        self.notice = crate::locale::message(
            "已发送至 {name}",
            &[("name", &self.computers[id].credential.peer.name)],
        );
        Ok(())
    }
    pub(super) fn auto_clipboard(&mut self, item: &str) -> Result<()> {
        if !Modules::read(&self.store.db)?.clipboard {
            return Ok(());
        }
        let allowed=self.store.db.query_row("SELECT EXISTS(SELECT 1 FROM list_cards c LEFT JOIN item_meta m USING(section,id) WHERE c.section='clip' AND c.id=? AND c.kind!='sensitive'
            AND NOT EXISTS(SELECT 1 FROM json_each(m.sources) WHERE value LIKE '来自 %') AND NOT EXISTS(SELECT 1 FROM json_each(m.tags) WHERE value LIKE 'device-origin:%'))",[item],|r|r.get::<_,bool>(0))?;
        if !allowed {
            return Ok(());
        }
        let ids: Vec<_> = self
            .details
            .iter()
            .filter(|(_, d)| d.auto)
            .map(|(k, _)| k.clone())
            .collect();
        let mut failure = None;
        for id in ids {
            if self.online.contains_key(&id) {
                if let Err(e) = self.computer_item(&id, Section::Clipboard, item, false) {
                    failure = Some(e);
                }
            } else if let Some(link) = self
                .links
                .values_mut()
                .find(|l| l.connected() && l.phone.as_ref().is_some_and(|p| p.id == id))
                && link.pending.len() < 64
            {
                link.pending.push_back(Outbound::Item {
                    section: Section::Clipboard,
                    id: item.into(),
                    delivery: ItemDelivery::Automatic,
                });
                advance(&self.store, link)?;
            }
        }
        failure.map_or(Ok(()), Err)
    }
}
