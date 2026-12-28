use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
const ALLOWED_EXTENSIONS: &[&str] = &[
    "md", "markdown", "txt", "json", "yaml", "yml", "toml", "swift", "js", "ts", "tsx", "jsx",
    "py", "rb", "go", "rs", "java", "kt", "sh", "zsh", "sql", "html", "css", "dart",
];

const MAX_BYTES_PREFIX: usize = 64 * 1024;
const MAX_SUMMARY_CHARS: usize = 300;
const MAX_FILES: usize = 40;

fn expand(raw: &str) -> PathBuf {
    let text = raw.trim();
    if text == "~" || text.starts_with("~/") {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        if let Some(home) = home {
            return PathBuf::from(home).join(text.strip_prefix("~/").unwrap_or(""));
        }
    }
    PathBuf::from(text)
}
pub(super) fn display_path(path: &Path) -> String {
    let p = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(tail) = p.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{tail}");
        }
        if let Some(tail) = p.strip_prefix(r"\\?\") {
            return tail.to_owned();
        }
    }
    p.into_owned()
}
pub(super) fn plain(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}
fn summary(parent: &Path, name: &str, len: u64) -> String {
    let Ok(file) = crate::skill_packages::open_selected_file(parent, name) else {
        return String::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_BYTES_PREFIX as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return String::new();
    }
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s,
        Err(e) if e.error_len().is_none() && len > bytes.len() as u64 => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return String::new(),
    };
    let mut collapsed = String::new();
    let mut count = 0;
    for line in text
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if count > 0 {
            if count == MAX_SUMMARY_CHARS {
                collapsed.push_str("...");
                return collapsed;
            }
            collapsed.push(' ');
            count += 1;
        }
        for ch in line.chars() {
            if count + ch.len_utf16() > MAX_SUMMARY_CHARS {
                collapsed.push_str("...");
                return collapsed;
            }
            collapsed.push(ch);
            count += ch.len_utf16();
        }
    }
    if len > bytes.len() as u64 && count == MAX_SUMMARY_CHARS {
        collapsed.push_str("...");
    }
    collapsed
}
pub(super) fn index(q: &Value) -> Result<(u16, Value)> {
    let raw = q
        .get("root")
        .or_else(|| q.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if raw.is_empty() {
        return Ok((
            400,
            json!({"status":"error","message":"root or path is required"}),
        ));
    }
    let root = std::path::absolute(expand(raw))?;
    let Ok(_pins) = crate::skill_packages::pin_selected_directory(&root) else {
        return Ok((
            400,
            json!({"status":"error","message":"Knowledge root is not a directory"}),
        ));
    };
    let root = root.canonicalize()?;
    let mut stack = vec![(
        crate::skill_packages::pin_selected_directory(&root)?,
        fs::read_dir(&root)?,
    )];
    let mut entries = Vec::new();
    let mut skipped = 0;
    let mut truncated = false;
    let limit = q["limit"]
        .as_str()
        .and_then(|v| v.parse::<i64>().ok())
        .or_else(|| q["limit"].as_i64())
        .unwrap_or(MAX_FILES as i64)
        .clamp(1, MAX_FILES as i64) as usize;
    while let Some((_, iterator)) = stack.last_mut() {
        let Some(entry) = iterator.next() else {
            stack.pop();
            continue;
        };
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !plain(&meta) {
            continue;
        }
        if meta.is_dir() {
            if let Ok(pins) = crate::skill_packages::pin_selected_directory(&path)
                && let Ok(dir) = fs::read_dir(&path)
            {
                stack.push((pins, dir));
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        if !path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ALLOWED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        {
            skipped += 1;
            continue;
        }
        if entries.len() >= limit {
            truncated = true;
            break;
        }
        let Ok(relative) = path.strip_prefix(&root) else {
            continue;
        };
        let mut doc = json!({"path":display_path(&path),"name":name,"relativePath":relative.to_string_lossy(),"byteCount":meta.len(),"summary":summary(path.parent().unwrap_or(&root),&name,meta.len())});
        if let Ok(modified) = meta.modified() {
            doc["modifiedAt"] = json!(DateTime::<Utc>::from(modified).to_rfc3339());
        }
        entries.push(doc);
    }
    entries.sort_by(|a, b| a["relativePath"].as_str().cmp(&b["relativePath"].as_str()));
    Ok((
        200,
        json!({"status":"ok","root":display_path(&root),"files":entries,"scannedCount":entries.len(),"skippedCount":skipped,"truncated":truncated}),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexes_only_selected_text_files_and_truncates() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        fs::create_dir(d.join(".private")).unwrap();
        fs::write(d.join(".private/hidden.md"), "hidden").unwrap();
        fs::write(d.join("one.md"), "   甲乙 \r\n  \n丙  ").unwrap();
        fs::write(d.join("skip.bin"), "ignored").unwrap();
        let (_, r) = index(&json!({"path":d,"limit":"40"})).unwrap();
        assert_eq!(r["files"][0]["summary"], "甲乙 丙");
        assert_eq!(r["scannedCount"], 1);
        assert_eq!(r["skippedCount"], 1);
        assert_eq!(r["truncated"], false);
        fs::write(d.join("two.rs"), "x".repeat(300_000)).unwrap();
        let (_, r) = index(&json!({"root":d,"limit":"1"})).unwrap();
        assert_eq!(r["scannedCount"], 1);
        assert_eq!(r["truncated"], true);
        let (_, r) = index(&json!({"root":d})).unwrap();
        assert_eq!(r["files"][1]["summary"].as_str().unwrap().len(), 303);
        assert_eq!(index(&json!({})).unwrap().0, 400);
    }
}
