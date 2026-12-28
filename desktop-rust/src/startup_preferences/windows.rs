use super::{LAUNCH_AT_LOGIN, LOGIN_STARTUP, Store};
use anyhow::{Context, Result, ensure};
use rusqlite::{Transaction, TransactionBehavior};
use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{Foundation::*, System::Registry::*};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn check(status: WIN32_ERROR) -> io::Result<()> {
    match status {
        ERROR_SUCCESS => Ok(()),
        _ => Err(io::Error::from_raw_os_error(status as i32)),
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Value {
    pub(super) kind: REG_VALUE_TYPE,
    pub(super) bytes: Vec<u8>,
}

pub(super) struct RunEntry {
    key: Vec<u16>,
    name: Vec<u16>,
    preview: bool,
}

impl RunEntry {
    pub(super) fn new(subkey: &str, preview: bool) -> Self {
        let name = if preview { "DingDong DEV" } else { "DingDong" };
        Self {
            key: wide(OsStr::new(subkey)),
            name: wide(OsStr::new(name)),
            preview,
        }
    }

    pub(super) fn current() -> Self {
        Self::new(RUN_KEY, cfg!(feature = "preview"))
    }

    pub(super) fn enabled(&self) -> Result<bool> {
        Ok(self.read()?.is_some_and(|value| value.kind == REG_SZ))
    }

    pub(super) fn read(&self) -> Result<Option<Value>> {
        let mut key = ptr::null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                self.key.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            )
        };
        if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(None);
        }
        check(status).context("无法读取当前用户的启动项")?;
        let key = Key(key);
        let mut kind = 0;
        let mut bytes = Vec::new();
        loop {
            let mut size = bytes.len() as u32;
            let data = if bytes.is_empty() {
                ptr::null_mut()
            } else {
                bytes.as_mut_ptr()
            };
            let status = unsafe {
                RegQueryValueExW(
                    key.0,
                    self.name.as_ptr(),
                    ptr::null(),
                    &mut kind,
                    data,
                    &mut size,
                )
            };
            match status {
                ERROR_FILE_NOT_FOUND => return Ok(None),
                ERROR_SUCCESS if size as usize <= bytes.len() => {
                    bytes.truncate(size as usize);
                    return Ok(Some(Value { kind, bytes }));
                }
                ERROR_MORE_DATA | ERROR_SUCCESS => bytes.resize(size as usize, 0),
                _ => {
                    return Err(io::Error::from_raw_os_error(status as i32))
                        .context("无法读取启动命令");
                }
            }
        }
    }

    pub(super) fn write(&self, value: Option<&Value>) -> Result<()> {
        let Some(value) = value else {
            let status = unsafe {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, self.key.as_ptr(), self.name.as_ptr())
            };
            return match status {
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
                _ => check(status).context("无法删除当前用户的启动项"),
            };
        };
        let mut key = ptr::null_mut();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                self.key.as_ptr(),
                0,
                ptr::null(),
                0,
                KEY_SET_VALUE,
                ptr::null(),
                &mut key,
                ptr::null_mut(),
            )
        };
        check(status).context("无法打开当前用户的启动项")?;
        let key = Key(key);
        let status = unsafe {
            RegSetValueExW(
                key.0,
                self.name.as_ptr(),
                0,
                value.kind,
                value.bytes.as_ptr(),
                value.bytes.len().try_into()?,
            )
        };
        check(status).context("无法写入启动命令")
    }

    fn command(&self, executable: &Path) -> Result<Value> {
        let path = executable.as_os_str();
        ensure!(
            executable.is_absolute() && !path.encode_wide().any(|unit| matches!(unit, 0 | 34)),
            "开机自启需要有效的程序绝对路径"
        );
        let mut command = std::ffi::OsString::from("\"");
        command.push(path);
        command.push("\"");
        if self.preview {
            command.push(" ");
            command.push(LOGIN_STARTUP);
        }
        Ok(Value {
            kind: REG_SZ,
            bytes: wide(&command)
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
        })
    }

    pub(super) fn set_preference(&self, store: &Store, executable: Option<&Path>) -> Result<()> {
        let requested = executable.map(|path| self.command(path)).transpose()?;
        // Reserve the SQLite write before changing the system. Serialize changes from other app instances.
        let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
        store.set_setting(
            LAUNCH_AT_LOGIN,
            if requested.is_some() { "true" } else { "false" },
        )?;
        let previous = self.read()?;
        if previous == requested {
            tx.commit()?;
            return Ok(());
        }
        self.write(requested.as_ref())?;
        // A failed COMMIT can leave the transaction active. Keep its write lock through recovery.
        if let Err(error) = tx.execute_batch("COMMIT") {
            // An external settings editor can also change this value. Only undo our own write.
            if self.read()? == requested {
                self.write(previous.as_ref())
                    .with_context(|| format!("保存偏好失败（{error}），恢复启动项也失败"))?;
            }
            return Err(error.into());
        }
        Ok(())
    }
}
