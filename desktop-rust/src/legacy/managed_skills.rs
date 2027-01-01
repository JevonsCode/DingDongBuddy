//! Reads verified Skill artifacts under the selected legacy library.
use crate::bridge::library_api::cache_snapshot;
use crate::skill_packages::{
    DeliveryLedger, DeliveryMode, Objects, PackageHistory, Snapshot, distinct_source, valid_slug,
};
use crate::skill_store::Binding;
use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

pub(super) enum PackageImport {
    Unmanaged,
    Already,
    Imported,
    Unavailable(String),
}

// The first Flutter versions kept Skill Packages/<name>/SKILL.md without
// recording a digest or linking the directory name to the resource ID.
type BodyIndex = BTreeMap<[u8; 32], Option<PathBuf>>;
#[derive(Default)]
pub(super) struct FlatPackages {
    by_body: Option<Result<BodyIndex>>,
}

impl FlatPackages {
    fn index(selected: &Path) -> Result<BodyIndex> {
        let root = selected.join("Skill Packages");
        // A text-only library can legitimately have no package store at all.
        // Inspect the entry itself so a dangling link is never treated as absent.
        match std::fs::symlink_metadata(&root) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BodyIndex::new()),
            Err(e) => return Err(e.into()),
            Ok(meta) => ensure!(meta.is_dir(), "旧版 Skill 目录无效"),
        }
        let _pins = crate::skill_packages::pin_selected_directory(&root)?;
        let mut by_body = BTreeMap::new();
        for entry in std::fs::read_dir(root)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            ensure!(!kind.is_symlink(), "旧版 Skill 目录不允许链接");
            if !kind.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if !name.to_str().is_some_and(|n| valid_slug(n).is_ok()) {
                continue;
            }
            let dir = entry.path();
            let file = match crate::skill_packages::open_selected_child(&dir, "SKILL.md") {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let mut buf = Vec::new();
            file.take(32 * 1024 * 1024 + 1).read_to_end(&mut buf)?;
            ensure!(buf.len() <= 32 * 1024 * 1024, "旧版 Skill 正文过大");
            let key: [u8; 32] = Sha256::digest(&buf).into();
            by_body
                .entry(key)
                .and_modify(|p| *p = None)
                .or_insert(Some(dir));
        }
        Ok(by_body)
    }
    fn find(&mut self, selected: &Path, body: &str, hint: Option<&str>) -> Result<Option<PathBuf>> {
        let hint = hint.filter(|h| !h.is_empty());
        let index = self
            .by_body
            .get_or_insert_with(|| Self::index(selected))
            .as_ref()
            .map_err(|_| anyhow!("无法核实旧版 Skill 目录"))?;
        let key: [u8; 32] = Sha256::digest(body.as_bytes()).into();
        let Some(candidate) = index.get(&key) else {
            ensure!(hint.is_none(), "未找到与旧版正文一致的 Skill 包");
            return Ok(None);
        };
        ensure!(!body.trim().is_empty(), "缺少旧版 Skill 正文");
        let dir = candidate.as_ref().context("多个旧版 Skill 包的正文相同")?;
        if let Some(path) = hint {
            let parts = path.split(['/', '\\']).collect::<Vec<_>>();
            let name = dir
                .file_name()
                .and_then(|v| v.to_str())
                .context("Skill 目录名无效")?;
            ensure!(
                !parts.iter().any(|p| matches!(*p, "." | ".."))
                    && matches!(parts.as_slice(),[..,"Skill Packages",leaf] | [..,"Skill Packages",leaf,"SKILL.md"] if *leaf==name),
                "旧版 Skill 目录与正文不匹配"
            );
        }
        Ok(Some(dir.clone()))
    }
}

