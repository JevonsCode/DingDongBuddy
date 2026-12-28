use anyhow::{Result, anyhow, bail};

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_HOTKEY};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(thread_id: u32) -> HANDLE;
    fn GetProcessWindowStation() -> HANDLE;
    fn GetUserObjectInformationW(
        h_obj: HANDLE,
        index: i32,
        pv_info: *mut u8,
        n_length: u32,
        pdw_length: *mut u32,
    ) -> i32;
}

const UOI_NAME: i32 = 2;

use super::{
    host::GlobalHost,
    model::{Chord, GLOBAL_KEY},
};
use crate::platform::Event;
use crate::store::Store;

fn env(name: &str) -> Result<String> {
    std::env::var(name).map_err(|_| anyhow!("environment variable {name} is not set"))
}

fn verify_named_object(desktop: HANDLE, expected: &str, prefix: &str) -> Result<()> {
    if desktop.is_null() {
        bail!("GetThreadDesktop returned null handle");
    }
    let mut buf = [0u16; 256];
    let mut len = 0u32;
    let ok = unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            buf.as_mut_ptr().cast(),
            (buf.len() * 2) as u32,
            &mut len,
        )
    };
    if ok == 0 {
        bail!("GetUserObjectInformationW failed");
    }
    if len == 0 {
        bail!("GetUserObjectInformationW returned zero length");
    }
    let length = buf.iter().position(|&v| v == 0).unwrap_or(buf.len());
    let name = String::from_utf16(&buf[..length])?;
    if name == "default" {
        bail!("running on the default desktop, expected a private desktop");
    }
    if !name.starts_with(prefix) {
        bail!("desktop name {name:?} does not start with \"DingDongHotkeyQA-\"");
    }
    if name != expected {
        bail!("actual desktop name {name:?} does not equal provided name {expected:?}");
    }
    Ok(())
}

fn wait_for(path: &std::path::Path) -> Result<()> {
    let started = Instant::now();
    while !path.exists() {
        anyhow::ensure!(
            started.elapsed() < Duration::from_secs(45),
            "等待隔离测试进程超时"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}
#[test]
#[ignore = "requires a dedicated hidden Windows desktop"]
fn private_desktop_native_hotkey_exercise() -> Result<()> {
    let desktop = env("DINGDONG_SHORTCUT_TEST_DESKTOP")?;
    let station = env("DINGDONG_SHORTCUT_TEST_STATION")?;
    verify_named_object(unsafe { GetProcessWindowStation() }, &station, "WinSta0")?;
    verify_named_object(
        unsafe { GetThreadDesktop(GetCurrentThreadId()) },
        &desktop,
        "DingDongHotkeyQA-",
    )?;
    let dir = PathBuf::from(env("DINGDONG_SHORTCUT_TEST_DIR")?);
    let role = env("DINGDONG_SHORTCUT_TEST_ROLE")?;
    let pid = std::process::id();
    let (tx, rx) = async_channel::unbounded::<Event>();
    let mut host = GlobalHost::new(tx.clone())?;
    assert!(host.active().is_none());
    let chord = |key| Chord::record(key, true, false, true, true);
    let first = chord("F8")?;
    let blocked = Chord::record("F9", false, false, true, true)?;
    let bad_save = Chord::record("F10", true, false, false, true)?;
    eprintln!(
        "role={role} pid={pid} desktop={desktop} station={station} initial=unregistered native_virtual_key=VK_NONAME(0xfc)"
    );
    match role.as_str() {
        "preflight" => {
            host.change_nonphysical(&first, || Ok(()))?;
            host.change_nonphysical(&blocked, || Ok(()))?;
            host.change_nonphysical(&bad_save, || Ok(()))?;
            eprintln!("three VK_NONAME modifier combinations initially free");
        }
        "blocker" => {
            host.change_nonphysical(&blocked, || Ok(()))?;
            fs::write(dir.join("blocker.ready"), pid.to_string())?;
            wait_for(&dir.join("release"))?;
            drop(host);
            fs::write(dir.join("blocker.done"), pid.to_string())?;
        }
        "target" => {
            wait_for(&dir.join("blocker.ready"))?;
            let other_pid: u32 = fs::read_to_string(dir.join("blocker.ready"))?.parse()?;
            assert_ne!(pid, other_pid);
            let profile = dir.join("profile");
            let store = Store::open(&profile, false)?;
            host.change_nonphysical(&first, || {
                store.set_setting(GLOBAL_KEY, &first.global_json()?)
            })?;
            let denied = host
                .change_nonphysical(&blocked, || anyhow::bail!("unreachable persist"))
                .expect_err("another process owns the candidate");
            assert_eq!(
                denied
                    .downcast_ref::<std::io::Error>()
                    .and_then(|e| e.raw_os_error()),
                Some(1409)
            );
            assert_eq!(host.active(), Some(&first));
            assert_eq!(store.setting(GLOBAL_KEY).unwrap(), first.global_json()?);
            let (id, mods, vk) = host.binding().unwrap();
            let hwnd = host.hwnd() as windows_sys::Win32::Foundation::HWND;
            let packed = ((vk << 16) | mods) as isize;
            unsafe {
                SendMessageW(hwnd, WM_HOTKEY, id as usize, packed);
            }
            assert!(matches!(rx.try_recv(), Ok(Event::GlobalShortcut)));
            unsafe {
                SendMessageW(hwnd, WM_HOTKEY, id as usize + 1, packed);
                SendMessageW(
                    hwnd,
                    WM_HOTKEY,
                    id as usize,
                    ((vk << 16) | blocked.modifiers()) as isize,
                );
            }
            assert!(rx.try_recv().is_err());
            assert!(
                host.change_nonphysical(&bad_save, || anyhow::bail!(
                    "synthetic persistence failure"
                ))
                .is_err()
            );
            assert_eq!(host.active(), Some(&first));
            let mut second = GlobalHost::new(tx)?;
            second.change_nonphysical(&bad_save, || Ok(()))?;
            fs::write(dir.join("release"), pid.to_string())?;
            wait_for(&dir.join("blocker.done"))?;
            host.change_nonphysical(&blocked, || {
                store.set_setting(GLOBAL_KEY, &blocked.global_json()?)
            })?;
            assert_eq!(host.active(), Some(&blocked));
            assert_eq!(store.setting(GLOBAL_KEY).unwrap(), blocked.global_json()?);
            second.change_nonphysical(&first, || Ok(()))?;
            eprintln!(
                "target_pid={pid} blocker_pid={other_pid} error={denied:#} kept={} new={} target_hwnd={} current_dispatch=1 stale_dispatch=0 persistence_rollback=ok",
                first.label(),
                blocked.label(),
                host.hwnd()
            );
        }
        _ => bail!("unknown isolated test role"),
    }
    Ok(())
}
