mod activity;
mod clip_organization;
pub(crate) mod managed_skills;
mod presentation;
mod reminder_profiles;
mod shortcuts;
use crate::{
    classify,
    store::{Section, Store},
};
use anyhow::{Context, Result, ensure};
use chrono::DateTime;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior, params,
    types::ValueRef,
};
use serde::de::{Deserializer as _, Error as _, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use std::{fmt, fs::File, io::BufReader, path::Path};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Imported {
    pub(crate) device_links: usize,
    pub(crate) device_identity: bool,
    pub(crate) device_warning: Option<String>,
    pub adapter_files: usize,
    pub reminder_count: usize,
    pub reminder_audio_count: usize,
    pub reminder_warnings: Vec<String>,
    pub presentation_count: usize,
    pub presentation_warnings: Vec<String>,
    pub shortcut_count: usize,
    pub shortcut_warnings: Vec<String>,
    pub shortcut_global_written: bool,
    pub shortcut_workspaces_written: bool,
    pub history: usize,
    pub clip_group_count: usize,
    pub clip_rule_count: usize,
    pub clip_warnings: Vec<String>,
    pub archives: usize,
    pub resources: usize,
    pub skill_packages: usize,
    pub skill_warnings: Vec<String>,
    pub unavailable_skills: usize,
    pub activities: usize,
    pub token_days: usize,
    pub token_warning: Option<String>,
    pub skipped: usize,
}
impl fmt::Display for Imported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "已导入 {} 条历史、{} 条归档和 {} 项资源，跳过 {} 条已有记录。",
            self.history, self.archives, self.resources, self.skipped
        )?;
        if self.token_days > 0 {
            write!(f, " 已导入 {} 条 Token 用量统计。", self.token_days)?;
        }
        if self.adapter_files > 0 {
            write!(
                f,
                " 另导入 {} 份 Agent 适配器和历史文件。",
                self.adapter_files
            )?;
        }
        if self.device_links > 0 {
            write!(f, " 已恢复 {} 台已配对设备。", self.device_links)?;
        }
        if let Some(warning) = &self.device_warning {
            write!(f, " {warning}")?;
        }
        if let Some(error) = &self.token_warning {
            write!(f, " Token 用量导入失败：{error}")?;
        }
        if self.reminder_count + self.reminder_audio_count > 0 {
            write!(
                f,
                " 另导入 {} 项提醒和 {} 个铃声。",
                self.reminder_count, self.reminder_audio_count
            )?;
        }
        for warning in &self.reminder_warnings {
            write!(f, " {warning}")?;
        }
        if self.shortcut_count > 0 {
            write!(f, " 另导入 {} 项快捷键设置。", self.shortcut_count)?;
        }
        for w in &self.shortcut_warnings {
            write!(f, " {w}")?;
        }
        if self.presentation_count > 0 {
            write!(f, " 另导入 {} 项显示和提醒偏好。", self.presentation_count)?;
        }
        for warning in &self.presentation_warnings {
            write!(f, " {warning}")?;
        }
        if self.clip_group_count + self.clip_rule_count > 0 {
            write!(
                f,
                " 另导入 {} 个剪贴板分组和 {} 条分类规则。",
                self.clip_group_count, self.clip_rule_count
            )?;
        }
        for warning in &self.clip_warnings {
            write!(f, " {warning}")?;
        }
        if self.activities > 0 {
            write!(f, " 另导入 {} 条动态。", self.activities)?;
        }
        if self.skill_packages > 0 {
            write!(f, " 已导入 {} 个完整 Skill 包。", self.skill_packages)?;
        }
        if self.unavailable_skills > 0 {
            write!(
                f,
                " 有 {} 个 Skill 包需要检查。{}",
                self.unavailable_skills,
                self.skill_warnings.join("；")
            )?;
        }
        Ok(())
    }
}
pub fn import(store: &mut Store, folder: &Path) -> Result<Imported> {
    let absolute = std::path::absolute(folder)?;
    let folder = absolute.as_path();
    let _selected = crate::skill_packages::pin_selected_directory(folder)?;

    let clips = folder.join("clipboard-history.sqlite");
    let library = folder.join("resource-library.json");
    let feed = folder.join("agent-activity.json");
    ensure!(
        clips.is_file()
            || library.is_file()
            || feed.is_file()
            || folder.join("token-usage.sqlite").is_file()
            || clip_organization::present(folder)
            || shortcuts::present(folder)
            || folder.join(crate::devices::legacy::FILE).is_file()
            || crate::agent_adapters::legacy_present(folder),
        "所选目录中未找到旧版剪贴板、资源库、动态、快捷键或适配器设置"
    );
    let tx = store
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut report = Imported::default();
    crate::store::resources::import_groups(&tx, &folder.join("trigger-groups.json"))?;
    if feed.is_file() {
        activity::import(&tx, &feed, &mut report)?;
    }
    if clips.is_file() {
        let mut db = Connection::open_with_flags(
            &clips,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let snapshot = db.transaction()?;
        let has = |name: &str| -> rusqlite::Result<bool> {
            snapshot.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
                [name],
                |r| r.get(0),
            )
        };
        ensure!(has("ZCLIPBOARDRECORD")?, "无法识别剪贴板数据库");
        if has("ZCLIPBOARDARCHIVE")? {
            read_clips(&snapshot, &tx, Section::Archive, folder, &mut report)?;
        }
        read_clips(&snapshot, &tx, Section::Clipboard, folder, &mut report)?;
        snapshot.commit()?;
    }
    if library.is_file() {
        let reader = BufReader::new(crate::skill_packages::open_selected_child(
            folder,
            "resource-library.json",
        )?);
        let mut decoder = serde_json::Deserializer::from_reader(reader);
        decoder
            .deserialize_seq(Resources {
                tx: &tx,
                profile: &store.dir,
                selected: folder,
                report: &mut report,
            })
            .context("资源库格式无效")?;
        decoder.end()?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO settings VALUES('preview1-seeded','true')",
        [],
    )?;
    clip_organization::read(&tx, folder, &mut report)?;
    shortcuts::read(&tx, folder, &store.dir, &mut report)?;
    crate::devices::legacy::read(&tx, folder, &mut report)?;
    crate::store::activity_policy::trim(
        &tx,
        crate::store::activity_policy::Policy::read(&tx)?.items,
        chrono::Utc::now().timestamp_millis(),
    )?;
    crate::store::refresh_search(&tx)?;
    let adapters = if crate::agent_adapters::legacy_present(folder) {
        Some(
            crate::agent_adapters::Repository::for_profile(&store.dir)?
                .import_legacy(&tx, folder)?,
        )
    } else {
        None
    };
    tx.commit()?;
    if let Some(files) = adapters {
        report.adapter_files = files.commit();
    }
    match crate::manager_tokens::import_legacy(&store.dir, folder) {
        Ok(changed) => report.token_days = changed.unwrap_or(0),
        Err(error) => report.token_warning = Some(error.to_string()),
    }
    Ok(report)
}

