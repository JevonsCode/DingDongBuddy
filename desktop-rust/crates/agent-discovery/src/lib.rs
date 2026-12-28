//! Data-driven, read-only discovery of installed Agent clients. Probes never execute a client.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub supported: bool,
    pub evidence: Vec<String>,
    pub manual_env: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    name: String,
    #[serde(default)]
    os: Vec<String>,
    #[serde(default)]
    detect: Vec<Probe>,
    home: Option<Home>,
    #[serde(default)]
    manual_when_env: Vec<String>,
    #[serde(default)]
    requires_app_data: bool,
}
#[derive(Deserialize)]
struct Home {
    env: Option<String>,
    default: String,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Probe {
    Command { command: String },
    Path { path: String },
}

pub fn discover() -> Vec<Client> {
    let vars = env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    discover_with(&vars, env::consts::OS)
}

pub fn discover_with(vars: &HashMap<String, String>, os: &str) -> Vec<Client> {
    let windows = os == "windows";
    let get = |key: &str| vars.get(key).map(String::as_str).filter(|v| !v.is_empty());
    let home = get(if windows { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let config = get("XDG_CONFIG_HOME")
        .filter(|v| !windows && v.starts_with('/'))
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|p| p.join(".config")));
    let data = match os {
        "windows" => get("APPDATA").map(PathBuf::from),
        "macos" => home.as_ref().map(|p| p.join("Library/Application Support")),
        _ => config.clone(),
    };
    let path_dirs = get("PATH")
        .or_else(|| get("Path"))
        .unwrap_or("")
        .split(if windows { ';' } else { ':' })
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let mut suffixes = vec![String::new()];
    if windows {
        suffixes.extend(
            get("PATHEXT")
                .unwrap_or(".COM;.EXE;.BAT;.CMD")
                .split(';')
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase),
        );
    }
    let extensions = if windows {
        data.as_deref()
    } else {
        config.as_deref()
    };
    let catalog = install_catalog(extensions);
    let mut metadata = HashMap::<PathBuf, Option<fs::FileType>>::new();
    let mut kind = |p: PathBuf| {
        *metadata
            .entry(p.clone())
            .or_insert_with(|| fs::metadata(&p).ok().map(|m| m.file_type()))
    };
    let expand = |value: &str, client_home: Option<&Path>| -> Option<PathBuf> {
        let (root, rest) = if let Some(v) = value.strip_prefix("{home}") {
            (client_home, v)
        } else if let Some(v) = value.strip_prefix("{appData}") {
            (data.as_deref(), v)
        } else if let Some(v) = value.strip_prefix("{configHome}") {
            (config.as_deref(), v)
        } else if let Some(v) = value.strip_prefix('~') {
            (home.as_deref(), v)
        } else {
            return Some(PathBuf::from(value));
        };
        Some(root?.join(rest.trim_start_matches(['/', '\\'])))
    };
    catalog
        .into_iter()
        .filter_map(|(id, value)| {
            let t: Descriptor = serde_json::from_value(value).ok()?;
            let client_home = t.home.as_ref().and_then(|h| {
                h.env
                    .as_deref()
                    .and_then(get)
                    .map(PathBuf::from)
                    .or_else(|| expand(&h.default, home.as_deref()))
            });
            let supported = (t.os.is_empty() || t.os.iter().any(|v| v == os))
                && (!t.requires_app_data || data.is_some());
            let mut evidence = Vec::new();
            if supported {
                for rule in t.detect {
                    match rule {
                        Probe::Command { command }
                            if !command.is_empty() && !command.contains(['/', '\\']) =>
                        {
                            if path_dirs.iter().any(|d| {
                                suffixes.iter().any(|s| {
                                    kind(d.join(format!("{command}{s}")))
                                        .is_some_and(|v| v.is_file())
                                })
                            }) {
                                evidence.push(format!("command: {command}"));
                            }
                        }
                        Probe::Path { path } => {
                            if let Some(p) = expand(&path, client_home.as_deref())
                                && kind(p.clone()).is_some()
                            {
                                let label = home
                                    .as_ref()
                                    .and_then(|h| p.strip_prefix(h).ok())
                                    .map(|r| format!("~/{}", r.display()))
                                    .unwrap_or_else(|| p.display().to_string());
                                evidence.push(label.replace('\\', "/"));
                            }
                        }
                        _ => {}
                    }
                }
            }
            let manual_env = supported
                .then(|| t.manual_when_env.into_iter().find(|k| get(k).is_some()))
                .flatten();
            Some(Client {
                id,
                name: t.name,
                supported,
                evidence,
                manual_env,
            })
        })
        .collect()
}

