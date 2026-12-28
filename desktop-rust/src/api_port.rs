use crate::store::Store;
use anyhow::{Result, ensure};
pub(crate) const KEY: &str = "dingdong.api.port";
pub(crate) const DEFAULT: u16 = 2333;

pub(crate) fn preference(store: &Store) -> Option<u16> {
    store.setting(KEY).and_then(|v| parse(&v).ok())
}
pub(crate) fn parse(text: &str) -> Result<u16> {
    let port = text.trim().parse::<u16>().ok().filter(|p| *p >= 1024);
    port.ok_or_else(|| anyhow::anyhow!("本地端口可设为 1024 到 65535"))
}

const WAIT_ARG: &str = "--restart-after";
pub(crate) fn restart() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut command = std::process::Command::new(std::env::current_exe()?);
    while let Some(arg) = args.next() {
        if arg == WAIT_ARG {
            args.next();
        } else {
            command.arg(arg);
        }
    }
    command
        .arg(WAIT_ARG)
        .arg(std::process::id().to_string())
        .spawn()?;
    Ok(())
}
pub(crate) fn wait_for_previous(args: &[std::ffi::OsString]) -> Result<()> {
    let Some(i) = args.iter().position(|a| a == WAIT_ARG) else {
        return Ok(());
    };
    let id = args
        .get(i + 1)
        .and_then(|v| v.to_str())
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or_else(|| anyhow::anyhow!("缺少重启进程号"))?;
    ensure!(id != 0 && id != std::process::id(), "无效的重启进程号");
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, WAIT_OBJECT_0},
            System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        };
        unsafe {
            let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
            if process.is_null() {
                if GetLastError() != ERROR_INVALID_PARAMETER {
                    return Err(std::io::Error::last_os_error().into());
                }
            } else {
                let result = WaitForSingleObject(process, 15000);
                CloseHandle(process);
                ensure!(result == WAIT_OBJECT_0, "原进程未完成退出");
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_port_boundaries() {
        for raw in ["0", "1023", "65536", "abc", "-1"] {
            assert!(parse(raw).is_err());
        }
        assert_eq!(parse(" 1024 ").unwrap(), 1024);
        assert_eq!(parse("65535").unwrap(), 65535);
    }
}
