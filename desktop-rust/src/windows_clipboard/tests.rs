use super::*;
use std::ptr::null;
use windows_sys::Win32::{
    System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::{CWF_CREATE_ONLY, CreateWindowExW, DestroyWindow, HWND_MESSAGE},
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[test]
#[ignore = "measure in a separate process to isolate peak memory"]
fn bench_native_clipboard_buffers() {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    fn peak() -> (usize, usize) {
        let mut mem = PROCESS_MEMORY_COUNTERS::default();
        assert_ne!(
            unsafe {
                GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    &mut mem,
                    size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                )
            },
            0
        );
        (mem.PeakWorkingSetSize, mem.PeakPagefileUsage)
    }
    let text = "ABC行🌍".repeat(1_500_000);
    let before = peak();
    let start = std::time::Instant::now();
    let block = Block::text(&text).unwrap();
    let written = start.elapsed();
    let output = unsafe { with_bytes(block.0, clipboard::read_utf16) }
        .unwrap()
        .unwrap();
    let elapsed = start.elapsed();
    assert!(text == output);
    let after = peak();
    eprintln!(
        "bytes={} write={written:?} total={elapsed:?} peak_ws_delta={} peak_commit_delta={}",
        text.len(),
        after.0 - before.0,
        after.1 - before.1
    );
}

