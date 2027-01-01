use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

pub const GLOBAL_KEY: &str = "dingdong.shortcut.openClipboard";
pub const WORKSPACE_KEY: &str = "dingdong.shortcut.workspaces";

const MOD_ALT: u32 = 1;
const MOD_CTRL: u32 = 2;
const MOD_SHIFT: u32 = 4;
const MOD_WIN: u32 = 8;

// The stored format follows the Flutter client. GPUI reports physical
// modifiers, while "primary" is Command on Mac and Control elsewhere.
const MAC: bool = cfg!(target_os = "macos");
const PRIMARY: u32 = if MAC { MOD_WIN } else { MOD_CTRL };
const SECONDARY: u32 = if MAC { MOD_CTRL } else { MOD_WIN };
const AUTOMATIC: u32 = if MAC { MOD_CTRL } else { MOD_ALT };

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Chord {
    pub key: String,
    pub primary: bool,
    pub shift: bool,
    pub alt: bool,
    pub secondary: bool,
    pub automatic_modifier: bool,
}

impl Chord {
    pub fn global_default() -> Self {
        Self {
            key: "V".to_string(),
            primary: true,
            shift: true,
            alt: false,
            secondary: false,
            automatic_modifier: false,
        }
    }

    pub fn workspace_default(index: usize) -> Self {
        let key = match index {
            0 => "Q",
            1 => "W",
            2 => "E",
            _ => return Self::default(),
        };
        Self {
            key: key.to_string(),
            primary: false,
            shift: false,
            alt: false,
            secondary: false,
            automatic_modifier: true,
        }
    }

    pub(crate) fn from_physical(
        key: &str,
        control: bool,
        platform: bool,
        alt: bool,
        shift: bool,
    ) -> Result<Self> {
        if MAC {
            Self::record(key, platform, control, alt, shift)
        } else {
            Self::record(key, control, platform, alt, shift)
        }
    }

    pub fn record(
        key: &str,
        primary: bool,
        secondary: bool,
        alt: bool,
        shift: bool,
    ) -> Result<Self> {
        if !primary && !secondary && !alt && !shift {
            return Err(anyhow!("快捷键必须至少包含一个修饰键"));
        }

        let normalized = normalize_key(key)?;
        Ok(Self {
            key: normalized,
            primary,
            shift,
            alt,
            secondary,
            automatic_modifier: false,
        })
    }

    pub fn modifiers(&self) -> u32 {
        if self.automatic_modifier {
            return AUTOMATIC;
        }

        let mut flags = 0u32;
        if self.alt {
            flags |= MOD_ALT;
        }
        if self.primary {
            flags |= PRIMARY;
        }
        if self.shift {
            flags |= MOD_SHIFT;
        }
        if self.secondary {
            flags |= SECONDARY;
        }
        flags
    }

