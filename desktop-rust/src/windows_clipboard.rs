use crate::clipboard::{self, Payload};
use anyhow::{Result, anyhow, ensure};
use std::{
    ptr::null_mut,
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
struct Lock(HGLOBAL);
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            GlobalUnlock(self.0);
        }
    }
}
struct Block(HGLOBAL);
impl Block {
    fn new(bytes: &[u8]) -> Result<Self> {
        Self::filled(bytes.len(), |dst| dst.copy_from_slice(bytes))
    }
    fn text(text: &str) -> Result<Self> {
        let size = (text.encode_utf16().count() + 1)
            .checked_mul(2)
            .ok_or_else(|| anyhow!("无法分配剪贴板内存"))?;
        Self::filled(size, |dst| {
            for (pair, unit) in dst
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(text.encode_utf16().chain([0]))
            {
                *pair = unit.to_le_bytes();
            }
        })
    }
    fn filled(size: usize, fill: impl FnOnce(&mut [u8])) -> Result<Self> {
        ensure!(size != 0, "剪贴板数据为空");
        ensure!(size <= isize::MAX as usize, "无法分配剪贴板内存");
        // Receivers can read the entire allocation, including any rounded-up tail.
        let h = Self(unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size) });
        ensure!(!h.0.is_null(), "无法分配剪贴板内存");
        let buffer = unsafe { GlobalLock(h.0) }.cast::<u8>();
        ensure!(!buffer.is_null(), "无法锁定剪贴板内存");
        let _lock = Lock(h.0);
        fill(unsafe { std::slice::from_raw_parts_mut(buffer, size) });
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
// SAFETY: the source owns this handle for the entire call. No other code may
// modify the block while it is locked. The callback cannot return a borrowed slice.
unsafe fn with_bytes<T>(h: HGLOBAL, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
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
    let _lock = Lock(h);
    Some(read(unsafe { std::slice::from_raw_parts(p, n) }))
}
fn file_paths(h: HGLOBAL) -> Option<Vec<String>> {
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
    // Open holds the clipboard for every borrowed format below.
    Ok(unsafe {
        read_formats(
            skip_written,
            |format| IsClipboardFormatAvailable(format) != 0,
            |format| GetClipboardData(format),
        )
    })
}
// SAFETY: get must supply null or a valid, stable block for the requested format
// until this call returns. This function does not take ownership of any handles.
unsafe fn read_formats(
    skip_written: bool,
    available: impl Fn(u32) -> bool,
    fetch: impl Fn(u32) -> HGLOBAL,
) -> Read {
    let excluded = format_id("ExcludeClipboardContentFromMonitorProcessing");
    let history = format_id("CanIncludeInClipboardHistory");
    // A presence-only marker must never be fetched. If an advertised history
    // policy cannot be read, do not assume permission to store the content.
    if excluded == 0 || history == 0 || available(excluded) {
        return Read::Skip;
    }
    if available(history) {
        let allowed = unsafe {
            with_bytes(fetch(history), |v| {
                v.get(..4).is_some_and(|flag| flag != [0; 4])
            })
        };
        if allowed != Some(true) {
            return Read::Skip;
        }
    }
    let get = |format| {
        if format != 0 && available(format) {
            fetch(format)
        } else {
            null_mut()
        }
    };
    let bytes = |format| unsafe { with_bytes(get(format), <[u8]>::to_vec) };
    if let Some(paths) = file_paths(get(CF_HDROP as u32))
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
        return Read::Ready(Payload {
            body: paths.join("\n"),
            kind: if images { "image" } else { "file" }.into(),
            formats,
        });
    }
    let text = unsafe { with_bytes(get(CF_UNICODETEXT as u32), clipboard::read_utf16) }.flatten();
    // Many browsers offer a bitmap of the text selection as another representation.
    // When they supply text, keep the text and its rich equivalents together.
    if let Some(s) = text
        && !s.trim().is_empty()
    {
        let mut payload = Payload::text(s);
        let html = get(format_id(clipboard::HTML));
        if let Some(data) = unsafe { with_bytes(html, |v| clipboard::html_buffer(v).to_vec()) } {
            payload.formats.push((clipboard::HTML.into(), data));
        }
        // RTF can contain binary runs with embedded NUL bytes.
        if let Some(data) = bytes(format_id(clipboard::RTF)) {
            payload.formats.push((clipboard::RTF.into(), data));
        }
        return Read::Ready(payload);
    }
    for name in [clipboard::PNG, clipboard::DIBV5, clipboard::DIB] {
        if let Some(data) = bytes(format_id(name)) {
            return Read::Ready(Payload {
                body: "剪贴板图片".into(),
                kind: "image".into(),
                formats: vec![(name.into(), data)],
            });
        }
    }
    Read::Empty
}
fn prepare(text: &str, formats: Vec<(String, Vec<u8>)>) -> Result<Vec<(u32, Block)>> {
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
        blocks.push((CF_UNICODETEXT as u32, Block::text(text)?));
    }
    if blocks.is_empty() {
        return Err(anyhow!("这条记录没有可复制的内容"));
    }
    Ok(blocks)
}
pub fn write(owner: HWND, text: &str, formats: Vec<(String, Vec<u8>)>) -> Result<()> {
    ensure!(!owner.is_null(), "没有可用的剪贴板窗口");
    let blocks = prepare(text, formats)?;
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
