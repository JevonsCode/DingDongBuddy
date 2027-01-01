use super::*;
use crate::clipboard::Payload;
use std::{
    fmt,
    sync::mpsc,
    time::{Duration, Instant},
};
type Formats = Vec<(String, Vec<u8>)>;

// The text-only GPUI backend has no native file/image writer and no write result.
// Do not replace the clipboard with a file name and claim a native restore.
#[cfg(any(not(any(windows, target_os = "macos")), test))]
fn write_text_only(
    text: &str,
    formats: &[(String, Vec<u8>)],
    roundtrip: impl FnOnce(&str) -> Option<String>,
) -> Result<()> {
    anyhow::ensure!(formats.is_empty(), "Native clipboard format unavailable");
    anyhow::ensure!(
        !text.is_empty() && roundtrip(text).as_deref() == Some(text),
        "Clipboard write was not confirmed"
    );
    Ok(())
}

pub(crate) enum DesktopCommand {
    Read {
        until: Instant,
        reply: mpsc::SyncSender<Result<Option<Payload>>>,
    },
    Write {
        until: Instant,
        text: String,
        formats: Formats,
        reply: mpsc::SyncSender<Result<()>>,
    },
}
impl fmt::Debug for DesktopCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read { .. } => "ClipboardRead",
            Self::Write { .. } => "ClipboardWrite",
        })
    }
}
impl DesktopCommand {
    pub(crate) fn run(
        self,
        w: &mut gpui::Window,
        c: &mut gpui::App,
        mode: &crate::clipboard_mode::Mode,
    ) {
        let modules = mode.modules();
        if !modules.clipboard || (!modules.library && matches!(&self, Self::Read { .. })) {
            return;
        }
        match self {
            Self::Read { until, reply } if Instant::now() < until => {
                #[cfg(windows)]
                {
                    let mode = mode.clone();
                    c.background_executor()
                        .spawn(async move {
                            let modules = mode.modules();
                            if Instant::now() >= until || !modules.library || !modules.clipboard {
                                return;
                            }
                            let result =
                                crate::windows_clipboard::read_current().map(|r| match r {
                                    crate::windows_clipboard::Read::Ready(p) => Some(p),
                                    _ => None,
                                });
                            let _ = reply.send(result);
                        })
                        .detach();
                }
                #[cfg(target_os = "macos")]
                {
                    let _ = (&w, &c);
                    let _ = reply.send(Ok(crate::macos_clipboard::read()));
                }
                #[cfg(not(any(windows, target_os = "macos")))]
                {
                    let value = c
                        .read_from_clipboard()
                        .and_then(|v| v.text())
                        .map(Payload::text);
                    let _ = reply.send(Ok(value));
                }
            }
            Self::Write {
                until,
                text,
                formats,
                reply,
            } if Instant::now() < until => {
                #[cfg(windows)]
                let result =
                    crate::windows_clipboard::write(crate::platform::hwnd(w), &text, formats);
                #[cfg(target_os = "macos")]
                let result = crate::macos_clipboard::write(&text, &formats);
                #[cfg(not(any(windows, target_os = "macos")))]
                let result = write_text_only(&text, &formats, |value| {
                    let _ = w;
                    c.write_to_clipboard(gpui::ClipboardItem::new_string(value.to_owned()));
                    c.read_from_clipboard().and_then(|item| item.text())
                });
                let _ = reply.send(result);
            }
            _ => {}
        }
    }
}
const WAIT: Duration = Duration::from_secs(4);
pub(super) fn capture(
    store: &Store,
    query: &Value,
    sender: &async_channel::Sender<Event>,
) -> Result<Reply> {
    let a = Access::read(&store.db)?;
    if !a.allowed {
        return Ok(a.denied());
    }
    let include = match super::query::flag(query, "includeSensitiveClipboard") {
        Ok(v) => v,
        Err(e) => return Ok(err(400, e)),
    };
    let (reply, rx) = mpsc::sync_channel(1);
    if sender
        .try_send(Event::ClipboardIo(DesktopCommand::Read {
            until: Instant::now() + WAIT,
            reply,
        }))
        .is_err()
    {
        return Ok(err(503, "Clipboard capture is not available"));
    }
    let payload = match rx.recv_timeout(WAIT) {
        Ok(Ok(Some(p))) if !p.body.trim().is_empty() => p,
        Ok(Ok(_)) => {
            return Ok((
                204,
                json!({"status":"empty","message":"Clipboard has no text"}),
            ));
        }
        _ => return Ok(err(503, "Clipboard capture is not available")),
    };
    let source = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "本机".to_owned());
    let Some(id) = store.capture_if(&payload, &source, |db| Ok(Access::read(db)?.allowed))? else {
        return Ok(Access::read(&store.db)?.denied());
    };
    let tx = store.db.unchecked_transaction()?;
    let mut a = Access::read(&tx)?;
    if !a.allowed {
        return Ok(a.denied());
    }
    a.content = true;
    a.sensitive = include;
    let Some(rid) = tx
        .prepare_cached("SELECT rid FROM list_cards WHERE section='clip' AND id=?")?
        .query_row([id], |r| r.get(0))
        .optional()?
    else {
        return Ok(err(404, "Clipboard record not found"));
    };
    let mut item = record(&tx, rid, a)?;
    let fields = item.as_object_mut().expect("record is an object");
    for key in ["classification", "sensitive", "contentCharacterCount"] {
        fields.remove(key);
    }
    fields.insert("type".into(), json!("clipboard"));
    Ok((201, json!({"status":"captured","item":item})))
}
// Most Windows targets request a DIB. Generate it only for a stored PNG during an
// explicit restore. A path saved in a clipboard record is never opened here.
fn bitmap_from_png(png: &[u8]) -> Result<Vec<u8>> {
    use image::{DynamicImage, ImageDecoder, codecs::png::PngDecoder};
    use std::io::Cursor;
    let decoder = PngDecoder::new(Cursor::new(png))?;
    let (width, height) = decoder.dimensions();
    anyhow::ensure!(
        u64::from(width) * u64::from(height) <= 8 * 1024 * 1024
            && decoder.total_bytes() <= 32 * 1024 * 1024,
        "image exceeds bitmap conversion limit"
    );
    let pixels = DynamicImage::from_decoder(decoder)?.into_rgba8();
    let len = pixels.as_raw().len();
    let mut dib = Vec::with_capacity(40 + len);
    // BITMAPINFOHEADER with uncompressed, bottom-up 32-bit BGRX pixels.
    dib.extend(40_u32.to_le_bytes());
    dib.extend((width as i32).to_le_bytes());
    dib.extend((height as i32).to_le_bytes());
    dib.extend(1_u16.to_le_bytes());
    dib.extend(32_u16.to_le_bytes());
    dib.extend(0_u32.to_le_bytes());
    dib.extend((len as u32).to_le_bytes());
    dib.extend([0; 16]);
    for row in pixels.as_raw().rchunks_exact(width as usize * 4) {
        for &[red, green, blue, _alpha] in row.as_chunks::<4>().0 {
            dib.extend([blue, green, red, 0]);
        }
    }
    Ok(dib)
}
// Interpret the stored paths in the format's namespace, not the host's.
// Never emit a partial file list if a line is relative or malformed.
fn shell_files(body: &str) -> Option<Vec<u8>> {
    let paths: Vec<_> = body
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|path| {
            let absolute = match path.as_bytes() {
                [drive, b':', b'\\' | b'/', ..] => drive.is_ascii_alphabetic(),
                [b'\\', b'\\', ..] | [b'/', b'/', ..] => path[2..]
                    .split_once(['\\', '/'])
                    .is_some_and(|(host, share)| !host.is_empty() && !share.is_empty()),
                _ => false,
            };
            absolute.then(|| path.to_owned())
        })
        .collect::<Option<_>>()?;
    crate::clipboard::files_bytes(&paths)
}

