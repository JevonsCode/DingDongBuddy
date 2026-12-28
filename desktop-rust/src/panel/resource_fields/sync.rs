use super::{
    super::{EditorSourceSynced, Page},
    *,
};
use crate::{bridge::library_api::document, store::Store};
use anyhow::{Context as _, Result, ensure};
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::json;
use std::path::Path;
fn sync_existing(
    dir: &Path,
    id: &str,
    url: &str,
    expected_body: &str,
    expected_url: &str,
) -> Result<(String, String, Option<u64>)> {
    ensure!(!url.trim().is_empty(), "请填写更新链接");
    let content = crate::resource_transfer::fetch_online(url)?;
    let store = Store::open(dir, false)?;
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let mut doc = document::get(&tx, id)?.context("该资源已被移除")?;
    ensure!(
        doc["content"] == expected_body && doc["updateURL"].as_str().unwrap_or("") == expected_url,
        "正文或更新链接在下载期间已改变，请重新打开"
    );
    let visible = match doc["type"].as_str() {
        Some("prompt") => content.clone(),
        Some("mcp") => crate::mcp::masked::template(&content)
            .map_err(|_| anyhow::anyhow!("来源未返回有效的 MCP 配置"))?,
        _ => anyhow::bail!("此资源请从 Skill 来源更新"),
    };
    doc["content"] = json!(content);
    doc["updateURL"] = json!(url);
    doc["updatedAt"] = json!(chrono::Utc::now().to_rfc3339());
    document::replace_resource(&tx, &doc)?;
    let revision = crate::store::prompts::read_state(&tx, id)?.map(|v| v.revision);
    tx.commit()?;
    Ok((content, visible, revision))
}
impl Panel {
    pub(in crate::panel) fn sync_resource(&mut self, w: &mut Window, c: &mut Context<Panel>) {
        let (Page::Edit(item), Some(form)) = (&self.page, self.form.as_mut()) else {
            return;
        };
        if form.extra.fetching || item.kind == "skill" {
            return;
        }
        let id = item.id.clone();
        let expected = item.body.clone();
        let expected_url = form.extra.baseline.update_url.clone();
        let entered = form.extra.values(c).update_url;
        if entered.is_empty() {
            self.error = "请填写更新链接".into();
            c.notify();
            return;
        }
        let at_click = form
            .mcp
            .as_ref()
            .map_or_else(|| form.body.read(c).value(), |v| v.signature(c));
        let dir = self.store.dir.clone();
        let current = id.clone();
        let requested = entered.clone();
        form.extra.fetching = true;
        self.error.clear();
        c.notify();
        let job = c
            .background_executor()
            .spawn(async move { sync_existing(&dir, &id, &requested, &expected, &expected_url) });
        c.spawn_in(w, async move |this, aw| {
            let result = job.await;
            let _ = aw.update(|window, app| {
                this.update(app, |s, c| {
                    let (Page::Edit(item), Some(form)) = (&mut s.page, s.form.as_mut()) else {
                        return;
                    };
                    if item.id != current {
                        return;
                    }
                    form.extra.fetching = false;
                    match result {
                        Err(e) => s.error = e.to_string(),
                        Ok((raw, visible, revision)) => {
                            item.body = raw;
                            form.extra.baseline.update_url = entered.clone();
                            let is_current = form
                                .mcp
                                .as_ref()
                                .map_or_else(|| form.body.read(c).value(), |v| v.signature(c))
                                == at_click;
                            let restored = if item.kind == "mcp" {
                                Some(super::mcp::McpForm::new(&visible, true, window, c))
                            } else {
                                None
                            };
                            let signature = restored.as_ref().map_or_else(
                                || SharedString::from(visible.clone()),
                                |form| form.signature(c),
                            );
                            if is_current {
                                form.body
                                    .update(c, |v, c| v.set_value(visible.clone(), window, c));
                                if let Some(replacement) = restored {
                                    form.mcp = Some(replacement);
                                }
                            }
                            if let (Some(number), Some(options)) = (revision, &s.prompt_options) {
                                options.update(c, |v, c| v.adopt_source_revision(number, c));
                            }
                            let event = EditorSourceSynced {
                                title: None,
                                visible: signature,
                                link: entered,
                            };
                            if !s.embedded_editor
                                && let Some(baseline) = s.dialog.baseline.as_mut()
                            {
                                event.apply(baseline);
                            }
                            c.emit(event);
                            s.changed(c);
                        }
                    }
                    c.notify()
                })
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    use super::{Store, document, sync_existing};
    use anyhow::Result;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    #[test]
    fn source_update_validates_late_conflicts_and_keeps_mcp_values_out_of_user_facing_text()
    -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path(), false)?;
        let server = TcpListener::bind("127.0.0.1:0")?;
        let link = format!("http://{}/fixture", server.local_addr()?);
        let raw = r#"{"mcpServers":{"qa":{"type":"http","url":"https://example.invalid/service","headers":{"Authorization":"Bearer PRIVATE_FIXTURE"}}}}"#;
        let job = std::thread::spawn(move || -> std::io::Result<()> {
            for _ in 0..2 {
                let (mut conn, _) = server.accept()?;
                let mut line = String::new();
                BufReader::new(conn.try_clone()?).read_line(&mut line)?;
                assert!(line.starts_with("GET /fixture "));
                write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    raw.len(),
                    raw
                )?;
            }
            Ok(())
        });
        let now = chrono::Utc::now().to_rfc3339();
        let doc = json!({"type":"mcp","id":"sync","title":"更新","content":"{}","createdAt":now,"updatedAt":now,"scope":{"agents":["fixture"]}});
        document::insert_resource(&store.db, &doc)?;
        assert!(sync_existing(tmp.path(), "sync", &link, "stale", "").is_err());
        assert_eq!(document::get(&store.db, "sync")?.unwrap()["content"], "{}");
        let (saved, visible, _) = sync_existing(tmp.path(), "sync", &link, "{}", "")?;
        assert_eq!(saved, raw);
        assert!(!visible.contains("PRIVATE_FIXTURE"));
        let done = document::get(&store.db, "sync")?.unwrap();
        assert_eq!(done["scope"], doc["scope"]);
        assert_eq!(done["updateURL"], link);
        job.join().unwrap()?;
        Ok(())
    }
}
