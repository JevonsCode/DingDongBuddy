use super::*;
use tempfile::tempdir;

fn setup(folder: &Path) {
    let db = Connection::open(folder.join("clipboard-history.sqlite")).unwrap();
    db.execute_batch("
      CREATE TABLE ZCLIPBOARDRECORD(ZID TEXT,ZTITLE TEXT,ZCONTENT TEXT,ZGROUP TEXT,ZSOURCE TEXT,ZTAGSDATA BLOB,ZHTMLDATA BLOB,ZRTFDATA BLOB,ZCOPYCOUNT INTEGER,ZUPDATEDAT REAL,ZPINNED INTEGER);
      CREATE TABLE ZCLIPBOARDARCHIVE(ZID TEXT,ZSOURCECLIPBOARDID TEXT,ZCONTENT TEXT,ZGROUP TEXT,ZUPDATEDAT REAL,ZARCHIVEDAT REAL);
      INSERT INTO ZCLIPBOARDRECORD VALUES ('one','Ångström','Alpha%_ 你好','旧分组','[\"设备甲\",\"设备乙\"]',CAST('[\"code\",\"香蕉\"]' AS BLOB),X'3C623E',X'FF0102',4,1.125,1);
      INSERT INTO ZCLIPBOARDRECORD VALUES ('two','Two','same','[\"设计\",\"项目\"]','设备丙',NULL,NULL,NULL,1,5.0,0);
      INSERT INTO ZCLIPBOARDRECORD VALUES ('three','Three','same','[]','设备丙',NULL,NULL,NULL,2,6.0,0);
      INSERT INTO ZCLIPBOARDARCHIVE VALUES ('saved','two','旧快照','[\"设计\",\"项目\"]',4.0,5.0);").unwrap();
    std::fs::write(folder.join("resource-library.json"),r#"[{"id":"r","type":"skill","title":"Writing","content":"full skill","group":"写作","tags":["评审"],"scope":{"projects":["work"]},"variants":[{"client":"claude","value":"x"}],"updatedAt":"2026-01-02T03:04:05Z"}]"#).unwrap();
}
#[test]
fn imports_both_formats_preserves_independent_snapshots_and_never_resurrects() {
    let input = tempdir().unwrap();
    setup(input.path());
    let original = std::fs::read(input.path().join("clipboard-history.sqlite")).unwrap();
    let dest = tempdir().unwrap();
    let mut s = Store::open(dest.path(), false).unwrap();
    let report = import(&mut s, input.path()).unwrap();
    assert_eq!(
        report,
        Imported {
            history: 3,
            archives: 2,
            resources: 1,
            activities: 0,
            skipped: 0,
            ..Default::default()
        }
    );
    let history = s.list(Section::Clipboard, "ångström", "", 100).unwrap();
    assert_eq!(history.len(), 1);
    let one = &history[0];
    assert!(one.pinned);
    assert_eq!(one.updated, 978_307_201_125);
    assert_eq!(one.copies, 4);
    assert!(one.groups.is_empty());
    assert_eq!(s.editable_groups(one).unwrap(), ["旧分组"]);
    assert_eq!(
        s.filtered_list(Section::Clipboard, "%_", "code", "设备乙", true, 50)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(s.list(Section::Clipboard, "香蕉", "", 1).unwrap().len(), 1);
    assert_eq!(s.list(Section::Clipboard, "same", "", 50).unwrap().len(), 2);
    let group = s.list(Section::Clipboard, "", ":group:设计", 50).unwrap();
    assert_eq!(group.len(), 1);
    assert_eq!(group[0].section, Section::Archive);
    assert_eq!(group[0].body, "旧快照");
    assert_eq!(s.sources().unwrap().len(), 3);
    let blob: Vec<u8>=s.db.query_row("SELECT data FROM clipboard_formats WHERE section='archive' AND id='ARCHIVE-one' AND format='Rich Text Format'",[],|r|r.get(0)).unwrap();
    assert_eq!(blob, [255, 1, 2]);
    let doc: String =
        s.db.query_row(
            "SELECT document FROM item_meta WHERE section='library' AND id='r'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let doc: Value = serde_json::from_str(&doc).unwrap();
    assert_eq!(doc["scope"]["projects"][0], "work");
    assert_eq!(doc["variants"][0]["client"], "claude");
    s.flip(Section::Library, "r").unwrap();
    s.remove(Section::Clipboard, "one").unwrap();
    assert_eq!(
        s.body(Section::Archive, "ARCHIVE-one").unwrap(),
        "Alpha%_ 你好"
    );
    assert_eq!(
        import(&mut s, input.path()).unwrap(),
        Imported {
            skipped: 5,
            ..Default::default()
        }
    );
    assert!(s.body(Section::Clipboard, "one").is_err());
    assert!(!s.list(Section::Library, "", "", 5).unwrap()[0].enabled);
    assert_eq!(
        std::fs::read(input.path().join("clipboard-history.sqlite")).unwrap(),
        original
    );
}
#[test]
fn invalid_library_rolls_back_all_inputs_and_markers() {
    let input = tempdir().unwrap();
    setup(input.path());
    let target = tempdir().unwrap();
    let mut s = Store::open(target.path(), false).unwrap();
    std::fs::write(
        input.path().join("resource-library.json"),
        r#"[{"id":"r","type":"prompt","content":"ok"},{"title":"broken"}]"#,
    )
    .unwrap();
    assert!(import(&mut s, input.path()).is_err());
    for table in ["items", "imported", "clipboard_formats", "item_meta"] {
        assert_eq!(
            s.db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        )
    }
    std::fs::write(input.path().join("resource-library.json"), "[]").unwrap();
    assert_eq!(import(&mut s, input.path()).unwrap().history, 3);
}
#[test]
fn group_edits_preserve_saved_contents_after_source_removal() {
    let dest = tempdir().unwrap();
    let s = Store::open(dest.path(), false).unwrap();
    s.capture("记录", "text", "本机").unwrap();
    let i = s.list(Section::Clipboard, "", "", 1).unwrap().remove(0);
    s.assign_groups(&i, &["笔记".into(), "设计".into()])
        .unwrap();
    let archive = s
        .list(Section::Clipboard, "", ":group:设计", 5)
        .unwrap()
        .remove(0);
    assert_eq!(archive.body, "记录");
    s.remove(Section::Clipboard, &i.id).unwrap();
    s.assign_groups(&archive, &["长期".into()]).unwrap();
    assert_eq!(s.list(Section::Archive, "", "", 5).unwrap().len(), 1);
    assert_eq!(
        s.list(Section::Clipboard, "", ":group:长期", 5).unwrap()[0].id,
        archive.id
    );
    s.assign_groups(&archive, &[]).unwrap();
    assert!(s.list(Section::Archive, "", "", 5).unwrap().is_empty());
}
