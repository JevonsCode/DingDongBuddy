use crate::clipboard::{self, Payload};
use anyhow::{Result, anyhow, ensure};
use std::{
    ptr::{copy_nonoverlapping, null_mut},
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HGLOBAL, HWND},
    System::{
        DataExchange::*,
        Memory::*,
        Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT},
    },
    UI::Shell::DragQueryFileW,
};
struct Open;
impl Open {
    fn new(owner: HWND) -> Result<Self> {
        ensure!(unsafe { OpenClipboard(owner) } != 0, "系统剪贴板正在使用");
        Ok(Self)
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
struct Block(HGLOBAL);
impl Block {
    fn new(bytes: &[u8]) -> Result<Self> {
        ensure!(!bytes.is_empty(), "剪贴板数据为空");
        let h = Self(unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) });
        ensure!(!h.0.is_null(), "无法分配剪贴板内存");
        let buffer = unsafe { GlobalLock(h.0) }.cast::<u8>();
        ensure!(!buffer.is_null(), "无法锁定剪贴板内存");
        unsafe {
            copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
            GlobalUnlock(h.0);
        }
        Ok(h)
    }
    fn transfer(mut self, format: u32) -> Result<()> {
        ensure!(
            !unsafe { SetClipboardData(format, self.0) }.is_null(),
            "系统拒绝剪贴板格式 {format}"
        );
        self.0 = null_mut();
        Ok(())
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
}
fn format_id(name: &str) -> u32 {
    match name {
        clipboard::FILES => CF_HDROP as u32,
        clipboard::DIB => CF_DIB as u32,
        clipboard::DIBV5 => CF_DIBV5 as u32,
        name => {
            let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
            unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
        }
    }
}
fn bytes(format: u32) -> Option<Vec<u8>> {
    if format == 0 || unsafe { IsClipboardFormatAvailable(format) } == 0 {
        return None;
    }
    let h = unsafe { GetClipboardData(format) };
    if h.is_null() {
        return None;
    }
    let n = unsafe { GlobalSize(h) };
    if n == 0 || n > 128 * 1024 * 1024 {
        return None;
    }
    let p = unsafe { GlobalLock(h) }.cast::<u8>();
    if p.is_null() {
        return None;
    }
    let data = unsafe { std::slice::from_raw_parts(p, n).to_vec() };
    unsafe {
        GlobalUnlock(h);
    }
    Some(data)
}
fn file_paths() -> Option<Vec<String>> {
    let h = unsafe { GetClipboardData(CF_HDROP as u32) };
    if h.is_null() {
        return None;
    }
    let count = unsafe { DragQueryFileW(h, u32::MAX, null_mut(), 0) };
    if count == 0 {
        return None;
    }
    let mut paths = Vec::new();
    for i in 0..count {
        let len = unsafe { DragQueryFileW(h, i, null_mut(), 0) };
        if len == 0 {
            return None;
        }
        let mut buffer = vec![0u16; len as usize + 1];
        if unsafe { DragQueryFileW(h, i, buffer.as_mut_ptr(), len + 1) } != len {
            return None;
        }
        paths.push(String::from_utf16_lossy(&buffer[..len as usize]));
    }
    Some(paths)
}

pub enum Read {
    Ready(Payload),
    Empty,
    Skip,
}
static LAST_WRITTEN: AtomicU32 = AtomicU32::new(0);
pub(crate) fn last_written() -> u32 {
    LAST_WRITTEN.load(Ordering::Acquire)
}
pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}
pub fn read(seq: u32) -> Result<Read> {
    read_selected(seq, true)
}
pub(crate) fn read_current() -> Result<Read> {
    read_selected(sequence(), false)
}
fn read_selected(seq: u32, skip_written: bool) -> Result<Read> {
    let _open = Open::new(null_mut())?;
    if sequence() != seq || (skip_written && LAST_WRITTEN.load(Ordering::Acquire) == seq) {
        return Ok(Read::Skip);
    }
    let excluded = format_id("ExcludeClipboardContentFromMonitorProcessing");
    if unsafe { IsClipboardFormatAvailable(excluded) } != 0
        || bytes(format_id("CanIncludeInClipboardHistory"))
            .is_some_and(|v| v.get(..4) == Some(&[0, 0, 0, 0]))
    {
        return Ok(Read::Skip);
    }
    if let Some(paths) = file_paths()
        && let Some(data) = clipboard::files_bytes(&paths)
    {
        let mut formats = vec![(clipboard::FILES.into(), data)];
        let images = paths.iter().all(|path| clipboard::shell_image(path));
        // The explicit capture can retain an image representation supplied alongside the path.
        if !skip_written && images && paths.len() == 1 {
            for name in [clipboard::PNG, clipboard::DIBV5, clipboard::DIB] {
                if let Some(data) = bytes(format_id(name)) {
                    formats.push((name.into(), data));
                    break;
                }
            }
        }
        return Ok(Read::Ready(Payload {
            body: paths.join("\n"),
            kind: if images { "image" } else { "file" }.into(),
            formats,
        }));
    }
    let text = bytes(CF_UNICODETEXT as u32).and_then(|v| clipboard::read_utf16(&v));
    // Many browsers offer a bitmap of the text selection as another representation.
    // When they supply text, keep the text and its rich equivalents together.
    if let Some(s) = text
        && !s.trim().is_empty()
    {
        let mut payload = Payload::text(s);
        for format in [clipboard::HTML, clipboard::RTF] {
            if let Some(data) = bytes(format_id(format)) {
                payload.formats.push((format.into(), data));
            }
        }
        return Ok(Read::Ready(payload));
    }
    for name in [clipboard::PNG, clipboard::DIBV5, clipboard::DIB] {
        if let Some(data) = bytes(format_id(name)) {
            return Ok(Read::Ready(Payload {
                body: "剪贴板图片".into(),
                kind: "image".into(),
                formats: vec![(name.into(), data)],
            }));
        }
    }
    Ok(Read::Empty)
}
pub fn write(owner: HWND, text: &str, formats: Vec<(String, Vec<u8>)>) -> Result<()> {
    ensure!(!owner.is_null(), "没有可用的剪贴板窗口");
    let mut blocks = Vec::new();
    for (name, mut data) in formats {
        if !matches!(
            name.as_str(),
            clipboard::HTML
                | clipboard::RTF
                | clipboard::PNG
                | clipboard::DIB
                | clipboard::DIBV5
                | clipboard::FILES
        ) {
            continue;
        }
        if name == clipboard::HTML {
            data = clipboard::windows_html(&data)?;
        }
        if name == clipboard::RTF && !data.ends_with(&[0]) {
            data.push(0);
        }
        let fmt = format_id(&name);
        ensure!(fmt != 0, "无法注册剪贴板格式");
        blocks.push((fmt, Block::new(&data)?));
    }
    let has_image = blocks.iter().any(|(f, _)| {
        *f == format_id(clipboard::PNG) || *f == CF_DIB as u32 || *f == CF_DIBV5 as u32
    });
    if !text.is_empty() && !has_image {
        blocks.push((
            CF_UNICODETEXT as u32,
            Block::new(&clipboard::utf16_bytes(text))?,
        ));
    }
    if blocks.is_empty() {
        return Err(anyhow!("这条记录没有可复制的内容"));
    }
    let _open = Open::new(owner)?;
    ensure!(unsafe { EmptyClipboard() } != 0, "无法更新系统剪贴板");
    let result = blocks
        .into_iter()
        .try_for_each(|(format, block)| block.transfer(format));
    let stamp = sequence();
    LAST_WRITTEN.store(stamp, Ordering::Release);
    result
}
#[cfg(test)]
mod tests;
