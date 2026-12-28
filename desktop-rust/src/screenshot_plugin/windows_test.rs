use super::*;
use windows_sys::Win32::{
    System::StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_NAME},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{SendMessageW, WM_HOTKEY},
};

#[test]
#[ignore = "requires a dedicated, non-input Windows desktop"]
fn private_screenshot_native_dispatch() -> Result<()> {
    let expected = std::env::var("DINGDONG_SHORTCUT_TEST_DESKTOP")?;
    anyhow::ensure!(
        expected.starts_with("DingDongHotkeyQA-"),
        "expected private desktop"
    );
    let mut name = [0u16; 128];
    let mut bytes = 0;
    let ok = unsafe {
        GetUserObjectInformationW(
            GetThreadDesktop(GetCurrentThreadId()),
            UOI_NAME,
            name.as_mut_ptr().cast(),
            std::mem::size_of_val(&name) as u32,
            &mut bytes,
        )
    };
    anyhow::ensure!(ok != 0 && bytes > 0, "cannot verify desktop");
    let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    assert_eq!(String::from_utf16(&name[..end])?, expected);
    anyhow::ensure!(!native::current_input_desktop(), "refusing input desktop");
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let (sender, events) = async_channel::unbounded();
    let mut plugin = ScreenshotPlugin::new(&store, sender.clone(), &Config::default());
    assert!(!plugin.running());
    let first = Settings {
        enabled: true,
        ..Settings::default()
    };
    let mut host = GlobalHost::new_for(sender.clone(), || Event::Screenshot)?;
    host.change_nonphysical(&first.shortcut, || store.set_setting(KEY, &first.encode()?))?;
    let mut other = GlobalHost::new_for(sender, || Event::Screenshot)?;
    let occupied = other
        .change_nonphysical(&first.shortcut, || bail!("cannot save an occupied binding"))
        .expect_err("same nonphysical virtual key must conflict");
    assert_eq!(
        occupied
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::raw_os_error),
        Some(1409)
    );
    let (id, mods, vk) = host.binding().unwrap();
    let hwnd = host.hwnd() as _;
    unsafe {
        SendMessageW(hwnd, WM_HOTKEY, id as _, ((vk << 16) | mods) as _);
    }
    assert!(matches!(events.try_recv(), Ok(Event::Screenshot)));
    unsafe {
        SendMessageW(hwnd, WM_HOTKEY, (id + 1) as _, ((vk << 16) | mods) as _);
    }
    assert!(events.try_recv().is_err());
    plugin.settings = first.clone();
    plugin.host = Some(host);
    assert!(plugin.running());
    assert!(plugin.capture().is_err());
    assert!(!plugin.capturing());
    assert_eq!(plugin.error(), Some(CAPTURE_ERROR));
    assert!(conflicts(&store, &first.shortcut));
    plugin.configure(&store, &Config::default(), Settings::default())?;
    assert!(!plugin.running());
    assert!(!conflicts(&store, &first.shortcut));
    other.change_nonphysical(&first.shortcut, || Ok(()))?;
    assert!(!Settings::read(&store).enabled);
    eprintln!(
        "own_pid={} duplicate=1409 real_wm_hotkey=Screenshot stale_ignored=1 private_capture_rejected=1 disable_release=1 physical_input=0",
        std::process::id()
    );
    Ok(())
}
