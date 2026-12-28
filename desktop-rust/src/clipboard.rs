use anyhow::{Context, Result};
use image::{DynamicImage, ImageDecoder, ImageFormat};
use sha2::{Digest, Sha256};
use std::io::Cursor;

pub const HTML: &str = "HTML Format";
pub const RTF: &str = "Rich Text Format";
pub const PNG: &str = "PNG";
pub const DIB: &str = "CF_DIB";
pub const DIBV5: &str = "CF_DIBV5";
pub const FILES: &str = "CF_HDROP";
pub struct Payload {
    pub body: String,
    pub kind: String,
    pub formats: Vec<(String, Vec<u8>)>,
}
impl Payload {
    pub fn text(body: String) -> Self {
        let kind = crate::classify::classify(&body).into();
        Self {
            body,
            kind,
            formats: Vec::new(),
        }
    }
    pub(crate) fn shell_file_metadata(&self) -> Option<(String, Vec<String>)> {
        if !self.formats.iter().any(|(format, _)| format == FILES) {
            return None;
        }
        let paths: Vec<_> = self
            .body
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let name = shell_name(paths.first()?).file_name()?.to_str()?;
        let title = if paths.len() == 1 {
            name.to_owned()
        } else {
            format!("{} items · {name}", paths.len())
        };
        let mut tags = std::collections::BTreeSet::from([
            "clipboard".to_owned(),
            "file".to_owned(),
            "file-url".to_owned(),
        ]);
        if paths.iter().all(|p| shell_image(p)) {
            tags.insert("image".to_owned());
        }
        for path in paths {
            if let Some(ext) = shell_name(path).extension().and_then(|s| s.to_str()) {
                tags.insert(format!("ext:{}", ext.to_lowercase()));
            }
        }
        Some((title, tags.into_iter().collect()))
    }
    pub fn picture_id(&self) -> Option<String> {
        self.formats
            .iter()
            .find(|(k, _)| image_format(k))
            .map(|(_, b)| format!("image-{:x}", Sha256::digest(b)))
    }
}
#[cfg(test)]
mod tests_storage;
pub fn image_format(format: &str) -> bool {
    matches!(format, PNG | DIB | DIBV5)
}

// CF_HDROP records retain Windows path syntax even when inspected on another OS.
fn shell_name(path: &str) -> &std::path::Path {
    std::path::Path::new(
        path.rsplit(['\\', '/'])
            .find(|s| !s.is_empty())
            .unwrap_or(""),
    )
}

pub(crate) fn shell_image(path: &str) -> bool {
    shell_name(path)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "avif"
                    | "bmp"
                    | "gif"
                    | "heic"
                    | "heif"
                    | "jpeg"
                    | "jpg"
                    | "png"
                    | "tif"
                    | "tiff"
                    | "webp"
            )
        })
}

