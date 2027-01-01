use super::*;
use crate::{
    bridge::transport::Service,
    clipboard::{self, Payload},
    store::Section,
};
use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tempfile::tempdir;

fn request(port: u16, method: &str, path: &str, body: Option<&Value>) -> Result<Reply> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(8)))?;
    let bytes = body
        .map(serde_json::to_vec)
        .transpose()?
        .unwrap_or_default();
    let mime = if body.is_some() {
        "Content-Type: application/json\r\n"
    } else {
        ""
    };
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{mime}Content-Length: {}\r\n\r\n",
        bytes.len()
    )?;
    stream.write_all(&bytes)?;
    stream.flush()?;
    let mut result = Vec::new();
    stream.read_to_end(&mut result)?;
    let header = result
        .windows(4)
        .position(|s| s == b"\r\n\r\n")
        .expect("HTTP response");
    let raw = std::str::from_utf8(&result[..header])?;
    let status = raw.split_whitespace().nth(1).unwrap().parse()?;
    assert!(raw.to_ascii_lowercase().contains("cache-control: no-store"));
    Ok((
        status,
        if result.len() > header + 4 {
            serde_json::from_slice(&result[header + 4..])?
        } else {
            Value::Null
        },
    ))
}
fn fixture(s: &Store) -> Result<()> {
    let tx = s.db.unchecked_transaction()?;
    let now = chrono::Utc::now().timestamp_millis();
    let docs = [
        (
            "clip",
            "normal",
            "text",
            "Build desktop",
            "flutter build windows",
            "#1",
            "[\"clipboard\",\"command\",\"alias:b%75ild\"]",
            true,
        ),
        (
            "clip",
            "another",
            "text",
            "Other action",
            "only incidental text",
            "#2",
            "[\"clipboard\",\"text\",\"alias:build\"]",
            false,
        ),
        (
            "clip",
            "private",
            "sensitive",
            "PRIVATE-TITLE-fixture",
            "PRIVATE-BODY-fixture",
            "#1",
            "[\"clipboard\",\"sensitive\",\"alias:private\"]",
            false,
        ),
        (
            "archive",
            "archive-id",
            "text",
            "Archived title",
            "archive-only body",
            "Archive",
            "[\"clipboard\",\"text\"]",
            false,
        ),
        (
            "clip",
            "files",
            "file",
            "Window file",
            "C:\\synthetic\\one.txt\nC:\\synthetic\\two.txt",
            "#1",
            "[\"clipboard\",\"file-url\"]",
            true,
        ),
    ];
    for (section, id, kind, title, body, group, tags, pinned) in docs {
        tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned) VALUES(?1,?2,?3,?4,?5,?6,'fixture',?7,?8)",params![section,id,kind,title,body,serde_json::to_string(&[group])?,now,pinned])?;
        tx.execute(
            "INSERT INTO item_meta(section,id,document,tags) VALUES(?1,?2,'{}',?3)",
            params![section, id, tags],
        )?;
    }
    crate::store::refresh_search(&tx)?;
    tx.commit()?;
    Ok(())
}
type RecordedWrite = (String, Vec<(String, Vec<u8>)>);

