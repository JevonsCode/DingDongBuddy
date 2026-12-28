//! Only recognized resource files are opened. Scanning never executes tools,
//! writes to the selected folder, or stages unapproved copies in the profile.
use super::*;
use crate::skill_packages::{self, Snapshot, open_selected_file, pin_selected_directory};
use sha2::{Digest, Sha256};
use std::{fs, io::Read};

const MAX_TEXT: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

pub(super) struct FileItem {
    pub key: Key,
    pub kind: Kind,
    pub title: String,
    pub digest: String,
    pub files: usize,
    pub body: String,
}

pub(super) fn check_root(store: &Store, root: &Path) -> Result<()> {
    ensure!(
        root.is_absolute() && root.parent().is_some(),
        "请选择本地文件夹，不能选择整个磁盘"
    );
    pin_selected_directory(root).context("目录不可用，请检查路径和访问权限")?;
    skill_packages::distinct_source(root, &store.dir).context("请选择叮咚数据目录以外的文件夹")?;
    Ok(())
}

pub(super) fn text(path: &Path) -> Result<String> {
    let parent = path.parent().context("缺少文件夹")?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("文件名无效")?;
    let f = open_selected_file(parent, name).context("不能读取文件或链接")?;
    ensure!(f.metadata()?.len() <= MAX_TEXT, "文件超过 4 MB");
    let mut buf = String::new();
    f.take(MAX_TEXT + 1)
        .read_to_string(&mut buf)
        .context("请将文件保存为 UTF-8")?;
    ensure!(
        buf.len() as u64 <= MAX_TEXT && !buf.trim().is_empty() && !buf.contains('\0'),
        "文件过大、为空或含有二进制内容"
    );
    Ok(buf)
}

pub(super) fn digest(kind: Kind, body: &str) -> String {
    if kind == Kind::Tool
        && let Ok(v) = serde_json::from_str::<Value>(body.trim_start_matches('\u{feff}'))
    {
        return format!("{:x}", Sha256::digest(v.to_string()));
    }
    format!("{:x}", Sha256::digest(body.as_bytes()))
}

fn file(root: &Path, rel: &str, kind: Kind) -> Result<Vec<FileItem>> {
    let path = root.join(rel);
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("文件名无效")?;
    let make = |slot: &str, title: &str, body: String| FileItem {
        key: Key::new(rel, slot),
        kind,
        title: title.into(),
        digest: digest(kind, &body),
        files: 1,
        body,
    };
    match kind {
        Kind::Skill => {
            let dir = path.parent().context("缺少 Skill 目录")?;
            let slug = dir
                .file_name()
                .and_then(|s| s.to_str())
                .context("Skill 名称无效")?;
            skill_packages::valid_slug(slug)?;
            let snapshot =
                Snapshot::inspect_selected(dir).context("Skill 包不完整、过大或含不支持的链接")?;
            let body = text(&path)?;
            let (title, _) = crate::store::resources::skill_meta(slug, &body, &Value::Null);
            Ok(vec![FileItem {
                digest: snapshot.digest(),
                files: snapshot.files().len(),
                ..make("", &title, body)
            }])
        }
        Kind::Prompt => Ok(vec![make("", name, text(&path)?)]),
        Kind::Tool => {
            let raw = text(&path)?;
            let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                .context("请检查 MCP JSON 格式")?;
            if let Some(servers) = value.get("mcpServers").or_else(|| value.get("servers")) {
                let map = servers.as_object().context("工具集合需要 JSON 对象")?;
                ensure!(
                    !map.is_empty() && map.len() <= 256,
                    "工具集合应包含 1 至 256 个服务"
                );
                return map
                    .iter()
                    .map(|(key, config)| {
                        let body =
                            serde_json::to_string_pretty(&json!({"mcpServers":{(key):config}}))?;
                        crate::mcp::Server::parse(&body, key)
                            .map_err(|_| anyhow::anyhow!("请检查工具集合中的 MCP 配置"))?;
                        Ok(make(key, key, body))
                    })
                    .collect();
            }
            let server = crate::mcp::Server::parse(&raw, name)
                .map_err(|_| anyhow::anyhow!("请检查 MCP 配置和文件名"))?;
            Ok(vec![make("", &server.name, raw)])
        }
    }
}

