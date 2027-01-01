use crate::store::Store;
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{Value, json};

pub(crate) const KEY: &str = "dingdong.mode.clipboardOnly";

use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

const MODULES: &str = "dingdong.mode.modules";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Modules {
    pub notifications: bool,
    pub library: bool,
    pub clipboard: bool,
}

impl Default for Modules {
    fn default() -> Self {
        Self::legacy(false)
    }
}

impl Modules {
    pub(crate) const fn legacy(only: bool) -> Self {
        Self {
            notifications: !only,
            library: !only,
            clipboard: true,
        }
    }
    fn from_bits(value: u8) -> Self {
        Self {
            notifications: value & 1 != 0,
            library: value & 2 != 0,
            clipboard: value & 4 != 0,
        }
    }
    fn bits(self) -> u8 {
        u8::from(self.notifications) | u8::from(self.library) << 1 | u8::from(self.clipboard) << 2
    }
    pub(crate) fn plugins(self) -> bool {
        self.clipboard && self.library
    }
    pub(crate) fn monitoring(self, store: &Store) -> bool {
        self.clipboard && store.setting("monitoring").as_deref() == Some("true")
    }
    pub(crate) fn count(self) -> usize {
        self.bits().count_ones() as usize
    }
    pub(crate) fn allows(self, tab: usize) -> bool {
        match tab {
            0 => self.notifications,
            1 => self.library,
            2 => self.clipboard,
            _ => false,
        }
    }
    pub(crate) fn position(self, tab: usize) -> f32 {
        (0..tab.min(3)).filter(|i| self.allows(*i)).count() as f32
    }
    pub(crate) fn active(self, preferred: usize) -> Option<usize> {
        if self.allows(preferred) {
            Some(preferred)
        } else {
            (0..3).find(|i| self.allows(*i))
        }
    }
    pub(crate) fn read(db: &Connection) -> Result<Self> {
        // A single snapshot, with no eager writes on first run. An upgrade
        // can therefore still bring over an explicit legacy preference.
        let raw: String = db.query_row(
            "SELECT coalesce((SELECT value FROM settings WHERE key=?1),
                CASE WHEN EXISTS(SELECT 1 FROM settings WHERE key=?2 AND value='true') THEN '4' ELSE '7' END)",
            [MODULES, KEY], |row| row.get(0))?;
        let bits = raw.parse::<u8>()?;
        anyhow::ensure!(bits <= 7, "Invalid module selection");
        Ok(Self::from_bits(bits))
    }
    pub(crate) fn explicit(db: &Connection) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?)",
            [MODULES],
            |row| row.get(0),
        )?)
    }
    pub(crate) fn load(store: &Store) -> Self {
        Self::read(&store.db).unwrap_or_else(|_| Self::from_bits(0))
    }
    pub(crate) fn save(self, store: &Store) -> Result<()> {
        store.set_setting(MODULES, &self.bits().to_string())
    }

    pub(crate) fn response(self, method: &str, path: &str) -> Option<(u16, Value)> {
        let permitted = match (method, path) {
            ("GET", "/health") | ("POST", "/ui/show") => true,
            ("GET" | "POST", "/agent/bridge") if !self.library && !self.notifications => {
                return Some((200, empty_catalog()));
            }
            ("GET" | "POST", "/agent/bridge") => true,
            ("POST", "/ding") if !self.notifications => {
                return Some((200, json!({"status":"suppressed"})));
            }
            ("POST", "/agent/conversation/opened") if !self.notifications => {
                return Some((200, json!({"status":"unchanged","acknowledgedCount":0})));
            }
            ("POST", "/agent/conversation/progress") => true, // Store returns silent delivery.
            (_, "/ding" | "/settings/reminders" | "/settings/reminder-sounds") => {
                self.notifications
            }
            (_, path) if path.starts_with("/agent/conversation/") => self.notifications,
            (_, path) if path.starts_with("/clipboard/promote/") => self.clipboard && self.library,
            (_, path) if path.starts_with("/clipboard/") => self.clipboard,
            (
                _,
                "/agent/manifest"
                | "/.well-known/dingdong-agent.json"
                | "/agent/capabilities"
                | "/system/status",
            ) => self.notifications || self.library,
            _ => self.library,
        };
        (!permitted).then(|| (403, json!({"status":"error","message":"Module disabled."})))
    }
}

// Publish all three flags together to menu, shortcut and background workers.
#[derive(Clone)]
pub(crate) struct Mode(Arc<AtomicU8>);

impl Default for Mode {
    fn default() -> Self {
        Self::new(Modules::default())
    }
}
impl Mode {
    pub(crate) fn new(modules: Modules) -> Self {
        Self(Arc::new(AtomicU8::new(modules.bits())))
    }
    pub(crate) fn modules(&self) -> Modules {
        Modules::from_bits(self.0.load(Ordering::Acquire))
    }
    pub(crate) fn get(&self) -> bool {
        !self.modules().notifications
    }
    pub(crate) fn set_modules(&self, modules: Modules) {
        self.0.store(modules.bits(), Ordering::Release);
    }
}

pub(crate) fn read(db: &Connection) -> Result<bool> {
    Ok(!Modules::read(db)?.notifications)
}

pub(crate) fn enabled(store: &Store) -> bool {
    !Modules::load(store).notifications
}

pub(crate) fn silent_delivery() -> Value {
    json!({"completion":false,"attention":false,"clipboardOnly":true})
}

pub(crate) fn empty_catalog() -> Value {
    json!({"status":"ok","hash":"clipboard-only",
            "active":{"prompts":[],"skills":[],"mcps":[]}})
}

#[cfg(test)]
mod tests;
