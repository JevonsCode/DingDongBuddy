mod edits;
mod hooks;
mod manual;
pub(crate) use manual::ManualConnection;
mod persist;
#[cfg(test)]
mod tests;
mod view;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
pub(crate) use view::{BatchView, detected_update};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Install,
    Remove,
}
#[derive(Clone)]
struct Change {
    path: PathBuf,
    before: Option<String>,
    after: Option<String>,
    components: BTreeSet<&'static str>,
    owners: BTreeMap<String, String>,
    other_clients: BTreeSet<String>,
}
impl Change {
    fn action(&self) -> &'static str {
        if self.before.is_none() {
            "预计创建"
        } else if self.after.is_none() {
            "预计删除"
        } else {
            "预计更新"
        }
    }
    fn display_path(&self, home: &Path) -> String {
        self.path
            .strip_prefix(home)
            .map(|p| {
                format!(
                    "~/{}",
                    p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
                )
            })
            .unwrap_or_else(|_| self.path.display().to_string())
    }
}
#[derive(Default, Clone)]
struct Plan {
    files: BTreeMap<PathBuf, Change>,
    problems: Vec<String>,
}
impl Plan {
    fn changed(&self) -> impl Iterator<Item = &Change> {
        self.files.values().filter(|c| c.before != c.after)
    }
    fn mutate(
        &mut self,
        owner: (&str, &str),
        path: PathBuf,
        component: &'static str,
        edit: impl Fn(&str) -> Result<String>,
    ) -> Result<()> {
        if !self.files.contains_key(&path) {
            let raw = persist::read(&path)?;
            self.files.insert(
                path.clone(),
                Change {
                    path: path.clone(),
                    after: raw.clone(),
                    before: raw,
                    components: Default::default(),
                    owners: Default::default(),
                    other_clients: Default::default(),
                },
            );
        }
        let change = self.files.get_mut(&path).unwrap();
        let original = change.after.as_deref().unwrap_or_default();
        let plain = original.strip_prefix('\u{feff}').unwrap_or(original);
        let text = edit(plain)?;
        // Distinguish an edit already made by another selected client
        // from a component which was up to date before this batch.
        let shared_edit = plain == text && change.components.contains(component) && {
            let before = change.before.as_deref().unwrap_or_default();
            let before = before.strip_prefix('\u{feff}').unwrap_or(before);
            edit(before).is_ok_and(|edited| edited != before)
        };
        if plain != text || shared_edit {
            change.owners.insert(owner.0.to_owned(), owner.1.to_owned());
        }
        if plain != text {
            change.components.insert(component);
        }
        change.after = if text.is_empty() && plain != text {
            None
        } else if text == plain {
            change.after.clone()
        } else {
            Some(if plain != original {
                format!("\u{feff}{text}")
            } else {
                text
            })
        };
        Ok(())
    }
    fn groups(&self) -> BTreeMap<&BTreeMap<String, String>, Vec<&Change>> {
        let mut groups = BTreeMap::new();
        for change in self.changed() {
            groups
                .entry(&change.owners)
                .or_insert_with(Vec::new)
                .push(change);
        }
        groups
    }
}
struct Catalog {
    home: PathBuf,
    app_data: Option<PathBuf>,
    config: PathBuf,
    targets: BTreeMap<String, Value>,
}
impl Catalog {
    fn load(profile: &Path) -> Result<Self> {
        let repository = crate::agent_adapters::Repository::for_profile(profile)?;
        let home = repository.home.clone();
        let config = if cfg!(windows) {
            None
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        }
        .unwrap_or_else(|| home.join(".config"));
        let app_data = if cfg!(windows) {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        } else if cfg!(target_os = "macos") {
            Some(home.join("Library/Application Support"))
        } else {
            Some(config.clone())
        };
        let mut targets = agent_discovery::install_catalog(if cfg!(windows) {
            app_data.as_deref()
        } else {
            Some(&config)
        });
        for entry in repository.entries(false)? {
            let id = crate::agent_adapters::client_id(&entry.id);
            let Some(adapter) = entry.adapter else {
                targets.insert(id.to_owned(), json!({"configurationError": entry.error.unwrap_or_else(|| "适配器无效".into())}));
                continue;
            };
            let desc = targets.entry(id.to_owned()).or_insert_with(|| json!({}));
            if entry.file.is_some() || desc.get("mcp").is_none() {
                match &adapter.mcp {
                    Some(mcp) => desc["mcp"] = json!({"file":mcp.file,"format":mcp.format}),
                    None => {
                        desc.as_object_mut().unwrap().remove("mcp");
                    }
                }
            }
            if entry.file.is_some() || desc.get("instructions").is_none() {
                match &adapter.prompt {
                    Some(p) if p.include_bridge_routing_instructions => {
                        desc["instructions"] = json!({"file":p.file})
                    }
                    _ => {
                        desc.as_object_mut().unwrap().remove("instructions");
                    }
                }
            }
            desc["name"] = json!(adapter.display_name);
        }
        Ok(Self {
            home,
            app_data,
            config,
            targets,
        })
    }
    fn expand(&self, template: &str, client_home: Option<&Path>) -> Result<PathBuf> {
        if Path::new(template).is_absolute() {
            let p = Path::new(template);
            ensure!(
                p.starts_with(&self.home)
                    && !p
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                "适配器路径超出用户目录"
            );
            return Ok(p.to_owned());
        }
        let (prefix, tail) = template.split_once('/').unwrap_or((template, ""));
        let root = match prefix {
            "~" => &self.home,
            "{home}" => client_home.unwrap_or(&self.home),
            "{configHome}" => &self.config,
            "{appData}" => self.app_data.as_ref().context("未找到应用数据目录")?,
            _ => anyhow::bail!("未知的配置目录"),
        };
        ensure!(
            Path::new(tail)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
                && !tail.contains(['\\', ':']),
            "配置目录无效"
        );
        Ok(root.join(tail))
    }
    fn plan(
        &self,
        id: &str,
        operation: Operation,
        exe: &Path,
        profile: &Path,
        plan: &mut Plan,
    ) -> Result<()> {
        let d = self.targets.get(id).context("该客户端需要手动配置")?;
        if let Some(error) = d["configurationError"].as_str() {
            anyhow::bail!("{error}");
        }
        let exe = exe.to_str().context("程序路径格式无效")?;
        let profile = profile.to_str().context("配置路径格式无效")?;
        let remove = operation == Operation::Remove;
        let owner = (id, d["name"].as_str().unwrap_or(id));
        let client_home = d["home"]["env"]
            .as_str()
            .and_then(std::env::var_os)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or(d["home"]["default"]
                .as_str()
                .map(|s| self.expand(s, None))
                .transpose()?);
        let resolve = |s: &str| self.expand(s, client_home.as_deref());
        ensure!(
            !d["manualWhenEnv"].as_array().is_some_and(|kv| kv
                .iter()
                .filter_map(Value::as_str)
                .any(|k| std::env::var_os(k).is_some())),
            "此客户端指定了自定义配置文件，请手动接入"
        );
        ensure!(
            ["mcp", "hooks", "instructions", "permissions"]
                .iter()
                .any(|k| !d[k].is_null()),
            "此客户端需要手动接入"
        );
        if let Some(format) = d["mcp"]["format"].as_str() {
            let templates = &d["mcp"]["file"];
            let files: Vec<_> = if let Some(s) = templates.as_str() {
                vec![resolve(s)?]
            } else {
                templates
                    .as_array()
                    .context("适配器缺少 MCP 文件")?
                    .iter()
                    .map(|s| resolve(s.as_str().context("MCP 路径无效")?))
                    .collect::<Result<_>>()?
            };
            let existing = files.iter().filter(|p| p.exists()).collect::<Vec<_>>();
            ensure!(existing.len() <= 1, "存在多个 MCP 配置文件，请确认优先级");
            let path = existing
                .first()
                .copied()
                .or(files.first())
                .context("无 MCP 路径")?;
            plan.mutate(owner, path.clone(), "MCP", |raw| {
                edits::mcp(raw, format, exe, profile, remove)
            })?;
        }
        if let Some(file) = d["instructions"]["file"].as_str() {
            let preferred = d["instructions"]["overrideFile"]
                .as_str()
                .map(resolve)
                .transpose()?
                .filter(|p| p.is_file());
            plan.mutate(
                owner,
                preferred.unwrap_or(resolve(file)?),
                "提示词",
                |raw| edits::instructions(raw, remove),
            )?;
        }
        if let Some(file) = d["permissions"]["file"].as_str() {
            plan.mutate(owner, resolve(file)?, "工具权限", |raw| {
                edits::permissions(raw, remove)
            })?;
        }
        if let Some(file) = d["hooks"]["file"].as_str() {
            let path = resolve(file)?;
            let format = d["hooks"]["format"].as_str().context("缺少 Hook 格式")?;
            let events = if remove {
                BTreeMap::new()
            } else {
                hooks::desired(
                    format,
                    &d["hooks"]["events"],
                    exe,
                    profile,
                    d["name"].as_str().unwrap_or(id),
                )?
            };
            let toml = d["hooks"]["tomlFile"].as_str().map(resolve).transpose()?;
            if let Some(toml) = toml
                && hooks::toml_has_hooks(persist::read(&toml)?.as_deref().unwrap_or(""))?
            {
                // Codex loads both files. Keep external groups in place and
                // remove only duplicate DingDong handlers from hooks.json.
                plan.mutate(owner, toml, "Hooks", |raw| {
                    hooks::edit_toml(raw, &events, exe)
                })?;
                plan.mutate(owner, path, "Hooks", |raw| {
                    hooks::edit_json(raw, &BTreeMap::new(), exe, false)
                })?;
            } else {
                plan.mutate(owner, path, "Hooks", |raw| {
                    hooks::edit_json(raw, &events, exe, format == "cursor-hooks")
                })?;
            }
        }
        Ok(())
    }

