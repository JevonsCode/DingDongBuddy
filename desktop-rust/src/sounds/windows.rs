use std::{os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::Media::Audio::{
    PlaySoundW, SND_ALIAS, SND_FILENAME, SND_MEMORY, SND_NODEFAULT, SND_SYNC,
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

pub(super) fn custom(path: &Path) {
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        PlaySoundW(
            name.as_ptr(),
            std::ptr::null_mut(),
            SND_SYNC | SND_FILENAME | SND_NODEFAULT,
        );
    }
}

pub(super) fn system() {
    unsafe {
        PlaySoundW(
            windows_sys::w!("SystemNotification"),
            std::ptr::null_mut(),
            SND_ALIAS | SND_SYNC | SND_NODEFAULT,
        );
    }
}
