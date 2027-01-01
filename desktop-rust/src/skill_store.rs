pub(crate) mod revision;
pub(crate) mod text;
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::skill_packages::{DeliveryLedger, DeliveryMode, DeliveryTarget, PackageHistory};
use crate::store::{Item, Store};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Binding {
    pub agent: String,
    pub mode: DeliveryMode,
    pub project: Option<PathBuf>,
    pub folder: Option<PathBuf>,
}

impl Binding {
    pub fn id(&self) -> String {
        serde_json::json!([
            self.agent.as_str(),
            &self.mode,
            self.project
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
        ])
        .to_string()
    }
    pub fn target(&self) -> Result<DeliveryTarget> {
        let simple = |p: &Path| {
            p.to_str().is_some()
                && p.is_absolute()
                && !p
                    .components()
                    .any(|x| matches!(x, std::path::Component::ParentDir))
        };
        if self.agent.trim().is_empty() {
            return Err(anyhow::anyhow!("agent 不能为空"));
        }
        let folder = match self.mode {
            DeliveryMode::OnDemand => {
                if !self.project.as_deref().is_some_and(simple) {
                    return Err(anyhow::anyhow!("OnDemand 模式需要项目路径"));
                }
                if self.folder.as_ref().is_some() {
                    return Err(anyhow::anyhow!("OnDemand 模式不允许文件夹"));
                }
                None
            }
            DeliveryMode::NativeProject => {
                if !self.project.as_deref().is_some_and(simple) {
                    return Err(anyhow::anyhow!("NativeProject 模式需要有效的项目路径"));
                }
                let folder = self
                    .folder
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("NativeProject 模式需要文件夹"))?;
                if !simple(folder) || !folder.starts_with(self.project.as_deref().unwrap()) {
                    return Err(anyhow::anyhow!("NativeProject 文件夹必须位于项目内"));
                }
                Some(folder.to_path_buf())
            }
            DeliveryMode::NativeGlobal => {
                if self.project.is_some() {
                    return Err(anyhow::anyhow!("NativeGlobal 模式不允许项目"));
                }
                let folder = self
                    .folder
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("NativeGlobal 模式需要文件夹"))?;
                if !simple(folder) {
                    return Err(anyhow::anyhow!("NativeGlobal 文件夹路径无效"));
                }
                Some(folder.to_path_buf())
            }
        };
        Ok(DeliveryTarget {
            id: self.id(),
            mode: self.mode.clone(),
            skills_root: folder,
        })
    }
}

impl Binding {
    fn for_delivery(&self) -> anyhow::Result<DeliveryTarget> {
        if self.folder.is_none()
            && matches!(
                self.mode,
                DeliveryMode::NativeGlobal | DeliveryMode::NativeProject
            )
        {
            return Ok(DeliveryTarget {
                id: self.id(),
                mode: self.mode.clone(),
                skills_root: None,
            });
        }
        self.target()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SkillRecord {
    pub id: String,
    pub title: String,
    pub slug: String,
    pub source: PathBuf,
    pub body: String,
    pub history: PackageHistory,
    pub bindings: Vec<Binding>,
    pub ledger: DeliveryLedger,
    pub version: i64,
}

impl SkillRecord {
    pub fn draft(store: &Store, existing: Option<&Item>, source: &Path) -> Result<Self> {
        crate::skill_packages::distinct_source(source, &store.dir.join("skill-objects-v2"))?;
        let objects = crate::skill_packages::Objects::profile(&store.dir)?;
        let history = PackageHistory::import_into(&objects, source)?;
        let body = history.current().body()?;

        let title = if let Some(item) = existing {
            item.title.clone()
        } else {
            let file_name = source
                .file_name()
                .ok_or_else(|| anyhow::anyhow!("Source path has no file name"))?;
            let name = file_name
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("File name is not valid UTF-8"))?;
            ensure!(!name.is_empty(), "File name cannot be empty");
            name.to_owned()
        };

        let id = if let Some(item) = existing {
            item.id.clone()
        } else {
            store.new_id()?
        };

        let file_name = source
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("Source path has no file name"))?;
        let slug = file_name
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("文件名包含非 UTF-8 字符"))?
            .to_owned();
        crate::skill_packages::valid_slug(&slug)?;