pub(super) fn load_one(root: &Path, rel: &str, kind: Kind, member: &str) -> Result<FileItem> {
    file(root, rel, kind)?
        .into_iter()
        .find(|item| item.key.member == member)
        .context("未找到写入的资源")
}

pub(super) fn read(root: &Path, row: &Row) -> Result<FileItem> {
    file(root, &row.key.path, row.kind)?
        .into_iter()
        .find(|f| f.key == row.key && Some(&f.digest) == row.disk.as_ref())
        .context("文件已变化，请重新检查")
}

#[derive(Default)]
pub(super) struct Scan {
    pub rows: Vec<Row>,
    pub count: usize,
}

impl Scan {
    pub fn run(mut self, root: &Path) -> Result<Vec<Row>> {
        let _pins = pin_selected_directory(root)?;
        for entry in fs::read_dir(root)? {
            self.budget()?;
            let item = entry?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            match name.to_lowercase().as_str() {
                "prompts" | "提示词" => self.walk(root, &name, Kind::Prompt, 0)?,
                "tools" | "mcp" | "工具" => self.walk(root, &name, Kind::Tool, 0)?,
                "skills" => self.walk(root, &name, Kind::Skill, 0)?,
                ".mcp.json" | "mcp.json" | "tools.json" => self.add(root, &name, Kind::Tool),
                _ if !name.starts_with('.')
                    && item.file_type()?.is_dir()
                    && !item.file_type()?.is_symlink() =>
                {
                    // A selected skills directory may already contain packages at its root.
                    if let Ok(_guard) = pin_selected_directory(&item.path())
                        && item.path().join("SKILL.md").try_exists()?
                    {
                        self.add(root, &format!("{name}/SKILL.md"), Kind::Skill);
                    }
                }
                _ => {}
            }
        }
        Ok(self.rows)
    }
    fn budget(&mut self) -> Result<()> {
        self.count += 1;
        ensure!(
            self.count <= MAX_ENTRIES && self.rows.len() < MAX_ENTRIES,
            "目录条目过多，请缩小范围"
        );
        Ok(())
    }
    fn walk(&mut self, root: &Path, rel: &str, kind: Kind, depth: usize) -> Result<()> {
        ensure!(depth <= 12, "资源目录嵌套过深");
        let path = root.join(rel);
        let Ok(_pins) = pin_selected_directory(&path) else {
            self.rows
                .push(Row::problem(rel, kind, "跳过链接或无法访问的目录"));
            return Ok(());
        };
        if kind == Kind::Skill && path.join("SKILL.md").try_exists()? {
            self.add(root, &format!("{rel}/SKILL.md"), kind);
            return Ok(());
        }
        for result in fs::read_dir(&path)? {
            self.budget()?;
            let entry = result?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.')
                || matches!(name.as_str(), "node_modules" | "target" | "__pycache__")
            {
                continue;
            }
            let child = format!("{rel}/{name}");
            if entry.file_type()?.is_dir() {
                self.walk(root, &child, kind, depth + 1)?;
            } else if entry.file_type()?.is_symlink() {
                self.rows.push(Row::problem(&child, kind, "已跳过链接"));
            } else {
                let ext = name
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase())
                    .unwrap_or_default();
                if (kind == Kind::Prompt && matches!(ext.as_str(), "md" | "txt" | "markdown"))
                    || (kind == Kind::Tool && ext == "json")
                {
                    self.add(root, &child, kind);
                }
            }
        }
        Ok(())
    }
    fn add(&mut self, root: &Path, rel: &str, kind: Kind) {
        match file(root, rel, kind) {
            Ok(files) => self.rows.extend(files.into_iter().map(|f| Row {
                kind,
                key: f.key,
                title: f.title,
                disk: Some(f.digest),
                files: f.files,
                ..Default::default()
            })),
            Err(e) => self.rows.push(Row::problem(rel, kind, &e.to_string())),
        }
    }
}
