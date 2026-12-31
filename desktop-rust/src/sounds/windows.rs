use windows_sys::Win32::{
    Media::Audio::{PlaySoundW, SND_ALIAS_ID, SND_MEMORY, SND_NODEFAULT, SND_SYNC, SND_SYSTEM},
    System::Diagnostics::Debug::MessageBeep,
    UI::WindowsAndMessaging::MB_OK,
};

pub(super) fn wav(bytes: &[u8]) {
    unsafe {
        PlaySoundW(
            bytes.as_ptr().cast(),
            std::ptr::null_mut(),
            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
        );
    }
}

pub(super) fn system() {
    // playsoundapi.h defines SND_ALIAS_SYSTEMDEFAULT as sndAlias('S','D').
    // Play the default beep synchronously on the dedicated sound worker.
    const DEFAULT_BEEP: usize = u16::from_le_bytes(*b"SD") as usize;
    unsafe {
        if PlaySoundW(
            std::ptr::without_provenance(DEFAULT_BEEP),
            std::ptr::null_mut(),
            SND_ALIAS_ID | SND_SYNC | SND_NODEFAULT | SND_SYSTEM,
        ) == 0
        {
            MessageBeep(MB_OK);
        }
    }
}
