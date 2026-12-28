use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const RULES: &str = "dingdong.agentActivity.notificationRules";
pub(crate) const EXTRA_KEYS: &[&str] = &[
    "dingdong.selectedSound",
    "dingdong.customSoundPath",
    "dingdong.macos.trayNotificationColor",
    "dingdong.agentActivity.notifyCompletions",
    "dingdong.agentActivity.notifyAttention",
];

fn valid_utf16_len(s: &str, max_units: usize) -> bool {
    s.encode_utf16().count() <= max_units
}

fn is_valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

use crate::sound_bank::valid as valid_sound;

fn valid_style(s: &str) -> bool {
    matches!(s, "softPulse" | "staticMarker")
}

fn valid_color(s: &str) -> bool {
    matches!(s, "orange" | "pink" | "blue" | "green" | "purple" | "amber")
}

pub(super) fn profile(item: &Value) -> Option<Value> {
    let obj = item.as_object()?;

    let get_str = |key: &str, max_units: usize, default: &str| -> Option<String> {
        match obj.get(key) {
            None => Some(default.to_string()),
            Some(v) => {
                if v.is_null() {
                    return Some(default.to_string());
                }
                let s = v.as_str()?;
                if !valid_utf16_len(s, max_units) {
                    return None;
                }
                Some(s.trim().to_owned())
            }
        }
    };

    let get_bool = |key: &str, default: bool| -> Option<bool> {
        match obj.get(key) {
            None => Some(default),
            Some(v) => {
                if v.is_null() {
                    return Some(default);
                }
                v.as_bool()
            }
        }
    };

    let id = get_str("id", 64, "")?;
    if !is_valid_id(&id) {
        return None;
    }

    let name = get_str("name", 64, "")?;
    if name.is_empty() {
        return None;
    }

    let description = get_str("description", 160, "")?;
    let kind = get_str("kind", 16, "attention")?;
    let style = get_str("style", 32, "softPulse")?;
    let color = get_str("color", 16, "amber")?;
    let sound = get_str("sound", 32, "default")?;
    let custom_sound_path = get_str("customSoundPath", 4096, "")?;
    let enabled = get_bool("enabled", true)?;
    let to_phone = get_bool("toPhone", true)?;
    let temporary = get_bool("temporary", false)?;

    if kind != "completion" && kind != "attention" {
        return None;
    }
    if !valid_sound(&sound) {
        return None;
    }
    if !valid_style(&style) {
        return None;
    }
    if !valid_color(&color) {
        return None;
    }

    let mut doc = json!({
        "id": id,
        "name": name,
        "description": description,
        "kind": kind,
        "style": style,
        "color": color,
        "sound": sound,
        "enabled": enabled,
        "toPhone": to_phone,
        "temporary": temporary
    });
    if sound == "custom" && !custom_sound_path.is_empty() {
        doc["customSoundPath"] = json!(custom_sound_path);
    }
    Some(doc)
}

pub(super) fn builtins(rules: &Value, prefs: &BTreeMap<String, Value>) -> [Value; 2] {
    ["completion", "attention"].map(|id| {
        let mut doc = serde_json::json!({ "id": id, "kind": id });
        doc["name"] = serde_json::json!(if id == "completion" {
            "完成提醒"
        } else {
            "需要处理"
        });
        let enabled = prefs
            .get(if id == "completion" {
                "dingdong.agentActivity.notifyCompletions"
            } else {
                "dingdong.agentActivity.notifyAttention"
            })
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        doc["enabled"] = serde_json::json!(enabled);
        let to_phone = rules
            .get(if id == "completion" {
                "completionToPhone"
            } else {
                "attentionToPhone"
            })
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        doc["toPhone"] = serde_json::json!(to_phone);
        let style = rules
            .get(if id == "completion" {
                "completionTrayStyle"
            } else {
                "attentionTrayStyle"
            })
            .and_then(|v| v.as_str())
            .filter(|s| valid_style(s))
            .unwrap_or(if id == "completion" {
                "staticMarker"
            } else {
                "softPulse"
            });
        doc["style"] = serde_json::json!(style);
        let color = rules
            .get(if id == "completion" {
                "completionTrayColor"
            } else {
                "attentionTrayColor"
            })
            .filter(|v| !v.is_null())
            .or_else(|| {
                if id == "completion" {
                    prefs.get("dingdong.macos.trayNotificationColor")
                } else {
                    None
                }
            })
            .and_then(|v| v.as_str())
            .filter(|s| valid_color(s))
            .unwrap_or(if id == "completion" {
                "orange"
            } else {
                "amber"
            });
        doc["color"] = serde_json::json!(color);
        let sound = if id == "completion" {
            prefs
                .get("dingdong.selectedSound")
                .and_then(|v| v.as_str())
                .filter(|s| valid_sound(s))
                .unwrap_or("default")
        } else {
            rules
                .get("attentionSound")
                .and_then(|v| v.as_str())
                .filter(|s| *s == "sameAsCompletion" || valid_sound(s))
                .unwrap_or("sameAsCompletion")
        };
        doc["sound"] = serde_json::json!(sound);
        if sound == "custom" {
            let path = if id == "completion" {
                prefs
                    .get("dingdong.customSoundPath")
                    .and_then(|v| v.as_str())
            } else {
                rules
                    .get("attentionCustomSoundPath")
                    .and_then(|v| v.as_str())
            };
            if let Some(p) = path {
                let p = p.trim();
                if !p.is_empty() && p.encode_utf16().count() <= 4096 {
                    doc["customSoundPath"] = serde_json::json!(p);
                }
            }
        }
        doc
    })
}

pub(super) fn builtin_sound_valid(
    id: &str,
    rules: &Value,
    prefs: &BTreeMap<String, Value>,
) -> bool {
    let raw = if id == "attention" {
        rules.get("attentionSound")
    } else {
        prefs.get("dingdong.selectedSound")
    };
    raw.filter(|value| !value.is_null()).is_none_or(|value| {
        value.as_str().is_some_and(|sound| {
            valid_sound(sound) || (id == "attention" && sound == "sameAsCompletion")
        })
    })
}
