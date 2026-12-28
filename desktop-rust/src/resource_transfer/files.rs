use super::format::{Candidate, parse_bundle, portable};
use crate::store::{Store, resources};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufWriter, Read, Write},
    path::Path,
    time::Duration,
};
use tempfile::NamedTempFile;
use url::Url;
pub(super) const MAX_BYTES: usize = 32 * 1024 * 1024;
const ONLINE_BYTES: usize = 100 * 1024;

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}
// The only file paths opened by this module come from the native selection dialog.
fn selected_path(path: &Path, allow_new: bool) -> Result<()> {
    ensure!(path.is_absolute(), "请选择绝对文件路径");
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("无法识别文件名")?;
    ensure!(!name.contains(':'), "不支持备用数据流");
    for component in path.ancestors() {
        match fs::symlink_metadata(component) {
            Ok(meta) => {
                ensure!(!link(&meta), "不支持链接或重解析点");
                if component == path {
                    ensure!(meta.is_file(), "请选择普通文件")
                } else {
                    ensure!(meta.is_dir(), "父路径不是文件夹")
                }
            }
            Err(e)
                if allow_new && component == path && e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => bail!("无法读取所选路径"),
        }
    }
    Ok(())
}
pub(super) fn read_file(path: &Path) -> Result<Vec<Candidate>> {
    selected_path(path, false)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let file = options.open(path).context("无法读取资源包")?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && !link(&meta), "请选择普通 JSON 文件");
    ensure!(meta.len() <= MAX_BYTES as u64, "资源包超过 32 MiB");
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .context("读取资源包失败")?;
    ensure!(data.len() <= MAX_BYTES, "资源包超过 32 MiB");
    let mut candidates = parse_bundle(&data)?;
    super::recovery::selected_package(path, &data, &mut candidates)?;
    Ok(candidates)
}
const ROWS:&str=" FROM items i LEFT JOIN item_meta m USING(section,id)
 WHERE i.section='library' AND i.kind IN ('prompt','skill','mcp','knowledge') AND (?1 IS NULL OR i.id IN (SELECT value FROM json_each(?1)))
 ORDER BY coalesce(json_extract(m.document,'$.sortOrder'),9223372036854775807),i.updated DESC,i.id";
