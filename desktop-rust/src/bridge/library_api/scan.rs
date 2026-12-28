use super::{
    document::{default_group, insert_resource},
    knowledge::{display_path, plain},
};
use crate::{
    skill_packages::{open_selected_file, pin_selected_directory},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
const MAX_ITEMS: usize = 50;
const MAX_PROMPT_CHARS: usize = 20000;
const MAX_PORTABLE_CHARS: usize = 100000;
const KNOWLEDGE_FILE_LIMIT: usize = 30;

const PROMPT_EXTENSIONS: [&str; 3] = [".md", ".markdown", ".txt"];
const MCP_EXTENSIONS: [&str; 4] = [".json", ".toml", ".yaml", ".yml"];
const KNOWLEDGE_EXTENSIONS: [&str; 6] = [".md", ".markdown", ".txt", ".json", ".yaml", ".yml"];
const SKILL_MARKERS: [&str; 2] = ["SKILL.md", "skill.md"];
const MCP_MARKERS: [&str; 3] = ["package.json", "mcp.json", "server.json"];

fn ext(path: &Path, options: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        options
            .iter()
            .any(|option| e.eq_ignore_ascii_case(option.trim_start_matches('.')))
    })
}
fn read(path: &Path, char_limit: usize) -> Result<String> {
    let file = open_selected_file(
        path.parent().context("missing directory")?,
        path.file_name()
            .and_then(|n| n.to_str())
            .context("invalid file name")?,
    )?;
    let budget = char_limit.saturating_mul(4).saturating_add(4);
    let mut b = Vec::new();
    file.take(budget as u64).read_to_end(&mut b)?;
    let text = match std::str::from_utf8(&b) {
        Ok(s) => s,
        Err(e) if e.error_len().is_none() && b.len() == budget => {
            std::str::from_utf8(&b[..e.valid_up_to()])?
        }
        Err(e) => return Err(e.into()),
    };
    let mut units = 0;
    Ok(text
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= char_limit
        })
        .collect())
}
fn first(root: &Path, options: &[&str]) -> Option<PathBuf> {
    options
        .iter()
        .map(|n| root.join(n))
        .find(|p| fs::symlink_metadata(p).is_ok_and(|m| plain(&m) && m.is_file()))
}
pub(super) fn online_name(body: &str) -> Result<String> {
    let normalized = body.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let front = normalized
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---").map(|p| p.0))
        .context("SKILL.md requires YAML frontmatter")?;
    let fields: Value = serde_yaml::from_str(front)?;
    let name = fields["name"].as_str().unwrap_or("").trim();
    let desc = fields["description"].as_str().unwrap_or("").trim();
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name.split('-').all(|p| !p.is_empty()
                && p.bytes()
                    .all(|v| v.is_ascii_lowercase() || v.is_ascii_digit())),
        "Invalid Skill name"
    );
    ensure!(
        !desc.is_empty() && desc.encode_utf16().count() <= 1024,
        "Invalid Skill description"
    );
    Ok(name.to_owned())
}
fn knowledge_dir(path: &Path) -> Result<String> {
    let mut stack = vec![(pin_selected_directory(path)?, fs::read_dir(path)?)];
    let mut files = Vec::new();
    while let Some((_, dir)) = stack.last_mut() {
        let Some(entry) = dir.next() else {
            stack.pop();
            continue;
        };
        let p = entry?.path();
        let m = fs::symlink_metadata(&p)?;
        if !plain(&m) {
            continue;
        }
        if m.is_dir() {
            stack.push((pin_selected_directory(&p)?, fs::read_dir(p)?));
        } else if m.is_file() && ext(&p, &KNOWLEDGE_EXTENSIONS) {
            files.push(p);
            if files.len() >= KNOWLEDGE_FILE_LIMIT {
                break;
            }
        }
    }
    files.sort();
    let mut out = String::new();
    let mut used = 0;
    for f in files {
        let input = read(&f, MAX_PORTABLE_CHARS + 1)?;
        let section = format!("## {}\n\n{}\n\n", f.strip_prefix(path)?.display(), input);
        let n = section.encode_utf16().count();
        if used + n > MAX_PORTABLE_CHARS {
            break;
        }
        out.push_str(&section);
        used += n;
    }
    Ok(out.trim().into())
}
pub(crate) fn portable_file(kind: &str, body: &str) -> Result<Option<String>> {
    if kind == "prompt" {
        return Ok(None);
    }
    let raw = body.trim();
    let raw_path = Path::new(raw);
    if !raw_path.is_absolute() && !raw.starts_with("~/") && !raw.starts_with("~\\") {
        return Ok(None);
    }
    let p = expand(raw)?;
    let meta = fs::symlink_metadata(&p)?;
    ensure!(
        plain(&meta),
        "Resource path must be a regular file or directory"
    );
    if meta.is_file() {
        return read(&p, MAX_PORTABLE_CHARS).map(Some);
    }
    let _pins = pin_selected_directory(&p)?;
    let text = match kind {
        "skill" => read(
            &first(&p, &SKILL_MARKERS).context("No portable Skill file")?,
            MAX_PORTABLE_CHARS,
        )?,
        "mcp" => read(
            &first(&p, &["mcp.json", "server.json", "package.json"])
                .context("No portable MCP file")?,
            MAX_PORTABLE_CHARS,
        )?,
        _ => knowledge_dir(&p)?,
    };
    Ok(Some(text))
}
fn expand(raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim();
    if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .context("Home directory unavailable")?;
        return Ok(PathBuf::from(home).join(trimmed.get(2..).unwrap_or("")));
    }
    Ok(std::path::absolute(trimmed)?)
}
fn make(kind: &str, path: &Path) -> Result<Option<(String, String)>> {
    let m = fs::symlink_metadata(path)?;
    if !plain(&m) {
        return Ok(None);
    }
    let title = path
        .file_stem()
        .and_then(|p| p.to_str())
        .unwrap_or_default()
        .to_string();
    let text = match kind {
        "prompt" if m.is_file() && ext(path, &PROMPT_EXTENSIONS) => read(path, MAX_PROMPT_CHARS)?,
        "skill" if m.is_dir() => {
            let Some(marker) = first(path, &SKILL_MARKERS) else {
                return Ok(None);
            };
            let text = read(&marker, MAX_PORTABLE_CHARS)?;
            return Ok(Some((online_name(&text)?, text)));
        }
        "mcp" if m.is_file() && ext(path, &MCP_EXTENSIONS) => read(path, MAX_PORTABLE_CHARS)?,
        "mcp" if m.is_dir() => {
            let Some(file) = first(path, &MCP_MARKERS) else {
                return Ok(None);
            };
            read(&file, MAX_PORTABLE_CHARS)?
        }
        "knowledge" if m.is_file() && ext(path, &KNOWLEDGE_EXTENSIONS) => {
            read(path, MAX_PORTABLE_CHARS)?
        }
        "knowledge" if m.is_dir() => knowledge_dir(path)?,
        _ => return Ok(None),
    };
    Ok((!text.trim().is_empty()).then_some((title, text)))
}
pub(crate) fn import_path(store: &Store, p: &Value) -> Result<(u16, Value)> {
    let kind = p["type"].as_str().context("Invalid resource type")?;
    let group = default_group(kind).context("clipboard resources cannot be bulk imported")?;
    let raw = p["path"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("path is required")?;
    let root = expand(raw)?;
    let _pins = pin_selected_directory(&root).context("Import path is not a directory")?;
    let mut children = if kind == "skill" && first(&root, &SKILL_MARKERS).is_some() {
        vec![root.clone()]
    } else {
        fs::read_dir(&root)?
            .filter_map(|x| x.ok())
            .filter(|x| !x.file_name().to_string_lossy().starts_with('.'))
            .map(|x| x.path())
            .collect()
    };
    children.sort_by_key(|p| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    });
    let scanned = children.len();
    let limit = p["limit"].as_i64().unwrap_or(30).clamp(1, MAX_ITEMS as i64) as usize;
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let mut known = HashSet::new();
    {
        let mut st =
            tx.prepare_cached("SELECT body FROM items WHERE section='library' AND kind=?1")?;
        let mut rows = st.query([kind])?;
        while let Some(row) = rows.next()? {
            known.insert(crate::resource_transfer::content_key(
                kind,
                row.get_ref(0)?.as_str()?,
            ));
        }
    }
    let mut imported = Vec::new();
    let now = chrono::Utc::now().to_rfc3339();
    for path in children {
        if imported.len() >= limit {
            break;
        }
        let Some((title, body)) = make(kind, &path)? else {
            continue;
        };
        if !known.insert(crate::resource_transfer::content_key(kind, &body)) {
            continue;
        }
        let mut doc = json!({"id":store.new_id()?,"type":kind,"group":p["group"].as_str().filter(|s|!s.trim().is_empty()).unwrap_or(group),"title":title,"content":body,"tags":p.get("tags").cloned().unwrap_or_else(||json!(["imported",kind])),"source":p["source"].as_str().unwrap_or("Library Import"),"createdAt":now,"updatedAt":now});
        if kind == "skill" {
            doc["packagePath"] = json!(display_path(&path));
        }
        imported.push(insert_resource(&tx, &doc)?);
    }
    tx.commit()?;
    Ok((
        200,
        json!({"status":"imported","importedCount":imported.len(),"skippedCount":scanned-imported.len(),"scannedCount":scanned,"items":imported}),
    ))
}
