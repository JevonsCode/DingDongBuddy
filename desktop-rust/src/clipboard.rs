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

// CF_HTML is UTF-8. The allocation may extend past the text's terminator.
// Keep the terminator itself when storing the format and discard allocator padding.
pub(crate) fn html_buffer(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(end) => &bytes[..=end],
        None => bytes,
    }
}

// Retain a Windows clipboard fragment including its original byte offsets. Old macOS records
// may instead contain bare UTF-8 HTML, which a Windows paste target needs inside CF_HTML.
pub fn windows_html(bytes: &[u8]) -> Result<Vec<u8>> {
    let bytes = html_buffer(bytes);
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
#[cfg(test)]
pub fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}
pub fn read_utf16(bytes: &[u8]) -> Option<String> {
    // Count the output bytes while locating the terminator. Each half of a
    // surrogate pair accounts for two bytes. An unpaired half may need one more.
    let pairs = bytes.as_chunks::<2>().0;
    let mut capacity = 0;
    let end = pairs.iter().position(|pair| {
        let unit = u16::from_le_bytes(*pair);
        capacity += match unit {
            0 => return true,
            1..=0x7f => 1,
            0x80..=0x7ff | 0xd800..=0xdfff => 2,
            _ => 3,
        };
        false
    })?;
    let mut out = String::with_capacity(capacity);
    let units = pairs[..end].iter().map(|pair| u16::from_le_bytes(*pair));
    out.extend(char::decode_utf16(units).map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER)));
    Some(out)
}
pub fn files_bytes(paths: &[String]) -> Option<Vec<u8>> {
    if paths.is_empty() || paths.iter().any(|p| p.is_empty() || p.contains('\0')) {
        return None;
    }
    let mut bytes = vec![0u8; 20];
    bytes[..4].copy_from_slice(&20u32.to_le_bytes());
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    for path in paths {
        bytes.extend(path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    bytes.extend([0, 0]);
    Some(bytes)
}
pub fn image_preview(format: &str, bytes: &[u8], side: u32) -> Result<Vec<u8>> {
    let image = decode_preview(format, bytes, side)?;
    let mut buf = Cursor::new(Vec::new());
    image.write_to(&mut buf, ImageFormat::Png)?;
    Ok(buf.into_inner())
}

pub(crate) fn decode_preview(format: &str, bytes: &[u8], side: u32) -> Result<DynamicImage> {
    fn resize(dec: impl ImageDecoder, side: u32) -> Result<DynamicImage> {
        let (w, h) = dec.dimensions();
        anyhow::ensure!(
            w > 0 && h > 0 && dec.total_bytes() <= 96 * 1024 * 1024,
            "图片尺寸过大"
        );
        let image = DynamicImage::from_decoder(dec)?;
        Ok(if w > side || h > side {
            image.thumbnail(side, side)
        } else {
            image
        })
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
    read_payload(store.db.unchecked_transaction()?, store, item, plain)
}

fn record_payload(
    store: &crate::store::Store,
    item: &crate::store::Item,
    plain: bool,
) -> Result<Payload> {
    let tx = store.db.unchecked_transaction()?;
    crate::store::clipboard_edit::check_card(&tx, item)?;
    anyhow::ensure!(
        item.kind != "sensitive" && crate::store::clip_rules::KINDS.contains(&item.kind.as_str()),
        "敏感内容已隐藏"
    );
    read_payload(tx, store, item, plain)
}

fn read_payload(
    tx: rusqlite::Transaction<'_>,
    store: &crate::store::Store,
    item: &crate::store::Item,
    plain: bool,
) -> Result<Payload> {
    let body = store.card_body(item)?;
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
    write_payload(payload, plain, win, cx)
}

pub(crate) fn copy_record(
    store: &crate::store::Store,
    item: &crate::store::Item,
    win: &mut gpui::Window,
    cx: &mut gpui::App,
) -> Result<()> {
    let payload = record_payload(store, item, !cfg!(windows) && item.kind != "image")?;
    write_payload(payload, false, win, cx)
}

fn write_payload(
    payload: Payload,
    plain: bool,
    win: &mut gpui::Window,
    cx: &mut gpui::App,
) -> Result<()> {
    #[cfg(not(target_os = "macos"))]
    let _ = plain;
    #[cfg(windows)]
    {
        let _ = cx;
        crate::windows_clipboard::write(crate::platform::hwnd(win), &payload.body, payload.formats)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (win, cx);
        anyhow::ensure!(
            plain || payload.kind != "image" || !payload.formats.is_empty(),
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
    fn manager_copy_reads_formats_only_for_a_current_visible_card() -> Result<()> {
        use crate::store::{Filters, Section, Store, refresh_search};
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute_batch(
            "INSERT INTO items VALUES('clip','a','text','Title','Full','[]','QA',2,0,1,1);
            INSERT INTO clipboard_formats VALUES('clip','a','HTML Format',x'4142');
            INSERT INTO items VALUES('clip','b','sensitive','Hidden','Secret','[]','QA',1,0,1,1);",
        )?;
        refresh_search(&tx)?;
        tx.commit()?;
        let page = store.page(Section::Clipboard, &Filters::default(), None, 50)?;
        let row = page.rows.iter().find(|i| i.id == "a").unwrap();
        let hidden = page.rows.iter().find(|i| i.id == "b").unwrap();
        let payload = record_payload(&store, row, false)?;
        assert_eq!(payload.body, "Full");
        assert_eq!(payload.formats.len(), 1);
        assert!(record_payload(&store, hidden, false).is_err());
        store
            .db
            .execute("UPDATE items SET body='Replaced' WHERE id='a'", [])?;
        assert!(record_payload(&store, row, false).is_err());
        Ok(())
    }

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
        let mut padded = payload.clone();
        padded.extend([0xff, 0, 0x88, 0]);
        assert_eq!(windows_html(&padded).unwrap(), payload);
        assert!(windows_html(&[255, 0, 0]).is_err());
        assert!(windows_html(&[255]).is_err());
    }
    #[test]
    fn unicode_and_shell_paths() {
        assert_eq!(read_utf16(&utf16_bytes("中🌍")).as_deref(), Some("中🌍"));
        assert_eq!(read_utf16(&[65, 0]), None);
        assert_eq!(read_utf16(&[65, 0, 0, 0, 127]).as_deref(), Some("A"));
        assert_eq!(
            read_utf16(&[0, 216, 65, 0, 0, 220, 0, 0]).as_deref(),
            Some("�A�")
        );
        assert_eq!(read_utf16(&[0, 0, 127]).as_deref(), Some(""));
        assert_eq!(read_utf16(&[65, 0, 0]), None);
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
