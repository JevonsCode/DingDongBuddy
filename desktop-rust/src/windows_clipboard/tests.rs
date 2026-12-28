use super::*;
use std::ptr::null;
use windows_sys::Win32::{
    System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::{CWF_CREATE_ONLY, CreateWindowExW, DestroyWindow, HWND_MESSAGE},
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
// A desktop alone shares its window station's clipboard. Use a noninteractive station and
// reject an unexpected station name before touching any clipboard.
unsafe fn object_name(object: *mut std::ffi::c_void) -> String {
    let mut buf = [0u16; 256];
    let mut n = 0;
    assert_ne!(
        unsafe {
            GetUserObjectInformationW(object, UOI_NAME, buf.as_mut_ptr().cast(), 512, &mut n)
        },
        0
    );
    String::from_utf16_lossy(&buf[..buf.iter().position(|v| *v == 0).unwrap()])
}
#[test]
#[ignore = "run as a separate test process, changes only its private window station"]
fn roundtrip_on_private_window_station() {
    unsafe {
        let previous = GetProcessWindowStation();
        let previous_desk = GetThreadDesktop(GetCurrentThreadId());
        let name = wide(&format!("DingDongClipboardTest{}", std::process::id()));
        let mut station = CreateWindowStationW(name.as_ptr(), CWF_CREATE_ONLY, 0x037F, null());
        if station.is_null() {
            station = CreateWindowStationW(null(), CWF_CREATE_ONLY, 0x037F, null());
        }
        assert!(!station.is_null(), "{:?}", std::io::Error::last_os_error());
        let name = object_name(station);
        assert!(
            !name.eq_ignore_ascii_case("WinSta0")
                && !name.eq_ignore_ascii_case(&object_name(previous))
        );
        assert_ne!(SetProcessWindowStation(station), 0);
        let desk = CreateDesktopW(
            wide("ClipboardTest").as_ptr(),
            null(),
            null(),
            0,
            0x000F01FF,
            null(),
        );
        assert!(!desk.is_null());
        assert_ne!(SetThreadDesktop(desk), 0);
        assert_eq!(object_name(GetProcessWindowStation()), name);
        assert_eq!(
            object_name(GetThreadDesktop(GetCurrentThreadId())),
            "ClipboardTest"
        );
        let hwnd = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("Clipboard Test").as_ptr(),
            0,
            0,
            0,
            1,
            1,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!hwnd.is_null());
        let html = "<b>排版🌍</b>";
        write(
            hwnd,
            "排版🌍",
            vec![
                (clipboard::HTML.into(), html.as_bytes().into()),
                (clipboard::RTF.into(), br"{\rtf1 bold}".to_vec()),
            ],
        )
        .unwrap();
        assert!(matches!(read(sequence()).unwrap(), Read::Skip));
        LAST_WRITTEN.store(0, Ordering::Release);
        let Read::Ready(clip) = read(sequence()).unwrap() else {
            panic!("missing text")
        };
        assert_eq!(clip.body, "排版🌍");
        let rich = &clip
            .formats
            .iter()
            .find(|(k, _)| k == clipboard::HTML)
            .unwrap()
            .1;
        assert!(
            std::str::from_utf8(rich)
                .unwrap()
                .contains("<!--StartFragment--><b>排版🌍</b>")
        );
        assert!(clip.formats.iter().any(|(k, _)| k == clipboard::RTF));
        let names = vec![
            r"C:\测试\一.txt".to_string(),
            r"D:\folder with space\two.txt".to_string(),
        ];
        write(
            hwnd,
            "",
            vec![(
                clipboard::FILES.into(),
                clipboard::files_bytes(&names).unwrap(),
            )],
        )
        .unwrap();
        LAST_WRITTEN.store(0, Ordering::Release);
        let Read::Ready(clip) = read(sequence()).unwrap() else {
            panic!("missing paths")
        };
        assert_eq!(clip.kind, "file");
        assert_eq!(clip.body, names.join("\n"));
        let pixels = include_bytes!("../../assets/dingdong.png").to_vec();
        write(hwnd, "", vec![(clipboard::PNG.into(), pixels.clone())]).unwrap();
        LAST_WRITTEN.store(0, Ordering::Release);
        let Read::Ready(clip) = read(sequence()).unwrap() else {
            panic!("missing image")
        };
        assert_eq!(clip.kind, "image");
        assert!(clip.formats[0].1.starts_with(&pixels));
        let thumbnail = clipboard::image_preview(clipboard::PNG, &clip.formats[0].1, 112).unwrap();
        assert!(image::load_from_memory(&thumbnail).unwrap().width() <= 112);
        let excluded = Open::new(hwnd).unwrap();
        EmptyClipboard();
        Block::new(&clipboard::utf16_bytes("exclude this fixture"))
            .unwrap()
            .transfer(CF_UNICODETEXT as u32)
            .unwrap();
        Block::new(&[0; 4])
            .unwrap()
            .transfer(format_id("CanIncludeInClipboardHistory"))
            .unwrap();
        drop(excluded);
        assert!(matches!(read(sequence()).unwrap(), Read::Skip));
        DestroyWindow(hwnd);
        assert_ne!(SetThreadDesktop(previous_desk), 0);
        assert_ne!(SetProcessWindowStation(previous), 0);
        CloseDesktop(desk);
        CloseWindowStation(station);
    }
}
#[test]
fn native_shell_reads_multiple_unicode_paths_from_owned_global_memory() {
    let paths = [r"C:\合成数据\一.txt".into(), r"D:\two files\二.txt".into()];
    let data = clipboard::files_bytes(&paths).unwrap();
    let block = Block::new(&data).unwrap();
    unsafe {
        assert_eq!(DragQueryFileW(block.0, u32::MAX, null_mut(), 0), 2);
        for (i, path) in paths.iter().enumerate() {
            let n = DragQueryFileW(block.0, i as u32, null_mut(), 0);
            let mut out = vec![0u16; n as usize + 1];
            assert_eq!(
                DragQueryFileW(block.0, i as u32, out.as_mut_ptr(), n + 1),
                n
            );
            assert_eq!(&String::from_utf16(&out[..n as usize]).unwrap(), path);
        }
    }
}
