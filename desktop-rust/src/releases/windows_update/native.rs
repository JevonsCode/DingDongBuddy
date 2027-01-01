use anyhow::{Result, ensure};
use std::{os::windows::ffi::OsStrExt, path::Path};
use windows::Win32::{
    System::Com::*,
    UI::Shell::{AttachmentServices, IAttachmentExecute},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
    UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
};

fn sta<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    std::thread::Builder::new()
        .spawn(move || unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let result = f();
            CoUninitialize();
            result
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("Windows update thread failed"))?
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub(super) fn check(path: &Path, source: &str) -> Result<()> {
    use windows::core::PCWSTR;
    let path = wide(path);
    let source: Vec<_> = source.encode_utf16().chain([0]).collect();
    sta(move || unsafe {
        let file: IAttachmentExecute =
            CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER)?;
        file.SetLocalPath(PCWSTR(path.as_ptr()))?;
        file.SetSource(PCWSTR(source.as_ptr()))?;
        file.Save()?;
        Ok(())
    })
}

pub(super) fn open(path: &Path) -> Result<()> {
    let dir = wide(path.parent().unwrap());
    let exe = wide(path);
    sta(move || unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpFile: exe.as_ptr(),
            lpDirectory: dir.as_ptr(),
            nShow: SW_SHOWNORMAL,
            ..Default::default()
        };
        ensure!(
            ShellExecuteExW(&mut info) != 0 && !info.hProcess.is_null(),
            "cannot open installer"
        );
        let mut status = 1;
        let success = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut status) != 0
            && status == 0;
        CloseHandle(info.hProcess);
        ensure!(success, "setup not completed");
        Ok(())
    })
}