// A private Shell IDataObject exercises real Windows HGLOBAL ownership and format
// handling. Never publish the object, open the clipboard, or access the named files.
fn roundtrip(blocks: Vec<(u32, Block)>, monitoring: bool) -> Result<Read> {
    use windows::Win32::{
        Foundation::HGLOBAL as Global,
        System::{Com::*, Ole::ReleaseStgMedium},
        UI::Shell::SHCreateDataObject,
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    struct Medium(STGMEDIUM);
    impl Drop for Medium {
        fn drop(&mut self) {
            unsafe {
                ReleaseStgMedium(&mut self.0);
            }
        }
    }
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // A test host can already have initialized this thread in another apartment.
    // Only balance successful initializations made by this helper.
    let _apartment = if initialized == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        None
    } else {
        initialized.ok()?;
        Some(Apartment)
    };
    let data: IDataObject = unsafe { SHCreateDataObject(None, None, None::<&IDataObject>)? };
    let mut formats = Vec::new();
    for (id, mut block) in blocks {
        let format = FORMATETC {
            cfFormat: id.try_into()?,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let medium = STGMEDIUM {
            tymed: format.tymed,
            u: STGMEDIUM_0 {
                hGlobal: Global(block.0),
            },
            ..Default::default()
        };
        unsafe { data.SetData(&format, &medium, true)? };
        block.0 = null_mut(); // ownership passed to data on success
        formats.push((id, format));
    }
    let mut received = Vec::new();
    for (id, format) in formats {
        let medium = Medium(unsafe { data.GetData(&format)? });
        assert_eq!(medium.0.tymed, TYMED_HGLOBAL.0 as u32);
        assert!(!unsafe { medium.0.u.hGlobal.0 }.is_null());
        received.push((id, medium));
    }
    // The received STGMEDIUMs remain alive until decoding finishes.
    Ok(unsafe {
        read_formats(
            monitoring,
            |format| received.iter().any(|(id, _)| *id == format),
            |format| {
                received
                    .iter()
                    .find(|(id, _)| *id == format)
                    .map_or(null_mut(), |(_, medium)| medium.0.u.hGlobal.0)
            },
        )
    })
}

#[test]
fn native_object_keeps_unicode_and_rich_formats() -> Result<()> {
    let text = "中英 café 🌍\r\n第二行";
    let html = "<b>中英 🌍</b>".as_bytes();
    let rtf = br"{\rtf1 bold}";
    let blocks = prepare(
        text,
        vec![
            (clipboard::HTML.into(), html.into()),
            (clipboard::RTF.into(), rtf.to_vec()),
        ],
    )?;
    let Read::Ready(payload) = roundtrip(blocks, true)? else {
        panic!("missing text")
    };
    assert_eq!(payload.body, text);
    assert_eq!(payload.formats.len(), 2);
    for (name, expected) in [
        (clipboard::HTML, clipboard::windows_html(html)?),
        (clipboard::RTF, [&rtf[..], &[0]].concat()),
    ] {
        let actual = &payload.formats.iter().find(|(k, _)| k == name).unwrap().1;
        assert!(actual.starts_with(&expected));
        assert!(actual[expected.len()..].iter().all(|b| *b == 0));
    }
    Ok(())
}

#[test]
fn native_object_discards_html_padding_but_preserves_binary_rtf() -> Result<()> {
    let expected = clipboard::windows_html("<b>你好</b>".as_bytes())?;
    let mut padded = expected.clone();
    padded.extend([0xff, 0, 0x88]);
    let rtf = b"{\\rtf1\\bin3 a\0b}\0";
    let mut blocks = prepare("你好", vec![(clipboard::RTF.into(), rtf.to_vec())])?;
    blocks.push((format_id(clipboard::HTML), Block::new(&padded)?));
    let Read::Ready(payload) = roundtrip(blocks, true)? else {
        panic!("missing rich text")
    };
    assert_eq!(payload.formats[0].1, expected);
    assert!(payload.formats[1].1.starts_with(rtf));
    let Read::Ready(restored) = roundtrip(prepare(&payload.body, payload.formats)?, false)? else {
        panic!("could not restore rich text")
    };
    assert_eq!(restored.formats[0].1, expected);
    assert!(restored.formats[1].1.starts_with(rtf));
    Ok(())
}

#[test]
fn native_object_decodes_bitmap_fallback() -> Result<()> {
    for (format, size) in [(clipboard::DIB, 40u32), (clipboard::DIBV5, 124u32)] {
        let mut dib = vec![0u8; size as usize];
        dib[..4].copy_from_slice(&size.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib.extend([18, 32, 64, 0]);
        let Read::Ready(payload) = roundtrip(prepare("", vec![(format.into(), dib)])?, true)?
        else {
            panic!("missing {format}")
        };
        assert_eq!(payload.formats[0].0, format);
        let preview = clipboard::image_preview(format, &payload.formats[0].1, 112)?;
        let pixel = image::load_from_memory(&preview)?.to_rgb8();
        assert_eq!(pixel.dimensions(), (1, 1));
        assert_eq!(pixel.get_pixel(0, 0).0, [64, 32, 18]);
    }
    Ok(())
}

#[test]
fn skip_excluded_or_unreadable_history_policy_before_requesting_content() {
    let excluded = format_id("ExcludeClipboardContentFromMonitorProcessing");
    let history = format_id("CanIncludeInClipboardHistory");
    for monitoring in [true, false] {
        let marked = unsafe {
            read_formats(
                monitoring,
                |id| id == excluded,
                |_| panic!("unexpected request"),
            )
        };
        assert!(matches!(marked, Read::Skip));
        let unreadable = unsafe {
            read_formats(
                monitoring,
                |id| id == history || id == CF_UNICODETEXT as u32,
                |id| {
                    assert_eq!(id, history);
                    null_mut()
                },
            )
        };
        assert!(matches!(unreadable, Read::Skip));
    }
}

#[test]
fn native_object_honors_history_opt_out_and_text_priority() -> Result<()> {
    for monitoring in [true, false] {
        let mut blocks = prepare("private fixture", vec![])?;
        blocks.push((
            format_id("CanIncludeInClipboardHistory"),
            Block::new(&[0; 4])?,
        ));
        assert!(matches!(roundtrip(blocks, monitoring)?, Read::Skip));
    }
    let mut blocks = prepare("selection", vec![])?;
    blocks.push((
        format_id("CanIncludeInClipboardHistory"),
        Block::new(&1u32.to_le_bytes())?,
    ));
    blocks.push((
        format_id(clipboard::PNG),
        Block::new(include_bytes!("../../assets/dingdong.png"))?,
    ));
    let Read::Ready(payload) = roundtrip(blocks, true)? else {
        panic!("missing selection")
    };
    assert_eq!(payload.body, "selection");
    assert!(payload.formats.is_empty());
    Ok(())
}

#[test]
fn native_object_keeps_files_and_only_captures_supplemental_image_on_request() -> Result<()> {
    let files = |paths: &[String]| {
        (
            clipboard::FILES.into(),
            clipboard::files_bytes(paths).unwrap(),
        )
    };
    let paths = [r"C:\合成\🌍.txt".into(), r"D:\two files\图.png".into()];
    let Read::Ready(payload) = roundtrip(prepare("", vec![files(&paths)])?, true)? else {
        panic!("missing files")
    };
    assert_eq!(payload.kind, "file");
    assert_eq!(payload.body, paths.join("\n"));
    let png = include_bytes!("../../assets/dingdong.png");
    let image = || (clipboard::PNG.into(), png.to_vec());
    for monitoring in [true, false] {
        let blocks = prepare("", vec![files(&paths[1..]), image()])?;
        let Read::Ready(payload) = roundtrip(blocks, monitoring)? else {
            panic!("missing image path")
        };
        assert_eq!(payload.kind, "image");
        assert_eq!(payload.body, paths[1]);
        assert_eq!(payload.formats.len(), if monitoring { 1 } else { 2 });
        assert_eq!(payload.formats[0].0, clipboard::FILES);
        if !monitoring {
            assert!(payload.formats[1].1.starts_with(png));
        }
    }
    let Read::Ready(payload) = roundtrip(prepare("caption", vec![image()])?, true)? else {
        panic!("missing image")
    };
    assert_eq!(payload.kind, "image");
    assert!(payload.formats[0].1.starts_with(png));
    let preview = clipboard::image_preview(clipboard::PNG, &payload.formats[0].1, 112)?;
    assert!(image::load_from_memory(&preview)?.width() <= 112);
    Ok(())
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
            let named = std::io::Error::last_os_error();
            station = CreateWindowStationW(null(), CWF_CREATE_ONLY, 0x037F, null());
            assert!(
                !station.is_null(),
                "named station: {named:?}, default station: {:?}",
                std::io::Error::last_os_error()
            );
        }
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
