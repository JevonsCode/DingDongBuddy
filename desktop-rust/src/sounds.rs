use crate::sound_bank::{TONES, tone};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "macos")]
mod macos;
mod queue;
#[cfg(any(target_os = "macos", test))]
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

fn play_one(request: Playback) {
    let (sound, id, custom) = match request {
        Playback::Wav(bytes) => return output::wav(&bytes),
        Playback::Tone { sound, id, custom } => (sound, id, custom),
    };
    let tick = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|v| v.subsec_nanos())
        .unwrap_or_default()
        .wrapping_add(id as u32) as usize;
    match sound.as_str() {
        "random" => output::wav(TONES[tick % TONES.len()].2),
        "queueCall" => output::wav(&queue_call(150 + tick % 850)),
        "custom" => {
            if let Some(path) = custom {
                output::custom(&path);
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
        (clip!("ding"), 50),
        (clip!("qing"), 38),
        (digits[number / 100], 4),
        (clip!("bai"), 15),
    ];
    let tens = number % 100 / 10;
    let units = number % 10;
    if tens != 0 {
        phrase.push((digits[tens], 4));
        phrase.push((clip!("shi"), 15));
    } else if units != 0 {
        phrase.push((digits[0], 4));
    }
    if units != 0 {
        phrase.push((digits[units], 4));
    }
    phrase.push((clip!("hao"), 0));

    // Our offline renderer emits canonical mono PCM. One continuous stream avoids
    // the variable device reopen delay and clicks of one PlaySound call per word.
    const HEADER: usize = 44;
    let mut output = clip!("ding")[..HEADER].to_vec();
    for (part, gap_ms) in phrase {
        debug_assert_eq!(&part[8..40], &output[8..40]);
        output.extend_from_slice(&part[HEADER..]);
        let gap_frames = (44100 * gap_ms + 500) / 1000;
        output.resize(output.len() + 2 * gap_frames, 0);
    }
    let size = output.len() as u32;
    output[4..8].copy_from_slice(&(size - 8).to_le_bytes());
    output[40..44].copy_from_slice(&(size - HEADER as u32).to_le_bytes());
    output
}

#[cfg(test)]
mod tests {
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
    fn queue_announcement_is_one_contiguous_pcm_recording() -> anyhow::Result<()> {
        for number in [150, 200, 305, 410, 567, 682, 793, 841, 999] {
            let data = super::queue_call(number);
            crate::store::reminder_audio::validate_wav(&data, false)?;
            assert_eq!(data.windows(4).filter(|s| *s == b"RIFF").count(), 1);
            assert_eq!(data[24..28], 44100_u32.to_le_bytes());
            assert_eq!(data[40..44], ((data.len() - 44) as u32).to_le_bytes());
        }
        Ok(())
    }
}
