use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
fn rejected() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "计量文件不是所选目录内的普通文件",
    )
}
/// Open for concurrent reading/writing by the Agent. Pin the observed Windows name while SQLite reopens it.
pub(super) fn open_in(path: &Path, root: &Path, pin_name: bool) -> io::Result<File> {
    #[cfg(not(windows))]
    let _ = pin_name;
    let mut opt = fs::OpenOptions::new();
    opt.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opt.custom_flags(0x00200000)
            .share_mode(if pin_name { 3 } else { 7 });
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opt.custom_flags(0x20000 | 0x800);
    }
    let f = opt.open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file()
        || super::data::linked(&meta)
        || !single_link(&f)?
        || !final_path(&f, path)?.starts_with(root)
    {
        return Err(rejected());
    }
    Ok(f)
}
#[cfg(windows)]
fn final_path(file: &File, _: &Path) -> io::Result<PathBuf> {
    use std::{
        ffi::{OsString, c_void},
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(h: *mut c_void, buf: *mut u16, size: u32, flags: u32) -> u32;
    }
    let mut buf = vec![0u16; 512];
    loop {
        let n = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
        };
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if (n as usize) < buf.len() {
            return Ok(PathBuf::from(OsString::from_wide(&buf[..n as usize])));
        }
        if n > 32768 {
            return Err(rejected());
        }
        buf.resize(n as usize + 1, 0u16);
    }
}
#[cfg(windows)]
fn single_link(file: &File) -> io::Result<bool> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct ByHandle {
        attributes: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(h: *mut c_void, info: *mut ByHandle) -> i32;
    }
    let mut data = ByHandle::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut data) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(data.links == 1)
}

#[cfg(unix)]
fn single_link(file: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.nlink() == 1)
}
#[cfg(target_os = "linux")]
fn final_path(file: &File, _: &Path) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}
#[cfg(all(not(windows), not(target_os = "linux")))]
fn final_path(_: &File, path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}
