use super::state::Pose;
use gpui::RenderImage;
use std::sync::Arc;
const SIDE: u32 = 60;
pub(super) fn frames(pose: Pose, dark: bool) -> Arc<RenderImage> {
    let bytes: &[u8] = match (pose, dark) {
        (Pose::Normal, false) => include_bytes!("../../../assets/popup-mascot/normal.png"),
        (Pose::Normal, true) => include_bytes!("../../../assets/popup-mascot/normal-dark.png"),
        (Pose::Reminder, false) => include_bytes!("../../../assets/popup-mascot/reminder.png"),
        (Pose::Reminder, true) => include_bytes!("../../../assets/popup-mascot/reminder-dark.png"),
        (Pose::Resting, false) => include_bytes!("../../../assets/popup-mascot/resting.png"),
        (Pose::Resting, true) => include_bytes!("../../../assets/popup-mascot/resting-dark.png"),
        (Pose::Sleeping, false) => include_bytes!("../../../assets/popup-mascot/sleeping.png"),
        (Pose::Sleeping, true) => include_bytes!("../../../assets/popup-mascot/sleeping-dark.png"),
        (Pose::Thinking, _) => include_bytes!("../../../assets/popup-mascot/thinking.png"),
    };
    let mut strip = image::load_from_memory(bytes)
        .expect("packaged mascot artwork")
        .into_rgba8();
    for px in strip.pixels_mut() {
        px.0.swap(0, 2);
    }
    let frames = (0..17)
        .map(|n| {
            image::Frame::new(image::imageops::crop_imm(&strip, 0, n * SIDE, SIDE, SIDE).to_image())
        })
        .collect::<Vec<_>>();
    Arc::new(RenderImage::new(frames))
}

#[cfg(test)]
mod tests {
    use super::{Pose, frames};
    #[test]
    fn panda_states_include_all_tap_frames_in_both_themes() {
        for pose in [
            Pose::Normal,
            Pose::Reminder,
            Pose::Resting,
            Pose::Sleeping,
            Pose::Thinking,
        ] {
            for dark in [true, false] {
                let art = frames(pose, dark);
                assert_eq!(art.frame_count(), 17);
                assert_eq!(i32::from(art.size(8).width), 60);
            }
        }
    }
}