    pub(crate) fn vk(&self) -> Option<u32> {
        let key = self.key.as_str();
        if key.len() == 1 {
            let c = key.as_bytes()[0];
            if c.is_ascii_uppercase() || c.is_ascii_digit() {
                return Some(c as u32);
            }
        }
        match key {
            "F1" => Some(112),
            "F2" => Some(113),
            "F3" => Some(114),
            "F4" => Some(115),
            "F5" => Some(116),
            "F6" => Some(117),
            "F7" => Some(118),
            "F8" => Some(119),
            "F9" => Some(120),
            "F10" => Some(121),
            "F11" => Some(122),
            "F12" => Some(123),
            "UP" => Some(38),
            "DOWN" => Some(40),
            "LEFT" => Some(37),
            "RIGHT" => Some(39),
            "SPACE" => Some(32),
            "RETURN" => Some(13),
            _ => None,
        }
    }
    pub fn label(&self) -> String {
        let mods = self.modifiers();
        if MAC {
            let mut label = String::new();
            for (flag, symbol) in [
                (MOD_WIN, '⌘'),
                (MOD_CTRL, '⌃'),
                (MOD_ALT, '⌥'),
                (MOD_SHIFT, '⇧'),
            ] {
                if mods & flag != 0 {
                    label.push(symbol);
                }
            }
            label.push_str(display_key(&self.key));
            return label;
        }
        let mut parts = Vec::new();

        if mods & MOD_CTRL != 0 {
            parts.push("Ctrl");
        }
        if mods & MOD_WIN != 0 {
            parts.push("Win");
        }
        if mods & MOD_ALT != 0 {
            parts.push("Alt");
        }
        if mods & MOD_SHIFT != 0 {
            parts.push("Shift");
        }

        let key_label = display_key(&self.key);
        parts.push(key_label);

        parts.join("+")
    }
    pub fn matches(&self, other: &Self) -> bool {
        self.key == other.key && self.modifiers() == other.modifiers()
    }
    pub fn reserved_workspace(&self) -> bool {
        let mods = self.modifiers();

        if mods == PRIMARY
            && (matches!(self.key.as_str(), "F" | "R")
                || (MAC && matches!(self.key.as_str(), "Q" | "W")))
        {
            return true;
        }
        if !MAC && mods == MOD_ALT && self.key == "F4" {
            return true;
        }

        if mods & PRIMARY != 0
            && self.key.len() == 1
            && matches!(self.key.as_bytes()[0], b'1'..=b'9')
        {
            return true;
        }

        if self.key == "UP" || self.key == "DOWN" || self.key == "SPACE" || self.key == "RETURN" {
            return true;
        }

        false
    }
    // Only an explicit opt-out may disable the global binding. In particular,
    // a corrupt or empty saved chord must still fail validation.
    pub(crate) fn disabled(&self) -> bool {
        MAC && self == &Self::default()
    }
    pub(crate) fn global_json(&self) -> Result<String> {
        if self.disabled() {
            return Ok(r#"{"disabled":true}"#.into());
        }
        let json = serde_json::json!({
            "key": self.key,
            "primary": self.primary,
            "secondary": self.secondary,
            "alt": self.alt,
            "shift": self.shift
        });
        Ok(serde_json::to_string(&json)?)
    }
}
pub(crate) fn normalize_key(input: &str) -> Result<String> {
    let mut normalized = if input == " " {
        "SPACE".to_owned()
    } else {
        input.trim().to_ascii_uppercase()
    };
    if normalized == "ENTER" || normalized == "NUMPADENTER" {
        normalized = "RETURN".to_string();
    }
    let temp = Chord {
        key: normalized.clone(),
        ..Default::default()
    };
    if temp.vk().is_none() {
        return Err(anyhow!("键名无效"));
    }
    Ok(normalized)
}
fn display_key(key: &str) -> &str {
    match key {
        "SPACE" => "Space",
        "RETURN" => "Return",
        "LEFT" => "←",
        "RIGHT" => "→",
        "UP" => "↑",
        "DOWN" => "↓",
        other => other,
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub global: Chord,
    pub workspaces: [Chord; 3],
}

impl Default for Config {
    fn default() -> Self {
        Self {
            global: Chord::global_default(),
            workspaces: [
                Chord::workspace_default(0),
                Chord::workspace_default(1),
                Chord::workspace_default(2),
            ],
        }
    }
}

impl Config {
    pub(crate) fn validate_change(&self, index: Option<usize>, candidate: &Chord) -> Result<()> {
        if index.is_none() && candidate.disabled() {
            return Ok(());
        }
        if candidate.modifiers() == 0 {
            return Err(anyhow!("至少需要一个修饰键"));
        }
        if candidate.vk().is_none() {
            return Err(anyhow!("键名无效"));
        }

        if index.is_none() {
            if candidate.automatic_modifier {
                return Err(anyhow!("全局快捷键不允许自动修饰键"));
            }
            for ws in &self.workspaces {
                if ws.matches(candidate) {
                    return Err(anyhow!("与工作区快捷键冲突"));
                }
            }
        } else {
            if candidate.reserved_workspace() {
                return Err(anyhow!("工作区快捷键不能占用保留键"));
            }
            if self.global.matches(candidate) {
                return Err(anyhow!("与全局快捷键冲突"));
            }
            for (i, workspace) in self.workspaces.iter().enumerate() {
                if Some(i) == index {
                    continue;
                }
                if workspace.matches(candidate) {
                    return Err(anyhow!("与工作区其他槽位冲突"));
                }
            }
        }

        if index.is_some_and(|i| i >= self.workspaces.len()) {
            return Err(anyhow!("索引越界"));
        }

        Ok(())
    }
    pub fn workspace_json(&self) -> Result<String> {
        let obj = serde_json::json!({
            "today": &self.workspaces[0],
            "library": &self.workspaces[1],
            "clipboard": &self.workspaces[2],
        });
        serde_json::to_string(&obj).map_err(|e| anyhow!("序列化工作区快捷键失败: {}", e))
    }
}
pub(crate) fn parse_global(input: &str) -> Result<Chord> {
    if MAC
        && serde_json::from_str::<serde_json::Value>(input)?
            == serde_json::json!({"disabled": true})
    {
        return Ok(Chord::default());
    }
    let mut chord = serde_json::from_str::<Chord>(input)?;
    chord.key = normalize_key(&chord.key)?;
    chord.automatic_modifier = false;
    if chord.modifiers() == 0 {
        return Err(anyhow!("至少需要一个修饰键"));
    }
    Ok(chord)
}
pub(crate) fn parse_workspaces(input: &str) -> Result<[Chord; 3]> {
    decode_workspaces(input, false)
}

pub(crate) fn saved_workspaces(input: &str) -> Result<[Chord; 3]> {
    // Beta allowed custom Command chords on macOS. Keep an existing user's
    // explicit choices on upgrade without offering these keys for new bindings.
    decode_workspaces(input, MAC)
}

fn decode_workspaces(input: &str, allow_beta: bool) -> Result<[Chord; 3]> {
    let value = serde_json::from_str::<serde_json::Value>(input)?;
    let obj = value.as_object().ok_or_else(|| anyhow!("必须是对象"))?;
    let mut result = [Chord::default(), Chord::default(), Chord::default()];
    let names = ["today", "library", "clipboard"];
    for (i, name) in names.iter().enumerate() {
        if let Some(entry) = obj.get(*name) {
            let mut chord = serde_json::from_value::<Chord>(entry.clone())?;
            chord.key = normalize_key(&chord.key)?;
            if chord.modifiers() == 0 {
                return Err(anyhow!("至少需要一个修饰键"));
            }
            if chord.reserved_workspace()
                && !(allow_beta
                    && chord.primary
                    && !chord.secondary
                    && matches!(
                        chord.key.as_str(),
                        "Q" | "W" | "F" | "R" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
                    ))
            {
                return Err(anyhow!("工作区快捷键不能占用保留键"));
            }
            result[i] = chord;
        } else {
            result[i] = Chord::workspace_default(i);
        }
        if result[..i].iter().any(|other| result[i].matches(other)) {
            return Err(anyhow!("两个工作区使用了相同的快捷键"));
        }
    }
    Ok(result)
}
