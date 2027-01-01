mod delivery;
use super::*;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};
use tempfile::tempdir;
fn send(port: u16, verb: &str, path: &str, payload: Option<&Value>) -> Result<(u16, Value)> {
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(Duration::from_secs(12)))?;
    let data = payload.map(Value::to_string).unwrap_or_default();
    write!(
        s,
        "{verb} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        data.len(),
        data
    )?;
    s.flush()?;
    let mut raw = String::new();
    s.read_to_string(&mut raw)?;
    let (h, d) = raw.split_once("\r\n\r\n").context("HTTP headers")?;
    Ok((
        h.split_whitespace().nth(1).context("status")?.parse()?,
        serde_json::from_str(d)?,
    ))
}
#[test]
fn real_loopback_resource_creation_scope_fts_and_history() -> Result<()> {
    let d = tempdir()?;
    let store = Store::open(d.path(), false)?;
    let (tx, events) = async_channel::unbounded();
    let service = crate::bridge::transport::Service::start(d.path(), 0, tx)?;
    let port = service.port();
    let (c, g) = send(
        port,
        "POST",
        "/library/trigger-groups/upsert",
        Some(&json!({"name":"qa-scope","source":"QA-Client"})),
    )?;
    assert_eq!(c, 201, "{g}");
    let gid = g["group"]["id"].as_str().context("group id")?;
    let (c, new) = send(
        port,
        "POST",
        "/library",
        Some(
            &json!({"type":"prompt","title":"Test","content":"fixture 中文🌟","tags":["受控"],"triggerGroupIds":[gid]}),
        ),
    )?;
    assert_eq!(c, 201, "{new}");
    let id = new["item"]["id"].as_str().context("new id")?;
    let (code, list) = send(port, "GET", "/library?q=fixture", None)?;
    assert_eq!(code, 200, "{list}");
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert!(list["items"][0].get("content").is_none());
    assert_eq!(
        list["items"][0]["contentCharacterCount"],
        "fixture 中文🌟".encode_utf16().count()
    );
    assert_eq!(
        send(
            port,
            "GET",
            &format!("/library/{id}?mode=full&source=other"),
            None
        )?
        .0,
        404
    );
    let (code, summary) = send(
        port,
        "GET",
        &format!("/library/{id}?source=other&trackUsage=true"),
        None,
    )?;
    assert_eq!(code, 200);
    assert_eq!(summary["item"], list["items"][0]);
    let (c, item) = send(
        port,
        "GET",
        &format!("/library/{id}?mode=full&source=QA-Client&trackUsage=true"),
        None,
    )?;
    assert_eq!(c, 200);
    assert_eq!(item["item"]["content"], "fixture 中文🌟");
    assert_eq!(item["item"]["usageCount"], 1);
    let (c, changed) = send(
        port,
        "PATCH",
        &format!("/library/{id}"),
        Some(&json!({"content":"second revision"})),
    )?;
    assert_eq!(c, 200, "{changed}");
    assert_eq!(store.prompt_version(id, 1)?.body, "fixture 中文🌟");
    assert_eq!(store.prompt_version(id, 2)?.body, "second revision");
    let (c, duplicate) = send(
        port,
        "POST",
        "/library/trigger-groups/upsert",
        Some(&json!({"name":"QA-SCOPE","source":"Other"})),
    )?;
    assert_eq!(c, 200, "{duplicate}");
    assert_eq!(duplicate["group"]["id"], gid);
    assert_eq!(
        send(
            port,
            "GET",
            &format!("/library/{id}?mode=full&source=QA-Client"),
            None
        )?
        .0,
        404
    );
    let (c, detached) = send(
        port,
        "DELETE",
        &format!("/library/trigger-groups/{gid}"),
        None,
    )?;
    assert_eq!(c, 200);
    assert_eq!(detached["detachedResourceCount"], 1);
    let (c, closed) = send(port, "GET", &format!("/library/{id}"), None)?;
    assert_eq!(c, 200);
    assert_eq!(closed["item"]["enabled"], false);
    assert_eq!(
        send(port, "POST", "/library/seed-defaults", Some(&json!({})))?.1["inserted"],
        1
    );
    assert_eq!(
        send(port, "POST", "/library/seed-defaults", Some(&json!({})))?.1["skipped"],
        1
    );
    assert_eq!(
        send(port, "GET", "/library/groups?type=prompt", None)?.1["groups"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        send(port, "DELETE", &format!("/library/{id}"), None)?.0,
        200
    );
    assert_eq!(send(port, "GET", &format!("/library/{id}"), None)?.0, 404);
    assert!(events.try_recv().is_ok());
    Ok(())
}
#[test]
fn scoped_mcp_raw_access_requires_explicit_full_and_nonsensitive_listing() -> Result<()> {
    let d = tempdir()?;
    let store = Store::open(d.path(), false)?;
    let (tx, _rx) = async_channel::unbounded();
    let service = crate::bridge::transport::Service::start(d.path(), 0, tx)?;
    let port = service.port();
    let marker = "QA_SYNTHETIC_PRIVATE_MARKER";
    let body = json!({"mcpServers":{"qa":{"command":"qa-local","args":[marker]}}}).to_string();
    let (c, item) = send(
        port,
        "POST",
        "/library",
        Some(&json!({"type":"mcp","title":"QA service","content":body})),
    )?;
    assert_eq!(c, 201, "{item}");
    let id = item["item"]["id"].as_str().context("id")?;
    let (_, summary) = send(port, "GET", &format!("/library/{id}"), None)?;
    assert!(!summary.to_string().contains(marker));
    assert_eq!(
        send(port, "GET", &format!("/library?q={marker}"), None)?.1["items"],
        json!([])
    );
    assert_eq!(
        send(
            port,
            "GET",
            &format!("/library/{id}?mode=full&expectedType=mcp"),
            None
        )?
        .1["item"]["content"],
        body
    );
    assert_eq!(
        send(
            port,
            "PATCH",
            &format!("/library/{id}"),
            Some(&json!({"enabled":false}))
        )?
        .0,
        200
    );
    assert_eq!(
        send(port, "GET", &format!("/library/{id}?mode=full"), None)?.0,
        404
    );
    assert_eq!(store.count(crate::store::Section::Clipboard)?, 0);
    Ok(())
}
#[test]
fn bridge_usage_is_visible_in_the_api_without_changing_content_or_counting_edits() -> Result<()> {
    let root = tempdir()?;
    let store = Store::open(root.path(), false)?;
    let (tx, events) = async_channel::unbounded();
    let service = crate::bridge::transport::Service::start(root.path(), 0, tx)?;
    let port = service.port();
    let create = |title: &str, active: bool| -> Result<String> {
        let (status, r) = send(
            port,
            "POST",
            "/library",
            Some(
                &json!({"title":title,"type":"prompt","activation":"always","enabled":active,"content":"quick sample"}),
            ),
        )?;
        assert_eq!(status, 201, "{r}");
        Ok(r["item"]["id"].as_str().unwrap().to_string())
    };
    let id = create("Selected", true)?;
    let other = create("Disabled", false)?;
    let path = format!("/library/{id}");
    let get = || -> Result<Value> { Ok(send(port, "GET", &path, None)?.1["item"].clone()) };
    let initial = get()?;
    while events.try_recv().is_ok() {}
    let disabled = format!("/library/{other}");
    let original = send(port, "GET", &disabled, None)?;
    assert_eq!(original.0, 200);
    assert_eq!(
        send(port, "GET", &format!("{disabled}?trackUsage=true"), None)?,
        original
    );
    assert_eq!(send(port, "GET", &disabled, None)?, original);
    assert!(events.try_recv().is_err());
    let mut req = json!({"source":"Codex","acceptDelta":true});
    let (status, r) = send(port, "POST", "/agent/bridge", Some(&req))?;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["active"]["prompts"][0]["id"], id);
    assert!(matches!(events.try_recv(), Ok(Event::Resources)));
    req["knownHash"] = r["hash"].clone();
    let (_, again) = send(port, "POST", "/agent/bridge", Some(&req))?;
    assert_eq!(again["unchanged"], true);
    let after = get()?;
    assert_eq!(after["usageCount"], 2);
    assert_eq!(after["updatedAt"], initial["updatedAt"]);
    assert!(after["lastUsedAt"].is_string());
    assert_eq!(
        send(port, "GET", &format!("/library/{other}"), None)?.1["item"]["usageCount"],
        0
    );
    assert_eq!(
        send(port, "GET", "/library?q=Selected", None)?.1["items"][0],
        after
    );
    let (status, updated) = send(port, "PATCH", &path, Some(&json!({"title":"Changed"})))?;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["item"]["usageCount"], 2);
    assert_eq!(
        send(port, "GET", &format!("{path}?trackUsage=true"), None)?.1["item"]["usageCount"],
        3
    );
    assert_eq!(get()?["usageCount"], 3);
    assert_eq!(document::get(&store.db, &id)?.unwrap()["usageCount"], 1);
    drop(service);
    drop(store);
    let reopened = Store::open(root.path(), false)?;
    assert_eq!(
        crate::store::usage::one(&reopened.db, &id)?
            .unwrap()
            .offered,
        3
    );
    reopened
        .db
        .execute("DELETE FROM items WHERE section='library' AND id=?1", [id])?;
    assert_eq!(
        reopened
            .db
            .query_row("SELECT count(*) FROM resource_offers", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    Ok(())
}
