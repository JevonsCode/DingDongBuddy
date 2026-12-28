use super::{monitor, uia};
use anyhow::{Result, anyhow, ensure};
use std::{
    fs,
    path::PathBuf,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND},
    System::{
        LibraryLoader::GetModuleHandleW,
        StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_NAME},
        Threading::GetCurrentThreadId,
    },
    UI::WindowsAndMessaging::*,
};
fn env(name: &str) -> Result<String> {
    std::env::var(name).map_err(|_| anyhow!("missing private QA setting"))
}
fn name(handle: HANDLE) -> Result<String> {
    let mut buf = [0u16; 256];
    let mut bytes = 0;
    ensure!(
        !handle.is_null()
            && unsafe {
                GetUserObjectInformationW(
                    handle,
                    UOI_NAME,
                    buf.as_mut_ptr().cast(),
                    std::mem::size_of_val(&buf) as u32,
                    &mut bytes,
                )
            } != 0,
        "private desktop unavailable"
    );
    Ok(String::from_utf16(
        &buf[..buf
            .iter()
            .position(|c| *c == 0)
            .ok_or_else(|| anyhow!("invalid desktop name"))?],
    )?)
}
fn desktop() -> Result<String> {
    let expected = env("DINGDONG_SHORTCUT_TEST_DESKTOP")?;
    ensure!(
        expected.starts_with("DingDongHotkeyQA-") && !crate::screenshot_plugin::on_input_desktop(),
        "hidden desk required"
    );
    ensure!(
        name(unsafe { GetThreadDesktop(GetCurrentThreadId()) })? == expected,
        "unexpected desktop"
    );
    Ok(expected)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn make(class: &str, text: &str, style: u32, parent: HWND, left: i32) -> Result<HWND> {
    let h = unsafe {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            style,
            left,
            20,
            290,
            50,
            parent,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    ensure!(!h.is_null(), "could not create fixture");
    Ok(h)
}
#[test]
#[ignore = "uses two verified private-desktop fixture processes"]
fn selection_private_windows_accessibility_fixture() -> Result<()> {
    let private = desktop()?;
    let dir = PathBuf::from(env("DINGDONG_SHORTCUT_TEST_DIR")?);
    let ready = dir.join("uia-controls.json");
    let done = dir.join("uia.done");
    if env("DINGDONG_SHORTCUT_TEST_ROLE")? == "fixture" {
        let host = unsafe {
            make(
                "STATIC",
                "SelectionFixture",
                WS_POPUP | WS_VISIBLE,
                null_mut(),
                20,
            )?
        };
        let rich = unsafe {
            windows_sys::Win32::System::LibraryLoader::LoadLibraryW(wide("Msftedit.dll").as_ptr())
        };
        ensure!(
            !rich.is_null(),
            "Windows RichEdit fixture library unavailable"
        );
        let normal = unsafe {
            make(
                "RICHEDIT50W",
                "Before selected text after",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_NOHIDESEL as u32,
                host,
                4,
            )?
        };
        let password = unsafe {
            make(
                "EDIT",
                "synthetic-password",
                WS_CHILD | WS_VISIBLE | ES_PASSWORD as u32,
                host,
                314,
            )?
        };
        let empty = unsafe {
            make(
                "EDIT",
                "unselected fixture",
                WS_CHILD | WS_VISIBLE,
                host,
                620,
            )?
        };
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(normal);
            SendMessageW(normal, 0x00b1, 7, 20);
            let selected = SendMessageW(normal, 0x00b0, 0, 0) as u32;
            assert_eq!((selected & 0xffff, selected >> 16), (7, 20));
            SendMessageW(password, 0x00b1, 0, 9);
            SendMessageW(empty, 0x00b1, 0, 0);
        }
        let tmp = dir.join("uia-controls.pending");
        fs::write(
            &tmp,
            serde_json::to_vec(&(
                std::process::id(),
                [normal as isize, password as isize, empty as isize],
            ))?,
        )?;
        fs::rename(tmp, ready)?;
        let deadline = Instant::now() + Duration::from_secs(35);
        while !done.exists() && Instant::now() < deadline {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            thread::sleep(Duration::from_millis(3));
        }
        unsafe {
            DestroyWindow(host);
        }
        return Ok(());
    }
    let (pid, controls): (u32, [isize; 3]) = serde_json::from_slice(&fs::read(ready)?)?;
    ensure!(
        pid != std::process::id(),
        "must be independent control process"
    );
    for hwnd in controls {
        let mut actual = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd as _, &mut actual) };
        ensure!(
            tid != 0 && pid == actual && name(unsafe { GetThreadDesktop(tid) })? == private,
            "target outside the dedicated fixture"
        );
    }
    let read = uia::Reader::new()?;
    let req = monitor::Request::fixture(controls[0], pid);
    let (text, bounds) = read
        .read_fixture(controls[0], &req)
        .ok_or_else(|| anyhow!("private Win32 Edit offered no explicit selection"))?;
    ensure!(text == "selected text", "fixture text mismatch");
    ensure!(
        bounds.right >= bounds.left && bounds.bottom >= bounds.top,
        "invalid range anchor"
    );
    assert!(read.read_fixture(controls[1], &req).is_none());
    assert!(read.read_fixture(controls[2], &req).is_none());
    assert!(
        read.read_fixture(
            controls[0],
            &monitor::Request::fixture(controls[0], std::process::id())
        )
        .is_none()
    );
    eprintln!(
        "verified_private_fixture_pid={pid} actual_uia_selected_range=1 password_rejected=1 empty_rejected=1 foreign_pid_rejected=1 clipboard_operations=0"
    );
    Ok(())
}

#[test]
#[ignore = "renders an explicit synthetic selection on a verified hidden Windows desktop"]
fn selection_private_rendered_overlay() -> Result<()> {
    use gpui::{AppContext, Application};
    let _private = desktop()?;
    let dir = PathBuf::from(env("DINGDONG_SHORTCUT_TEST_DIR")?);
    let endpoint = env("DINGDONG_SELECTION_TEST_ENDPOINT")?;
    let parsed = url::Url::parse(&endpoint)?;
    ensure!(
        parsed.scheme() == "http"
            && parsed.host_str() == Some("127.0.0.1")
            && parsed.port().is_some()
    );
    let store = std::rc::Rc::new(crate::store::Store::open(
        &dir.join("overlay-profile"),
        false,
    )?);
    let mut conf = super::config::Config::default();
    conf.switch_provider(super::config::PRESETS[4]);
    conf.endpoint = endpoint;
    conf.save(&store)?;
    crate::locale::load(&store);
    Application::new().run(move |cx| {
        gpui_component::init(cx);
        let service = cx.new(|cx| {
            super::SelectionPlugin::new(
                store.clone(),
                crate::design::Appearance::new("light".into()),
                cx,
            )
        });
        service.update(cx, |owner, c| {
            owner.present(
                monitor::Selected {
                    text: "SYNTHETIC SELECTION FOR UI".into(),
                    anchor: monitor::Area::point(200, 150),
                    work: monitor::Area {
                        left: 0,
                        top: 0,
                        right: 1200,
                        bottom: 880,
                    },
                    dpi: 96,
                },
                c,
            )
        });
        cx.spawn(async move |c| {
            let _alive = service;
            let deadline = Instant::now() + Duration::from_secs(110);
            while !dir.join("overlay.done").is_file() && Instant::now() < deadline {
                c.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
            }
            let _ = c.update(|c| c.quit());
        })
        .detach();
    });
    Ok(())
}
