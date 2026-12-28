use crate::store::Store;
use anyhow::Result;
use std::ffi::OsString;

pub(crate) const LAUNCH_AT_LOGIN: &str = "dingdong.launchAtLogin";
const LOGIN_STARTUP: &str = "--login-startup";

#[cfg(windows)]
mod windows;

pub(crate) fn show_panel_on_launch(preview: bool, args: &[OsString]) -> bool {
    !cfg!(windows)
        || args.iter().any(|arg| arg == "--show")
        || (preview && !args.iter().any(|arg| arg == LOGIN_STARTUP))
}

#[cfg(windows)]
pub(crate) fn launch_at_login() -> Result<bool> {
    windows::RunEntry::current().enabled()
}

#[cfg(windows)]
pub(crate) fn set_launch_at_login(store: &Store, enabled: bool) -> Result<()> {
    let executable = enabled.then(std::env::current_exe).transpose()?;
    windows::RunEntry::current().set_preference(store, executable.as_deref())
}

#[cfg(not(windows))]
pub(crate) fn launch_at_login() -> Result<bool> {
    anyhow::bail!("当前平台暂不支持开机自启")
}

#[cfg(not(windows))]
pub(crate) fn set_launch_at_login(_: &Store, _: bool) -> Result<()> {
    anyhow::bail!("当前平台暂不支持开机自启")
}

#[cfg(windows)]
pub(crate) fn position_hidden_window(w: &gpui::Window, bounds: gpui::Bounds<gpui::Pixels>) {
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::WindowsAndMessaging::{
            GetClientRect, GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
        },
    };
    // GPUI defers placement until activate_window. The tray reveals the panel directly through Win32.
    let hwnd = crate::platform::hwnd(w);
    let rect = bounds.to_device_pixels(w.scale_factor());
    unsafe {
        let mut frame = RECT::default();
        let mut client = RECT::default();
        if GetWindowRect(hwnd, &mut frame) == 0 || GetClientRect(hwnd, &mut client) == 0 {
            return;
        }
        let border_x = (frame.right - frame.left) - (client.right - client.left);
        let border_y = (frame.bottom - frame.top) - (client.bottom - client.top);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            rect.origin.x.0 - border_x / 2,
            rect.origin.y.0 - border_y / 2,
            rect.size.width.0 + border_x,
            rect.size.height.0 + border_y,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

#[cfg(all(test, windows))]
mod tests;
