use super::*;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess};

pub(super) fn import(tx: &Transaction<'_>, path: &Path, report: &mut Imported) -> Result<()> {
    tx.execute_batch("CREATE TEMP TABLE legacy_activity_tally(stream INTEGER NOT NULL,stamp INTEGER NOT NULL,total INTEGER NOT NULL,PRIMARY KEY(stream,stamp));")?;
    let mut decoder = serde_json::Deserializer::from_reader(BufReader::new(File::open(path)?));
    decoder
        .deserialize_map(History { tx, report })
        .context("旧版动态文件无效")?;
    decoder.end()?;
    Ok(())
}
struct History<'a, 'db> {
    tx: &'a Transaction<'db>,
    report: &'a mut Imported,
}
struct Entries<'a, 'db> {
    tx: &'a Transaction<'db>,
    report: &'a mut Imported,
}
impl<'de> Visitor<'de> for History<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("旧版动态历史")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut version = None;
        let mut entries = false;
        let mut times = false;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "version" => version = Some(map.next_value::<u32>()?),
                "completionTimes" => {
                    if times {
                        return Err(A::Error::custom("重复的完成时间列表"));
                    }
                    map.next_value_seed(Times(self.tx))?;
                    times = true;
                }
                "activities" => {
                    if entries {
                        return Err(A::Error::custom("重复的动态列表"));
                    }
                    map.next_value_seed(Entries {
                        tx: self.tx,
                        report: self.report,
                    })?;
                    entries = true;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        if !entries || !matches!(version, Some(1 | 2)) {
            return Err(A::Error::custom("不支持的旧版动态格式"));
        }
        merge_tally(self.tx, times).map_err(A::Error::custom)?;
        Ok(())
    }
}
impl<'de> DeserializeSeed<'de> for Entries<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_seq(self)
    }
}
impl<'de> Visitor<'de> for Entries<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("动态数组")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while let Some(record) = seq.next_element::<Value>()? {
            write(self.tx, record, self.report).map_err(A::Error::custom)?;
        }
        Ok(())
    }
}
struct Times<'a, 'db>(&'a Transaction<'db>);
impl<'de> DeserializeSeed<'de> for Times<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<(), D::Error> {
        d.deserialize_seq(self)
    }
}
impl<'de> Visitor<'de> for Times<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("完成时间列表")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while let Some(value) = seq.next_element::<Value>()? {
            if let Some(time) = value
                .as_str()
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            {
                tally(self.0, true, time.timestamp_millis()).map_err(A::Error::custom)?;
            }
        }
        Ok(())
    }
}
fn tally(tx: &Transaction<'_>, times: bool, stamp: i64) -> Result<()> {
    tx.prepare_cached("INSERT INTO legacy_activity_tally VALUES(?1,?2,1) ON CONFLICT(stream,stamp) DO UPDATE SET total=total+1")?.execute((times,stamp))?;
    Ok(())
}
fn merge_tally(tx: &Transaction<'_>, times: bool) -> Result<()> {
    tx.execute("INSERT INTO activity_legacy_counts SELECT s.stamp,s.total-coalesce(i.total,0) FROM legacy_activity_tally s LEFT JOIN activity_count_imported i USING(stamp) WHERE stream=? AND s.total>coalesce(i.total,0)
        ON CONFLICT(stamp) DO UPDATE SET total=total+excluded.total",[times])?;
    tx.execute("INSERT INTO activity_count_imported SELECT stamp,total FROM legacy_activity_tally WHERE stream=?
        ON CONFLICT(stamp) DO UPDATE SET total=max(total,excluded.total)",[times])?;
    tx.execute_batch("DROP TABLE legacy_activity_tally;")?;
    Ok(())
}
fn write(tx: &Transaction<'_>, mut record: Value, report: &mut Imported) -> Result<()> {
    let field = |key: &str| record[key].as_str().unwrap_or("");
    let old_id = field("id");
    ensure!(!old_id.is_empty(), "旧动态缺少 ID");
    let stamp = DateTime::parse_from_rfc3339(field("completedAt"))
        .context("动态完成时间无效")?
        .timestamp_millis();
    tally(tx, false, stamp)?;
    if tx.execute(
        "INSERT OR IGNORE INTO imported(section,id) VALUES('activity',?)",
        [old_id],
    )? == 0
    {
        report.skipped += 1;
        return Ok(());
    }
    if report
        .activity_capacity
        .is_some_and(|cap| report.activities >= cap)
    {
        tx.execute(
            "DELETE FROM imported WHERE section='activity' AND id=?",
            [old_id],
        )?;
        report.deferred_activity += 1;
        return Ok(());
    }
    let source = field("source");
    let message = field("message");
    ensure!(
        record["message"].is_string() && !source.is_empty(),
        "动态缺少来源或消息"
    );
    let id = crate::store::activity_policy::next_id(tx)?;
    tx.execute(
        "INSERT INTO activity(id,source,message,stamp,seen) VALUES(?1,?2,?3,?4,?5)",
        params![id, source, message, stamp, record["unseen"] != true],
    )?;
    let target = &record["conversationTarget"];
    let kind = if field("notificationKind") == "attention" {
        "attention"
    } else {
        "completion"
    };
    let reminder = record["reminder"]["id"].as_str().unwrap_or(kind);
    tx.execute("INSERT INTO reminder_events(id,delivery_key,kind,detail,reminder_id,conversation,workspace,client,created)
        VALUES(?1,NULL,?2,?3,?4,?5,?6,?7,?8)",params![id,kind,field("detail"),reminder,
        target["conversationId"].as_str().unwrap_or(""),target["workspacePath"].as_str().unwrap_or(""),target["client"].as_str().unwrap_or(""),stamp])?;
    let repeats = record["repeatCount"].as_i64().unwrap_or(1).max(1);
    if let Some(map) = record.as_object_mut() {
        for key in ["message", "detail", "source", "completedAt"] {
            map.remove(key);
        }
    }
    tx.execute(
        "INSERT INTO activity_context VALUES(?1,?2,?3)",
        params![id, record.to_string(), repeats],
    )?;
    report.activities += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_old_history_lazily_and_preserves_order_details_and_tombstones() -> Result<()> {
        let src = tempfile::tempdir()?;
        let dest = tempfile::tempdir()?;
        let mut store = Store::open(dest.path(), false)?;
        let path = src.path().join("agent-activity.json");
        let old = json!({"version":2,"activities":[
            {"id":"b","completedAt":"2026-05-13T10:00:03Z","source":"Codex","message":"新通知","unseen":true,"detail":"保留详情","repeatCount":3,"reminder":{"id":"release","name":"版本发布"},"notificationKind":"attention","pinned":true},
            {"id":"a","completedAt":"2026-05-12T10:00:00Z","source":"Cursor","message":"旧通知","unseen":false}
        ]});
        std::fs::write(&path, old.to_string())?;
        assert_eq!(super::super::import(&mut store, src.path())?.activities, 2);
        let recent = store.activity_page(None, 1)?;
        assert_eq!(
            (&recent[0].summary, recent[0].repeats, recent[0].seen),
            (&"新通知".to_string(), 3, false)
        );
        assert_eq!(recent[0].topic, "版本发布");
        assert_eq!(store.activity_detail(recent[0].id)?, "新通知\n\n保留详情");
        let next = store.activity_page(Some((recent[0].stamp, recent[0].id)), 1)?;
        assert_eq!(next[0].summary, "旧通知");
        store
            .db
            .execute("DELETE FROM activity WHERE id=?", [recent[0].id])?;
        let again = super::super::import(&mut store, src.path())?;
        assert_eq!((again.activities, again.skipped), (0, 2));
        assert_eq!(store.activity_page(None, 5)?.len(), 1);
        Ok(())
    }
}
