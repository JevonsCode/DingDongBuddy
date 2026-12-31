use crate::sound_bank::tone;
use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;

#[cfg(target_os = "macos")]
mod macos;
mod queue;
mod recording;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use macos as output;
#[cfg(windows)]
use windows as output;

enum Playback {
    Tone {
        sound: String,
        id: i64,
        custom: Option<PathBuf>,
    },
    Wav(Vec<u8>),
}

fn request(sound: &str, id: i64, custom: Option<PathBuf>) -> Option<Playback> {
    if sound == "muted" || (sound == "custom" && custom.is_none()) {
        return None;
    }
    Some(Playback::Tone {
        sound: sound.to_owned(),
        id,
        custom,
    })
}

pub fn play(sound: &str, id: i64, custom: Option<PathBuf>) {
    if let Some(item) = request(sound, id, custom) {
        queue::alert(item);
    }
}

pub fn preview(sound: &str, custom: Option<PathBuf>) {
    queue::preview(request(sound, 0, custom));
}

pub(crate) fn preview_wav(bytes: Vec<u8>) {
    queue::preview(Some(Playback::Wav(bytes)));
}

// 1.12 picked among these seven IDs. Both wood entries are intentional.
// New opt-in tones must not change a saved random sound preference.
const RANDOM_SOUNDS: [&str; 7] = [
    "default",
    "dingSoft",
    "dingBright",
    "dingCrisp",
    "dingWood",
    "dingDeep",
    "queueCall",
];

fn play_one(request: Playback) {
    let (sound, id, custom) = match request {
        Playback::Wav(bytes) => return output::wav(&bytes),
        Playback::Tone { sound, id, custom } => (sound, id, custom),
    };
    // The clock can advance in coarse multiples on Windows. Avoid using
    // its low bits for choosing a number or repeated previews of the same ID.
    let draw = || RandomState::new().hash_one(id) as usize;
    let resolved = if sound == "random" {
        RANDOM_SOUNDS[draw() % RANDOM_SOUNDS.len()]
    } else {
        sound.as_str()
    };
    match resolved {
        "queueCall" => output::wav(&queue_call(150 + draw() % 850)),
        "custom" => {
            if let Some(bytes) = custom.as_deref().and_then(recording::read) {
                output::wav(&bytes);
            }
        }
        "system" => output::system(),
        id => {
            if let Some(bytes) = tone(id) {
                output::wav(bytes);
            }
        }
    }
}