#[derive(Default)]
struct Fake {
    read_count: usize,
    fail_write: bool,
    next: Option<Payload>,
    writes: Vec<RecordedWrite>,
}
#[test]
fn actual_loopback_preserves_permissions_queries_aliases_updates_collections_and_native_receipts()
-> Result<()> {
    let dir = tempdir()?;
    let s = Store::open(dir.path(), false)?;
    fixture(&s)?;
    let (send, recv) = async_channel::unbounded();
    let fake = Arc::new(Mutex::new(Fake::default()));
    let seam = fake.clone();
    let ui = thread::spawn(move || {
        while let Ok(event) = recv.recv_blocking() {
            match event {
                Event::ClipboardIo(DesktopCommand::Read { reply, .. }) => {
                    let mut x = seam.lock().unwrap();
                    x.read_count += 1;
                    let _ = reply.send(Ok(x.next.take()));
                }
                Event::ClipboardIo(DesktopCommand::Write {
                    text,
                    formats,
                    reply,
                    ..
                }) => {
                    let mut state = seam.lock().unwrap();
                    if state.fail_write {
                        let _ = reply.send(Err(anyhow::anyhow!("synthetic device busy")));
                        continue;
                    }
                    state.writes.push((text, formats));
                    let _ = reply.send(Ok(()));
                }
                _ => {}
            }
        }
    });
    let server = Service::start(dir.path(), 0, send.clone())?;
    let port = server.port();
    let get = |p: &str| request(port, "GET", p, None);
    let post = |p: &str, b: Option<&Value>| request(port, "POST", p, b);
    for url in [
        "/clipboard/snippets?includeContent=true",
        "/clipboard/digest?q=windows&includeContent=true",
    ] {
        assert_eq!(get(url)?.0, 403);
    }
    for url in [
        "/clipboard/collect",
        "/clipboard/promote/normal",
        "/clipboard/capture",
    ] {
        assert_eq!(post(url, Some(&json!({})))?.0, 403);
    }
    assert_eq!(fake.lock().unwrap().read_count, 0);
    let (_, snip) = get("/clipboard/snippets?alias=BUILD")?;
    assert_eq!(snip["counts"]["returned"], 2);
    assert!(snip["items"][0].get("title").is_none());
    assert!(snip["items"][0].get("content").is_none());
    assert_eq!(
        get("/clipboard/digest?q=windows")?.1["counts"]["matched"],
        0
    );
    for url in [
        "/clipboard/snippets?includeSensitiveClipboard=yes",
        "/clipboard/insights?includeSensitiveClipboard=true",
        "/clipboard/digest?q=private&includeSensitiveClipboard=true",
    ] {
        let (code, out) = get(url)?;
        assert_eq!(code, 200);
        assert!(!out.to_string().contains("PRIVATE-"));
    }
    assert_eq!(get("/clipboard/snippets?alias=")?.0, 400);
    assert_eq!(post("/clipboard/snippet/%FF/restore", None)?.0, 400);
    assert_eq!(
        get("/clipboard/insights?includeSensitiveClipboard=maybe")?.0,
        400
    );
    assert_eq!(get("/clipboard/digest?q=")?.0, 400);
    let patched = request(
        port,
        "PATCH",
        "/clipboard/normal",
        Some(
            &json!({"groups":[" Work ","work","Release"],"tags":["alias:deploy","command"],"pinned":true}),
        ),
    )?;
    assert_eq!(patched.0, 200);
    assert_eq!(patched.1["item"]["groups"], json!(["Work", "Release"]));
    assert!(patched.1["item"].get("title").is_none());
    assert_eq!(
        request(
            port,
            "PATCH",
            "/clipboard/normal",
            Some(&json!({"title":"unchanged","content":"no"}))
        )?
        .0,
        400
    );
    assert_eq!(
        request(
            port,
            "PATCH",
            "/clipboard/archive-id",
            Some(&json!({"group":"Kept","title":"Edited archive"}))
        )?
        .0,
        200
    );
    assert_eq!(
        get("/clipboard/history?group=Kept")?.1["items"][0]["id"],
        "archive-id"
    );
    assert_eq!(post("/clipboard/snippet/build/restore", None)?.0, 200);
    assert_eq!(
        fake.lock().unwrap().writes.last().unwrap().0,
        "flutter build windows"
    );
    assert_eq!(post("/clipboard/snippet/private/restore", None)?.0, 404);
    let archive = post("/clipboard/restore/archive-id", None)?;
    assert_eq!(archive.0, 200);
    assert_eq!(
        fake.lock().unwrap().writes.last().unwrap().0,
        "archive-only body"
    );
    fake.lock().unwrap().fail_write = true;
    assert_eq!(post("/clipboard/restore/normal", None)?.0, 500);
    assert_eq!(post("/clipboard/snippet/build/restore", None)?.0, 503);
    fake.lock().unwrap().fail_write = false;
    let file = post("/clipboard/restore/files", None)?;
    assert_eq!(file.0, 200);
    assert!(file.1.get("title").is_none());
    assert_eq!(
        fake.lock().unwrap().writes.last().unwrap().1[0].0,
        clipboard::FILES
    );
    {
        let state = fake.lock().unwrap();
        let (text, formats) = state.writes.last().unwrap();
        let paths: Vec<_> = text.lines().map(str::to_owned).collect();
        assert_eq!(formats[0].1, clipboard::files_bytes(&paths).unwrap());
    }
    let before = fake.lock().unwrap().writes.len();
    s.db.execute(
        "UPDATE items SET body='relative.txt' WHERE section='clip' AND id='files'",
        [],
    )?;
    crate::store::refresh_search(&s.db)?;
    assert_eq!(post("/clipboard/restore/files", None)?.0, 500);
    assert_eq!(fake.lock().unwrap().writes.len(), before);
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 1).write_to(&mut png, image::ImageFormat::Png)?;
    let image = Payload {
        kind: "image".into(),
        body: r"C:\synthetic\clipboard-image.png".into(),
        formats: vec![(clipboard::PNG.into(), png.into_inner())],
    };
    let picture_id = image.picture_id().unwrap();
    s.capture_payload(&image, "synthetic")?;
    assert_eq!(
        post(&format!("/clipboard/restore/{picture_id}"), None)?.0,
        200
    );
    {
        let fake = fake.lock().unwrap();
        let formats = &fake.writes.last().unwrap().1;
        assert!(formats.iter().any(|(name, _)| name == clipboard::FILES));
        let bitmap = formats
            .iter()
            .find(|(name, _)| name == clipboard::DIB)
            .unwrap();
        let preview = clipboard::image_preview(clipboard::DIB, &bitmap.1, 4)
            .map_err(|e| anyhow::anyhow!("restored DIB thumbnail: {e}"))?;
        assert_eq!(image::load_from_memory(&preview)?.width(), 2);
        assert!(
            formats
                .iter()
                .any(|(name, bytes)| name == clipboard::PNG && bytes == &image.formats[0].1)
        );
    }
    s.set_setting(super::super::PERMISSION, "true")?;
    let (code, dig) = get("/clipboard/digest?q=WINDOWS&includeContent=true")?;
    assert_eq!(code, 200);
    assert_eq!(dig["counts"]["returned"], 1);
    assert_eq!(
        dig["candidates"][0]["contentExcerpt"],
        "flutter build windows"
    );
    assert_eq!(dig["byClassification"]["command"], 1);
    let (_, safe) = get("/clipboard/snippets?alias=private&includeSensitiveClipboard=true")?;
    assert!(safe["items"][0].get("title").is_none());
    assert_eq!(
        get(
            "/clipboard/snippets?alias=private&includeSensitiveClipboard=true&includeContent=true"
        )?
        .1["items"][0]["content"],
        "PRIVATE-BODY-fixture"
    );
    assert_eq!(post("/clipboard/promote/private", Some(&json!({})))?.0, 404);
    let (code, prom) = post(
        "/clipboard/promote/normal",
        Some(&json!({"targetType":"prompt","title":"Published","tags":["release"]})),
    )?;
    assert_eq!((code, &prom["status"]), (201, &json!("promoted")));
    let pid = prom["item"]["id"].as_str().unwrap();
    assert_eq!(prom["item"]["tags"], json!(["release", "from-clipboard"]));
    assert_eq!(s.body(Section::Library, pid)?, "flutter build windows");
    let (code, col) = post(
        "/clipboard/collect",
        Some(
            &json!({"title":"Windows notes","task":"only","ids":["normal","normal","private"],"limit":10}),
        ),
    )?;
    assert_eq!(code, 201);
    assert_eq!(col["included"].as_array().unwrap().len(), 2);
    assert!(!col.to_string().contains("PRIVATE-BODY-fixture"));
    let cid = col["item"]["id"].as_str().unwrap();
    assert!(
        s.body(Section::Library, cid)?
            .contains("flutter build windows")
    );
    assert!(
        s.body(Section::Library, cid)?
            .contains("only incidental text")
    );
    assert_eq!(
        post(
            "/clipboard/collect",
            Some(&json!({"title":"No","task":"no-match"}))
        )?
        .0,
        404
    );
    fake.lock().unwrap().next = Some(Payload::text("synthetic captured value".into()));
    let (code, cap) = post("/clipboard/capture", None)?;
    assert_eq!(code, 201);
    assert_eq!(cap["item"]["content"], "synthetic captured value");
    assert_eq!(cap["item"]["type"], "clipboard");
    let shell_paths = vec![
        r"C:\synthetic\report.txt".to_owned(),
        r"C:\synthetic\notes.txt".to_owned(),
    ];
    fake.lock().unwrap().next = Some(Payload {
        body: shell_paths.join("\n"),
        kind: "file".into(),
        formats: vec![(
            clipboard::FILES.into(),
            clipboard::files_bytes(&shell_paths).unwrap(),
        )],
    });
    let (_, files) = post("/clipboard/capture", None)?;
    assert_eq!(files["item"]["title"], "2 items · report.txt");
    assert_eq!(
        files["item"]["tags"],
        json!(["clipboard", "ext:txt", "file", "file-url"])
    );
    assert_eq!(post("/clipboard/capture", None)?.0, 204);
    s.set_setting(crate::clipboard_mode::KEY, "true")?;
    assert_eq!(get("/clipboard/snippets")?.0, 200);
    assert_eq!(get("/clipboard/digest?q=alias")?.0, 200);
    assert_eq!(get("/clipboard/snippets?includeContent=true")?.0, 403);
    assert_eq!(
        post(
            "/clipboard/collect",
            Some(&json!({"title":"Denied","ids":["normal"]}))
        )?
        .0,
        403
    );
    assert_eq!(post("/clipboard/capture", None)?.0, 403);
    assert!(
        post("/clipboard/restore/normal", None)?
            .1
            .get("title")
            .is_none()
    );
    assert_eq!(fake.lock().unwrap().read_count, 3);
    drop(server);
    drop(send);
    ui.join().unwrap();
    Ok(())
}

