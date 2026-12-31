//! All native audio objects live on the serial sound worker.
use super::queue::interrupted;
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_app_kit::NSSound;
use objc2_foundation::{NSData, NSString};
use std::{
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
        play(&sound);
    });
}

pub(super) fn system() {
    autoreleasepool(|_| {
        if let Some(sound) = NSSound::soundNamed(&NSString::from_str("Glass")) {
            play(&sound);
        } else if !interrupted() {
            objc2_app_kit::NSBeep();
        }
    });
}

fn play(sound: &NSSound) {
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
            let announcement = super::super::queue_call(305);
            let data = NSData::with_bytes(&announcement);
            let sound = NSSound::initWithData(NSSound::alloc(), &data).expect("queueCall");
            assert!(sound.duration() > 0.);
        });
    }
}
