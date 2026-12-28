use anyhow::{Result, anyhow};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_SIZE: u64 = 2 * 1024 * 1024;

fn read_file_bounded(path: &Path, missing: &'static str) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => anyhow!(missing),
        _ => anyhow!("暂时无法读取清单，请检查 Agent 安装后重试。"),
    })?;
    let mut buf = Vec::new();
    let mut take = file.take(MAX_SIZE + 1);
    let n = take
        .read_to_end(&mut buf)
        .map_err(|_| anyhow!("暂时无法读取清单，请检查 Agent 安装后重试。"))?;
    if n > MAX_SIZE as usize {
        return Err(anyhow!("清单超出安全读取大小，未加载。"));
    }
    Ok(buf)
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct PluginEntry {
    pub(super) name: String,
    pub(super) market: Option<String>,
    pub(super) version: Option<String>,
    pub(super) enabled: Option<bool>,
}
impl PluginEntry {
    fn from_id(id: &str, version: Option<String>, enabled: Option<bool>) -> Option<Self> {
        let (name, market) = id
            .rsplit_once('@')
            .map_or((id, None), |(name, market)| (name, Some(market)));
        component(name).then(|| Self {
            name: name.to_owned(),
            market: market.filter(|s| component(s)).map(str::to_owned),
            version,
            enabled,
        })
    }
}
pub(super) type HostEntries = Result<Vec<PluginEntry>, String>;
pub(super) struct Inventory {
    pub(super) codex: HostEntries,
    pub(super) claude: HostEntries,
}
pub(super) fn local() -> Inventory {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from);
    let root = |env: &str, sub: &str| {
        std::env::var_os(env)
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .and_then(|p| {
                if p.is_absolute() {
                    Some(p)
                } else {
                    home.as_ref().map(|base| base.join(p))
                }
            })
            .or_else(|| home.as_ref().map(|p| p.join(sub)))
    };
    Inventory {
        codex: root("CODEX_HOME", ".codex")
            .ok_or_else(|| "未找到 Codex 配置目录。".to_owned())
            .and_then(|p| read_codex(&p).map_err(|e| e.to_string())),
        claude: root("CLAUDE_CONFIG_DIR", ".claude")
            .ok_or_else(|| "未找到 Claude Code 配置目录。".to_owned())
            .and_then(|p| read_claude(&p).map_err(|e| e.to_string())),
    }
}
fn component(v: &str) -> bool {
    safe_metadata(v) && !matches!(v, "." | "..")
}
fn cached_version(root: &Path, market: &str, name: &str) -> Option<String> {
    let cache = root.join("plugins").join("cache").canonicalize().ok()?;
    let base = cache.join(market).join(name).canonicalize().ok()?;
    if !base.starts_with(cache) {
        return None;
    }
    let mut versions = BTreeSet::new();
    for dir in base.read_dir().ok()?.take(64).flatten() {
        if !dir.file_type().ok()?.is_dir() {
            continue;
        }
        let value = dir.file_name().into_string().ok()?;
        if value.as_bytes().first().is_some_and(u8::is_ascii_digit) && component(&value) {
            versions.insert(value);
        }
    }
    // Several cached versions can coexist. Only an unambiguous version is displayed.
    if versions.len() == 1 {
        versions.pop_first()
    } else {
        None
    }
}
fn read_codex(root: &Path) -> Result<Vec<PluginEntry>> {
    let raw = read_file_bounded(&root.join("config.toml"), "未找到 Codex 插件注册配置。")?;
    let doc = std::str::from_utf8(&raw)
        .ok()
        .and_then(|v| {
            v.trim_start_matches('\u{feff}')
                .parse::<toml_edit::DocumentMut>()
                .ok()
        })
        .ok_or_else(|| anyhow!("Codex 插件注册配置格式无效。"))?;
    let mut entries = Vec::new();
    if let Some(plugins) = doc.get("plugins").and_then(|v| v.as_table_like()) {
        for (id, item) in plugins.iter() {
            let Some((name, market)) = id.split_once('@') else {
                continue;
            };
            if !component(name) || !component(market) {
                continue;
            }
            if let Some(entry) = PluginEntry::from_id(
                id,
                cached_version(root, market, name),
                item.get("enabled").and_then(|v| v.as_bool()),
            ) {
                entries.push(entry);
            }
        }
    }
    entries.sort();
    Ok(entries)
}
pub(super) fn read_claude(dir: &Path) -> Result<Vec<PluginEntry>> {
    let plugin_file = dir.join("plugins").join("installed_plugins.json");
    let bytes = read_file_bounded(&plugin_file, "未找到 Claude Code 插件注册表。")?;
    let registry: Value =
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("Agent 清单格式不受支持或已损坏。"))?;
    let installations = registry
        .get("plugins")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("Agent 清单格式不受支持或已损坏。"))?;
    let settings = dir.join("settings.json");
    let config: Value = if settings.is_file() {
        let bytes = read_file_bounded(&settings, "暂时无法读取 Claude Code 启用状态。")?;
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("Claude Code 启用状态格式无效。"))?
    } else {
        Value::Null
    };
    let invalid = || anyhow!("Agent 清单格式不受支持或已损坏，请更新 Agent 后重试。");
    if config
        .get("enabledPlugins")
        .is_some_and(|entry| !entry.is_null() && !entry.is_object())
    {
        return Err(invalid());
    }
    let mut result = BTreeSet::new();
    for (id, install) in installations {
        let installs = install.as_array().ok_or_else(invalid)?;
        for entry in installs {
            let entry = entry.as_object().ok_or_else(invalid)?;
            let version = entry
                .get("version")
                .and_then(Value::as_str)
                .filter(|s| safe_metadata(s))
                .map(str::to_owned);
            let enabled = if entry.get("scope").and_then(Value::as_str) == Some("user") {
                config
                    .get("enabledPlugins")
                    .and_then(|v| v.get(id))
                    .and_then(Value::as_bool)
            } else {
                None
            };
            if let Some(plugin) = PluginEntry::from_id(id, version, enabled) {
                result.insert(plugin);
            }
        }
    }
    Ok(result.into_iter().collect())
}
fn safe_metadata(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_read_claude() {
        let dir = tempdir().unwrap();
        let plugins_dir = dir.path().join("plugins");
        std::fs::create_dir_all(&plugins_dir).unwrap();

        // settings.json with enabledPlugins
        let settings = r#"{"enabledPlugins":{"test@market":true,"other@market":false}}"#;
        std::fs::write(dir.path().join("settings.json"), settings).unwrap();

        // installed_plugins.json
        let plugins = r#"{"plugins":{"test@market":[{"scope":"user","version":"1.0","installPath":"secret"},{"scope":"project","version":"1.2"}]}}"#;
        std::fs::write(plugins_dir.join("installed_plugins.json"), plugins).unwrap();

        let result = read_claude(dir.path()).unwrap();

        assert_eq!(
            result,
            vec![
                PluginEntry::from_id("test@market", Some("1.0".into()), Some(true)).unwrap(),
                PluginEntry::from_id("test@market", Some("1.2".into()), None).unwrap()
            ]
        );
        assert!(!format!("{result:?}").contains("secret"));
    }

    #[test]
    fn test_file_too_large() {
        let dir = tempdir().unwrap();
        let plugins_dir = dir.path().join("plugins");
        std::fs::create_dir_all(&plugins_dir).unwrap();

        // Create a file larger than 1MiB
        let large_content = vec![b'x'; MAX_SIZE as usize + 1];
        std::fs::write(plugins_dir.join("installed_plugins.json"), &large_content).unwrap();

        let result = read_claude(dir.path());
        assert_eq!(
            result.unwrap_err().to_string(),
            "清单超出安全读取大小，未加载。"
        );
    }

    #[test]
    fn codex_registrations_exclude_uninstalled_caches_and_unrelated_config() {
        let root = tempdir().unwrap();
        std::fs::write(
            root.path().join("config.toml"),
            r#"[plugins."keeper@market"]
enabled=true
[plugins."disabled@market"]
enabled=false
[plugins."..@market"]
enabled=true
[mcp_servers.private]
command="private-fixture-command"
"#,
        )
        .unwrap();
        for name in ["keeper", "cached-only"] {
            std::fs::create_dir_all(
                root.path()
                    .join("plugins/cache/market")
                    .join(name)
                    .join("1.2.0"),
            )
            .unwrap();
        }
        let items = read_codex(root.path()).unwrap();
        assert_eq!(
            items,
            vec![
                PluginEntry::from_id("disabled@market", None, Some(false)).unwrap(),
                PluginEntry::from_id("keeper@market", Some("1.2.0".into()), Some(true)).unwrap()
            ]
        );
    }

    #[test]
    fn test_missing_files() {
        let dir = tempdir().unwrap();
        assert_eq!(
            read_claude(dir.path()).unwrap_err().to_string(),
            "未找到 Claude Code 插件注册表。"
        );
    }
}