#[test]
fn independent_switches_recheck_database_permissions_before_clipboard_actions() -> Result<()> {
    use crate::clipboard_mode::Modules;
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    fixture(&store)?;
    store.set_setting(super::super::PERMISSION, "true")?;
    let (send, recv) = async_channel::unbounded();
    for bits in 0..8 {
        let modules = Modules {
            notifications: bits & 1 != 0,
            library: bits & 2 != 0,
            clipboard: bits & 4 != 0,
        };
        modules.save(&store)?;
        let read = Store::reader(dir.path())?;
        let expected = if modules.clipboard { 200 } else { 403 };
        let body = json!({});
        assert_eq!(history::history(&read, &body)?.0, expected);
        assert_eq!(super::super::summary(&read, false)?.0, expected);
        assert_eq!(super::super::summary(&read, true)?.0, expected);
        let (status, insights) = queries::read(&read, "insights", &body)?;
        assert_eq!(status, expected);
        if !modules.library {
            assert!(!insights.to_string().contains("/clipboard/promote"));
        }
        let access = modules.clipboard && modules.library;
        let (status, items) = history::history(&read, &json!({"includeContent": true}))?;
        assert_eq!(status, if access { 200 } else { 403 });
        assert_eq!(items.to_string().contains("flutter build windows"), access);
        if !access {
            assert_eq!(actions::promote(&store, "normal", &body)?.0, 403);
            assert_eq!(actions::collect(&store, &body)?.0, 403);
            assert_eq!(desktop::capture(&store, &body, &send)?.0, 403);
        }
        if !modules.clipboard {
            assert_eq!(
                actions::patch(&store, "normal", &json!({"title":"blocked"}))?.0,
                403
            );
            assert_eq!(
                desktop::restore(&store, "normal", false, &body, &send)?.0,
                403
            );
        }
        assert!(recv.is_empty());
    }
    assert_eq!(
        store.setting(super::super::PERMISSION).as_deref(),
        Some("true")
    );
    assert_eq!(
        store.body(Section::Clipboard, "normal")?,
        "flutter build windows"
    );
    Ok(())
}

