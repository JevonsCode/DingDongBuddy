use super::{Destination, codex::codex_openable, local_directory};
use anyhow::{Context, Result, ensure};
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
fn open_shell(value: &OsStr) -> anyhow::Result<()> {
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

    if result as isize > 32 {
        Ok(())
    } else {
        Err(anyhow::anyhow!("Windows 未能打开目标"))
    }
}

#[cfg(not(windows))]
fn protocol(_scheme: &str) -> bool {
    false
}

#[cfg(not(windows))]
fn open_shell(_value: &OsStr) -> anyhow::Result<()> {
    Err(anyhow::anyhow!("Windows 未能打开目标"))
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

    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(&file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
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
    ensure!(registered(scheme), "本机未注册此客户端协议，可打开项目目录");
    if let Some(id) = codex_id {
        ensure!(inspect(id)?, "此 Codex 线程无法恢复，可打开项目目录");
    }
    open(OsStr::new(url))
}
/// Probe local installation only. Opening an inbox card must never spawn
/// a CLI, perform a Codex RPC or follow a deep link.
pub(super) fn available(destination: &Destination) -> bool {
    match destination {
        Destination::Uri {
            scheme, codex_id, ..
        } => protocol(scheme) && (codex_id.is_none() || executable("codex").is_some()),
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
                open_shell,
            )?;
        }
        Destination::Cli {
            program,
            args,
            directory,
            codex_id,
        } => {
            if let Some(id) = codex_id {
                ensure!(codex_openable(id)?, "此 Codex 线程无法恢复，可打开项目目录");
            }
            ensure!(directory.is_dir(), "项目目录不存在");
            let path = executable(program)
                .context("未发现可直接启动的客户端程序，请先安装客户端，或打开项目目录")?;
            #[cfg(windows)]
            spawn_console(&path, args, directory)?;
            #[cfg(not(windows))]
            std::process::Command::new(path)
                .args(args)
                .current_dir(directory)
                .spawn()
                .map_err(|_| anyhow::anyhow!("启动客户端失败"))?;
        }
    }
    Ok(())
}

pub(crate) fn open_project(path: &Path) -> Result<()> {
    ensure!(
        local_directory(path.to_str().unwrap_or("")).is_some(),
        "项目目录不存在"
    );
    open_shell(path.as_os_str())?;
    Ok(())
}
