//! Per-phone preferences for the authenticated Agent activity channel.
use crate::{host::Phone, wire::Pairing};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub sharing: bool,
    pub notifications: bool,
    pub vibrate: bool,
    pub completion: bool,
    pub attention: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            sharing: false,
            notifications: true,
            vibrate: true,
            completion: true,
            attention: true,
        }
    }
}

pub fn schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS phone_agent_settings(
            phone TEXT PRIMARY KEY REFERENCES phone_devices(id) ON DELETE CASCADE,
            sharing INTEGER NOT NULL, notifications INTEGER NOT NULL, vibrate INTEGER NOT NULL,
            completion INTEGER NOT NULL, attention INTEGER NOT NULL);",
    )?;
    Ok(())
}

impl Preferences {
    pub fn read(db: &Connection, phone: &str) -> Result<Self> {
        Ok(db.query_row("SELECT sharing,notifications,vibrate,completion,attention FROM phone_agent_settings WHERE phone=?", [phone],
            |row| Ok(Self { sharing:row.get(0)?, notifications:row.get(1)?, vibrate:row.get(2)?, completion:row.get(3)?, attention:row.get(4)? })
        ).optional()?.unwrap_or_default())
    }
    pub fn save(&self, db: &Connection, phone: &str) -> Result<()> {
        db.execute("INSERT INTO phone_agent_settings(phone,sharing,notifications,vibrate,completion,attention)
            VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(phone) DO UPDATE SET sharing=excluded.sharing,notifications=excluded.notifications,
            vibrate=excluded.vibrate,completion=excluded.completion,attention=excluded.attention",
            params![phone,self.sharing,self.notifications,self.vibrate,self.completion,self.attention])?;
        Ok(())
    }

    /// The phone controls its alerts. Only the desktop device page grants access to conversation history.
    pub fn update_remote(&mut self, message: &Value) -> Result<()> {
        if let Some(kinds) = message
            .get("agentNotificationKinds")
            .filter(|v| !v.is_null())
        {
            let array = kinds
                .as_array()
                .filter(|v| v.len() <= 2)
                .ok_or_else(|| anyhow::anyhow!("手机提醒类型无效"))?;
            ensure!(
                array
                    .iter()
                    .all(|v| matches!(v.as_str(), Some("completion" | "attention"))),
                "手机提醒类型无效"
            );
            self.completion = array.iter().any(|v| v == "completion");
            self.attention = array.iter().any(|v| v == "attention");
        }
        if let Some(on) = message["agentNotificationsEnabled"].as_bool() {
            self.notifications = on;
        }
        if let Some(on) = message["vibrationEnabled"].as_bool() {
            self.vibrate = on;
        }
        Ok(())
    }
    pub fn wants_alert(&self, kind: &str) -> bool {
        self.sharing
            && self.notifications
            && match kind {
                "completion" => self.completion,
                "attention" => self.attention,
                _ => false,
            }
    }
    fn kinds(&self) -> Vec<&'static str> {
        [
            ("completion", self.completion),
            ("attention", self.attention),
        ]
        .into_iter()
        .filter_map(|(name, on)| on.then_some(name))
        .collect()
    }
    pub fn update_message(&self) -> Value {
        json!({"type":"settings.update", "agentNotificationsEnabled":self.sharing && self.notifications,
            "agentNotificationKinds":self.kinds(),"vibrationEnabled":self.vibrate})
    }
    pub fn welcome(&self, pair: &Pairing, delivery: Value) -> Value {
        let mut message = crate::host::welcome(pair);
        message["permissions"]["receiveAgentNotifications"] =
            json!(self.sharing && self.notifications);
        if self.sharing {
            message["permissions"]["agentNotificationKinds"] = json!(self.kinds());
            message["agentDelivery"] = delivery;
        }
        message
    }
}

pub fn paired(db: &Connection, phone: &Phone, input: &Value) -> Result<Preferences> {
    let mut prefs = Preferences::read(db, &phone.id)?;
    prefs.update_remote(input)?;
    prefs.save(db, &phone.id)?;
    Ok(prefs)
}
