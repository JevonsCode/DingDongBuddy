use crate::shortcuts::model::{Chord, Config, parse_global};
use crate::store::Store;
use anyhow::Result;
use serde_json::{Value, json};

pub(crate) const KEY: &str = "dingdong.screenshot.configuration";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub enabled: bool,
    pub shortcut: Chord,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            shortcut: Chord::record("A", true, false, true, false).unwrap(),
        }
    }
}

impl Settings {
    pub(super) fn read(store: &Store) -> Self {
        store
            .setting(KEY)
            .and_then(|raw| Self::parse(&raw))
            .unwrap_or_default()
    }
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(raw).ok()?;
        let value = match value {
            Value::String(s) => serde_json::from_str(&s).ok()?,
            other => other,
        };
        let shortcut = parse_global(&serde_json::to_string(value.get("shortcut")?).ok()?).ok()?;
        shortcut.vk()?;
        Some(Self {
            enabled: value.get("enabled").and_then(Value::as_bool) == Some(true),
            shortcut,
        })
    }
    pub(super) fn encode(&self) -> Result<String> {
        let shortcut: Value = serde_json::from_str(&self.shortcut.global_json()?)?;
        Ok(serde_json::to_string(
            &json!({"enabled":self.enabled,"shortcut":shortcut}),
        )?)
    }
    pub(super) fn conflicts_with(&self, config: &Config) -> bool {
        self.enabled
            && (self.shortcut.matches(&config.global)
                || config
                    .workspaces
                    .iter()
                    .any(|chord| self.shortcut.matches(chord))
                || self
                    .shortcut
                    .matches(&Chord::record("S", false, true, false, true).expect("Win+Shift+S")))
    }
}
pub(crate) fn conflicts(store: &Store, candidate: &Chord) -> bool {
    let settings = Settings::read(store);
    settings.enabled && settings.shortcut.matches(candidate)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_configuration_roundtrips_with_default_disabled() {
        let defaults = Settings::default();
        assert!(!defaults.enabled);
        assert_eq!(
            defaults.shortcut.label(),
            if cfg!(target_os = "macos") {
                "⌘⌥A"
            } else {
                "Ctrl+Alt+A"
            }
        );
        let stored = r#"{"enabled":true,"shortcut":{"primary":true,"alt":true,"shift":false,"secondary":false,"key":"A"},"backend":"retired"}"#;
        let config = Settings::parse(stored).unwrap();
        assert!(config.enabled);
        assert!(config.shortcut.matches(&defaults.shortcut));
        assert_eq!(
            Settings::parse(&serde_json::to_string(stored).unwrap()),
            Some(config.clone())
        );
        let raw = config.encode().unwrap();
        assert!(!raw.contains("backend"));
        assert_eq!(Settings::parse(&raw), Some(config));
        assert!(
            Settings::parse(r#"{"enabled":true,"shortcut":{"key":"图","alt":true}}"#).is_none()
        );
    }
    #[test]
    fn built_in_and_active_key_conflicts_are_physical() {
        let mut setting = Settings {
            enabled: true,
            ..Settings::default()
        };
        let mut config = Config::default();
        assert!(!setting.conflicts_with(&config));
        config.global = setting.shortcut.clone();
        assert!(setting.conflicts_with(&config));
        config = Config::default();
        setting.shortcut = config.workspaces[0].clone();
        assert!(setting.conflicts_with(&config));
        setting.shortcut = Chord::record("S", false, true, false, true).unwrap();
        assert!(setting.conflicts_with(&config));
        setting.enabled = false;
        assert!(!setting.conflicts_with(&config));
    }
}