#[test]
fn concurrent_patch_merges_tags_and_fallback_history_finds_unindexed_text() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    fixture(&store)?;
    let tx = store.db.unchecked_transaction()?;
    let rid: i64 = tx.query_row(
        "SELECT rid FROM list_cards WHERE section='clip' AND id='normal'",
        [],
        |r| r.get(0),
    )?;
    tx.execute("DELETE FROM search_long WHERE rowid=?", [rid])?;
    tx.execute("DELETE FROM search_short WHERE rowid=?", [rid])?;
    tx.execute("INSERT INTO search_text_pending VALUES(?)", [rid])?;
    tx.commit()?;
    store.set_setting(super::super::PERMISSION, "true")?;
    let (send, _) = async_channel::unbounded();
    let server = Service::start(dir.path(), 0, send)?;
    let port = server.port();
    for q in ["windows", "wi", "w"] {
        let (status, list) = request(port, "GET", &format!("/clipboard/history?q={q}"), None)?;
        assert_eq!(status, 200);
        assert!(
            list["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == "normal")
        );
    }
    for private in ["PRIVATE-BODY-fixture", "PRIVATE-TITLE-fixture"] {
        assert_eq!(
            request(
                port,
                "GET",
                &format!("/clipboard/history?q={private}&includeSensitiveClipboard=true"),
                None
            )?
            .1["counts"]["matched"],
            0
        );
    }
    let workers: Vec<_> = (0..6)
        .map(|n| {
            let d = dir.path().to_owned();
            thread::spawn(move || -> Result<()> {
                let other = Store::open(&d, false)?;
                assert_eq!(
                    actions::patch(&other, "normal", &json!({"tags":[format!("tag{n}")]}))?.0,
                    200
                );
                Ok(())
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap()?;
    }
    let out = request(port, "GET", "/clipboard/snippets?alias=build", None)?.1;
    let tags = out["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "normal")
        .unwrap()["tags"]
        .as_array()
        .unwrap();
    for n in 0..6 {
        assert!(tags.contains(&json!(format!("tag{n}"))));
    }
    Ok(())
}
#[test]
fn original_unicode_token_and_alias_rules_keep_literal_plus_and_distinct_dialects() {
    assert_eq!(
        terms::digest_tokens("a X7 écho 中语 foo-bar"),
        ["x7", "cho", "中语", "foo", "bar"]
    );
    assert_eq!(
        terms::collection_tokens("a X7 écho 中语 foo-bar"),
        ["x7", "écho", "中语", "foo-bar"]
    );
    assert_eq!(
        terms::record_aliases(&[
            " Alias:Build+One ".into(),
            "alias:b%75ild+one".into(),
            "alias:%E4%B8%AD".into(),
            "alias:%FF".into()
        ]),
        ["build+one", "中"]
    );
}

#[test]
fn pending_records_are_unavailable_by_id_or_workflow_token() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path(), false)?;
    fixture(&store)?;
    let db = &store.db;
    let rid = find_record(db, "normal", true)?.unwrap();
    let a = Access {
        allowed: true,
        content: true,
        ..Default::default()
    };
    assert_eq!(record(db, rid, a)?["content"], "flutter build windows");
    db.execute("UPDATE items SET body='later text' WHERE id='normal'", [])?;
    assert_eq!(find_record(db, "normal", true)?, None);
    assert!(record(db, rid, a).is_err());
    for access in [Access::default(), a] {
        queries::visit(
            db,
            access,
            &["later text".into()],
            &["normal".into()],
            |_| panic!("stale record"),
        )?;
    }
    // Alias resolution with no content permission knows only the projected tags.
    db.execute("UPDATE items SET kind='sensitive' WHERE id='normal'", [])?;
    db.execute("DELETE FROM list_pending WHERE id='normal'", [])?;
    let (sender, receiver) = async_channel::unbounded();
    receiver.close();
    assert_eq!(
        desktop::restore(&store, "build", true, &json!({}), &sender)?.0,
        404
    );
    Ok(())
}
