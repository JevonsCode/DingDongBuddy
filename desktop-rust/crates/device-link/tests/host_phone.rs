use anyhow::Result;
use dingdong_device_link::{
    host::{self, Incoming, Phone},
    wire::Pairing,
};
use rusqlite::{Connection, params};
use serde_json::json;

#[test]
fn original_mobile_contract_and_text_limits() -> Result<()> {
    let pair = Pairing::new("computer", "Windows", &url::Url::parse("http://127.0.0.1")?)?;
    let hello = json!({"type":"hello","device":{"id":"companion-1","name":"测试手机","kind":"phone","platform":"android"}});
    let phone = Phone::from_hello(&hello, &pair, None)?;
    assert_eq!(phone.name, "测试手机");
    assert!(Phone::from_hello(&hello, &pair, Some("other")).is_err());
    let mut impostor = hello.clone();
    impostor["device"]["kind"] = json!("computer");
    assert!(Phone::from_hello(&impostor, &pair, None).is_err());
    let accepted = json!({"type":"clipboard.create","requestId":"r1","content":"  测试文本\n"});
    assert!(matches!(
        host::incoming(&accepted)?,
        Incoming::Text {
            request: Some("r1"),
            content: "  测试文本\n",
            ..
        }
    ));
    let over = json!({"type":"clipboard.create","requestId":"r2","content":"字".repeat(host::MAX_TEXT/3+1)});
    assert!(
        matches!(host::incoming(&over)?,Incoming::TooLarge(reason) if reason["requestId"]=="r2")
    );
    assert_eq!(host::welcome(&pair)["host"]["id"], "computer");
    Ok(())
}

#[cfg(windows)]
#[test]
fn credentials_history_and_receive_are_bound_to_the_paired_phone() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch("PRAGMA foreign_keys=on")?;
    host::initialize(&db)?;
    let pair = Pairing::new(
        "host",
        "测试电脑",
        &url::Url::parse("http://127.0.0.1:19001")?,
    )?;
    let phone = Phone::from_hello(
        &json!({"type":"hello","device":{"id":"phone-a","name":"测试手机"}}),
        &pair,
        None,
    )?;
    let tx = db.transaction()?;
    host::bind(&tx, &phone, &pair)?;
    tx.commit()?;
    let stored: Vec<u8> = db.query_row("SELECT credential FROM phone_devices", [], |r| r.get(0))?;
    let private = serde_json::to_value(&pair)?;
    assert!(
        !stored
            .windows(43)
            .any(|bytes| bytes == private["secret"].as_str().unwrap().as_bytes())
    );
    assert_eq!(host::credential(&db, &phone)?.room, pair.room);
    let tx = db.transaction()?;
    assert!(host::accept_once(&tx, &phone, Some("request-a"))?);
    tx.rollback()?;
    let tx = db.transaction()?;
    assert!(host::accept_once(&tx, &phone, Some("request-a"))?);
    assert!(!host::accept_once(&tx, &phone, Some("request-a"))?);
    for n in 0..60 {
        host::remember_share(&tx, "phone-a", "clip", &n.to_string())?;
    }
    host::remember_share(&tx, "phone-a", "clip", "11")?;
    tx.commit()?;
    let shares = host::snapshot_ids(&db, "phone-a")?;
    assert_eq!(shares.len(), 50);
    assert_eq!(shares.first().unwrap().1, "10");
    assert_eq!(shares.last().unwrap().1, "11");
    assert!(host::snapshot_ids(&db, "another")?.is_empty());
    host::pause(&db, "phone-a", true)?;
    let tx = db.transaction()?;
    assert!(host::accept_once(&tx, &phone, Some("next")).is_err());
    tx.rollback()?;
    assert!(host::phones(&db)?[0].paused);
    host::forget(&db, "phone-a")?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM phone_inbox", params![], |r| r
            .get::<_, i64>(0))?,
        0
    );
    assert!(host::snapshot_ids(&db, "phone-a")?.is_empty());
    Ok(())
}