        Ok(SkillRecord {
            id,
            title,
            slug,
            source: source.to_path_buf(),
            body,
            history,
            bindings: Vec::new(),
            ledger: DeliveryLedger::default(),
            version: 0,
        })
    }

    pub fn bind(&mut self, b: Binding) -> Result<()> {
        b.target()?;

        let binding_id = b.id();
        if let Some(existing) = self.bindings.iter_mut().find(|x| x.id() == binding_id) {
            *existing = b;
        } else {
            self.bindings.push(b);
        }

        Ok(())
    }

    pub fn remove_binding(&mut self, id: &str) {
        self.bindings.retain(|b| b.id() != id);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum WriteAction {
    Save,
    Deliver,
    Retry(String),
    Content,
}

pub(crate) fn load(store: &Store, id: &str) -> Result<Option<SkillRecord>> {
    let table_exists = store.db.query_row(
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='dingdong_skill_packages_v2')",
    [],
    |r| r.get::<_, bool>(0),
)?;
    if !table_exists {
        return Ok(None);
    }

    let raw = store
        .db
        .prepare_cached(
            "SELECT i.title, p.slug, p.source, p.history, p.bindings, p.ledger, p.version, i.body
             FROM dingdong_skill_packages_v2 p
             INNER JOIN items i ON i.section = p.section AND i.id = p.id
             WHERE p.section = 'library' AND p.id = ?1 AND i.kind = 'skill'",
        )?
        .query_row(params![id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
            ))
        })
        .optional()?;

    let Some((title, slug, source, history, bindings, ledger, version, body)) = raw else {
        return Ok(None);
    };
    let objects = crate::skill_packages::Objects::open_profile(&store.dir)?;
    let history = PackageHistory::from_header(&objects, &history)?;
    let bindings: Vec<Binding> = serde_json::from_str(&bindings)?;
    let ledger: DeliveryLedger = serde_json::from_str(&ledger)?;

    Ok(Some(SkillRecord {
        id: id.to_string(),
        title,
        slug,
        source: PathBuf::from(source),
        body,
        history,
        bindings,
        ledger,
        version,
    }))
}

