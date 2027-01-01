use super::{AgentAdapter, BUILTINS, DIRECTORY, HISTORY};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub(crate) struct Repository {
    pub(crate) profile: PathBuf,
    pub(crate) home: PathBuf,
}
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) document: String,
    pub(crate) file: Option<String>,
    pub(crate) builtin: Option<&'static str>,
    pub(crate) adapter: Option<AgentAdapter>,
    pub(crate) installed: bool,
    pub(crate) error: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Revision {
    pub(crate) recorded_at: DateTime<Utc>,
    pub(crate) document: String,
}
pub(super) const REVISION_CHANGED: &str = "适配器历史已变化，请重新选择版本";
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    schema_version: u32,
    revisions: Vec<Revision>,
}
pub(super) fn normalized(text: &str) -> String {
    format!("{}\n", text.replace("\r\n", "\n").trim_end())
}
pub(super) fn read(root: &Path, name: &str) -> Result<Option<String>> {
    match fs::symlink_metadata(root.join(name)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(_) => {
            let mut file = crate::skill_packages::open_selected_file(root, name)?;
            let mut out = String::new();
            file.read_to_string(&mut out)?;
            Ok(Some(out))
        }
    }
}
pub(super) fn replace(
    root: &Path,
    name: &str,
    expected: Option<&str>,
    text: Option<&str>,
) -> Result<()> {
    let path = root.join(name);
    let staged = if let Some(value) = text {
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        tmp.write_all(value.as_bytes())?;
        tmp.as_file().sync_all()?;
        Some(tmp)
    } else {
        None
    };
    ensure!(
        read(root, name)?.as_deref() == expected,
        "磁盘文件已更改，请刷新后再保存"
    );
    match staged {
        Some(file) if expected.is_none() => {
            file.persist_noclobber(&path)
                .with_context(|| format!("无法在 {} 保存新文件", path.display()))?;
        }
        Some(file) => {
            file.persist(&path)
                .with_context(|| format!("无法替换 {}", path.display()))?;
        }
        None if expected.is_some() => fs::remove_file(path)?,
        None => {}
    }
    Ok(())
}
impl Repository {
    pub(crate) fn for_profile(profile: &Path) -> Result<Self> {
        Ok(Self {
            profile: std::path::absolute(profile)?,
            home: std::path::absolute(super::home().context("无法确定用户目录")?)?,
        })
    }
    pub(crate) fn native_skill_paths(&self, id: &str) -> Result<Option<(PathBuf, PathBuf)>> {
        ensure!(super::model::valid_id(id), "Invalid Agent Adapter id");
        let folder = self.profile.join(DIRECTORY);
        let mut selected = None;
        if folder.try_exists()? {
            let _pins = crate::skill_packages::pin_selected_directory(&folder)?;
            for file in fs::read_dir(&folder)? {
                let file = file?;
                let path = file.path();
                if !matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("yaml" | "yml")
                ) {
                    continue;
                }
                let name = file
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Invalid adapter file name"))?;
                let text = read(&folder, &name)?.context("Agent Adapter moved")?;
                let declared = serde_yaml::from_str::<serde_yaml::Value>(&text).ok();
                let candidate = declared
                    .as_ref()
                    .and_then(|d| d["id"].as_str())
                    .map(str::trim)
                    .or_else(|| path.file_stem()?.to_str());
                if candidate == Some(id) {
                    ensure!(selected.is_none(), "Conflicting Agent Adapter definitions");
                    selected = Some(text);
                }
            }
        }
        let text = selected
            .as_deref()
            .or_else(|| BUILTINS.iter().find(|(k, _)| *k == id).map(|v| v.1));
        let Some(text) = text else { return Ok(None) };
        let def = AgentAdapter::parse(text, &self.home)?;
        let Some(skills) = def.skills else {
            return Ok(None);
        };
        let global = super::model::user_path(&self.home, &skills.global)?;
        Ok(Some((global, PathBuf::from(skills.project))))
    }
    pub(super) fn folder(&self, name: &str) -> Result<(PathBuf, Vec<File>)> {
        let _parent = crate::skill_packages::pin_selected_directory(&self.profile)?;
        let dir = self.profile.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        let (guards, _) = crate::skill_packages::writable_owned_child(&dir, "adapter-files")?;
        Ok((dir, guards))
    }
    pub(super) fn lock(&self) -> Result<(File, Vec<File>)> {
        let guards = crate::skill_packages::pin_selected_directory(&self.profile)?;
        let path = self.profile.join("agent-adapters.lock");
        if !path.try_exists()? {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => drop(file),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        let file =
            crate::skill_packages::open_selected_child(&self.profile, "agent-adapters.lock")?;
        file.lock()?;
        Ok((file, guards))
    }
    pub(crate) fn entries(&self, record: bool) -> Result<Vec<Entry>> {
        let _lock = if record { Some(self.lock()?) } else { None };
        let mut collected: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
        let folder = self.profile.join(DIRECTORY);
        if folder.try_exists()? {
            let _guard = crate::skill_packages::pin_selected_directory(&folder)?;
            let mut files = fs::read_dir(&folder)?.collect::<std::io::Result<Vec<_>>>()?;
            files.sort_by_key(|p| p.file_name());
            for file in files {
                let p = file.path();
                if !matches!(p.extension().and_then(|v| v.to_str()), Some("yaml" | "yml")) {
                    continue;
                }
                let name = file
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Adapter 文件名不支持 UTF-8"))?;
                let document = read(&folder, &name)?.context("Adapter 文件已移走")?;
                let parsed = AgentAdapter::parse(&document, &self.home).map(|mut definition| {
                    definition.local_definition = true;
                    definition
                });
                let id = parsed.as_ref().map(|v| v.id.clone()).unwrap_or_else(|_| {
                    p.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
                let builtin = BUILTINS.iter().find(|v| v.0 == id).map(|v| v.1);
                let display = parsed
                    .as_ref()
                    .map(|v| v.display_name.clone())
                    .unwrap_or_else(|_| id.clone());
                let error = parsed.as_ref().err().map(|e| format!("{e:#}"));
                let installed = parsed.as_ref().is_ok_and(|v| v.directory_exists);
                collected.entry(id.clone()).or_default().push(Entry {
                    id,
                    name: display,
                    document,
                    file: Some(name),
                    builtin,
                    adapter: parsed.ok(),
                    installed,
                    error,
                });
            }
        }
        for &(id, document) in BUILTINS {
            if collected.contains_key(id) {
                continue;
            }
            let parsed = AgentAdapter::parse(document, &self.home);
            let error = parsed.as_ref().err().map(|e| format!("{e:#}"));
            let name = parsed
                .as_ref()
                .map(|v| v.display_name.clone())
                .unwrap_or_else(|_| id.into());
            let installed = parsed.as_ref().is_ok_and(|v| v.directory_exists);
            collected.insert(
                id.to_owned(),
                vec![Entry {
                    id: id.into(),
                    name,
                    document: document.into(),
                    file: None,
                    builtin: Some(document),
                    adapter: parsed.ok(),
                    installed,
                    error,
                }],
            );
        }
        let mut entries = Vec::new();
        for group in collected.into_values() {
            let duplicate = group.len() > 1;
            for mut entry in group {
                if duplicate {
                    entry.error = Some(format!("多个 YAML 文件声明同一 ID {}", entry.id));
                    entry.adapter = None;
                    entry.installed = false;
                }
                if record && !duplicate {
                    if let Some(builtin) = entry.builtin
                        && builtin != entry.document
                        && self.history(&entry.id)?.is_empty()
                    {
                        self.record(&entry.id, builtin)?;
                    }
                    self.record(&entry.id, &entry.document)?;
                }
                entries.push(entry);
            }
        }
        Ok(entries)
    }
    pub(crate) fn effective(&self) -> Result<Vec<AgentAdapter>> {
        self.entries(false)?
            .into_iter()
            .map(|entry| {
                entry.adapter.with_context(|| {
                    format!(
                        "{}: {}",
                        entry.id,
                        entry.error.as_deref().unwrap_or("无效的适配器")
                    )
                })
            })
            .collect()
    }
    pub(crate) fn history(&self, id: &str) -> Result<Vec<Revision>> {
        let dir = self.profile.join(HISTORY);
        if !dir.try_exists()? {
            return Ok(vec![]);
        }
        let _guard = crate::skill_packages::pin_selected_directory(&dir)?;
        match read(&dir, &history_name(id))? {
            Some(raw) => decode(&raw),
            None => Ok(vec![]),
        }
    }
    fn record(&self, id: &str, text: &str) -> Result<()> {
        let (dir, _guard) = self.folder(HISTORY)?;
        let name = history_name(id);
        let original = read(&dir, &name)?;
        let mut history = original
            .as_deref()
            .map(decode)
            .transpose()?
            .unwrap_or_default();
        let text = normalized(text);
        if history.last().is_some_and(|v| v.document == text) {
            return Ok(());
        }
        history.push(Revision {
            recorded_at: Utc::now(),
            document: text,
        });
        let drop = history.len().saturating_sub(3);
        history.drain(..drop);
        let content = encode(history)?;
        replace(&dir, &name, original.as_deref(), Some(&content))
    }
    pub(crate) fn save(&self, existing: Option<&Entry>, document: &str) -> Result<String> {
        self.save_checked(existing, document, None)
    }
    pub(super) fn restore(&self, entry: &Entry, revision: &Revision) -> Result<String> {
        self.save_checked(Some(entry), &revision.document, Some(revision))
    }
    fn save_checked(
        &self,
        existing: Option<&Entry>,
        document: &str,
        revision: Option<&Revision>,
    ) -> Result<String> {
        let adapter = AgentAdapter::parse(document, &self.home)?;
        ensure!(
            existing.is_none_or(|e| e.id == adapter.id),
            "无法修改已有 Adapter 的 ID"
        );
        let _lock = self.lock()?;
        // The three-entry history may have rotated since the user compared
        // this revision. Verify the exact version under the writer lock.
        if let Some(expected) = revision {
            ensure!(
                self.history(&adapter.id)?.contains(expected),
                "{}",
                crate::locale::ui(REVISION_CHANGED)
            );
        }
        let entries = self.entries(false)?;
        ensure!(
            !entries.iter().any(|e| e.id == adapter.id
                && e.file.is_some()
                && existing.is_none_or(|old| old.file != e.file)),
            "已有另一个文件使用该 ID"
        );
        let (dir, _guards) = self.folder(DIRECTORY)?;
        let filename = existing
            .and_then(|e| e.file.clone())
            .unwrap_or_else(|| format!("{}.yaml", adapter.id));
        let original = read(&dir, &filename)?;
        let baseline = existing.and_then(|e| e.file.as_ref().map(|_| normalized(&e.document)));
        ensure!(
            original.as_deref().map(normalized) == baseline,
            "磁盘文件已更改，请刷新后再保存"
        );
        if let Some(entry) = existing {
            self.record(&adapter.id, &entry.document)?;
        } else {
            self.history(&adapter.id)?;
        }
        let next = normalized(document);
        replace(&dir, &filename, original.as_deref(), Some(&next))?;
        if let Err(e) = self.record(&adapter.id, &next) {
            replace(&dir, &filename, Some(&next), original.as_deref())?;
            return Err(e);
        }
        super::changed();
        Ok(adapter.id)
    }
    pub(crate) fn remove(&self, entry: &Entry, restore_builtin: bool) -> Result<()> {
        ensure!(
            entry.builtin.is_some() == restore_builtin,
            "操作与 Adapter 来源不符"
        );
        let name = entry.file.as_deref().context("没有本地覆盖文件")?;
        let _lock = self.lock()?;
        let (dir, _guards) = self.folder(DIRECTORY)?;
        let current = read(&dir, name)?.context("磁盘文件已移走")?;
        ensure!(
            normalized(&current) == normalized(&entry.document),
            "磁盘文件已更改，请刷新后再保存"
        );
        self.record(&entry.id, &entry.document)?;
        replace(&dir, name, Some(&current), None)?;
        if let Some(origin) = entry.builtin
            && let Err(e) = self.record(&entry.id, origin)
        {
            replace(&dir, name, None, Some(&current))?;
            return Err(e);
        }
        super::changed();
        Ok(())
    }
}
pub(super) fn history_name(id: &str) -> String {
    format!("{}.json", URL_SAFE_NO_PAD.encode(id.as_bytes()))
}
pub(super) fn encode(revisions: Vec<Revision>) -> Result<String> {
    Ok(serde_json::to_string_pretty(&History {
        schema_version: 1,
        revisions,
    })? + "\n")
}
pub(super) fn decode(raw: &str) -> Result<Vec<Revision>> {
    let data: History = serde_json::from_str(raw).context("Adapter 修订历史格式无效")?;
    ensure!(data.schema_version == 1, "不支持该历史格式");
    Ok(data.revisions)
}
