use super::{AgentAdapter, DIRECTORY, HISTORY, Repository, repository};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::Transaction;
use std::{collections::HashSet, fs, path::Path};

pub(crate) fn legacy_present(folder: &Path) -> bool {
    [DIRECTORY, HISTORY]
        .iter()
        .any(|dir| folder.join(dir).is_dir())
}

pub(crate) struct ImportedFiles {
    repo: Repository,
    _lock: Option<(fs::File, Vec<fs::File>)>,
    files: Vec<(&'static str, String, String)>,
}
impl ImportedFiles {
    pub(crate) fn commit(mut self) -> usize {
        let count = self.files.len();
        self.files.clear();
        if count > 0 {
            super::changed();
        }
        count
    }
}
impl Drop for ImportedFiles {
    fn drop(&mut self) {
        // The SQL transaction failed, or a later file could not be installed. External edits win.
        for (dir, name, contents) in self.files.drain(..).rev() {
            if let Ok((folder, _guard)) = self.repo.folder(dir) {
                let _ = repository::replace(&folder, &name, Some(&contents), None);
            }
        }
    }
}

impl Repository {
    /// Import only into empty slots. The persistent claims also protect subsequent user deletions.
    pub(crate) fn import_legacy(
        &self,
        tx: &Transaction<'_>,
        folder: &Path,
    ) -> Result<ImportedFiles> {
        let mut staged = ImportedFiles {
            repo: self.clone(),
            _lock: None,
            files: Vec::new(),
        };
        if !legacy_present(folder) || self.profile.canonicalize()? == folder.canonicalize()? {
            return Ok(staged);
        }
        staged._lock = Some(self.lock()?);
        let occupied: HashSet<_> = self
            .entries(false)?
            .into_iter()
            .filter(|v| v.file.is_some())
            .map(|v| v.id)
            .collect();
        for dir in [HISTORY, DIRECTORY] {
            let source = folder.join(dir);
            if !source.try_exists()? {
                continue;
            }
            let _source_guard = crate::skill_packages::pin_selected_directory(&source)?;
            let mut files = fs::read_dir(&source)?.collect::<std::io::Result<Vec<_>>>()?;
            files.sort_by_key(|f| f.file_name());
            let (dest, _guard) = self.folder(dir)?;
            for file in files {
                let path = file.path();
                let ext = path
                    .extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default();
                if !(dir == HISTORY && ext == "json"
                    || dir == DIRECTORY && matches!(ext, "yaml" | "yml"))
                {
                    continue;
                }
                let name = file
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("旧版适配器文件名无法读取"))?;
                let raw = repository::read(&source, &name)?.context("旧版适配器文件已移走")?;
                let stem = path
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .context("适配器文件名为空")?;
                let (id, contents) = if dir == HISTORY {
                    let id = String::from_utf8(URL_SAFE_NO_PAD.decode(stem)?)?;
                    let mut revisions = repository::decode(&raw)?;
                    let extra = revisions.len().saturating_sub(3);
                    if extra == 0 {
                        (id, raw)
                    } else {
                        revisions.drain(..extra);
                        (id, repository::encode(revisions)?)
                    }
                } else {
                    (
                        AgentAdapter::parse(&raw, &self.home)
                            .map(|v| v.id)
                            .unwrap_or_else(|_| stem.to_owned()),
                        raw,
                    )
                };
                let claim = format!("{dir}/{name}");
                if tx.execute(
                    "INSERT OR IGNORE INTO imported(section,id) VALUES('agent-adapter',?1)",
                    [&claim],
                )? == 0
                {
                    continue;
                }
                if occupied.contains(&id) || repository::read(&dest, &name)?.is_some() {
                    continue;
                }
                if id.is_empty() {
                    continue;
                }
                repository::replace(&dest, &name, None, Some(&contents))?;
                staged.files.push((dir, name, contents));
            }
        }
        Ok(staged)
    }
}
