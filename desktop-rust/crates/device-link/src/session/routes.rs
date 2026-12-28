use super::{Event, Socket};
use crate::{
    rtc::{Direct, Notice},
    wire::{Cipher, MAX_FRAME_BYTES, data_frame},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::HashMap, net::IpAddr, sync::mpsc::TryRecvError};
use tungstenite::Message;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Preference {
    #[default]
    Automatic,
    LocalNetwork,
    ServiceRelay,
}
impl Preference {
    pub fn from_key(key: &str) -> Self {
        match key {
            "localNetwork" => Self::LocalNetwork,
            "serviceRelay" => Self::ServiceRelay,
            _ => Self::Automatic,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::LocalNetwork => "localNetwork",
            Self::ServiceRelay => "serviceRelay",
        }
    }
}
fn control(body: &Value) -> bool {
    matches!(
        body["type"].as_str(),
        Some("hello" | "welcome" | "settings.update" | "request.rejected")
    )
}
fn needs_lan(body: &Value) -> bool {
    body["lanOnly"] == true
}
fn relay_allowed(pref: Preference, body: &Value) -> bool {
    !needs_lan(body) && (pref != Preference::LocalNetwork || control(body))
}
pub(super) struct Routes<'a> {
    pub(super) preference: Preference,
    hosts: &'a [IpAddr],
    direct: Option<Direct>,
    opened: bool,
    verified: bool,
    awaiting: HashMap<u64, Value>,
}
impl<'a> Routes<'a> {
    pub fn new(preference: Preference, hosts: &'a [IpAddr]) -> Self {
        Self {
            preference,
            hosts,
            direct: None,
            opened: false,
            verified: false,
            awaiting: HashMap::new(),
        }
    }
    pub fn connected(&self) -> bool {
        self.opened
    }
    pub fn negotiating(&self) -> bool {
        self.direct.is_some()
    }
    fn reset(&mut self, post: &impl Fn(Event)) {
        self.direct = None;
        if self.opened {
            post(Event::Direct {
                open: false,
                verified: false,
            });
        }
        self.opened = false;
        self.verified = false;
        for (id, _) in self.awaiting.drain() {
            post(Event::Failed(id));
        }
    }
    fn start(&mut self, post: &impl Fn(Event)) {
        self.reset(post);
        if self.preference != Preference::ServiceRelay && !self.hosts.is_empty() {
            self.direct = Direct::start(self.hosts.to_vec()).ok();
        }
    }
    fn relay(
        s: Option<&mut Socket>,
        cipher: &Cipher,
        id: u64,
        body: &Value,
        post: &impl Fn(Event),
    ) -> Result<()> {
        let Some(s) = s else {
            post(Event::Failed(id));
            return Ok(());
        };
        let Ok(frame) = cipher.seal(body).and_then(|payload| data_frame(&payload)) else {
            post(Event::Failed(id));
            return Ok(());
        };
        if let Err(err) = s.send(Message::Text(frame.into())) {
            post(Event::Failed(id));
            return Err(err.into());
        }
        post(Event::Sent(id));
        Ok(())
    }
    pub fn send(
        &mut self,
        s: Option<&mut Socket>,
        cipher: &Cipher,
        id: u64,
        body: Value,
        post: &impl Fn(Event),
    ) -> Result<()> {
        if self.opened {
            if needs_lan(&body) && !self.verified {
                post(Event::Failed(id));
                return Ok(());
            }
            if self.awaiting.len() < 32
                && let Some(direct) = &self.direct
                && let Ok(envelope) = cipher.seal(&body)
                && direct.write(id, envelope, needs_lan(&body))
            {
                self.awaiting.insert(id, body);
                return Ok(());
            }
            if matches!(body["type"].as_str(), Some("file.chunk" | "file.end")) {
                post(Event::Failed(id));
                return Ok(());
            }
        }
        if relay_allowed(self.preference, &body) {
            Self::relay(s, cipher, id, &body, post)
        } else {
            post(Event::Failed(id));
            Ok(())
        }
    }
    pub fn notices(
        &mut self,
        mut s: Option<&mut Socket>,
        cipher: &Cipher,
        post: &impl Fn(Event),
    ) -> Result<()> {
        for _ in 0..96 {
            let Some(direct) = self.direct.as_ref() else {
                break;
            };
            match direct.notices.try_recv() {
                Ok(Notice::Signal(value)) => {
                    let raw = serde_json::to_string(
                        &json!({"type":"signal","payload":cipher.seal(&value)?}),
                    )?;
                    ensure!(raw.len() <= MAX_FRAME_BYTES, "WebRTC 信令过大");
                    if let Some(socket) = s.as_deref_mut() {
                        socket.send(Message::Text(raw.into()))?;
                    }
                }
                Ok(Notice::Route { open, verified }) => {
                    self.opened = open;
                    self.verified = verified;
                    post(Event::Direct { open, verified });
                }
                Ok(Notice::Envelope(value)) => {
                    if let Ok(body) = cipher.open(&value)
                        && (!needs_lan(&body) || self.verified)
                    {
                        post(Event::DirectReceived {
                            body,
                            verified: self.verified,
                        });
                    }
                }
                Ok(Notice::Written(id, success)) => {
                    if let Some(body) = self.awaiting.remove(&id) {
                        if success {
                            post(Event::Sent(id));
                        } else if relay_allowed(self.preference, &body)
                            && !matches!(body["type"].as_str(), Some("file.chunk" | "file.end"))
                        {
                            Self::relay(s.as_deref_mut(), cipher, id, &body, post)?;
                        } else {
                            post(Event::Failed(id));
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.reset(post);
                    break;
                }
            }
        }
        Ok(())
    }
    pub fn receive(&mut self, cipher: &Cipher, raw: &str, post: &impl Fn(Event)) -> Result<()> {
        ensure!(raw.len() <= MAX_FRAME_BYTES, "中继帧过大");
        let frame: Value = serde_json::from_str(raw)?;
        match frame["type"].as_str() {
            Some("data") => {
                let body = cipher.open(frame["payload"].as_str().context("缺少密文")?)?;
                if relay_allowed(self.preference, &body) {
                    post(Event::Received(body));
                }
            }
            Some("signal") => {
                if let Some(direct) = &self.direct {
                    let body = cipher.open(frame["payload"].as_str().context("缺少密文")?)?;
                    direct.signal(body);
                }
            }
            Some("relay") => match frame["event"].as_str() {
                Some("peer_joined") => {
                    self.start(post);
                    post(Event::Presence(true));
                }
                Some("peer_left") => {
                    self.reset(post);
                    post(Event::Presence(false));
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }
}