    fn hooks_only(mut self, id: &str, exe: &Path, profile: &Path) -> Result<Plan> {
        ensure!(
            matches!(id, "codex" | "claude-code" | "cursor"),
            "不支持此客户端"
        );
        let adapter = self
            .targets
            .get_mut(id)
            .and_then(Value::as_object_mut)
            .context("未找到接入信息")?;
        for key in ["mcp", "instructions", "permissions"] {
            adapter.remove(key);
        }
        let mut owned = Plan::default();
        self.plan(id, Operation::Remove, exe, profile, &mut owned)?;
        ensure!(
            owned.changed().next().is_some(),
            "没有已安装的叮咚 Hook，请在应用中首次接入"
        );
        let mut plan = Plan::default();
        self.plan(id, Operation::Install, exe, profile, &mut plan)?;
        ensure!(
            owned
                .files
                .iter()
                .all(|(path, old)| plan.files.get(path).is_some_and(|c| c.before == old.before)),
            "配置在预览期间发生变化"
        );
        Ok(plan)
    }
}

/// Explicit upgrade of existing local hooks only. The normal DEV batch
/// installer stays read-only and no trust decisions are made here.
pub(crate) fn upgrade_hooks(profile: &Path, args: &[std::ffi::OsString]) -> Result<()> {
    let id = args
        .windows(2)
        .find(|v| v[0] == "--upgrade-agent-hooks")
        .and_then(|v| v[1].to_str())
        .context("请指定需更新的客户端")?;
    ensure!(
        args.iter().any(|v| v == "--profile") && profile.is_absolute() && profile.is_dir(),
        "请指定已有的叮咚数据目录"
    );
    let apply = args.iter().any(|s| s == "--apply");
    let plan = Catalog::load(profile)?.hooks_only(id, &std::env::current_exe()?, profile)?;
    let changes = plan.changed().map(|c| &c.path).collect::<Vec<_>>();
    let backup = if apply {
        persist::apply(&plan, profile, false)?
    } else {
        None
    };
    println!(
        "{}",
        json!({"client":id,"apply":apply,"changes":changes,"backup":backup})
    );
    Ok(())
}
