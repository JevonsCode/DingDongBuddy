//! Resource 1 also supplies GPUI's native window class and the taskbar.
//! Ask Windows for the tray size explicitly instead of shrinking a 32px icon.
use super::*;

const APP_ICON: *const u16 = std::ptr::without_provenance(1);

pub(super) struct TrayIcon {
    small: HICON,
    shared: HICON,
}

impl TrayIcon {
    pub(super) fn load() -> Self {
        unsafe {
            let module = GetModuleHandleW(null());
            // GPUI has already loaded the default-size resource with LR_SHARED.
            // A private handle prevents that cache from defeating optical sizing.
            let small = LoadImageW(
                module,
                APP_ICON,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            );
            let mut shared = LoadIconW(module, APP_ICON);
            if shared.is_null() {
                shared = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            Self { small, shared }
        }
    }

    pub(super) fn small(&self) -> HICON {
        if self.small.is_null() {
            self.shared
        } else {
            self.small
        }
    }

    pub(super) fn balloon(&self) -> HICON {
        self.shared
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if !self.small.is_null() {
            // LoadIconW's shared handle belongs to Windows.
            unsafe { DestroyIcon(self.small) };
        }
    }
}

#[test]
fn windows_decodes_every_dingdong_icon_size() {
    let ico = include_bytes!("../../../assets/dingdong.ico");
    let sizes = [
        16, 20, 24, 28, 32, 36, 40, 48, 56, 60, 64, 72, 80, 96, 128, 256,
    ];
    assert_eq!(&ico[..6], &[0, 0, 1, 0, sizes.len() as u8, 0]);
    for (i, size) in sizes.into_iter().enumerate() {
        let entry = &ico[(6 + 16 * i)..];
        let dimension = size as u8; // 0 encodes 256 in ICONDIRENTRY.
        assert_eq!(&entry[..8], &[dimension, dimension, 0, 0, 1, 0, 32, 0]);
        let len = u32::from_le_bytes(entry[8..12].try_into().unwrap());
        let start = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        // Packed ICO offsets need not be DWORD aligned, Win32 resources must be.
        let mut words = vec![0_u32; (len as usize).div_ceil(4)];
        unsafe {
            std::ptr::copy_nonoverlapping(
                ico[start..start + len as usize].as_ptr(),
                words.as_mut_ptr().cast(),
                len as usize,
            );
            let icon = CreateIconFromResourceEx(
                words.as_ptr().cast(),
                len,
                1,
                0x0003_0000,
                size,
                size,
                LR_DEFAULTCOLOR,
            );
            assert!(!icon.is_null(), "Invalid {size}px icon");
            assert_ne!(DestroyIcon(icon), 0);
        }
    }
}