// Retain a Windows clipboard fragment including its original byte offsets. Old macOS records
// may instead contain bare UTF-8 HTML, which a Windows paste target needs inside CF_HTML.
pub fn windows_html(bytes: &[u8]) -> Result<Vec<u8>> {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    let html = std::str::from_utf8(bytes).context("HTML 不是有效的 UTF-8")?;
    if html
        .get(..8)
        .is_some_and(|x| x.eq_ignore_ascii_case("Version:"))
    {
        let mut out = bytes.to_owned();
        out.push(0);
        return Ok(out);
    }
    let prefix = "<html><body><!--StartFragment-->";
    let suffix = "<!--EndFragment--></body></html>";
    let header = |start, end, first, last| {
        format!(
            "Version:1.0\r\nStartHTML:{start:010}\r\nEndHTML:{end:010}\r\nStartFragment:{first:010}\r\nEndFragment:{last:010}\r\n"
        )
    };
    let start = header(0, 0, 0, 0).len();
    let first = start + prefix.len();
    let last = first + bytes.len();
    let mut out = format!(
        "{}{prefix}{html}{suffix}",
        header(start, last + suffix.len(), first, last)
    )
    .into_bytes();
    out.push(0);
    Ok(out)
}
pub fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}
pub fn read_utf16(bytes: &[u8]) -> Option<String> {
    let mut units = Vec::new();
    for pair in bytes.as_chunks::<2>().0 {
        let ch = u16::from_le_bytes(*pair);
        if ch == 0 {
            return Some(String::from_utf16_lossy(&units));
        }
        units.push(ch);
    }
    None
}
pub fn files_bytes(paths: &[String]) -> Option<Vec<u8>> {
    if paths.is_empty() || paths.iter().any(|p| p.is_empty() || p.contains('\0')) {
        return None;
    }
    let mut bytes = vec![0u8; 20];
    bytes[..4].copy_from_slice(&20u32.to_le_bytes());
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    for path in paths {
        bytes.extend(utf16_bytes(path));
    }
    bytes.extend([0, 0]);
    Some(bytes)
}
pub fn image_preview(format: &str, bytes: &[u8], side: u32) -> Result<Vec<u8>> {
    fn resize(dec: impl ImageDecoder, side: u32) -> Result<Vec<u8>> {
        let (w, h) = dec.dimensions();
        anyhow::ensure!(
            w > 0 && h > 0 && dec.total_bytes() <= 96 * 1024 * 1024,
            "图片尺寸过大"
        );
        let image = DynamicImage::from_decoder(dec)?;
        let image = if w > side || h > side {
            image.thumbnail(side, side)
        } else {
            image
        };
        let mut buf = Cursor::new(Vec::new());
        image.write_to(&mut buf, ImageFormat::Png)?;
        Ok(buf.into_inner())
    }
    if matches!(format, DIB | DIBV5) {
        return resize(
            image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(bytes))?,
            side,
        );
    }
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    resize(reader.into_decoder()?, side)
}
// Capture just the version the user acted on. Re-reading a body with its
// old kind risks exposing a reclassified value or an unmasked MCP config.
// Keep the database snapshot short and release it before calling the OS.
fn restore_payload(
    store: &crate::store::Store,
    item: &crate::store::Item,
    plain: bool,
) -> Result<Payload> {
    use rusqlite::OptionalExtension;
    let tx = store.db.unchecked_transaction()?;
    let body: String = tx
        .prepare_cached(
            "SELECT body FROM items WHERE section=?1 AND id=?2 AND kind=?3 AND updated=?4",
        )?
        .query_row(
            rusqlite::params![item.section.key(), item.id, item.kind, item.updated],
            |row| row.get(0),
        )
        .optional()?
        .context(crate::locale::ui("条目已变化，请重新选择"))?;
    let mcp = item.kind == "mcp";
    let formats = if plain || mcp {
        vec![]
    } else {
        store.formats(item)?
    };
    tx.commit()?;
    Ok(Payload {
        kind: item.kind.clone(),
        body: if mcp {
            crate::mcp::masked::template(&body).map_err(anyhow::Error::msg)?
        } else {
            body
        },
        formats,
    })
}
pub fn restore(
    store: &crate::store::Store,
    item: &crate::store::Item,
    win: &mut gpui::Window,
    cx: &mut gpui::App,
    plain: bool,
) -> Result<()> {
    let want_formats = cfg!(windows) || (cfg!(target_os = "macos") && item.kind == "image");
    let payload = restore_payload(store, item, plain || !want_formats)?;
    #[cfg(windows)]
    {
        let _ = cx;
        crate::windows_clipboard::write(crate::platform::hwnd(win), &payload.body, payload.formats)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (win, cx);
        anyhow::ensure!(
            plain || item.kind != "image" || !payload.formats.is_empty(),
            "Image unavailable"
        );
        crate::macos_clipboard::write(&payload.body, &payload.formats)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = win;
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(payload.body));
        Ok(())
    }
}
pub fn write_text(win: &mut gpui::Window, cx: &mut gpui::App, text: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        let _ = cx;
        crate::windows_clipboard::write(crate::platform::hwnd(win), text, Vec::new())
    }

    #[cfg(target_os = "macos")]
    {
        let _ = (win, cx);
        crate::macos_clipboard::write(text, &[])
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = win;
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn html_offsets_are_utf8_byte_offsets() {
        let html = "含 <b>中🌍</b> 文\r\n";
        let payload = windows_html(html.as_bytes()).unwrap();
        let as_text = std::str::from_utf8(&payload).unwrap();
        let at = |name: &str| {
            as_text
                .lines()
                .find_map(|l| l.strip_prefix(name))
                .unwrap()
                .parse::<usize>()
                .unwrap()
        };
        assert_eq!(
            &payload[at("StartFragment:")..at("EndFragment:")],
            html.as_bytes()
        );
        assert_eq!(&payload[at("StartHTML:")..at("StartHTML:") + 6], b"<html>");
        assert_eq!(&payload[at("EndHTML:")..], &[0]);
        assert_eq!(windows_html(&payload).unwrap(), payload);
        assert!(windows_html(&[255]).is_err());
    }
    #[test]
    fn unicode_and_shell_paths() {
        assert_eq!(read_utf16(&utf16_bytes("中🌍")).as_deref(), Some("中🌍"));
        assert_eq!(read_utf16(&[65, 0]), None);
        assert_eq!(read_utf16(&[65, 0, 0, 0, 127]).as_deref(), Some("A"));
        let paths = [r"C:\导出\一.txt".to_string(), r"D:\a b.txt".to_string()];
        let d = files_bytes(&paths).unwrap();
        assert_eq!(d[0], 20);
        assert_eq!(d[16], 1);
        assert_eq!(
            &d[20..],
            [utf16_bytes(&paths[0]), utf16_bytes(&paths[1]), vec![0, 0]]
                .concat()
                .as_slice()
        );
        assert!(files_bytes(&["a\0b".into()]).is_none());
    }
}
