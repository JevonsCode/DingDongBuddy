//! Reads only the content-addressed artifact referenced by the selected legacy library.
use crate::skill_packages::{
    DeliveryLedger, DeliveryMode, Objects, PackageHistory, Snapshot, distinct_source, valid_slug,
};
use crate::skill_store::Binding;
use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(super) enum PackageImport {
    Unmanaged,
    Already,
    Imported,
    Unavailable(String),
}

pub(super) fn attach(
    tx: &rusqlite::Transaction<'_>,
    profile: &Path,
    selected: &Path,
    row: &Value,
) -> Result<PackageImport> {
    if row["type"].as_str() != Some("skill") {
        return Ok(PackageImport::Unmanaged);
    }

    let id = row["id"].as_str().ok_or_else(|| anyhow!("missing id"))?;

    if row["skillPackageDigest"].is_null() && row["packagePath"].is_null() {
        return Ok(PackageImport::Unmanaged);
    }
    crate::skill_store::ensure_package_schema(tx)?;
    if !eligible(tx, id, row)? {
        return Ok(PackageImport::Already);
    }

    let prepared: Result<Option<(PathBuf, PackageHistory, String)>> = (|| {
        let Some((path, expected)) = selected_artifact(selected, row)? else {
            return Ok(None);
        };
        let _selected = crate::skill_packages::pin_selected_directory(&path)?;
        let preview = Snapshot::inspect_selected(&path)?;
        ensure!(
            dart_digest(&preview, true) == expected || dart_digest(&preview, false) == expected,
            "旧版包摘要与文件内容不符"
        );
        let body = row["content"].as_str().context("缺少旧版库正文")?;
        ensure!(
            preview.files()["SKILL.md"].hash == format!("{:x}", Sha256::digest(body.as_bytes())),
            "旧版库正文与 SKILL.md 不同"
        );
        distinct_source(&path, &profile.join("skill-objects-v2"))?;
        let objects = Objects::profile(profile)?;
        let history = PackageHistory::import_into(&objects, &path)?;
        ensure!(
            history.current_digest() == preview.digest(),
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

    let (path, history, slug) = match prepared {
        Ok(Some(v)) => v,
        Ok(None) => return Ok(PackageImport::Unmanaged),
        Err(e) => return Ok(PackageImport::Unavailable(e.to_string())),
    };

    let bindings = bindings(row);
    let binding_ids = binding_ids(&bindings)?;

    tx.execute(
        "INSERT INTO dingdong_skill_packages_v2 (section,id,slug,source,history,bindings,ledger,version,active_digest) VALUES (?,?,?,?,?,?,?,1,?)",
        params![
            "library",
            id,
            &slug,
            path.to_str().context("旧版数据路径不是 UTF-8")?,
            history.to_header()?,
            serde_json::to_string(&bindings)?,
            serde_json::to_string(&DeliveryLedger::default())?,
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
fn eligible(tx: &rusqlite::Transaction<'_>, id: &str, input: &Value) -> anyhow::Result<bool> {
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

    if digest.as_deref() != input["skillPackageDigest"].as_str()
        || path.as_deref() != input["packagePath"].as_str()
        || Some(body.as_str()) != input["content"].as_str()
    {
        return Ok(false);
    }

    let occupied:bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM legacy_managed_skill_import WHERE id=?1) OR EXISTS(SELECT 1 FROM dingdong_skill_packages_v2 WHERE section='library' AND id=?1)",
        [id],
        |r| r.get::<_, bool>(0),
    )?;

    Ok(!occupied)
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

// Dart orders paths by native separator and UTF-16 units, then writes slash-separated records.
fn dart_digest(snapshot: &Snapshot, windows_order: bool) -> String {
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
            Some(d) => hash.update(format!("F\0{path}\0{d}\0{}\n", 0).as_bytes()),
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