fn queue_call(number: usize) -> Vec<u8> {
    macro_rules! clip {
        ($name:literal) => {
            include_bytes!(concat!("../assets/Sounds/queue-call/", $name, ".wav")).as_slice()
        };
    }
    let digits = [
        clip!("0"),
        clip!("1"),
        clip!("2"),
        clip!("3"),
        clip!("4"),
        clip!("5"),
        clip!("6"),
        clip!("7"),
        clip!("8"),
        clip!("9"),
    ];
    let mut phrase = vec![
        clip!("ding"),
        clip!("qing"),
        digits[number / 100],
        clip!("bai"),
    ];
    let tens = number % 100 / 10;
    let units = number % 10;
    if tens != 0 {
        phrase.push(digits[tens]);
        phrase.push(clip!("shi"));
    } else if units != 0 {
        phrase.push(digits[0]);
    }
    if units != 0 {
        phrase.push(digits[units]);
    }
    phrase.push(clip!("hao"));

    // The original mono 16-bit recordings have canonical 44-byte headers.
    // Both 1.12 players appended 20 ms of silence after *every* fragment.
    const HEADER: usize = 44;
    const GAP: usize = 22_050 * 2 / 50;
    let mut output = Vec::with_capacity(
        HEADER
            + phrase
                .iter()
                .map(|part| part.len() - HEADER + GAP)
                .sum::<usize>(),
    );
    output.extend_from_slice(&clip!("ding")[..HEADER]);
    for part in phrase {
        debug_assert_eq!(&part[8..40], &output[8..40]);
        output.extend_from_slice(&part[HEADER..]);
        output.resize(output.len() + GAP, 0);
    }
    let size = output.len() as u32;
    output[4..8].copy_from_slice(&(size - 8).to_le_bytes());
    output[40..44].copy_from_slice(&(size - HEADER as u32).to_le_bytes());
    output
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    #[test]
    fn legacy_random_choices_and_tone_ids_retain_the_original_recordings() {
        assert_eq!(
            super::RANDOM_SOUNDS,
            [
                "default",
                "dingSoft",
                "dingBright",
                "dingCrisp",
                "dingWood",
                "dingDeep",
                "queueCall"
            ]
        );
        let mut digest = Sha256::new();
        for id in ["default", "dingSoft", "dingBright", "dingCrisp", "dingDeep"] {
            digest.update(super::tone(id).unwrap());
        }
        // 1.12.0 Assets/Sounds, in wood, soft, bright, crisp, deep order.
        assert_eq!(
            format!("{:x}", digest.finalize()),
            "65057414b23ec7de0d084cc561e1f48623011cb07e8230f5c334094e58ff6bca"
        );
    }

    #[test]
    fn muted_and_unresolved_custom_requests_do_not_enqueue_sound() {
        for id in [0, 42] {
            assert!(super::request("muted", id, Some("ignored.wav".into())).is_none());
            assert!(super::request("custom", id, None).is_none());
            assert!(super::request("default", id, None).is_some());
            assert!(super::request("system", id, None).is_some());
        }
    }

    #[test]
    fn inherited_custom_sound_and_named_queue_survive_reopen() -> anyhow::Result<()> {
        use crate::store::Store;
        use serde_json::json;

        let dir = tempfile::tempdir()?;
        let profile = dir.path().join("profile");
        let audio = dir.path().join("original.wav");
        let original = super::tone("dingSoft").unwrap();
        std::fs::write(&audio, original)?;
        {
            let store = Store::open(&profile, false)?;
            let imported = store.import_sound(&audio, "QA")?;
            store.change_reminder(&json!({
                "id":"completion","sound":"custom","customSoundPath":imported["sound"]["path"]
            }))?;
            store.change_reminder(&json!({"id":"attention","sound":"sameAsCompletion"}))?;
            store.change_reminder(&json!({
                "id":"queue","name":"QA","kind":"attention","sound":"queueCall"
            }))?;
        }
        std::fs::remove_file(&audio)?;
        let store = Store::open(&profile, false)?;
        let alert = store.notify(&json!({"reminderId":"attention"}))?.unwrap();
        assert_eq!(alert.sound, "custom");
        let path = alert.custom_sound.unwrap();
        assert_eq!(super::recording::read(&path).as_deref(), Some(original));
        let extra = store.notify(&json!({"reminderId":"queue"}))?.unwrap();
        assert_eq!(extra.sound, "queueCall");
        assert!(extra.custom_sound.is_none());
        store.change_reminder(&json!({"id":"completion","sound":"muted"}))?;
        let silent = store
            .notify(&json!({"reminderId":"attention","sound":"dingBright"}))?
            .unwrap();
        assert_eq!(silent.sound, "muted");
        assert!(silent.custom_sound.is_none());
        Ok(())
    }

    #[test]
    fn queue_announcement_is_one_contiguous_pcm_recording() -> anyhow::Result<()> {
        let mut digest = Sha256::new();
        for number in [150, 200, 305, 410, 567, 682, 793, 841, 999] {
            let data = super::queue_call(number);
            crate::store::reminder_audio::validate_wav(&data, false)?;
            assert_eq!(data.windows(4).filter(|s| *s == b"RIFF").count(), 1);
            assert_eq!(data[24..28], 22_050_u32.to_le_bytes());
            assert_eq!(data[40..44], ((data.len() - 44) as u32).to_le_bytes());
            digest.update(&data);
        }
        // Reference WAVs assembled from 1.12.0 by both native players' recipe.
        // The sequence covers all 15 clips, skipped tens, and the trailing gap.
        assert_eq!(
            format!("{:x}", digest.finalize()),
            "2d7aaba52613e752c46f85fad88db01d5a2854468578c149f7a34889f938aa33"
        );
        Ok(())
    }
}
