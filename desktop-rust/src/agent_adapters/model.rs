use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AgentAdapter {
    #[serde(skip)]
    pub(super) directory_exists: bool,
    #[serde(skip)]
    pub(super) local_definition: bool,
    schema_version: u32,
    pub(crate) id: String,
    pub(crate) display_name: String,
    pub(crate) detect: Detection,
    #[serde(default, deserialize_with = "present")]
    pub(crate) skills: Option<Skills>,
    #[serde(default, deserialize_with = "present")]
    pub(crate) mcp: Option<Mcp>,
    #[serde(default, deserialize_with = "present")]
    pub(crate) prompt: Option<Prompt>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Detection {
    pub(crate) directory: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Skills {
    pub(crate) global: String,
    pub(crate) project: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mcp {
    pub(crate) file: String,
    pub(crate) format: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Prompt {
    pub(crate) file: String,
    #[serde(default = "yes")]
    pub(crate) include_bridge_routing_instructions: bool,
}
fn yes() -> bool {
    true
}
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    source: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(source).map(Some)
}

pub(crate) fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.split('-').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}
fn safe_string(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains(['\0', '\r', '\n'])
}
fn normalize(path: &Path) -> Result<PathBuf> {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => ensure!(result.pop(), "路径超出所选目录"),
            Component::CurDir => {}
            other => result.push(other.as_os_str()),
        }
    }
    Ok(result)
}
fn resolve_ancestors(path: &Path) -> Result<PathBuf> {
    let mut current = path;
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(current) {
            Ok(_) => {
                let mut actual = current.canonicalize().context("无法解析目录或符号链接")?;
                for part in missing.iter().rev() {
                    actual.push(part);
                }
                return Ok(actual);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                missing.push(
                    current
                        .file_name()
                        .context("路径没有可解析的上级目录")?
                        .to_owned(),
                );
                current = current.parent().context("路径没有上级目录")?;
            }
            Err(e) => return Err(e.into()),
        }
    }
}
pub(crate) fn user_path(home: &Path, value: &str) -> Result<PathBuf> {
    ensure!(safe_string(value), "用户目录包含无效字符");
    let raw = match value {
        "~" => home.to_owned(),
        s if s.starts_with("~/") => home.join(&s[2..]),
        s if Path::new(s).is_absolute() => PathBuf::from(s),
        _ => bail!("用户路径必须以 ~/ 开头或使用绝对路径"),
    };
    let target = normalize(&raw)?;
    ensure!(target.starts_with(home), "路径必须位于用户目录");
    let actual = resolve_ancestors(&target)?;
    ensure!(
        actual.starts_with(resolve_ancestors(home)?),
        "符号链接指向用户目录以外"
    );
    Ok(actual)
}
impl AgentAdapter {
    pub(crate) fn parse(document: &str, home: &Path) -> Result<Self> {
        // Deserialize the YAML scalar types before serde can coerce numeric IDs into strings.
        let value: serde_yaml::Value =
            serde_yaml::from_str(document).context("无效的 Agent Adapter YAML")?;
        let mut item: Self = serde_yaml::from_value(value).context("无效的 Agent Adapter YAML")?;
        ensure!(item.schema_version == 1, "不支持该 schemaVersion");
        item.id = item.id.trim().to_owned();
        item.display_name = item.display_name.trim().to_owned();
        ensure!(
            valid_id(&item.id),
            "ID 须为 1–64 位小写字母、数字和单个连字符"
        );
        ensure!(!item.display_name.is_empty(), "缺少 displayName");
        item.detect.directory = item.detect.directory.trim().to_owned();
        item.directory_exists = user_path(home, &item.detect.directory)?.is_dir();
        if let Some(v) = &mut item.skills {
            v.global = v.global.trim().to_owned();
            v.project = v.project.trim().to_owned();
            user_path(home, &v.global)?;
            let path = Path::new(&v.project);
            ensure!(
                safe_string(&v.project)
                    && !v.project.contains(['\\', ':'])
                    && !path.is_absolute()
                    && !normalize(path)?.as_os_str().is_empty(),
                "skills.project 必须是安全的项目相对路径"
            );
        }
        if let Some(v) = &mut item.mcp {
            v.file = v.file.trim().to_owned();
            v.format = v.format.trim().to_owned();
            user_path(home, &v.file)?;
            ensure!(
                matches!(
                    v.format.as_str(),
                    "codex-toml"
                        | "claude-json"
                        | "cursor-json"
                        | "gemini-json"
                        | "kiro-json"
                        | "opencode-json"
                        | "antigravity-json"
                        | "copilot-json"
                        | "mcpServers-json"
                ),
                "不支持该 MCP 配置格式"
            );
        }
        if let Some(v) = &mut item.prompt {
            v.file = v.file.trim().to_owned();
            user_path(home, &v.file)?;
        }
        Ok(item)
    }
}
