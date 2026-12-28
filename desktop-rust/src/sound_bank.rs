//! Shared by profile validation, the sound picker and the native players.
mod preview;
pub(crate) use preview::built_in_preview;
pub(crate) const TONES: &[(&str, &str, &[u8])] = &[
    (
        "dingDeep",
        "低沉提示音",
        include_bytes!("../assets/Sounds/ding-deep.wav"),
    ),
    (
        "dingSoft",
        "柔和提示音",
        include_bytes!("../assets/Sounds/ding-soft.wav"),
    ),
    (
        "dingBright",
        "清脆提示音",
        include_bytes!("../assets/Sounds/ding-bright.wav"),
    ),
    (
        "dingCrisp",
        "明快提示音",
        include_bytes!("../assets/Sounds/ding-crisp.wav"),
    ),
    (
        "dingWood",
        "木质提示音",
        include_bytes!("../assets/Sounds/ding-wood.wav"),
    ),
    ("joy", "雀跃", include_bytes!("../assets/Sounds/joy.wav")),
    (
        "levelUp",
        "升级",
        include_bytes!("../assets/Sounds/level-up.wav"),
    ),
    ("taDa", "登场", include_bytes!("../assets/Sounds/ta-da.wav")),
    (
        "bubble",
        "气泡",
        include_bytes!("../assets/Sounds/bubble.wav"),
    ),
    ("coin", "金币", include_bytes!("../assets/Sounds/coin.wav")),
    (
        "fanfare",
        "号角",
        include_bytes!("../assets/Sounds/fanfare.wav"),
    ),
    (
        "arcade",
        "街机",
        include_bytes!("../assets/Sounds/arcade.wav"),
    ),
    (
        "bloom",
        "花开",
        include_bytes!("../assets/Sounds/bloom.wav"),
    ),
    (
        "sunrise",
        "日出",
        include_bytes!("../assets/Sounds/sunrise.wav"),
    ),
    (
        "popcorn",
        "爆米花",
        include_bytes!("../assets/Sounds/popcorn.wav"),
    ),
    (
        "glimmer",
        "微光",
        include_bytes!("../assets/Sounds/glimmer.wav"),
    ),
    (
        "rocket",
        "升空",
        include_bytes!("../assets/Sounds/rocket.wav"),
    ),
    (
        "confetti",
        "彩纸",
        include_bytes!("../assets/Sounds/confetti.wav"),
    ),
    (
        "marimba",
        "马林巴",
        include_bytes!("../assets/Sounds/marimba.wav"),
    ),
    (
        "candy",
        "糖果",
        include_bytes!("../assets/Sounds/candy.wav"),
    ),
    (
        "sparkle",
        "星光",
        include_bytes!("../assets/Sounds/sparkle.wav"),
    ),
    (
        "success",
        "成功",
        include_bytes!("../assets/Sounds/success.wav"),
    ),
    (
        "celebrate",
        "庆祝",
        include_bytes!("../assets/Sounds/celebrate.wav"),
    ),
];

const MODES: &[(&str, &str)] = &[
    ("default", "默认"),
    ("random", "随机"),
    ("queueCall", "队列提醒"),
    ("system", "系统提示音"),
    ("muted", "静音"),
    ("custom", "本地音频"),
    ("sameAsCompletion", "与完成相同"),
];

pub(crate) fn options() -> impl Iterator<Item = (&'static str, &'static str)> {
    MODES
        .iter()
        .copied()
        .chain(TONES.iter().map(|&(id, label, _)| (id, label)))
}

pub(crate) fn valid(id: &str) -> bool {
    id != "sameAsCompletion" && options().any(|(key, _)| key == id)
}

#[cfg(any(windows, target_os = "macos", test))]
pub(crate) fn tone(id: &str) -> Option<&'static [u8]> {
    let id = if id == "default" { "dingWood" } else { id };
    TONES.iter().find(|t| t.0 == id).map(|t| t.2)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn named_tones_are_distinct_bounded_pcm_with_silent_edges() -> anyhow::Result<()> {
        let mut ids = std::collections::HashSet::new();
        assert!(options().all(|(id, _)| ids.insert(id)));
        assert_eq!(tone("default"), tone("dingWood"));
        let mut samples = std::collections::HashSet::new();
        for &(id, _, bytes) in TONES {
            assert!(
                valid(id) && tone(id).is_some() && samples.insert(bytes),
                "{id}"
            );
            crate::store::reminder_audio::validate_wav(bytes, true)?;
            assert!(bytes.len() <= 44 + 44100 * 3, "{id}");
            assert_eq!(&bytes[44..46], &[0, 0]);
            assert_eq!(&bytes[bytes.len() - 2..], &[0, 0]);
            let peak = bytes[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs())
                .max()
                .unwrap();
            assert!((2000..=16384).contains(&peak), "{id} peak {peak}");
        }
        Ok(())
    }
}
