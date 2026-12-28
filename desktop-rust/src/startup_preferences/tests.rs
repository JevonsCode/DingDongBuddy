use super::{windows::*, *};
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{Foundation::*, System::Registry::*};

struct Fixture {
    profile: tempfile::TempDir,
    key: String,
}

impl Fixture {
    fn new() -> Result<Self> {
        let profile = tempfile::tempdir()?;
        let unique = profile.path().file_name().unwrap().to_string_lossy();
        Ok(Self {
            key: format!(r"Software\DingDong.Startup.QA-{unique}"),
            profile,
        })
    }

    fn system_command(&self, name: &str) -> Result<Option<String>> {
        let key: Vec<_> = OsStr::new(&self.key).encode_wide().chain([0]).collect();
        let name: Vec<_> = OsStr::new(name).encode_wide().chain([0]).collect();
        let mut buffer = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match status {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
            ERROR_SUCCESS => {
                let units = &buffer[..size as usize / 2];
                assert_eq!(units.last(), Some(&0));
                Ok(Some(String::from_utf16(&units[..units.len() - 1])?))
            }
            _ => Err(std::io::Error::from_raw_os_error(status as i32).into()),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let key: Vec<_> = OsStr::new(&self.key).encode_wide().chain([0]).collect();
        let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) };
        if !std::thread::panicking() {
            assert!(
                matches!(
                    status,
                    ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND
                ),
                "temporary registry key cleanup failed: {status}"
            );
        }
    }
}

#[test]
fn manually_opened_preview_is_visible_and_login_starts_in_tray() {
    for (preview, args, show) in [
        (false, vec![], false),
        (true, vec![], true),
        (false, vec!["--login-startup"], false),
        (true, vec!["--login-startup"], false),
        (false, vec!["--show"], true),
        (true, vec!["--show", "--login-startup"], true),
    ] {
        let args: Vec<_> = args.iter().map(OsString::from).collect();
        assert_eq!(show_panel_on_launch(preview, &args), show);
    }
}

#[test]
fn windows_run_commands_match_flutter_identity_and_pin_preview_login_mode() -> Result<()> {
    let fixture = Fixture::new()?;
    let stable_dir = tempfile::tempdir_in(fixture.profile.path())?;
    let preview_dir = tempfile::tempdir_in(fixture.profile.path())?;
    let stable_store = Store::open(stable_dir.path(), false)?;
    let preview_store = Store::open(preview_dir.path(), false)?;
    let stable = RunEntry::new(&fixture.key, false);
    let preview = RunEntry::new(&fixture.key, true);
    let stable_exe = Path::new(r"C:\Program Files\叮咚\DingDong.exe");
    let preview_exe = Path::new(r"C:\试用 目录\DingDong Preview.exe");

    assert!(!stable.enabled()? && !preview.enabled()?);
    stable.set_preference(&stable_store, Some(stable_exe))?;
    preview.set_preference(&preview_store, Some(preview_exe))?;
    assert!(stable.enabled()? && preview.enabled()?);
    let stable_command = r#""C:\Program Files\叮咚\DingDong.exe""#;
    let preview_command = r#""C:\试用 目录\DingDong Preview.exe" --login-startup"#;
    assert_eq!(
        fixture.system_command("DingDong")?.as_deref(),
        Some(stable_command)
    );
    assert_eq!(
        fixture.system_command("DingDong DEV")?.as_deref(),
        Some(preview_command)
    );
    assert_eq!(
        stable_store.setting(LAUNCH_AT_LOGIN).as_deref(),
        Some("true")
    );
    assert_eq!(
        preview_store.setting(LAUNCH_AT_LOGIN).as_deref(),
        Some("true")
    );

    // A user can remove the registration outside DingDong. The switch reads the OS.
    stable.write(None)?;
    assert!(!stable.enabled()?);
    assert_eq!(
        stable_store.setting(LAUNCH_AT_LOGIN).as_deref(),
        Some("true")
    );
    stable.set_preference(&stable_store, None)?;
    stable.set_preference(&stable_store, None)?;
    assert_eq!(
        stable_store.setting(LAUNCH_AT_LOGIN).as_deref(),
        Some("false")
    );
    assert_eq!(
        fixture.system_command("DingDong DEV")?.as_deref(),
        Some(preview_command)
    );
    preview.set_preference(&preview_store, None)?;
    assert_eq!(fixture.system_command("DingDong DEV")?, None);
    Ok(())
}

#[test]
fn storage_and_registry_failures_restore_both_sides() -> Result<()> {
    let fixture = Fixture::new()?;
    let store = Store::open(fixture.profile.path(), false)?;
    let entry = RunEntry::new(&fixture.key, false);
    let exe = Path::new(r"C:\DingDong.exe");
    let before = Value {
        kind: REG_BINARY,
        bytes: vec![0, 1, 255],
    };
    entry.write(Some(&before))?;
    let reader = Store::reader(fixture.profile.path())?;
    assert!(entry.set_preference(&reader, Some(exe)).is_err());
    assert_eq!(entry.read()?.as_ref(), Some(&before));
    assert_eq!(store.setting(LAUNCH_AT_LOGIN), None);

    let invalid_key = format!(r"{}\{}", fixture.key, "x".repeat(300));
    let invalid = RunEntry::new(&invalid_key, true);
    assert!(invalid.set_preference(&store, Some(exe)).is_err());
    assert_eq!(store.setting(LAUNCH_AT_LOGIN), None);

    store.db.execute_batch(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE qa_parent(id INTEGER PRIMARY KEY);
         CREATE TABLE qa_child(id INTEGER REFERENCES qa_parent(id) DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER qa_fail_commit AFTER INSERT ON settings
         WHEN NEW.key='dingdong.launchAtLogin' BEGIN INSERT INTO qa_child VALUES(1); END;",
    )?;
    assert!(entry.set_preference(&store, Some(exe)).is_err());
    assert_eq!(entry.read()?.as_ref(), Some(&before));
    assert!(!entry.enabled()?);
    assert_eq!(store.setting(LAUNCH_AT_LOGIN), None);
    Ok(())
}

#[test]
fn importing_flutter_preference_preserves_the_key_and_later_local_choices() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let source = tempfile::tempdir()?;
    let mut store = Store::open(profile.path(), false)?;
    let file = source.path().join("shared_preferences.json");
    std::fs::write(&file, r#"{"dingdong.launchAtLogin":true}"#)?;
    assert_eq!(
        crate::legacy::import(&mut store, source.path())?.presentation_count,
        1
    );
    assert_eq!(store.setting(LAUNCH_AT_LOGIN).as_deref(), Some("true"));
    store.set_setting(LAUNCH_AT_LOGIN, "false")?;
    assert_eq!(
        crate::legacy::import(&mut store, source.path())?.presentation_count,
        0
    );
    assert_eq!(store.setting(LAUNCH_AT_LOGIN).as_deref(), Some("false"));
    Ok(())
}