// Import markers outlive deleted records so retrying never restores a user deletion.
fn claim(tx: &Transaction<'_>, section: Section, id: &str) -> Result<bool> {
    ensure!(!id.trim().is_empty(), "旧记录缺少 ID");
    let first = tx.execute(
        "INSERT OR IGNORE INTO imported(section,id) VALUES(?1,?2)",
        params![section.key(), id],
    )? != 0;
    let occupied: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM items WHERE section=?1 AND id=?2)",
        params![section.key(), id],
        |r| r.get(0),
    )?;
    Ok(first && !occupied)
}
fn names(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    let entries: Vec<String> = serde_json::from_str::<Vec<Value>>(raw)
        .map(|values| {
            values
                .into_iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_else(|_| vec![raw.to_owned()]);
    let mut names = Vec::new();
    for s in entries {
        let s = s.trim();
        if !s.is_empty() && !names.iter().any(|n| n == s) {
            names.push(s.to_owned());
        }
    }
    names
}
fn custom_group(name: &str) -> bool {
    !matches!(
        name.to_ascii_lowercase().as_str(),
        "clipboard"
            | "code"
            | "commands"
            | "email"
            | "files"
            | "images"
            | "json"
            | "paths"
            | "sensitive"
            | "urls"
    )
}
fn field<'a>(row: &'a Row<'_>, name: &str) -> Result<ValueRef<'a>> {
    match row.as_ref().column_index(name) {
        Ok(i) => Ok(row.get_ref(i)?),
        Err(rusqlite::Error::InvalidColumnName(_)) => Ok(ValueRef::Null),
        Err(e) => Err(e.into()),
    }
}
fn text<'a>(r: &'a Row<'_>, key: &str) -> Result<&'a str> {
    let v = field(r, key)?;
    if v == ValueRef::Null {
        return Ok("");
    }
    Ok(v.as_str()?)
}
fn integer(r: &Row<'_>, key: &str, default: i64) -> Result<i64> {
    let v = field(r, key)?;
    Ok(if v == ValueRef::Null {
        default
    } else {
        v.as_i64()?
    })
}
fn apple_ms(r: &Row<'_>, key: &str) -> Result<i64> {
    let seconds = match field(r, key)? {
        ValueRef::Null => 0.0,
        ValueRef::Integer(n) => n as f64,
        ValueRef::Real(n) => n,
        _ => anyhow::bail!("无效的旧版时间字段 {key}"),
    };
    Ok(((seconds + 978_307_200.0) * 1000.0).round() as i64)
}
fn clip_kind<'a>(tags: &'a [String], content: &str) -> &'a str {
    if tags
        .iter()
        .any(|value| value.eq_ignore_ascii_case("sensitive"))
        || classify::private_title(content).is_some()
    {
        return "sensitive";
    }
    for s in tags {
        match s.to_ascii_lowercase().as_str() {
            "image" | "images" => return "image",
            "file" | "files" | "file-url" => return "file",
            "url" | "urls" => return "url",
            "json" => return "json",
            "code" => return "code",
            "command" | "commands" => return "command",
            "path" | "paths" => return "path",
            "email" => return "email",
            _ => {}
        }
    }
    classify::classify(content)
}
fn read_clips(
    source: &Connection,
    tx: &Transaction<'_>,
    section: Section,
    folder: &Path,
    report: &mut Imported,
) -> Result<()> {
    let sql = if section == Section::Archive {
        "SELECT * FROM ZCLIPBOARDARCHIVE"
    } else {
        "SELECT * FROM ZCLIPBOARDRECORD"
    };
    let mut stmt = source.prepare(sql)?;
    for key in ["ZID", "ZCONTENT"] {
        stmt.column_index(key).context("旧版剪贴板缺少必要字段")?;
    }
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id = text(row, "ZID")?;
        if !claim(tx, section, id)? {
            report.skipped += 1;
            continue;
        }
        let body = text(row, "ZCONTENT")?;
        let title = text(row, "ZTITLE")?;
        let sources = names(text(row, "ZSOURCE")?);
        let groups = names(text(row, "ZGROUP")?);
        let tags = match field(row, "ZTAGSDATA")? {
            ValueRef::Blob(b) | ValueRef::Text(b) if !b.is_empty() => {
                serde_json::from_slice::<Vec<String>>(b).context("无效的剪贴板标签")?
            }
            _ => Vec::new(),
        };
        let kind = clip_kind(&tags, body);
        let display = if kind == "sensitive" {
            classify::private_title(body)
                .unwrap_or("敏感内容")
                .to_owned()
        } else if title.is_empty() {
            classify::title(body)
        } else {
            title.to_owned()
        };
        let stamp = apple_ms(row, "ZUPDATEDAT")?;
        let primary_groups = if section == Section::Archive {
            groups.clone()
        } else {
            groups
                .iter()
                .filter(|s| !custom_group(s))
                .cloned()
                .collect()
        };
        tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![section.key(),id,kind,display,body,json!(primary_groups).to_string(),sources.join(" · "),stamp,integer(row,"ZPINNED",0)?!=0,integer(row,"ZENABLED",1)?!=0,integer(row,"ZCOPYCOUNT",1)?.clamp(1,u32::MAX as i64)])?;
        let mut document = Map::new();
        for (i, key) in row.as_ref().column_names().enumerate() {
            if matches!(key, "ZCONTENT" | "ZHTMLDATA" | "ZRTFDATA" | "ZTAGSDATA") {
                continue;
            }
            let value = match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(n) => json!(n),
                ValueRef::Text(b) => Value::String(std::str::from_utf8(b)?.to_owned()),
                ValueRef::Blob(b) => json!(b),
            };
            document.insert(key.to_owned(), value);
        }
        let origin = text(row, "ZSOURCECLIPBOARDID")?;
        tx.execute("INSERT INTO item_meta(section,id,document,tags,sources,origin) VALUES(?1,?2,?3,?4,?5,?6)",params![section.key(),id,Value::Object(document).to_string(),json!(tags).to_string(),json!(sources).to_string(),if origin.is_empty(){None}else{Some(origin)}])?;
        for (key, format) in [
            ("ZHTMLDATA", "HTML Format"),
            ("ZRTFDATA", "Rich Text Format"),
        ] {
            if let ValueRef::Blob(data) | ValueRef::Text(data) = field(row, key)?
                && !data.is_empty()
            {
                tx.execute(
                    "INSERT INTO clipboard_formats VALUES(?1,?2,?3,?4)",
                    params![section.key(), id, format, data],
                )?;
            }
        }
        if kind == "file" {
            let paths = body
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>();
            if let Some(bytes) = crate::clipboard::files_bytes(&paths) {
                tx.execute(
                    "INSERT INTO clipboard_formats VALUES(?1,?2,?3,?4)",
                    params![section.key(), id, crate::clipboard::FILES, bytes],
                )?;
            }
        } else if kind == "image" {
            import_picture(tx, folder, section, id, body)?;
        }
        if section == Section::Archive {
            report.archives += 1;
            continue;
        }
        report.history += 1;
        let custom = groups
            .into_iter()
            .filter(|s| custom_group(s))
            .collect::<Vec<_>>();
        if custom.is_empty() {
            continue;
        }
        let existing = tx
            .query_row(
                "SELECT 1 FROM item_meta WHERE section='archive' AND origin=? LIMIT 1",
                [id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        let archive_id = format!("ARCHIVE-{id}");
        if !existing && claim(tx, Section::Archive, &archive_id)? {
            crate::store::save_archive_snapshot(tx, id, &archive_id, &json!(custom).to_string())?;
            report.archives += 1;
        }
    }
    Ok(())
}
fn import_picture(
    tx: &Transaction<'_>,
    folder: &Path,
    section: Section,
    id: &str,
    body: &str,
) -> Result<()> {
    // A record from another machine can point anywhere. Import only the attachment bundled in the selected backup.
    let Some(name) = body
        .lines()
        .next()
        .and_then(|s| s.trim().rsplit(['/', '\u{5c}']).next())
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let Ok(root) = folder.join("Clipboard Images").canonicalize() else {
        return Ok(());
    };
    let Ok(path) = root.join(name).canonicalize() else {
        return Ok(());
    };
    if !path.starts_with(&root) || !path.is_file() || path.metadata()?.len() > 128 * 1024 * 1024 {
        return Ok(());
    }
    let data = std::fs::read(path)?;
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO clipboard_formats VALUES(?1,?2,?3,?4)",
        params![section.key(), id, crate::clipboard::PNG, data],
    )?;
    if let Ok(png) = crate::clipboard::image_preview(crate::clipboard::PNG, &data, 112) {
        tx.execute(
            "INSERT INTO thumbnails VALUES(?1,?2,?3)",
            params![section.key(), id, png],
        )?;
    }
    Ok(())
}
struct Resources<'a, 'db> {
    tx: &'a Transaction<'db>,
    report: &'a mut Imported,
    profile: &'a Path,
    selected: &'a Path,
}
impl<'de> Visitor<'de> for Resources<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a resource array")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while let Some(resource) = seq.next_element::<Value>()? {
            if save_resource(self.tx, &resource).map_err(A::Error::custom)? {
                self.report.resources += 1;
            } else {
                self.report.skipped += 1;
            }
            match managed_skills::attach(self.tx, self.profile, self.selected, &resource)
                .map_err(A::Error::custom)?
            {
                managed_skills::PackageImport::Imported => self.report.skill_packages += 1,
                managed_skills::PackageImport::Unavailable(reason) => {
                    self.report.unavailable_skills += 1;
                    if self.report.skill_warnings.len() < 20 {
                        self.report.skill_warnings.push(format!(
                            "{}：{}",
                            resource["id"].as_str().unwrap_or("?"),
                            reason
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
fn save_resource(tx: &Transaction<'_>, r: &Value) -> Result<bool> {
    let id = r["id"].as_str().context("资源缺少 ID")?;
    if !claim(tx, Section::Library, id)? {
        return Ok(false);
    }
    let kind = r["type"].as_str().context("资源缺少类型")?;
    let body = r["content"].as_str().context("资源缺少内容")?;
    let tags = r["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let mut labels = Vec::new();
    for v in r["group"].as_str().into_iter().chain(tags.iter().copied()) {
        if !v.is_empty() && !labels.contains(&v) {
            labels.push(v);
        }
    }
    let stamp = r["updatedAt"]
        .as_str()
        .or_else(|| r["createdAt"].as_str())
        .map(DateTime::parse_from_rfc3339)
        .transpose()?
        .map(|t| t.timestamp_millis())
        .unwrap_or(0);
    tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies) VALUES('library',?1,?2,?3,?4,?5,?6,?7,?8,?9,1)",
        params![id,kind,r["title"].as_str().unwrap_or(""),body,json!(labels).to_string(),r["source"].as_str().unwrap_or("本地"),stamp,r["pinned"].as_bool().unwrap_or(false),r["enabled"].as_bool().unwrap_or(true)])?;
    tx.execute(
        "INSERT INTO item_meta(section,id,document,tags) VALUES('library',?1,?2,?3)",
        params![id, r.to_string(), json!(tags).to_string()],
    )?;
    Ok(true)
}
#[cfg(test)]
mod tests;
