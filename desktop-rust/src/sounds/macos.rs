//! All native audio objects live on the serial sound worker.
use super::queue::interrupted;
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_app_kit::{NSBeep, NSSound};
use objc2_foundation::NSData;
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(25);

pub(super) fn wav(bytes: &[u8]) {
    autoreleasepool(|_| {
        let data = NSData::with_bytes(bytes);
        let Some(sound) = NSSound::initWithData(NSSound::alloc(), &data) else {
            return;
        };
        if interrupted() || !sound.play() {
            return;
        }
        // NSSound starts asynchronously. Keep the sound alive and preserve FIFO
        // ordering. Imported clips are at most 15s; bound a stalled audio device.
        let start = Instant::now();
        while sound.isPlaying() {
            if interrupted() || start.elapsed() >= Duration::from_secs(16) {
                sound.stop();
                break;
            }
            thread::sleep(POLL);
        }
    });
}

pub(super) fn custom(path: &Path) {
    if let Some(bytes) = super::recording::read(path) {
        wav(&bytes);
    }
}

pub(super) fn system() {
    if interrupted() {
        return;
    }
    autoreleasepool(|_| NSBeep());
    // A dispatched system beep has no stop handle. Its cooldown can yield.
    for _ in 0..12 {
        if interrupted() {
            break;
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appkit_can_decode_embedded_clips_without_playing_them() {
        autoreleasepool(|_| {
            for &(id, _, bytes) in crate::sound_bank::TONES {
                let data = NSData::with_bytes(bytes);
                let sound = NSSound::initWithData(NSSound::alloc(), &data).expect(id);
                assert!(sound.duration() > 0., "{id}");
            }
        });
    }
}