pub(super) fn restore(
    store: &Store,
    input: &str,
    snippet: bool,
    query: &Value,
    sender: &async_channel::Sender<Event>,
) -> Result<Reply> {
    let tx = store.db.unchecked_transaction()?;
    let a = Access::read(&tx)?;
    if a.disabled {
        return Ok(disabled());
    }
    let alias = if snippet {
        match terms::normalized_alias(input) {
            Some(s) => Some(s),
            None => return Ok(err(400, "Invalid clipboard snippet alias")),
        }
    } else {
        None
    };
    let rid = if let Some(name) = &alias {
        let include = match super::query::flag(query, "includeSensitiveClipboard") {
            Ok(v) => v,
            Err(_) => return Ok(err(400, "Invalid clipboard snippet alias")),
        };
        let mut best: Option<((bool, i64), i64)> = None;
        queries::visit(&tx, a, &[], &[], |r| {
            if (include || !r.sensitive)
                && terms::record_aliases(&r.tags).contains(name)
                && best.is_none_or(|(old, _)| (r.pinned, r.updated) > old)
            {
                best = Some(((r.pinned, r.updated), r.rid));
            }
            Ok(true)
        })?;
        best.map(|(_, id)| id)
    } else {
        find_record(&tx, input, true)?
    };
    let Some(rid) = rid else {
        return Ok(err(
            404,
            if snippet {
                "Clipboard snippet not found"
            } else {
                "Clipboard record not found"
            },
        ));
    };
    // Aliases can be resolved using metadata alone. Validate the underlying
    // card in the same snapshot before a restore can use its contents.
    let guard = super::query::guard(true);
    let sql = format!(
        "SELECT c.id,i.body,m.classification,m.characters
        FROM list_cards c JOIN items i USING(section,id) JOIN clip_api_meta m USING(rid)
        WHERE c.rid=? AND {guard}"
    );
    let Some((id, body, class, chars)) = tx
        .prepare_cached(&sql)?
        .query_row([rid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .optional()?
    else {
        return Ok(err(404, "Clipboard record not found"));
    };
    let mut formats = Vec::new();
    if !snippet {
        formats=tx.prepare_cached("SELECT f.format,f.data FROM clipboard_formats f JOIN list_cards c USING(section,id) WHERE c.rid=?")?.query_map([rid],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?)))?.collect::<rusqlite::Result<_>>()?;
        if class == "image"
            && !formats
                .iter()
                .any(|(k, _)| matches!(k.as_str(), crate::clipboard::DIB | crate::clipboard::DIBV5))
            && let Some((_, png)) = formats.iter().find(|(k, _)| k == crate::clipboard::PNG)
            && let Ok(bitmap) = bitmap_from_png(png)
        {
            formats.push((crate::clipboard::DIB.to_owned(), bitmap));
        }
        if matches!(class.as_str(), "file" | "image")
            && !formats
                .iter()
                .any(|(name, _)| name == crate::clipboard::FILES)
            && let Some(bytes) = shell_files(&body)
        {
            formats.push((crate::clipboard::FILES.to_owned(), bytes));
        }
        if matches!(class.as_str(), "file" | "image")
            && !formats.iter().any(|(name, bytes)| {
                !bytes.is_empty()
                    && (name == crate::clipboard::FILES
                        || (class == "image" && crate::clipboard::image_format(name)))
            })
        {
            return Ok(err(500, "Native clipboard content is unavailable"));
        }
    }
    drop(tx);
    // Recheck after decoding large images, before queuing native I/O.
    if !crate::clipboard_mode::Modules::read(&store.db)?.clipboard {
        return Ok(disabled());
    }
    let (reply, rx) = mpsc::sync_channel(1);
    if sender
        .try_send(Event::ClipboardIo(DesktopCommand::Write {
            until: Instant::now() + WAIT,
            text: body,
            formats,
            reply,
        }))
        .is_err()
        || !matches!(rx.recv_timeout(WAIT), Ok(Ok(())))
    {
        return Ok(err(
            if snippet { 503 } else { 500 },
            if snippet {
                "Could not restore clipboard snippet"
            } else {
                "Could not restore clipboard"
            },
        ));
    }
    let tx = store.db.unchecked_transaction()?;
    let access = Access::read(&tx)?;
    if access.disabled {
        return Ok(disabled());
    }
    let mut out = json!({"status":"restored","id":id,"contentCharacterCount":chars});
    if let Some(name) = alias {
        out["alias"] = json!(name);
    }
    if access.allowed
        && let Some(title) = tx
            .prepare_cached(&format!(
                "SELECT c.title FROM list_cards c JOIN clip_api_meta m USING(rid)
        WHERE c.rid=? AND c.id=? AND m.sensitive=0 AND {guard}"
            ))?
            .query_row(params![rid, id], |r| r.get::<_, String>(0))
            .optional()?
    {
        out["title"] = json!(title);
    }
    Ok((200, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_restore_preserves_windows_paths_as_a_complete_list() {
        let paths = [
            r"C:\项目\one.txt".to_owned(),
            r"\\server\share\two.txt".to_owned(),
        ];
        assert_eq!(
            shell_files(&paths.join("\r\n")),
            crate::clipboard::files_bytes(&paths)
        );
        for body in [
            "",
            r"C:relative",
            r"\\server",
            "D:/ok.txt\nrelative.txt",
            "C:/a\0b",
        ] {
            assert!(shell_files(body).is_none());
        }
    }

    #[test]
    fn text_only_backend_requires_a_matching_receipt_and_refuses_native_formats() {
        let path = r"C:\example\a.txt";
        let files = vec![(
            crate::clipboard::FILES.to_owned(),
            shell_files(path).unwrap(),
        )];
        assert!(
            write_text_only(path, &files, |_| panic!("must not write a file as text")).is_err()
        );
        let plain = Formats::new();
        assert!(write_text_only("一", &plain, |_| None).is_err());
        assert!(write_text_only("一", &plain, |_| Some("二".into())).is_err());
        assert!(write_text_only("一", &plain, |s| Some(s.to_owned())).is_ok());
    }
}