pub(crate) fn projected(row: &rusqlite::Row<'_>) -> Result<Value> {
    let kind: &str = row.get_ref(1)?.as_str()?;
    let metadata = row.get_ref(8)?;
    let mut doc: Value = serde_json::from_str(metadata.as_str()?)?;
    ensure!(doc.is_object(), "资源元数据无效");
    let labels: Vec<String> = serde_json::from_str(row.get_ref(4)?.as_str()?)?;
    let stamp: i64 = row.get(5)?;
    let updated = DateTime::<Utc>::from_timestamp_millis(stamp)
        .context("资源更新时间无效")?
        .to_rfc3339();
    for (key, index) in [("id", 0), ("type", 1), ("title", 2), ("content", 3)] {
        doc[key] = json!(row.get_ref(index)?.as_str()?);
    }
    doc["pinned"] = json!(row.get::<_, bool>(6)?);
    doc["enabled"] = json!(row.get::<_, bool>(7)?);
    if doc["updatedAt"]
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_none_or(|time| time.timestamp_millis() != stamp)
    {
        doc["updatedAt"] = json!(updated);
    }
    if doc["createdAt"].as_str().is_none() {
        doc["createdAt"] = doc["updatedAt"].clone();
    }
    if doc["group"].as_str().is_none() {
        let default = match kind {
            "skill" => "Skills",
            "mcp" => "MCP",
            "knowledge" => "Knowledge",
            _ => "Prompts",
        };
        doc["group"] = json!(labels.first().map(String::as_str).unwrap_or(default));
    }
    if !doc["tags"].is_array() {
        let meta_tags: Vec<String> = serde_json::from_str(row.get_ref(9)?.as_str()?)?;
        doc["tags"] = if meta_tags.is_empty() {
            json!(
                labels
                    .iter()
                    .filter(|s| doc["group"].as_str() != Some(s.as_str()))
                    .collect::<Vec<_>>()
            )
        } else {
            json!(meta_tags)
        };
    }
    if row.get::<_, bool>(10)? {
        doc["requiresRuleReview"] = json!(true);
    }
    Ok(doc)
}
pub(super) fn export(store: &Store, ids: Option<&[String]>, path: &Path) -> Result<usize> {
    selected_path(path, true)?;
    let parent = path.parent().context("缺少导出目录")?;
    ensure!(
        !parent
            .canonicalize()?
            .starts_with(store.dir.canonicalize()?),
        "导出文件不能写入应用数据目录"
    );
    write_export(store, ids, path, MAX_BYTES as u64)
}
pub(super) fn write_export(
    store: &Store,
    ids: Option<&[String]>,
    path: &Path,
    limit: u64,
) -> Result<usize> {
    selected_path(path, true)?;
    let parent = path.parent().context("缺少导出目录")?;
    let selected = ids.map(serde_json::to_string).transpose()?;
    let tx = store.db.unchecked_transaction()?;
    let groups = resources::groups(&tx)?;
    let mut temp = NamedTempFile::new_in(parent).context("无法创建临时导出文件")?;
    let total;
    {
        let mut stream = BufWriter::new(temp.as_file_mut());
        write!(
            stream,
            "{{\"service\":\"DingDongBuddy\",\"schemaVersion\":2,\"generatedAt\":"
        )?;
        serde_json::to_writer(&mut stream, &Utc::now().to_rfc3339())?;
        stream.write_all(b",\"selectedIds\":[")?;
        let mut ids = tx.prepare(&format!("SELECT i.id{ROWS}"))?;
        let mut id_rows = ids.query(params![&selected])?;
        let mut count = 0;
        while let Some(row) = id_rows.next()? {
            if count > 0 {
                stream.write_all(b",")?;
            }
            serde_json::to_writer(&mut stream, row.get_ref(0)?.as_str()?)?;
            count += 1;
        }
        total = count;
        stream.write_all(b"],\"items\":[")?;
        let mut q=tx.prepare(&format!("SELECT i.id,i.kind,i.title,i.body,i.groups,i.updated,i.pinned,i.enabled,coalesce(json_remove(m.document,'$.content'),'{{}}'),coalesce(m.tags,'[]'),
            EXISTS(SELECT 1 FROM managed_skill_heads h WHERE h.id=i.id AND h.bindings<>'null'){ROWS}"))?;
        let mut rows = q.query(params![&selected])?;
        let mut first = true;
        while let Some(row) = rows.next()? {
            let item = portable(&projected(row)?, &groups)?;
            if !first {
                stream.write_all(b",")?;
            }
            serde_json::to_writer(&mut stream, &item)?;
            first = false;
        }
        stream.write_all(b"]}\n")?;
        stream.flush()?;
    }
    ensure!(
        temp.as_file().metadata()?.len() <= limit,
        "资源包超过 {} MiB，请减少所选条目",
        limit / (1024 * 1024)
    );
    tx.commit()?;
    temp.as_file().sync_all().context("写入导出文件失败")?;
    selected_path(path, true)?;
    temp.persist(path)
        .map_err(|_| anyhow::anyhow!("保存导出文件失败"))?;
    Ok(total)
}
fn checked_url(mut url: Url) -> Result<Url> {
    ensure!(
        url.has_host() && url.username().is_empty() && url.password().is_none(),
        "在线来源地址无效或含凭据"
    );
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        url.scheme() == "https" || url.scheme() == "http" && local,
        "在线来源仅支持 HTTPS 或回环 HTTP"
    );
    if url.host_str() == Some("github.com") {
        let parts: Vec<&str> = url.path_segments().into_iter().flatten().collect();
        ensure!(
            parts.len() >= 5 && matches!(parts[2], "blob" | "tree"),
            "请选择 GitHub 文件或 Skill 文件夹"
        );
        let mut file = parts[4..].join("/");
        if parts[2] == "tree"
            && !file.to_ascii_lowercase().ends_with("/skill.md")
            && !file.eq_ignore_ascii_case("skill.md")
        {
            file = file.trim_end_matches('/').to_owned() + "/SKILL.md";
        }
        url = Url::parse(&format!(
            "https://raw.githubusercontent.com/{}/{}/{}/{}",
            parts[0], parts[1], parts[3], file
        ))?;
    }
    Ok(url)
}
pub(crate) fn fetch_online(input: &str) -> Result<String> {
    let mut url = checked_url(Url::parse(input).map_err(|_| anyhow::anyhow!("在线来源地址无效"))?)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    for attempt in 0..=5 {
        let mut response = agent
            .get(url.as_str())
            .call()
            .map_err(|_| anyhow::anyhow!("在线资源请求失败，请检查来源后重试"))?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            ensure!(attempt < 5, "在线资源重定向过多");
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .context("重定向地址无效")?;
            url = checked_url(url.join(location).context("重定向地址无效")?)?;
            continue;
        }
        ensure!(response.status().is_success(), "在线来源返回 HTTP {status}");
        let mut body = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(ONLINE_BYTES as u64 + 1)
            .read_to_end(&mut body)
            .context("读取在线资源失败")?;
        ensure!(body.len() <= ONLINE_BYTES, "在线资源超过 100 KiB");
        let content = String::from_utf8(body).context("在线正文不是 UTF-8 文本")?;
        ensure!(!content.trim().is_empty(), "在线正文为空");
        return Ok(content);
    }
    bail!("在线资源重定向过多")
}
