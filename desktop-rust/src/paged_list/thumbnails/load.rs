use super::{ImagePreview, Key, local};
use crate::clipboard;
use anyhow::{Result, ensure};
use gpui::RenderImage;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader};
use rusqlite::{Connection, params};
use std::{
    io::{BufRead, Cursor, Seek},
    sync::Arc,
};

const EDGE: u32 = 60;
const MAX_THUMB_BYTES: usize = 128 * 1024;
const MAX_INPUT_BYTES: usize = 12 * 1024 * 1024;
const MAX_PIXELS: u64 = 8_388_608;
const MAX_DECODED: u64 = 32 * 1024 * 1024;

pub(super) fn preview(db: &Connection, key: &Key) -> Result<ImagePreview> {
    let tx = db.unchecked_transaction()?;
    // Without a version match never borrow metadata or a file reference from
    // a later copy. A shell payload is the only source of a path, never text.
    let (row,format,bytes,thumb)=tx.prepare_cached(
        "SELECT f.rowid,coalesce(f.format,''),length(f.data),
            CASE WHEN length(t.png)<=?4 THEN t.png END
         FROM items i LEFT JOIN thumbnails t USING(section,id)
         LEFT JOIN clipboard_formats f ON f.section=i.section AND f.id=i.id
           AND f.format IN ('PNG','CF_DIBV5','CF_DIB','CF_HDROP')
         WHERE i.section=?1 AND i.id=?2 AND i.kind='image' AND i.updated=?3
         ORDER BY CASE f.format WHEN 'PNG' THEN 0 WHEN 'CF_DIBV5' THEN 1 WHEN 'CF_DIB' THEN 2 ELSE 3 END LIMIT 1")?
        .query_row(params![key.section.key(),key.id,key.updated,MAX_THUMB_BYTES as i64], |r| Ok((
            r.get::<_,Option<i64>>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<u32>>(2)?.map(u64::from),r.get::<_,Option<Vec<u8>>>(3)?
        )))?;
    // SQLite substr(blob,...) can still materialize the entire column.
    // Incremental I/O reads only a header when a persisted thumbnail exists.
    let data = if let Some(row) = row {
        let blob = tx.blob_open(rusqlite::MAIN_DB, "clipboard_formats", "data", row, true)?;
        let take = if format == clipboard::FILES {
            8192
        } else if thumb.is_none() && blob.len() <= MAX_INPUT_BYTES {
            blob.len()
        } else {
            32
        };
        let mut data = vec![0; take.min(blob.len())];
        blob.read_at_exact(&mut data, 0)?;
        data
    } else {
        Vec::new()
    };
    tx.commit()?;

    let mut out = ImagePreview::default();
    if format == clipboard::FILES {
        let path = local::first_file(&data)?;
        let (file, len) = local::open(&path)?;
        out.bytes = Some(len);
        if len <= MAX_INPUT_BYTES as u64 {
            let _ = decode(std::io::BufReader::new(file), &mut out);
        }
        return Ok(out);
    }
    out.format = match format.as_str() {
        clipboard::PNG => "PNG",
        clipboard::DIB | clipboard::DIBV5 => "BMP",
        _ => "",
    };
    out.bytes = bytes;
    out.size = dimensions(&format, &data);
    if let Some(png) = thumb {
        // Ignore malformed or unexpectedly large cache entries. Do not use a
        // thumbnail's own dimensions as those of the original.
        if let Some((w, h)) = dimensions(clipboard::PNG, &png)
            && w <= 256
            && h <= 256
        {
            let _ = decode(Cursor::new(png), &mut out);
        }
    } else if data.len() > 32 {
        let _ = decode(Cursor::new(data), &mut out);
    }
    Ok(out)
}

fn dimensions(format: &str, data: &[u8]) -> Option<(u32, u32)> {
    let (width, height) = match format {
        clipboard::PNG if data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") => (
            u32::from_be_bytes(data.get(16..20)?.try_into().ok()?),
            u32::from_be_bytes(data.get(20..24)?.try_into().ok()?),
        ),
        clipboard::DIB | clipboard::DIBV5
            if u32::from_le_bytes(data.get(..4)?.try_into().ok()?) >= 40 =>
        {
            (
                u32::from_le_bytes(data.get(4..8)?.try_into().ok()?),
                i32::from_le_bytes(data.get(8..12)?.try_into().ok()?).unsigned_abs(),
            )
        }
        _ => return None,
    };
    (width > 0 && height > 0 && width <= i32::MAX as u32 && height <= i32::MAX as u32)
        .then_some((width, height))
}

fn decode(source: impl BufRead + Seek, result: &mut ImagePreview) -> Result<()> {
    let mut input = ImageReader::new(source).with_guessed_format()?;
    let label = match input.format() {
        Some(ImageFormat::Png) => "PNG",
        Some(ImageFormat::Jpeg) => "JPEG",
        Some(ImageFormat::Bmp) => "BMP",
        Some(ImageFormat::Gif) => "GIF",
        Some(ImageFormat::WebP) => "WEBP",
        _ => return Ok(()),
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(MAX_DECODED);
    input.limits(limits);
    let decoder = input.into_decoder()?;
    let (w, h) = decoder.dimensions();
    if result.format.is_empty() && result.bytes.is_some() {
        result.format = label;
        result.size = Some((w, h));
    }
    ensure!(
        w > 0
            && h > 0
            && u64::from(w) * u64::from(h) <= MAX_PIXELS
            && decoder.total_bytes() <= MAX_DECODED,
        "图片尺寸过大"
    );
    let original = DynamicImage::from_decoder(decoder)?;
    // Produce an actual square. Relying on a GPU cover transform left narrow
    // screenshots looking like a one-pixel stripe on some Windows backends.
    let side = w.min(h);
    let cropped = original.view((w - side) / 2, (h - side) / 2, side, side);
    let mut scaled = image::imageops::thumbnail(&*cropped, side.min(EDGE), side.min(EDGE));
    // Match GPUI's PNG loader exactly, including straight alpha. Avoid
    // encoding PNG on the worker and a second deferred decode for each row.
    for pixel in scaled.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    result.image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(scaled)])));
    Ok(())
}
