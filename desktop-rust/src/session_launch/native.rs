use super::{Destination, codex::codex_openable, local_directory};
use crate::locale::ui;
#[cfg(any(target_os = "macos", test))]
mod bundled;
#[cfg(target_os = "macos")]
mod macos;
use anyhow::{Context, Result, ensure};
#[cfg(target_os = "macos")]
use macos::{open_folder, protocol};
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::{
    env,
    path::{Path, PathBuf},
};

#[cfg(windows)]
use windows_sys::Win32::Foundation::S_FALSE;
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::{
    ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE, AssocQueryStringW, ShellExecuteW,
};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[cfg(windows)]
fn protocol(scheme: &str) -> bool {
    if scheme != "codex" && scheme != "claude" && scheme != "cursor" {
        return false;
    }

    let wide_scheme: Vec<u16> = OsStr::new(scheme)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut length: u32 = 0;

    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            wide_scheme.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut length,
        )
    };

    if hr != S_FALSE || !(1..=32_768).contains(&length) {
        return false;
    }

    let mut buffer: Vec<u16> = vec![0; length as usize];
    let mut length_filled: u32 = length;

    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            wide_scheme.as_ptr(),
            std::ptr::null(),
            buffer.as_mut_ptr(),
            &mut length_filled,
        )
    };

    hr == 0 && length_filled > 0
}

#[cfg(windows)]
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn shell_open(value: &OsStr) -> bool {
    let wide_value = wide(value);
    let wide_open: Vec<u16> = OsStr::new("open")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide_open.as_ptr(),
            wide_value.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };

    result as isize > 32
}

#[cfg(windows)]
fn open_folder(path: &Path) -> bool {
    shell_open(path.as_os_str())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn protocol(_: &str) -> bool {
    false
}
#[cfg(not(any(windows, target_os = "macos")))]
fn open_folder(_: &Path) -> bool {
    false
}

fn open_client(value: &OsStr) -> Result<()> {
    #[cfg(windows)]
    let sent = shell_open(value);
    #[cfg(target_os = "macos")]
    let sent = value.to_str().is_some_and(macos::open_client);
    #[cfg(not(any(windows, target_os = "macos")))]
    let sent = {
        let _ = value;
        false
    };
    ensure!(sent, ui("无法打开会话客户端"));
    Ok(())
}

pub(crate) fn executable(name: &str) -> Option<PathBuf> {
    const ALLOWED: [&str; 9] = [
        "claude", "codex", "gemini", "kiro-cli", "opencode", "copilot", "agy", "grok", "pi",
    ];
    if !ALLOWED.contains(&name) {
        return None;
    }

    let file_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };

    let path_var = env::var_os("PATH").unwrap_or_default();
    for dir in env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(&file_name);
        #[cfg(target_os = "macos")]
        if !bundled::executable(&candidate) {
            continue;
        }
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    #[cfg(target_os = "macos")]
    if name == "codex" {
        return macos::bundled_codex();
    }
    None
}

#[cfg(windows)]
fn spawn_console(program: &Path, args: &[String], directory: &Path) -> anyhow::Result<()> {
    use std::ffi::OsString;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CREATE_NEW_CONSOLE, CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
    };

    // Validate args.
    for arg in args {
        if arg.is_empty() {
            return Err(anyhow::anyhow!("参数不能为空"));
        }
        for ch in arg.chars() {
            if !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == ':' || ch == '-') {
                return Err(anyhow::anyhow!("参数包含非法字符"));
            }
        }
    }

    let mut cmdline = OsString::from("\"");
    cmdline.push(program);
    cmdline.push("\"");
    for arg in args {
        cmdline.push(" ");
        cmdline.push(arg);
    }
    let program_wide = wide(program.as_os_str());
    let mut cmdline_wide = wide(&cmdline);
    let cwd_wide = wide(directory.as_os_str());
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let result = unsafe {
        CreateProcessW(
            program_wide.as_ptr(),
            cmdline_wide.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            CREATE_NEW_CONSOLE,
            std::ptr::null_mut(),
            cwd_wide.as_ptr(),
            &si,
            &mut pi,
        )
    };

    if result == 0 {
        return Err(anyhow::anyhow!("Windows 未能启动会话终端"));
    }

    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }

    Ok(())
}

pub(super) fn open_uri_with(
    scheme: &str,
    url: &str,
    codex_id: Option<&str>,
    registered: impl FnOnce(&str) -> bool,
    inspect: impl FnOnce(&str) -> anyhow::Result<bool>,
    open: impl FnOnce(&OsStr) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    ensure!(
        matches!(scheme, "codex" | "claude" | "cursor")
            && url
                .split_once("://")
                .is_some_and(|(prefix, path)| prefix == scheme && !path.is_empty())
            && !url.chars().any(char::is_control)
            && registered(scheme),
        ui("本机未注册此客户端协议，可打开项目目录")
    );
    if let Some(id) = codex_id {
        ensure!(
            inspect(id).context(ui("无法确认此 Codex 会话"))?,
            ui("此 Codex 线程无法恢复，可打开项目目录")
        );
    }
    open(OsStr::new(url))
}
/// Probe local installation only. Opening an inbox card must never spawn
/// a CLI, perform a Codex RPC or follow a deep link.
pub(super) fn available(destination: &Destination) -> bool {
    match destination {
        Destination::Uri {
            scheme, codex_id, ..
        } => {
            protocol(scheme)
                && (cfg!(target_os = "macos")
                    || codex_id.is_none()
                    || executable("codex").is_some())
        }
        Destination::Cli { program, .. } => executable(program).is_some(),
    }
}

pub(crate) fn run(destination: &Destination) -> Result<()> {
    match destination {
        Destination::Uri {
            scheme,
            url,
            codex_id,
        } => {
            open_uri_with(
                scheme,
                url,
                codex_id.as_deref(),
                protocol,
                codex_openable,
                open_client,
            )?;
        }
        Destination::Cli {
            program,
            args,
            directory,
            codex_id,
        } => {
            if let Some(id) = codex_id {
                ensure!(
                    codex_openable(id).context(ui("无法确认此 Codex 会话"))?,
                    ui("此 Codex 线程无法恢复，可打开项目目录")
                );
            }
            ensure!(directory.is_dir(), ui("项目目录不存在"));
            let path = executable(program).context(ui(
                "未发现可直接启动的客户端程序，请先安装客户端，或打开项目目录",
            ))?;
            #[cfg(windows)]
            spawn_console(&path, args, directory).context(ui("无法启动会话终端"))?;
            #[cfg(not(windows))]
            std::process::Command::new(path)
                .args(args)
                .current_dir(directory)
                .spawn()
                .context(ui("无法启动会话终端"))?;
        }
    }
    Ok(())
}

pub(super) fn open_project_with(path: &Path, open: impl FnOnce(&Path) -> bool) -> Result<()> {
    let directory = path
        .to_str()
        .and_then(local_directory)
        .context(ui("项目目录不存在"))?;
    let failure = if cfg!(target_os = "macos") {
        ui("无法在访达中打开项目目录")
    } else {
        ui("无法打开项目目录")
    };
    ensure!(open(&directory), failure);
    Ok(())
}

pub(crate) fn open_project(path: &Path) -> Result<()> {
    open_project_with(path, open_folder)
}