pub fn install_catalog(app_data: Option<&Path>) -> BTreeMap<String, Value> {
    let mut builtins =
        serde_json::from_str(include_str!("../clients.json")).expect("built-in catalog");
    if let Some(base) = app_data {
        load_extensions(&base.join("agent-session-launcher/clients"), &mut builtins);
    }
    builtins
}
fn load_extensions(dir: &Path, catalog: &mut BTreeMap<String, Value>) {
    let Ok(files) = fs::read_dir(dir) else { return };
    for item in files.flatten() {
        let file = item.path();
        let Some(id) = file.file_stem().and_then(|v| v.to_str()) else {
            continue;
        };
        if file.extension().and_then(|v| v.to_str()) != Some("json")
            || id.starts_with('.')
            || !item.file_type().is_ok_and(|f| f.is_file())
        {
            continue;
        }
        let Some(value) = fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            continue;
        };
        let Some(install) = value.get("install").and_then(Value::as_object) else {
            continue;
        };
        let mut merged = catalog
            .get(id)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({"name":id}));
        if let Some(obj) = merged.as_object_mut() {
            obj.extend(install.clone());
        }
        if serde_json::from_value::<Descriptor>(merged.clone()).is_ok() {
            catalog.insert(id.to_owned(), merged);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiple_probes_and_manual_override_match_the_catalog() {
        let root = env::temp_dir().join(format!("dingdong-native-scan-{}", std::process::id()));
        fs::create_dir_all(root.join(".claude")).unwrap();
        fs::write(root.join("claude.cmd"), b"fixture").unwrap();
        let path = root.display().to_string();
        let vars = HashMap::from([
            ("USERPROFILE".into(), path.clone()),
            ("PATH".into(), path),
            ("OPENCODE_CONFIG".into(), "override".into()),
        ]);
        let rows = discover_with(&vars, "windows");
        let claude = rows.iter().find(|c| c.id == "claude-code").unwrap();
        assert_eq!(claude.evidence, ["command: claude", "~/.claude"]);
        assert!(
            !rows
                .iter()
                .find(|c| c.id == "claude-desktop")
                .unwrap()
                .supported
        );
        assert_eq!(
            rows.iter()
                .find(|c| c.id == "opencode")
                .unwrap()
                .manual_env
                .as_deref(),
            Some("OPENCODE_CONFIG")
        );
        fs::remove_file(root.join("claude.cmd")).unwrap();
        fs::remove_dir(root.join(".claude")).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn windows_curated_native_clients_evidence() {
        use std::collections::HashMap;
        use std::env;
        use std::fs;

        let unique = format!(
            "dingdong_test_{}_{}",
            std::process::id(),
            "windows_curated_native_clients"
        );
        let root = env::temp_dir().join(unique);
        fs::create_dir_all(&root).unwrap();

        let bin_dir = root.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let roaming_dir = root.join("roaming");
        fs::create_dir_all(&roaming_dir).unwrap();

        let cli_ids = [
            ("codex", "codex"),
            ("claude-code", "claude"),
            ("cursor", "cursor"),
            ("gemini-cli", "gemini"),
            ("kiro", "kiro-cli"),
            ("qwen-code", "qwen"),
            ("opencode", "opencode"),
            ("antigravity", "antigravity"),
            ("antigravity-cli", "agy"),
            ("copilot-cli", "copilot"),
            ("grok-build", "grok"),
            ("pi", "pi"),
            ("windsurf", "windsurf"),
        ];
        let mut env_map: HashMap<String, String> = HashMap::new();
        env_map.insert(
            "USERPROFILE".to_string(),
            root.to_string_lossy().to_string(),
        );
        env_map.insert(
            "APPDATA".to_string(),
            roaming_dir.to_string_lossy().to_string(),
        );
        env_map.insert("PATH".to_string(), bin_dir.to_string_lossy().to_string());
        env_map.insert("PATHEXT".to_string(), ".EXE;.CMD".to_string());

        let claude_dir = roaming_dir.join("Claude");
        fs::create_dir_all(&claude_dir).unwrap();

        for (_, cmd) in &cli_ids {
            fs::write(bin_dir.join(format!("{cmd}.cmd")), b"fixture").unwrap();
        }

        let result = discover_with(&env_map, "windows");

        for (id, cmd) in &cli_ids {
            let record = result.iter().find(|r| r.id == *id).unwrap();
            assert!(record.supported);
            assert!(record.evidence.contains(&format!("command: {cmd}")));
        }

        let desktop = result.iter().find(|r| r.id == "claude-desktop").unwrap();
        assert!(desktop.supported);
        assert!(
            desktop
                .evidence
                .iter()
                .any(|line| line.ends_with("/Claude"))
        );

        for (_, cmd) in &cli_ids {
            fs::remove_file(bin_dir.join(format!("{cmd}.cmd"))).unwrap();
        }
        fs::remove_dir(&claude_dir).unwrap();
        fs::remove_dir(&roaming_dir).unwrap();
        fs::remove_dir(&bin_dir).unwrap();
        fs::remove_dir(&root).unwrap();
    }
}
