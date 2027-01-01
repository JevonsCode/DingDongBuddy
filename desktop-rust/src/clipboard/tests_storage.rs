use super::*;
use crate::store::{Section, Store};
#[test]
fn pictures_are_deduplicated_by_pixels_payload_and_survive_archiving() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path(), false).unwrap();
    let input = include_bytes!("../../assets/dingdong.png");
    let photo = Payload {
        body: "剪贴板图片".into(),
        kind: "image".into(),
        formats: vec![(PNG.into(), input.to_vec())],
    };
    s.capture_payload(&photo, "本机甲").unwrap();
    s.capture_payload(&photo, "本机乙").unwrap();
    let rows = s.list(Section::Clipboard, "", "image", 50).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.copies, 2);
    assert_eq!(s.sources().unwrap().len(), 2);
    let thumb = s.thumbnail(row).unwrap().unwrap();
    let size = image::load_from_memory(&thumb).unwrap();
    assert!(size.width() <= 112 && size.height() <= 112);
    s.assign_groups(row, &["截图".into()]).unwrap();
    s.remove(Section::Clipboard, &row.id).unwrap();
    let archive = s
        .list(Section::Clipboard, "", ":group:截图", 1)
        .unwrap()
        .remove(0);
    assert_eq!(s.formats(&archive).unwrap()[0].1, input);
    assert_eq!(s.thumbnail(&archive).unwrap().unwrap(), thumb);
    assert!(s.picture(&archive).unwrap().is_some());
}
#[test]
fn duplicate_text_uses_latest_formats_and_source_without_affecting_archive() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path(), false).unwrap();
    let mut rich = Payload::text("a".into());
    rich.formats.push((HTML.into(), b"<b>a</b>".into()));
    s.capture_payload(&rich, "机甲").unwrap();
    let row = s.list(Section::Clipboard, "", "", 1).unwrap().remove(0);
    s.assign_groups(&row, &["保留格式".into()]).unwrap();
    s.capture_payload(&Payload::text("a".into()), "机乙")
        .unwrap();
    assert!(s.formats(&row).unwrap().is_empty());
    let saved = s.list(Section::Archive, "", "", 1).unwrap().remove(0);
    assert_eq!(&s.formats(&saved).unwrap()[0].1, b"<b>a</b>");
}
#[test]
fn full_history_search_and_copy_sort_cross_the_page_boundary() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path(), false).unwrap();
    for i in 0..120 {
        s.capture_payload(&Payload::text(format!("记录 {i:03}")), "本机")
            .unwrap();
    }
    let first = Payload::text("记录 000".into());
    s.capture_payload(&first, "第二台").unwrap();
    assert_eq!(
        s.list(Section::Clipboard, "005", "", 50).unwrap()[0].body,
        "记录 005"
    );
    assert_eq!(s.list(Section::Clipboard, "", "", 51).unwrap().len(), 51);
    assert_eq!(
        s.filtered_list(Section::Clipboard, "", "", "第二台", true, 50)
            .unwrap()[0]
            .copies,
        2
    );
}

#[test]
fn mixed_group_restore_keeps_the_selected_body_and_its_own_formats() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let store = Store::open(folder.path(), false)?;
    let tx = store.db.unchecked_transaction()?;
    for (section, text) in [("clip", "History"), ("archive", "Archive")] {
        tx.execute(
            r#"INSERT INTO items VALUES(?1,'same','text','Title',?2,'["Work"]','QA',7,0,1,1)"#,
            (section, text),
        )?;
        tx.execute(
            "INSERT INTO clipboard_formats VALUES(?1,'same',?2,?3)",
            (section, HTML, format!("<b>{text}</b>").as_bytes()),
        )?;
    }
    crate::store::refresh_search(&tx)?;
    tx.commit()?;
    let rows = store.list(Section::Clipboard, "", ":group:Work", 2)?;
    assert_eq!(rows.len(), 2);
    for row in &rows {
        let expected = match row.section {
            Section::Clipboard => "History",
            Section::Archive => "Archive",
            Section::Library => panic!("unexpected resource"),
        };
        let rich = restore_payload(&store, row, false)?;
        assert_eq!(rich.body, expected);
        assert_eq!(
            rich.formats,
            vec![(HTML.to_owned(), format!("<b>{expected}</b>").into_bytes())]
        );
        let plain = restore_payload(&store, row, true)?;
        assert_eq!(plain.body, expected);
        assert!(plain.formats.is_empty());
    }
    Ok(())
}

#[test]
fn restore_uses_one_snapshot_and_rejects_a_changed_type_or_version() -> Result<()> {
    let d = tempfile::tempdir()?;
    let store = Store::open(d.path(), false)?;
    let mut rich = Payload::text("original".into());
    rich.formats
        .push((HTML.into(), b"<b>original</b>".to_vec()));
    store.capture_payload(&rich, "example")?;
    let item = store.list(Section::Clipboard, "", "", 1)?.remove(0);
    let normal = restore_payload(&store, &item, false)?;
    assert_eq!(normal.formats, rich.formats);
    assert_eq!(normal.body, rich.body);
    assert!(restore_payload(&store, &item, true)?.formats.is_empty());
    store.flip(item.section, &item.id)?;
    assert_eq!(restore_payload(&store, &item, true)?.body, "original");
    store.db.execute(
        "UPDATE items SET kind='sensitive',body='private' WHERE id=?1",
        [&item.id],
    )?;
    assert!(restore_payload(&store, &item, false).is_err());
    store.db.execute(
        "UPDATE items SET kind=?2, updated=updated+1 WHERE id=?1",
        (&item.id, &item.kind),
    )?;
    assert!(restore_payload(&store, &item, true).is_err());
    store.remove(item.section, &item.id)?;
    assert!(restore_payload(&store, &item, false).is_err());
    Ok(())
}
#[test]
fn picture_preview_rejects_stale_private_or_broken_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path(), false)?;
    let input = include_bytes!("../../assets/dingdong.png");
    store.capture_payload(
        &Payload {
            body: "剪贴板图片".into(),
            kind: "image".into(),
            formats: vec![(PNG.into(), input.to_vec())],
        },
        "test",
    )?;
    let item = store.list(Section::Clipboard, "", "image", 1)?.remove(0);
    let reader = Store::reader(dir.path())?;
    let pic = reader.picture(&item)?.unwrap();
    assert!(pic.width().max(pic.height()) <= 1280);
    let mut stale = item.clone();
    stale.updated += 1;
    assert!(reader.picture(&stale)?.is_none());
    store.db.execute(
        "UPDATE clipboard_formats SET data=x'1234' WHERE id=?",
        [&item.id],
    )?;
    assert!(reader.picture(&item).is_err());
    store.db.execute(
        "UPDATE clipboard_formats SET data=?1 WHERE id=?2",
        (&input[..], &item.id),
    )?;
    store.db.execute(
        r#"UPDATE item_meta SET tags='["SeNsItIvE"]' WHERE id=?"#,
        [&item.id],
    )?;
    store
        .db
        .execute("DELETE FROM list_pending WHERE id=?", [&item.id])?;
    assert!(reader.picture(&item)?.is_none());
    store.remove(Section::Clipboard, &item.id)?;
    assert!(reader.picture(&item)?.is_none());
    Ok(())
}