pub(super) fn attach(
    tx: &rusqlite::Transaction<'_>,
    profile: &Path,
    selected: &Path,
    row: &Value,
    upgrading: bool,
    inserted: bool,
    flat: &mut FlatPackages,
) -> Result<PackageImport> {
    if row["type"].as_str() != Some("skill") {
        return Ok(PackageImport::Unmanaged);
    }

    let id = row["id"].as_str().ok_or_else(|| anyhow!("missing id"))?;

    if upgrading
        && ["skillPackageDigest", "packagePath"]
            .iter()
            .any(|&key| !row[key].is_null() && !row[key].is_string())
    {
        return Ok(PackageImport::Unavailable(
            "旧版 Skill 包信息无效".to_owned(),
        ));
    }
    let allow_flat = upgrading && row["skillPackageDigest"].is_null();
    if !allow_flat && row["skillPackageDigest"].is_null() && row["packagePath"].is_null() {
        return Ok(PackageImport::Unmanaged);
    }
    crate::skill_store::ensure_package_schema(tx)?;
    if !matches_resource(tx, id, row)? {
        return Ok(PackageImport::Already);
    }
    if upgrading && !inserted && !unchanged_import(tx, id, row)? {
        return Ok(PackageImport::Already);
    }
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM legacy_managed_skill_import WHERE id=?1) OR EXISTS(SELECT 1 FROM dingdong_skill_packages_v2 WHERE section='library' AND id=?1) OR EXISTS(SELECT 1 FROM managed_skill_heads WHERE id=?1)",
        [id], |r| r.get::<_, bool>(0),
    )? {
        if upgrading && !inserted {
            return relocate_import(tx, profile, selected, row, id);
        }
        return Ok(PackageImport::Already);
    }

    let prepared: Result<Option<(PathBuf, PackageHistory, String)>> = (|| {
        let body = row["content"].as_str().context("缺少旧版库正文")?;
        let (path, expected) = match selected_artifact(selected, row)? {
            Some((path, expected)) => (path, Some(expected)),
            None if allow_flat => {
                let Some(path) = flat.find(selected, body, row["packagePath"].as_str())? else {
                    return Ok(None);
                };
                (path, None)
            }
            None => return Ok(None),
        };
        let _selected = crate::skill_packages::pin_selected_directory(&path)?;
        let preview = Snapshot::inspect_selected(&path)?;
        let modes = executable_files(&preview);
        if let Some(expected) = expected {
            ensure!(
                matches_digest(&preview, &modes, &expected),
                "旧版包摘要与文件内容不符"
            );
        } else {
            ensure!(
                preview
                    .files()
                    .keys()
                    .any(|f| !matches!(f.as_str(), "SKILL.md" | ".dingdong-skill-deployment.json")),
                "旧版 Skill 附件缺失"
            );
        }
        ensure!(
            preview.files()["SKILL.md"].hash == format!("{:x}", Sha256::digest(body.as_bytes())),
            "旧版库正文与 SKILL.md 不同"
        );
        distinct_source(&path, &profile.join("skill-objects-v2"))?;
        let objects = Objects::profile(profile)?;
        let history = PackageHistory::import_into(&objects, &path)?;
        ensure!(
            history.current_digest() == preview.digest()
                && history.current().body()? == body
                && executable_files(history.current()) == modes,
            "导入时旧版包已改变"
        );
        let name =
            crate::store::resources::skill_meta(row["title"].as_str().unwrap_or(""), body, row).0;
        let slug = if valid_slug(&name).is_ok() {
            name
        } else {
            id.to_owned()
        };
        Ok(Some((path, history, slug)))
    })();

    let (path, mut history, slug) = match prepared {
        Ok(Some(v)) => v,
        Ok(None) => return Ok(PackageImport::Unmanaged),
        Err(e) => return Ok(PackageImport::Unavailable(e.to_string())),
    };

    let (path, bindings) = if upgrading {
        let cached = match cache_snapshot(profile, history.current()) {
            Ok(path) => path,
            Err(error) => return Ok(PackageImport::Unavailable(error.to_string())),
        };
        point_to_cache(tx, id, &path, &cached, history.current_digest())?;
        (cached, Vec::new())
    } else {
        (path, bindings(row))
    };
    crate::skill_store::text::attach_previous(
        tx,
        profile,
        id,
        row["title"].as_str().unwrap_or(""),
        &mut history,
        false,
    )?;
    let binding_ids = binding_ids(&bindings)?;

    tx.execute(
        "INSERT INTO dingdong_skill_packages_v2 (section,id,slug,source,history,bindings,ledger,version,active_digest) VALUES (?,?,?,?,?,?,?,?,?)",
        params![
            "library",
            id,
            &slug,
            path.to_str().context("旧版数据路径不是 UTF-8")?,
            history.to_header()?,
            serde_json::to_string(&bindings)?,
            serde_json::to_string(&DeliveryLedger::default())?,
            crate::skill_store::next_version(tx,id,0)?,
            history.current_digest(),
        ],
    )?;

    tx.execute(
        "INSERT INTO legacy_managed_skill_import (id, binding_ids, preserve_scope) VALUES (?,?,1)",
        params![id, &binding_ids],
    )?;

    tx.execute(
        "INSERT INTO managed_skill_heads (id,digest, bindings) VALUES (?,?, 'null')",
        params![id, history.current_digest()],
    )?;

    Ok(PackageImport::Imported)
}

