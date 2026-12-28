use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use anyhow::Result;

use super::parser::hash;

const MAX_LINE_BYTES: usize = 1024 * 1024;

pub(super) fn lines(
    file: &mut File,
    start: u64,
    size: u64,
    cancel: &AtomicBool,
    mut accept: impl FnMut(u64, Option<&[u8]>) -> Result<()>,
) -> Result<u64> {
    anyhow::ensure!(start <= size, "计量文件已缩短");

    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::new(file.take(size - start));
    let mut position = start;
    let mut accepted = start;
    let mut row: Vec<u8> = Vec::new();
    let mut oversized = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(accepted);
        }

        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }

        for &byte in buf {
            position += 1;

            if byte == 10 {
                let text: Option<&[u8]> = if oversized {
                    None
                } else {
                    if row.last() == Some(&13) {
                        row.pop();
                    }
                    Some(&row)
                };
                accept(position, text)?;
                accepted = position;
                row.clear();
                oversized = false;
            } else if !oversized {
                if row.len() >= MAX_LINE_BYTES {
                    row.clear();
                    oversized = true;
                } else {
                    row.push(byte);
                }
            }
        }

        let used = buf.len();
        reader.consume(used);
    }

    if !row.is_empty()
        && !oversized
        && !cancel.load(Ordering::Relaxed)
        && serde_json::from_slice::<serde_json::Value>(&row).is_ok_and(|v| v.is_object())
    {
        accept(position, Some(&row))?;
        accepted = position;
    }
    Ok(accepted)
}

pub(super) fn range_hash(file: &mut File, start: u64, end: u64) -> Result<String> {
    let saved = file.stream_position()?;
    file.seek(SeekFrom::Start(start))?;

    let count = end
        .checked_sub(start)
        .filter(|n| *n <= 4096)
        .ok_or_else(|| anyhow::anyhow!("计量文件指纹范围无效"))? as usize;
    let mut buf = vec![0u8; count];
    let bytes = file.read_exact(&mut buf);
    file.seek(SeekFrom::Start(saved))?;
    bytes?;
    Ok(hash(&buf))
}
