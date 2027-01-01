use crate::{
    classify,
    store::{Section, Store, refresh_search},
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use dingdong_device_link::host::{self, Phone};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

impl Store {
    /// Phone text is history. Only the user's explicit paste action writes the system clipboard.
    pub(crate) fn receive_phone_text(
        &self,
        phone: &Phone,
        request: Option<&str>,
        text: &str,
        title: Option<&str>,
    ) -> Result<bool> {
        ensure!(
            text.len() <= host::MAX_TEXT && !text.trim().is_empty(),
            "手机文本长度无效"
        );
        let tx = Transaction::new_unchecked(&self.db, rusqlite::TransactionBehavior::Immediate)?;
        if !crate::clipboard_mode::Modules::read(&tx)?.clipboard
            || !host::accept_once(&tx, phone, request)?
        {
            return Ok(false);
        }
        let kind = classify::classify(text);
        let safe_title = if kind == "sensitive" {
            classify::title(text)
        } else {
            title
                .map(str::to_owned)
                .unwrap_or_else(|| classify::title(text))
        };
        let source = format!("来自 {}", phone.name);
        let id = self.new_id()?;
        let now = Utc::now();
        tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated) VALUES('clip',?1,?2,?3,?4,'[]',?5,?6)",
           params![id,kind,safe_title,text,source,now.timestamp_millis()])?;
        tx.execute("INSERT INTO item_meta(section,id,sources,tags,document) VALUES('clip',?1,json_array(?2),json_array('手机',?4),json_object('createdAt',?3))",
           params![id,source,now.to_rfc3339_opts(SecondsFormat::Millis,true),format!("device-origin:{}",phone.id)])?;
        super::retention::trim(&tx, now.timestamp_millis())?;
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn phone_item(&self, section: Section, id: &str) -> Result<Value> {
        ensure!(
            matches!(section, Section::Clipboard | Section::Archive),
            "仅支持剪贴板条目"
        );
        let sql = format!(
            "SELECT c.kind,c.title,c.updated,coalesce(json_extract(m.document,'$.createdAt'),''),c.source,m.sources,
               CASE WHEN c.kind NOT IN ('sensitive','image','file') AND length(CAST(i.body AS BLOB))<=?3 THEN i.body END
             FROM list_cards c JOIN items i USING(section,id) LEFT JOIN item_meta m USING(section,id)
             WHERE c.section=?1 AND c.id=?2 AND {} AND {}",
            Self::CLIP_PROJECTION_READY,
            Self::CURRENT_CLIP_CARD
        );
        let result = self
            .db
            .prepare_cached(&sql)?
            .query_row(params![section.key(), id, host::MAX_TEXT as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })
            .optional()?
            .context("记录已被更改或删除，请重新打开")?;
        let (kind, title, updated, created, source, sources, body) = result;
        if matches!(kind.as_str(), "file" | "image") {
            bail!("此条目需要文件传输");
        }
        let updated = DateTime::<Utc>::from_timestamp_millis(updated)
            .context("条目时间无效")?
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let sources = sources
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| {
                if source.is_empty() {
                    Vec::new()
                } else {
                    vec![source]
                }
            });
        let sensitive = kind == "sensitive";
        let mut out = json!({"id":id,"kind":kind,"title":title,"sources":sources,"sensitive":sensitive,
            "createdAt":if DateTime::parse_from_rfc3339(&created).is_ok(){&created}else{&updated},"updatedAt":updated});
        if !sensitive {
            out["content"] = json!(body.context("手机文本上限为 128 KiB")?);
        }
        Ok(out)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use dingdong_device_link::wire::Pairing;
    #[test]
    fn received_text_is_atomic_searchable_and_private_items_keep_only_safe_metadata() -> Result<()>
    {
        let folder = tempfile::tempdir()?;
        let mut store = Store::open(folder.path(), false)?;
        host::initialize(&store.db)?;
        let pair = Pairing::new("host", "测试电脑", &url::Url::parse("http://127.0.0.1")?)?;
        let phone = Phone::from_hello(
            &json!({"type":"hello","device":{"id":"p","name":"测试设备","kind":"phone"}}),
            &pair,
            None,
        )?;
        let tx = store.db.transaction()?;
        host::bind(&tx, &phone, &pair)?;
        tx.commit()?;
        assert!(store.receive_phone_text(
            &phone,
            Some("first"),
            "  independent fixture\n",
            None
        )?);
        assert!(!store.receive_phone_text(&phone, Some("first"), "retry", None)?);
        let row = store
            .list(Section::Clipboard, "independent", "", 5)?
            .remove(0);
        assert_eq!(
            store.phone_item(Section::Clipboard, &row.id)?["content"],
            "  independent fixture\n"
        );
        assert!(store.receive_phone_text(
            &phone,
            Some("second"),
            "password=synthetic-private-value",
            Some("unsafe incoming title")
        )?);
        let private_id: String =
            store
                .db
                .query_row("SELECT id FROM items WHERE kind='sensitive'", [], |r| {
                    r.get(0)
                })?;
        let item = store.phone_item(Section::Clipboard, &private_id)?;
        assert_eq!(item["sensitive"], true);
        assert!(item.get("content").is_none());
        assert!(
            !item.to_string().contains("synthetic-private")
                && !item.to_string().contains("unsafe incoming title")
        );
        Ok(())
    }
}
