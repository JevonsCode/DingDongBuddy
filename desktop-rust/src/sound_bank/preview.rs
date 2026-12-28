use super::TONES;
use crate::design::{Palette, label, row};
use gpui::{Div, div, prelude::*, px, rgb};
use std::sync::LazyLock;

const BARS: usize = 15;

struct Envelope {
    bars: [u8; BARS],
    centiseconds: usize,
}

impl Envelope {
    /// Only called for our canonical embedded 44.1 kHz signed mono PCM
    /// tracks. No decoding or file access occurs while hovering a menu.
    fn measure(bytes: &[u8]) -> Self {
        let frames = bytes[44..].as_chunks::<2>().0;
        let mut energy = [0f64; BARS];
        for (index, level) in energy.iter_mut().enumerate() {
            let section = &frames[index * frames.len() / BARS..(index + 1) * frames.len() / BARS];
            let squares = section
                .iter()
                .map(|sample| f64::from(i16::from_le_bytes(*sample)).powi(2))
                .sum::<f64>();
            *level = (squares / section.len().max(1) as f64).sqrt();
        }
        let peak = energy.iter().copied().fold(1., f64::max);
        Self {
            // Compress the visual dynamic range without changing playback.
            bars: energy.map(|level| (2. + (level / peak).sqrt() * 15.).round() as u8),
            centiseconds: (frames.len() + 220) / 441,
        }
    }

    fn duration(&self, language: &str) -> String {
        let decimal = if language == "es" { ',' } else { '.' };
        format!(
            "{}{decimal}{:02} s",
            self.centiseconds / 100,
            self.centiseconds % 100
        )
    }
}

fn envelope(id: &str) -> Option<&'static Envelope> {
    static LEVELS: LazyLock<Vec<(&str, Envelope)>> = LazyLock::new(|| {
        TONES
            .iter()
            .map(|(key, _, bytes)| (*key, Envelope::measure(bytes)))
            .collect()
    });
    // Selection modes (including "default") are policies, not a named file.
    LEVELS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, value)| value)
}

pub(crate) fn built_in_preview(id: &str, p: Palette) -> Option<Div> {
    let track = envelope(id)?;
    Some(
        row()
            .w(px(92.))
            .h(px(18.))
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                row()
                    .w(px(44.))
                    .h_full()
                    .gap(px(1.))
                    .flex_shrink_0()
                    .children(track.bars.iter().map(|&height| {
                        div()
                            .w(px(2.))
                            .h(px(f32::from(height)))
                            .rounded_full()
                            .bg(rgb(if height <= 3 { p.dim } else { p.accent }))
                    })),
            )
            .child(
                label(track.duration(crate::locale::language_code()), 11.5, p.sub)
                    .w(px(42.))
                    .text_right()
                    .whitespace_nowrap(),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::{TONES, envelope};
    #[test]
    fn preview_measures_pcm_duration_instead_of_using_placeholder_art() {
        let mut drawings = std::collections::HashSet::new();
        for &(id, _, bytes) in TONES {
            let track = envelope(id).unwrap();
            let samples = (bytes.len() - 44) / 2;
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(&bytes[22..24], &1u16.to_le_bytes());
            assert_eq!(&bytes[24..28], &44100u32.to_le_bytes());
            assert_eq!(&bytes[34..36], &16u16.to_le_bytes());
            assert!(samples.abs_diff(track.centiseconds * 441) <= 220);
            assert_eq!(track.bars.iter().max(), Some(&17));
            assert!(track.bars.iter().all(|v| *v >= 2));
            assert!(track.duration("es").contains(','));
            assert!(track.duration("zh").ends_with(" s"));
            assert!(drawings.insert(track.bars), "{id}");
        }
        for other in [
            "random",
            "default",
            "custom",
            "queueCall",
            "system",
            "muted",
            "unknown",
        ] {
            assert!(envelope(other).is_none());
        }
    }
}