pub(crate) fn ensure_package_schema(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS dingdong_skill_packages_v2 (
            section TEXT NOT NULL DEFAULT 'library',
            id TEXT NOT NULL,
            slug TEXT NOT NULL,
            source TEXT NOT NULL,
            history TEXT NOT NULL,
            active_digest TEXT NOT NULL,
            bindings TEXT NOT NULL,
            ledger TEXT NOT NULL,
            version INTEGER NOT NULL,
            PRIMARY KEY (section, id),
            FOREIGN KEY (section, id) REFERENCES items (section, id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS detached_skill_versions (
            id TEXT PRIMARY KEY, section TEXT NOT NULL DEFAULT 'library' CHECK(section='library'),
            version INTEGER NOT NULL,
            FOREIGN KEY(section,id) REFERENCES items(section,id) ON DELETE CASCADE
        );",
    )?;

    Ok(())
}

/// Reattaching the same item must not make an older package editor current.
pub(crate) fn next_version(db: &rusqlite::Connection, id: &str, current: i64) -> Result<i64> {
    let last = if current > 0 {
        current
    } else {
        db.query_row(
            "SELECT version FROM detached_skill_versions WHERE id=?1",
            [id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0)
    };
    last.checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("版本记录已变化，请重新打开"))
}

pub(crate) fn save(
    store: &Store,
    doc: &mut SkillRecord,
    action: WriteAction,
) -> Result<Vec<crate::skill_packages::DeliveryOutcome>> {
    let tx = rusqlite::Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let (attempted, ledger, version) = persist_in(&tx, doc, action, None)?;
    tx.commit()?;
    doc.version = version;
    doc.ledger = ledger;
    Ok(attempted)
}
pub(crate) fn save_in(
    tx: &rusqlite::Transaction<'_>,
    doc: &mut SkillRecord,
    action: WriteAction,
) -> Result<Vec<crate::skill_packages::DeliveryOutcome>> {
    save_from_source_in(tx, doc, action, None)
}

pub(crate) fn save_from_source_in(
    tx: &rusqlite::Transaction<'_>,
    doc: &mut SkillRecord,
    action: WriteAction,
    installed: Option<&str>,
) -> Result<Vec<crate::skill_packages::DeliveryOutcome>> {
    let (attempted, ledger, version) = persist_in(tx, doc, action, installed)?;
    doc.version = version;
    doc.ledger = ledger;
    Ok(attempted)
}
fn persist_in(
    tx: &rusqlite::Transaction<'_>,
    doc: &mut SkillRecord,
    action: WriteAction,
    installed: Option<&str>,
) -> Result<(
    Vec<crate::skill_packages::DeliveryOutcome>,
    DeliveryLedger,
    i64,
)> {
    ensure_package_schema(tx)?;

    let current_version: i64 = tx
        .prepare_cached(
            "SELECT version FROM dingdong_skill_packages_v2 WHERE section = 'library' AND id = ?1",
        )?
        .query_row(params![&doc.id], |row| row.get::<_, i64>(0))
        .optional()?
        .unwrap_or(0);

    ensure!(current_version == doc.version, "数据已过期，请重新加载");

    let existing_item_kind: Option<String> = tx
        .prepare_cached("SELECT kind FROM items WHERE section = 'library' AND id = ?1")?
        .query_row(params![&doc.id], |row| row.get::<_, String>(0))
        .optional()?;

    if let Some(kind) = &existing_item_kind {
        ensure!(kind == "skill", "此条目已被占用，无法复用此 ID");
    }

    if doc.version == 0 && doc.history.revision_digests().len() == 1 && existing_item_kind.is_some()
    {
        let profile = doc
            .history
            .current()
            .objects()?
            .directory()
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Skill 资料目录不可用"))?
            .to_owned();
        if text::attach_previous(tx, &profile, &doc.id, &doc.title, &mut doc.history, true)?
            && doc.bindings.is_empty()
        {
            crate::legacy::managed_skills::preserve_resource_scope(tx, &doc.id, &doc.bindings)?;
        }
    }
    doc.history.note_package_source(&doc.title, installed);
    crate::skill_packages::valid_slug(&doc.slug)?;
    ensure!(!doc.title.is_empty(), "标题不能为空");

    if matches!(action, WriteAction::Content) {
        doc.body = doc.history.current().body()?;
    }
    let body = doc.body.as_str();
    let source = doc
        .source
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("源路径包含非 UTF-8 字符"))?;
    let updated = chrono::Utc::now().timestamp_millis();
    if matches!(action, WriteAction::Content) && doc.version > 0 {
        let (bindings_json, ledger_json) = tx.query_row(
            "SELECT bindings, ledger FROM dingdong_skill_packages_v2 WHERE section='library' AND id=?1",
            [&doc.id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        doc.bindings = serde_json::from_str(&bindings_json)?;
        doc.ledger = serde_json::from_str(&ledger_json)?;
    }
    if let WriteAction::Retry(id) = &action
        && doc.version > 0
    {
        let proposed = doc.bindings.iter().find(|b| b.id() == *id).cloned();
        let raw: String = tx.query_row(
            "SELECT bindings FROM dingdong_skill_packages_v2 WHERE section='library' AND id=?1",
            [&doc.id],
            |r| r.get::<_, String>(0),
        )?;
        let mut saved: Vec<Binding> = serde_json::from_str(&raw)?;
        let target = saved
            .iter_mut()
            .find(|b| b.id() == *id)
            .ok_or_else(|| anyhow::anyhow!("binding not found"))?;
        *target = proposed.ok_or_else(|| anyhow::anyhow!("proposed binding missing"))?;
        doc.bindings = saved;
    }
    let mut ledger = doc.ledger.clone();

    let attempted: Vec<crate::skill_packages::DeliveryOutcome> = match &action {
        WriteAction::Save => Vec::new(),
        WriteAction::Content => Vec::new(),
        WriteAction::Deliver => {
            ensure!(!doc.bindings.is_empty(), "请选择交付目标");
            let targets = doc
                .bindings
                .iter()
                .map(Binding::for_delivery)
                .collect::<Result<Vec<_>>>()?;
            ledger.deliver_selected(doc.history.current(), &doc.slug, &targets)
        }
        WriteAction::Retry(id) => {
            let selected = doc
                .bindings
                .iter()
                .find(|b| b.id() == *id)
                .ok_or_else(|| anyhow::anyhow!("未找到绑定"))?;
            let repaired = selected.for_delivery()?;
            if ledger.rows().get(id).is_some_and(|r| r.target == repaired) {
                vec![ledger.retry_failed(doc.history.current(), &doc.slug, id)?]
            } else {
                vec![ledger.retry_selected(doc.history.current(), &doc.slug, &repaired)?]
            }
        }
    };
    tx.execute(
        "INSERT INTO items (section, id, kind, title, body, groups, source, updated)
         VALUES ('library', ?1, 'skill', ?2, ?3, '[]', ?4, ?5)
         ON CONFLICT (section, id) DO UPDATE SET
            body = excluded.body,
            source = excluded.source,
            updated = excluded.updated",
        params![&doc.id, &doc.title, &body, &source, updated],
    )?;

    let next_version = next_version(tx, &doc.id, doc.version)?;
    let bindings = serde_json::to_string(&doc.bindings)?;
    let ledger_text = serde_json::to_string(&ledger)?;

    if doc.version == 0 || matches!(action, WriteAction::Content) {
        tx.execute(
            "INSERT INTO dingdong_skill_packages_v2 (section, id, slug, source, history, bindings, ledger, version, active_digest)
         VALUES ('library', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (section, id) DO UPDATE SET
            slug = excluded.slug,
            source = excluded.source,
            history = excluded.history,
            bindings = excluded.bindings,
            ledger = excluded.ledger,
            version = excluded.version,
            active_digest = excluded.active_digest",
            params![doc.id, doc.slug, source, doc.history.to_header()?, bindings, ledger_text, next_version, doc.history.current_digest()],
        )?;
    } else {
        let affected = tx.execute(
            "UPDATE dingdong_skill_packages_v2 SET bindings=?1, ledger=?2, version=?3 WHERE section='library' AND id=?4",
            params![bindings, ledger_text, next_version, doc.id],
        )?;
        if affected != 1 {
            anyhow::bail!("未找到技能记录");
        }
    }

    crate::store::resources::skill_saved(
        tx,
        &doc.id,
        doc.history.current_digest(),
        &doc.bindings,
        &attempted,
    )?;
    crate::store::refresh_search(tx)?;
    Ok((attempted, ledger, next_version))
}

use std::collections::{BTreeMap, BTreeSet};

use crate::skill_packages::{BlobRef, Objects, Snapshot};

#[derive(Debug, Clone)]
pub(crate) struct ActiveManifest {
    pub digest: String,
    pub files: BTreeMap<String, BlobRef>,
    pub empty_directories: BTreeSet<String>,
}

pub(crate) fn active_snapshot(store: &Store, id: &str) -> Result<Option<Snapshot>> {
    let table_exists: bool = store
        .db
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='dingdong_skill_packages_v2'",
            [],
            |row| row.get::<_, i64>(0),
        )? > 0;
    if !table_exists {
        return Ok(None);
    }

    let digest: Option<String> = store
        .db
        .query_row(
            "SELECT p.active_digest FROM dingdong_skill_packages_v2 p JOIN items i ON i.section=p.section AND i.id=p.id WHERE p.section='library' AND p.id=? AND i.kind='skill'",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;

    let digest = match digest {
        Some(h) => h,
        None => return Ok(None),
    };

    let objects = Objects::open_profile(&store.dir)?;
    Ok(Some(Snapshot::load_manifest(&objects, &digest)?))
}

pub(crate) fn active_manifest(store: &Store, id: &str) -> Result<Option<ActiveManifest>> {
    let history = active_snapshot(store, id)?;
    match history {
        Some(current) => Ok(Some(ActiveManifest {
            digest: current.digest(),
            files: current.files().clone(),
            empty_directories: current.empty_directories().clone(),
        })),
        None => Ok(None),
    }
}

pub(crate) fn read_active_file(
    store: &Store,
    id: &str,
    path: &str,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>> {
    crate::skill_packages::valid_relative(path)?;

    let history = active_snapshot(store, id)?;
    match history {
        Some(current) => {
            let entry = match current.files().get(path) {
                Some(e) => e,
                None => return Ok(None),
            };

            ensure!(
                entry.bytes <= max_bytes as u64,
                "file size exceeds max_bytes"
            );

            let mut bytes = Vec::new();
            bytes.try_reserve_exact(entry.bytes as usize)?;

            current.copy_file(path, &mut bytes)?;
            Ok(Some(bytes))
        }
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill_packages::DeliveryStatus;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_draft_lifecycle_and_history_restore() {
        let base = tempdir().unwrap();
        let profile_dir = base.path().join("profile");
        fs::create_dir_all(&profile_dir).unwrap();

        let source_dir = base.path().join("review-pr");
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("SKILL.md"), "v1").unwrap();
        fs::create_dir_all(source_dir.join("scripts")).unwrap();
        fs::write(source_dir.join("scripts/a"), b"abc").unwrap();

        let project_dir = base.path().join("project");
        fs::create_dir_all(&project_dir).unwrap();

        let store = Store::open(&profile_dir, false).unwrap();

        let mut doc = SkillRecord::draft(&store, None, &source_dir).unwrap();
        assert_eq!(doc.version, 0);

        let binding = Binding {
            agent: "Codex".to_string(),
            mode: DeliveryMode::OnDemand,
            project: Some(project_dir.clone()),
            folder: None,
        };
        doc.bind(binding).unwrap();

        let loaded_before_save = load(&store, &doc.id).unwrap();
        assert!(loaded_before_save.is_none());

        let outcomes = save(&store, &mut doc, WriteAction::Deliver).unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].status, DeliveryStatus::AwaitingMatch);

        let reader = Store::reader(&profile_dir).unwrap();
        let reloaded = load(&reader, &doc.id).unwrap();
        assert!(reloaded.is_some());
        let reloaded = reloaded.unwrap();
        assert_eq!(reloaded.version, doc.version);

        let original_digest = reloaded.history.current_digest().to_owned();

        // Change source body string to "v2"
        fs::write(source_dir.join("SKILL.md"), "v2").unwrap();

        // Check but reload observed v1 and no scope changes
        let review = doc.history.check_selected(&source_dir).unwrap();
        let observed = load(&store, &doc.id).unwrap().unwrap();
        assert_eq!(observed.body.as_bytes(), b"v1");
        assert_eq!(observed.bindings.len(), doc.bindings.len());

        // Apply explicit confirmed review and save Content, reload v2
        doc.history
            .apply_reviewed(&review, review.digest())
            .unwrap();
        save(&store, &mut doc, WriteAction::Content).unwrap();
        let reloaded_after_content = load(&store, &doc.id).unwrap().unwrap();
        assert_eq!(reloaded_after_content.body.as_bytes(), b"v2");

        // Remove bindings in local struct only simulating unsaved scope edits
        doc.bindings.clear();

        // Restore history to original and save Content
        doc.history.restore(&original_digest).unwrap();
        save(&store, &mut doc, WriteAction::Content).unwrap();

        let final_reloaded = load(&Store::reader(&profile_dir).unwrap(), &doc.id)
            .unwrap()
            .unwrap();
        assert_eq!(final_reloaded.bindings.len(), 1);
        assert_eq!(final_reloaded.body.as_bytes(), b"v1");

        // Simulate a second copy outdated (clone doc prior to state update); stale save errors
        let mut stale = doc.clone();
        save(&store, &mut doc, WriteAction::Save).unwrap();
        assert!(save(&store, &mut stale, WriteAction::Save).is_err());
    }

    #[test]
    fn restore_keeps_only_the_library_section_targets() -> Result<()> {
        let root = tempdir()?;
        let source = root.path().join("demo");
        fs::create_dir(&source)?;
        fs::write(source.join("SKILL.md"), "first")?;
        let store = Store::open(&root.path().join("profile"), false)?;
        let mut doc = SkillRecord::draft(&store, None, &source)?;
        let first = doc.history.current_digest().to_owned();
        ensure_package_schema(&store.db)?;
        // Insert another section first to catch unqualified lookups by ID.
        store.db.execute(
            "INSERT INTO items(section,id,kind,title,body,groups,source,updated)
             VALUES('clip',?1,'text','Synthetic','Other content','[]','',1)",
            [&doc.id],
        )?;
        store.db.execute(
            "INSERT INTO dingdong_skill_packages_v2
             (section,id,slug,source,history,active_digest,bindings,ledger,version)
             VALUES('clip',?1,'other','',?2,?3,'[]',?4,1)",
            params![
                &doc.id,
                doc.history.to_header()?,
                &first,
                serde_json::to_string(&doc.ledger)?
            ],
        )?;
        doc.bind(Binding {
            agent: "Codex".into(),
            mode: DeliveryMode::OnDemand,
            project: Some(root.path().to_path_buf()),
            folder: None,
        })?;
        save(&store, &mut doc, WriteAction::Deliver)?;
        let targets = doc.bindings.clone();
        let ledger = serde_json::to_value(&doc.ledger)?;
        fs::write(source.join("SKILL.md"), "second")?;
        let review = doc.history.check_selected(&source)?;
        doc.history.apply_reviewed(&review, review.digest())?;
        save(&store, &mut doc, WriteAction::Content)?;
        doc.history.restore(&first)?;
        save(&store, &mut doc, WriteAction::Content)?;
        let saved = load(&store, &doc.id)?.unwrap();
        assert_eq!(saved.body, "first");
        assert_eq!(saved.bindings, targets);
        assert_eq!(serde_json::to_value(&saved.ledger)?, ledger);
        Ok(())
    }

    #[test]
    fn test_delivery_retry_and_receipts() {
        let base = tempdir().unwrap();
        let profile_dir = base.path().join("profile");
        fs::create_dir_all(&profile_dir).unwrap();

        let source_dir = base.path().join("review-pr");
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("SKILL.md"), "v1").unwrap();

        let project_dir = base.path().join("project");
        fs::create_dir_all(&project_dir).unwrap();

        let good_root = project_dir.join("good");
        fs::create_dir_all(&good_root).unwrap();

        let bad_root = project_dir.join("bad");
        // bad future root path missing

        let store = Store::open(&profile_dir, false).unwrap();

        let mut doc = SkillRecord::draft(&store, None, &source_dir).unwrap();

        let binding1 = Binding {
            agent: "Agent1".to_string(),
            mode: DeliveryMode::NativeProject,
            project: Some(project_dir.clone()),
            folder: Some(good_root.clone()),
        };
        let binding2 = Binding {
            agent: "Agent2".to_string(),
            mode: DeliveryMode::NativeProject,
            project: Some(project_dir.clone()),
            folder: Some(bad_root.clone()),
        };

        doc.bind(binding1).unwrap();
        doc.bind(binding2).unwrap();

        let outcomes = save(&store, &mut doc, WriteAction::Deliver).unwrap();
        assert_eq!(outcomes.len(), 2);

        let installed_outcome = outcomes
            .iter()
            .find(|o| o.status == DeliveryStatus::Installed)
            .unwrap();
        let failed_outcome = outcomes
            .iter()
            .find(|o| o.status == DeliveryStatus::Failed)
            .unwrap();

        let installed_id = installed_outcome.target.id.clone();
        let failed_id = failed_outcome.target.id.clone();
        assert_ne!(installed_id, failed_id);

        let delivered_file = good_root.join("review-pr").join("SKILL.md");
        assert!(delivered_file.exists());

        // Change good target on disk externally
        fs::write(&delivered_file, "modified").unwrap();

        // Create bad folder
        fs::create_dir_all(&bad_root).unwrap();

        // save Retry(bad.id()) returns exactly one Installed and does not rewrite good
        let bad_id = failed_id;
        let retry_outcomes = save(&store, &mut doc, WriteAction::Retry(bad_id)).unwrap();
        assert_eq!(retry_outcomes.len(), 1);
        assert_eq!(retry_outcomes[0].status, DeliveryStatus::Installed);

        // Verify good target was not rewritten
        assert_eq!(fs::read_to_string(&delivered_file).unwrap(), "modified");

        // Reopen persisted doc
        let reloaded_doc = load(&store, &doc.id).unwrap().unwrap();
        assert_eq!(reloaded_doc.ledger.rows().len(), 2);
        assert_eq!(reloaded_doc.bindings.len(), 2);

        // Stable scope unchanged
        assert_eq!(reloaded_doc.bindings[0].folder, Some(good_root.clone()));
        assert_eq!(reloaded_doc.bindings[1].folder, Some(bad_root.clone()));

        // Retry good (already installed) returns error
        let good_id = installed_id;
        let retry_good_result = save(
            &store,
            &mut reloaded_doc.clone(),
            WriteAction::Retry(good_id),
        );
        assert!(retry_good_result.is_err());
    }
    #[test]
    fn test_corrected_target_path() {
        let tempdir = tempfile::tempdir().unwrap();
        let store = Store::open(&tempdir.path().join("profile"), false).unwrap();
        let project_dir = tempdir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();

        let source_dir = tempdir.path().join("demo");
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("SKILL.md"), "v").unwrap();
        let mut doc = SkillRecord::draft(&store, None, &source_dir).unwrap();
        let b = Binding {
            agent: "Codex".to_string(),
            mode: DeliveryMode::NativeProject,
            project: Some(project_dir.clone()),
            folder: Some(project_dir.join("missing")),
        };
        let id = b.id();
        doc.bind(b.clone()).unwrap();

        let outcome = save(&store, &mut doc, WriteAction::Deliver).unwrap();
        assert_eq!(outcome[0].status, DeliveryStatus::Failed);

        let replacement = project_dir.join("valid");
        std::fs::create_dir_all(&replacement).unwrap();
        doc.bind(Binding {
            folder: Some(replacement.clone()),
            ..b
        })
        .unwrap();

        let receipts = save(&store, &mut doc, WriteAction::Retry(id)).unwrap();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].status, DeliveryStatus::Installed);
        assert_eq!(
            std::fs::read_to_string(replacement.join("demo/SKILL.md")).unwrap(),
            "v"
        );
    }
    #[test]
    fn legacy_attach_preserves_library_metadata() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = Store::open(tmp.path(), false).unwrap();
        let source = tmp.path().join("old");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("SKILL.md"), "imported skill").unwrap();

        let item = crate::store::Item {
            section: crate::store::Section::Library,
            id: "legacy".into(),
            kind: "skill".into(),
            title: "old title".into(),
            body: "plain".into(),
            groups: vec!["original".into()],
            source: "old".into(),
            updated: 10,
            pinned: true,
            enabled: false,
            copies: 7,
        };
        store.put(item.section, &item).unwrap();

        let mut draft = SkillRecord::draft(&store, Some(&item), &source).unwrap();
        save(&store, &mut draft, WriteAction::Save).unwrap();

        let row = store.db.query_row(
        "SELECT title,body,groups,pinned,enabled,copies FROM items WHERE id='legacy' AND section='library'",
        [],
        |r| Ok((
            r.get::<_, String>(0).unwrap(),
            r.get::<_, String>(1).unwrap(),
            r.get::<_, String>(2).unwrap(),
            r.get::<_, bool>(3).unwrap(),
            r.get::<_, bool>(4).unwrap(),
            r.get::<_, i64>(5).unwrap(),
        )),
    ).unwrap();

        assert_eq!(row.0, "old title");
        assert_eq!(row.1, "imported skill");
        assert_eq!(
            serde_json::from_str::<Vec<String>>(&row.2).unwrap(),
            vec!["original"]
        );
        assert!(row.3);
        assert!(!row.4);
        assert_eq!(row.5, 7);
    }

    #[test]
    fn large_shared_attachment_memory_and_disk_contract() -> anyhow::Result<()> {
        use std::io::Write;
        let base = tempfile::tempdir()?;
        let profile = base.path().join("profile");
        let source = base.path().join("demo");
        std::fs::create_dir_all(&source)?;
        let project_good = base.path().join("project/good");
        std::fs::create_dir_all(&project_good)?;
        let project_bad = base.path().join("project/bad");
        std::fs::create_dir_all(base.path().join("project"))?;
        std::fs::create_dir_all(source.join("assets"))?;
        std::fs::write(source.join("SKILL.md"), "v0")?;
        let chunk = [69u8; 65536];
        let file = std::fs::File::create(source.join("assets/large.bin"))?;
        let mut writer = std::io::BufWriter::new(file);
        for _ in 0..256 {
            writer.write_all(&chunk)?;
        }
        writer.flush()?;
        drop(writer);
        let store = Store::open(&profile, false)?;
        let mut doc = SkillRecord::draft(&store, None, &source)?;
        let good = Binding {
            agent: "Codex".into(),
            mode: DeliveryMode::NativeProject,
            project: Some(base.path().join("project")),
            folder: Some(project_good.clone()),
        };
        let bad = Binding {
            agent: "OpenCode".into(),
            folder: Some(project_bad.clone()),
            ..good.clone()
        };
        let bad_id = bad.id();
        doc.bind(good)?;
        doc.bind(bad)?;
        save(&store, &mut doc, WriteAction::Save)?;
        for i in 1..=5 {
            std::fs::write(source.join("SKILL.md"), format!("v{i}"))?;
            let preview = doc.history.check_selected(&source)?;
            doc.history.apply_reviewed(&preview, preview.digest())?;
            save(&store, &mut doc, WriteAction::Content)?;
        }
        let reader = Store::reader(&profile)?;
        let mut loaded = load(&reader, &doc.id)?.unwrap();
        let objects = loaded.history.current().objects()?.clone();
        assert_eq!(objects.payload_bytes_read(), 0);
        assert_eq!(loaded.history.revision_digests().len(), 6);
        save(&store, &mut loaded, WriteAction::Save)?;
        assert_eq!(objects.payload_bytes_read(), 0);
        println!(
            "open_payload_bytes=0 config_save_payload_bytes={}",
            objects.payload_bytes_read()
        );
        let blobs = profile.join("skill-objects-v2/blobs");
        let mut blob_count = 0;
        let mut blob_sum = 0;
        for entry in std::fs::read_dir(&blobs)? {
            let p = entry?.path();
            if p.is_file() {
                blob_count += 1;
                blob_sum += std::fs::metadata(&p)?.len();
            }
        }
        assert_eq!(blob_count, 7);
        assert_eq!(blob_sum, 16 * 1024 * 1024 + 6 * 2);
        let manifests = profile.join("skill-objects-v2/manifests");
        let mut manifest_count = 0;
        let mut manifest_bytes = 0;
        for entry in std::fs::read_dir(&manifests)? {
            let p = entry?.path();
            if p.is_file() {
                manifest_count += 1;
                manifest_bytes += std::fs::metadata(&p)?.len();
            }
        }
        assert_eq!(manifest_count, 6);
        assert!(manifest_bytes < 32 * 1024);
        let db = profile.join("dingdong.sqlite3");
        let wal = profile.join("dingdong.sqlite3-wal");
        let mut db_size = 0;
        db_size += std::fs::metadata(&db)?.len();
        if wal.exists() {
            db_size += std::fs::metadata(&wal)?.len();
        }
        assert!(db_size < 4 * 1024 * 1024);
        println!("metrics: blobs={} sum={}", blob_count, blob_sum);
        println!(
            "metrics: manifests={} bytes={}",
            manifest_count, manifest_bytes
        );
        println!("metrics: db={} bytes={}", db.exists(), db_size);
        let result = save(&store, &mut loaded, WriteAction::Deliver)?;
        assert_eq!(result.len(), 2);
        assert!(result.iter().any(|r| r.status == DeliveryStatus::Installed));
        assert!(result.iter().any(|r| r.status == DeliveryStatus::Failed));
        std::fs::write(project_good.join("demo/SKILL.md"), "sentinel")?;
        std::fs::create_dir_all(&project_bad)?;
        let counter_before = objects.payload_bytes_read();
        let result = save(&store, &mut loaded, WriteAction::Retry(bad_id))?;
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].status, DeliveryStatus::Installed);
        assert_eq!(
            objects.payload_bytes_read() - counter_before,
            16 * 1024 * 1024 + 2
        );
        assert_eq!(
            std::fs::read_to_string(project_good.join("demo/SKILL.md"))?,
            "sentinel"
        );
        println!(
            "after: read_delta={} counter_before={}",
            objects.payload_bytes_read() - counter_before,
            counter_before
        );
        Ok(())
    }
    #[test]
    fn read_api_limits() -> anyhow::Result<()> {
        let base = tempfile::tempdir()?;
        let profile = base.path().to_path_buf();
        let source = profile.join("source");
        std::fs::create_dir_all(&source)?;
        std::fs::create_dir_all(source.join("assets"))?;
        std::fs::create_dir_all(source.join("references/empty"))?;
        std::fs::write(source.join("SKILL.md"), "test")?;
        std::fs::write(source.join("assets/a.bin"), "hello world")?;
        std::fs::write(source.join("assets/b.bin"), "abc")?;
        let store = Store::open(&profile, false)?;
        assert!(active_manifest(&store, "absent")?.is_none());
        let mut doc = SkillRecord::draft(&store, None, &source)?;
        save(&store, &mut doc, WriteAction::Save)?;
        assert!(active_manifest(&store, "absent")?.is_none());
        store.db.execute(
            "UPDATE dingdong_skill_packages_v2 SET history=?1 WHERE id=?2",
            params!["{}", doc.id],
        )?;
        let manifest = active_manifest(&store, &doc.id)?.unwrap();
        assert_eq!(manifest.digest, doc.history.current_digest());
        assert!(manifest.empty_directories.contains("references/empty"));
        assert_eq!(manifest.files.len(), 3);
        for (path, f) in &manifest.files {
            assert_eq!(f.bytes, std::fs::metadata(source.join(path))?.len());
        }
        let content = read_active_file(&store, &doc.id, "assets/a.bin", 1024)?;
        assert_eq!(content.as_deref(), Some(b"hello world".as_slice()));
        assert!(read_active_file(&store, &doc.id, "assets/a.bin", 5).is_err());
        assert!(read_active_file(&store, &doc.id, "../SKILL.md", 1024).is_err());
        assert_eq!(
            read_active_file(&store, &doc.id, "missing.bin", 1024)?,
            None
        );
        Ok(())
    }
    #[test]
    fn refuse_source_containing_profile_before_creating_objects() {
        let dir = tempdir().unwrap();
        let source = dir.path().to_owned();
        fs::write(source.join("SKILL.md"), "selected").unwrap();
        let profile = source.join("profile");
        let store = Store::open(&profile, false).unwrap();
        let objects_root = profile.join("skill-objects-v2");
        let result = SkillRecord::draft(&store, None, &source);
        assert!(result.is_err());
        assert!(!objects_root.exists());
    }
}