/// Only augment an imported package whose current revision is still the original.
/// An unavailable chain can be retried independently of the package import marker.
pub(super) fn recover_versions(
    tx: &rusqlite::Transaction<'_>,
    profile: &Path,
    selected: &Path,
    row: &Value,
) -> Result<Option<usize>> {
    let id = row["id"].as_str().context("missing Skill ID")?;
    let body = row["content"].as_str().context("missing Skill body")?;
    let saved:Option<(String,String)>=tx.prepare_cached(
        "SELECT p.history,p.active_digest FROM dingdong_skill_packages_v2 p
         JOIN imported USING(section,id) JOIN items i USING(section,id)
         JOIN item_meta m USING(section,id) JOIN legacy_managed_skill_import l USING(id)
         JOIN managed_skill_heads h USING(id)
         WHERE p.section='library' AND p.id=?1 AND i.kind='skill' AND i.body=?2
         AND json_extract(m.document,'$.id')=?1 AND json_extract(m.document,'$.type')='skill'
         AND json_extract(m.document,'$.skillPackageDigest')=p.active_digest
         AND json_extract(m.document,'$.packagePath')=p.source AND h.digest=p.active_digest
         AND json_array_length(p.history,'$.events')=1 AND json_type(p.history,'$.flutter') IS NULL")?
        .query_row(params![id,body],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let Some((saved, digest)) = saved else {
        return Ok(Some(0));
    };
    let prepare = || -> Result<(PackageHistory, usize)> {
        let objects = Objects::open_profile(profile)?;
        let mut history = PackageHistory::from_header(&objects, &saved)?;
        ensure!(history.current_digest() == digest);
        let n = history.import_flutter(selected, id)?;
        Ok((history, n))
    };
    let Ok((history, n)) = prepare() else {
        return Ok(None);
    };
    if n > 0 {
        ensure!(tx.execute("UPDATE dingdong_skill_packages_v2 SET history=?2,version=version+1 WHERE section='library' AND id=?1 AND history=?3",params![id,history.to_header()?,saved])?==1);
    }
    Ok(Some(n))
}

fn unchanged_import(tx: &rusqlite::Transaction<'_>, id: &str, row: &Value) -> Result<bool> {
    let saved:Option<String>=tx.query_row(
        "SELECT m.document FROM imported JOIN item_meta m USING(section,id) JOIN items i USING(section,id)
         WHERE i.section='library' AND i.id=?1 AND i.title=coalesce(json_extract(m.document,'$.title'),'')
           AND i.source=coalesce(json_extract(m.document,'$.source'),'本地')
           AND i.pinned=coalesce(json_extract(m.document,'$.pinned'),0)
           AND i.enabled=coalesce(json_extract(m.document,'$.enabled'),1)
           AND json(m.tags)=json(coalesce(json_extract(m.document,'$.tags'),'[]'))",
        [id],|r|r.get(0)).optional()?;
    let Some(saved) = saved else { return Ok(false) };
    let mut doc: Value = serde_json::from_str(&saved)?;
    Ok(super::upgrade::prepare_resource(&mut doc) && doc == *row)
}
fn matches_resource(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    input: &Value,
) -> anyhow::Result<bool> {
    let saved: Option<(Option<String>, Option<String>, String)> = tx
        .query_row(
            "SELECT json_extract(m.document,'$.skillPackageDigest'),json_extract(m.document,'$.packagePath'),i.body FROM items i JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.id=?1 AND i.kind='skill' AND json_extract(m.document,'$.id')=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;

    let Some((digest, path, body)) = saved else {
        return Ok(false);
    };

    Ok(digest.as_deref() == input["skillPackageDigest"].as_str()
        && path.as_deref() == input["packagePath"].as_str()
        && Some(body.as_str()) == input["content"].as_str())
}

// Keep a user-facing source label unless it is literally the old package path.
fn point_to_cache(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    old: &Path,
    new: &Path,
    digest: &str,
) -> Result<()> {
    let old = old.to_str().context("旧版数据路径不是 UTF-8")?;
    let new = new.to_str().context("本地资料路径不是 UTF-8")?;
    tx.execute(
        "UPDATE items SET source=?2 WHERE section='library' AND id=?1 AND source IN
         (?3,(SELECT json_extract(document,'$.packagePath') FROM item_meta WHERE section='library' AND id=?1))",
        params![id,new,old],
    )?;
    tx.execute(
        "UPDATE item_meta SET document=json_set(
            CASE WHEN json_extract(document,'$.source') IN (?3,json_extract(document,'$.packagePath'))
                THEN json_set(document,'$.source',?2) ELSE document END,
            '$.packagePath',?2,'$.skillPackageDigest',?4)
         WHERE section='library' AND id=?1",
        params![id,new,old,digest],
    )?;
    Ok(())
}

// Beta 1 kept the selected backup as the source even after persisting all blobs.
// Rebuild only an untouched import from its own verified objects. The previous
// source may no longer exist, so never open that path or an external project.
fn relocate_import(
    tx: &rusqlite::Transaction<'_>,
    profile: &Path,
    selected: &Path,
    row: &Value,
    id: &str,
) -> Result<PackageImport> {
    let saved: Option<(String, String)> = tx
        .query_row(
            "SELECT p.source,p.active_digest FROM dingdong_skill_packages_v2 p
         JOIN legacy_managed_skill_import l USING(id)
         JOIN imported i USING(section,id)
         WHERE p.section='library' AND p.id=? AND p.version=1 AND l.preserve_scope=1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((source, digest)) = saved else {
        return Ok(PackageImport::Already);
    };
    let Ok(Some((path, expected))) = selected_artifact(selected, row) else {
        return Ok(PackageImport::Already);
    };
    let old = Path::new(&source);
    if !old.ends_with(path.strip_prefix(selected)?) {
        return Ok(PackageImport::Already);
    }
    let materialize = || -> Result<PathBuf> {
        let objects = Objects::open_profile(profile)?;
        let snapshot = Snapshot::load_manifest(&objects, &digest)?;
        // Beta 1 only accepted manifests with zero executable bits.
        ensure!(
            matches_digest(&snapshot, &BTreeSet::new(), &expected),
            "已导入的旧版包摘要不一致"
        );
        cache_snapshot(profile, &snapshot)
    };
    let cached = match materialize() {
        Ok(path) => path,
        Err(error) => return Ok(PackageImport::Unavailable(error.to_string())),
    };
    point_to_cache(tx, id, old, &cached, &digest)?;
    tx.execute("UPDATE dingdong_skill_packages_v2 SET source=?1,version=version+1 WHERE section='library' AND id=?2",
        params![cached.to_str().context("本地资料路径不是 UTF-8")?,id])?;
    Ok(PackageImport::Imported)
}
fn selected_artifact(selected: &Path, row: &Value) -> Result<Option<(PathBuf, String)>> {
    if row["type"] != "skill" {
        return Ok(None);
    }

    ensure!(
        row["skillPackageDigest"].is_null() || row["skillPackageDigest"].is_string(),
        "旧版包摘要类型无效"
    );
    let declared = row["skillPackageDigest"].as_str();
    let hint = row["packagePath"].as_str();

    if declared.is_none() && hint.is_none() {
        return Ok(None);
    }

    let id = row["id"].as_str().context("missing id")?;
    ensure!((1..=128).contains(&id.len()), "invalid id length");
    ensure!(
        id.as_bytes()[0].is_ascii_alphanumeric(),
        "invalid id first char"
    );
    ensure!(
        id.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-'),
        "invalid id chars"
    );
    valid_slug(id)?;

    let valid =
        |s: &str| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));

    let declared_hex = if let Some(d) = declared {
        let stripped = d
            .strip_prefix("sha256:")
            .ok_or_else(|| anyhow::anyhow!("invalid digest prefix"))?;
        ensure!(valid(stripped), "invalid digest");
        Some(stripped.to_string())
    } else {
        None
    };

    let hint_parts: Vec<&str> = if let Some(h) = hint {
        h.split(['/', '\\']).collect()
    } else {
        vec![]
    };

    let recognized = if hint_parts.iter().any(|p| matches!(*p, "." | "..")) {
        None
    } else {
        match hint_parts.as_slice() {
            [.., "Skill Packages", identity, hex]
                if (*identity == id || *identity == ".staged") && valid(hex) =>
            {
                Some((*identity, *hex))
            }
            _ => None,
        }
    };
    let (identity, hex) = match (declared_hex.as_deref(), recognized) {
        (Some(expected), Some((identity, hex))) => {
            ensure!(hex == expected, "旧版包记录的两个摘要不一致");
            (identity, hex)
        }
        (Some(expected), None) => (id, expected),
        (None, Some(parts)) => parts,
        (None, None) => return Ok(None),
    };
    Ok(Some((
        selected.join("Skill Packages").join(identity).join(hex),
        format!("sha256:{hex}"),
    )))
}

fn executable_files(snapshot: &Snapshot) -> BTreeSet<String> {
    snapshot
        .files()
        .iter()
        .filter(|(_, entry)| entry.executable)
        .map(|(name, _)| name.clone())
        .collect()
}

fn matches_digest(snapshot: &Snapshot, modes: &BTreeSet<String>, expected: &str) -> bool {
    dart_digest(snapshot, modes, false) == expected
        || (modes.is_empty() && dart_digest(snapshot, modes, true) == expected)
}

// Dart orders paths by native separator and UTF-16 units, then writes slash-separated records.
fn dart_digest(snapshot: &Snapshot, modes: &BTreeSet<String>, windows_order: bool) -> String {
    let dirs = crate::skill_packages::package_directories(snapshot);
    let mut entries: Vec<(&str, Option<&str>)> = dirs.iter().map(|p| (p.as_str(), None)).collect();
    entries.extend(
        snapshot
            .files()
            .iter()
            .filter(|(p, _)| p.as_str() != ".dingdong-skill-deployment.json")
            .map(|(p, e)| (p.as_str(), Some(e.hash.as_str()))),
    );
    entries.sort_by_cached_key(|(p, _)| {
        let normalized = if windows_order {
            p.replace('/', "\\")
        } else {
            p.to_string()
        };
        normalized.encode_utf16().collect::<Vec<u16>>()
    });
    let mut hash = Sha256::new();
    hash.update(b"dingdong-skill-package-v1\n");
    for (path, digest) in entries {
        match digest {
            Some(d) => hash.update(
                format!(
                    "F\0{path}\0{d}\0{}\n",
                    u8::from(!windows_order && modes.contains(path))
                )
                .as_bytes(),
            ),
            None => hash.update(format!("D\0{path}\n").as_bytes()),
        }
    }
    format!("sha256:{:x}", hash.finalize())
}
fn bindings(row: &Value) -> Vec<Binding> {
    let projects = row["skillProjectPaths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let deliveries = row["skillDeliveryByAgent"]
        .as_object()
        .into_iter()
        .flatten();
    let mut out = Vec::new();
    for (agent, canonical) in deliveries {
        match canonical.as_str().unwrap_or("") {
            "nativeUser" => out.push(Binding {
                agent: agent.to_owned(),
                mode: DeliveryMode::NativeGlobal,
                project: None,
                folder: None,
            }),
            "nativeProject" => {
                for project in &projects {
                    out.push(Binding {
                        agent: agent.to_owned(),
                        mode: DeliveryMode::NativeProject,
                        project: Some(PathBuf::from(*project)),
                        folder: None,
                    });
                }
            }
            "dynamic" => {
                for project in &projects {
                    out.push(Binding {
                        agent: agent.to_owned(),
                        mode: DeliveryMode::OnDemand,
                        project: Some(PathBuf::from(*project)),
                        folder: None,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

fn binding_ids(list: &[Binding]) -> Result<String> {
    let mut ids: Vec<String> = list.iter().map(|b| b.id()).collect();
    ids.sort();
    Ok(serde_json::to_string(&ids)?)
}

pub(crate) fn preserve_resource_scope(
    db: &rusqlite::Connection,
    id: &str,
    bindings: &[Binding],
) -> Result<()> {
    db.execute("INSERT INTO legacy_managed_skill_import(id,binding_ids,preserve_scope) VALUES(?1,?2,1) ON CONFLICT(id) DO UPDATE SET binding_ids=excluded.binding_ids,preserve_scope=1",params![id,binding_ids(bindings)?])?;
    Ok(())
}
// Changing only the destination folder keeps legacy project rules and per-Agent defaults.
pub(crate) fn preserves_policy(
    db: &rusqlite::Connection,
    id: &str,
    bs: &[Binding],
) -> Result<bool> {
    let stored: Option<String> = db
        .query_row(
            "SELECT binding_ids FROM legacy_managed_skill_import WHERE id = ? AND preserve_scope = 1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;

    let Some(stored) = stored else {
        return Ok(false);
    };
    let current = binding_ids(bs)?;

    if stored == current {
        return Ok(true);
    }

    db.execute(
        "UPDATE legacy_managed_skill_import SET preserve_scope = 0 WHERE id = ?",
        params![id],
    )?;

    Ok(false)
}
#[cfg(test)]
#[path = "managed_skills_tests.rs"]
mod tests;
