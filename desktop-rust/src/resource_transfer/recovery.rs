use super::{files::projected, format::Candidate};
use crate::{
    skill_packages::{
        DeliveryLedger, Objects, PackageHistory, Snapshot, package_directories,
        pin_selected_directory,
    },
    skill_store,
    store::{Store, resources},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub(super) struct Package {
    root: PathBuf,
    digest: String,
}

fn write_json(dir: &Path, name: &str, doc: &Value) -> Result<()> {
    let mut file = fs::File::create_new(dir.join(name))?;
    serde_json::to_writer_pretty(&mut file, doc)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}
fn extract(snapshot: &Snapshot, dir: &Path) -> Result<()> {
    fs::create_dir(dir)?;
    for folder in package_directories(snapshot) {
        fs::create_dir_all(dir.join(folder))?;
    }
    for name in snapshot.files().keys() {
        let mut file = fs::File::create_new(dir.join(name))?;
        snapshot.write_new_file(name, &mut file)?;
        file.sync_all()?;
    }
    Ok(())
}
/// A recovery bundle is local. It names only its sibling package and can be restored offline.
pub(crate) fn backup_resource(store: &Store, id: &str) -> Result<tempfile::TempDir> {
    let mut statement = store.db.prepare(
        "SELECT i.id,i.kind,i.title,i.body,i.groups,i.updated,i.pinned,i.enabled,
        coalesce(json_remove(m.document,'$.content'),'{}'),coalesce(m.tags,'[]'),0 FROM items i
        LEFT JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.id=?1",
    )?;
    let mut rows = statement.query([id])?;
    let mut doc = projected(rows.next()?.context("资源已被删除")?)?;
    let root = store.dir.join("issue-backups");
    if !root.exists() {
        match fs::create_dir(&root) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            r => r?,
        }
    }
    let _guard = pin_selected_directory(&root)?;
    let folder = tempfile::Builder::new()
        .prefix("duplicate-")
        .tempdir_in(&root)?;
    let mut recovery = json!({"version":1,"resourceId":id});
    if doc["type"] == "skill" {
        let snapshot = if let Some(saved) = skill_store::active_snapshot(store, id)? {
            Some(saved)
        } else if let Some(path) = doc["packagePath"].as_str().filter(|s| !s.is_empty()) {
            Some(
                Snapshot::read_into(&Objects::profile(&store.dir)?, Path::new(path))
                    .context("无法读取完整 Skill 包，已取消清理")?,
            )
        } else {
            None
        };
        if let Some(snapshot) = snapshot {
            extract(&snapshot, &folder.path().join("skill-package"))?;
            recovery["packageDigest"] = json!(snapshot.digest());
        }
    }
    write_json(folder.path(), "resource.json", &doc)?;
    let item = doc.as_object_mut().context("资源元数据无效")?;
    for key in ["contentURL", "sourceURL", "updateURL", "packagePath"] {
        item.remove(key);
    }
    write_json(
        folder.path(),
        "restore-bundle.json",
        &json!({"service":"DingDongBuddy","schemaVersion":2,
        "generatedAt":chrono::Utc::now().to_rfc3339(),"localRecovery":recovery,"items":[doc]}),
    )?;
    fs::write(
        folder.path().join("restore.txt"),
        "在资源管理中导入同目录下的 restore-bundle.json 即可恢复本地快照。若移动备份，请保留整个目录。\n",
    )?;
    Ok(folder)
}
pub(super) fn selected_package(path: &Path, bytes: &[u8], rows: &mut [Candidate]) -> Result<()> {
    if path.file_name().and_then(|n| n.to_str()) != Some("restore-bundle.json") {
        return Ok(());
    }
    let doc: Value =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))?;
    let marker = &doc["localRecovery"];
    if marker.is_null() {
        return Ok(());
    }
    ensure!(
        marker["version"] == 1
            && rows.len() == 1
            && marker["resourceId"].as_str() == Some(rows[0].id())
            && rows[0].link.is_none(),
        "恢复清单与资源不一致"
    );
    rows[0].local_backup = true;
    if let Some(digest) = marker["packageDigest"].as_str() {
        ensure!(
            rows[0].kind() == "skill"
                && digest.len() == 64
                && digest.bytes().all(|c| c.is_ascii_hexdigit()),
            "Skill 恢复清单无效"
        );
        let root = path.parent().context("备份缺少目录")?.join("skill-package");
        let _guard = pin_selected_directory(&root).context("找不到备份的 Skill 包")?;
        rows[0].recovery = Some(Package {
            root,
            digest: digest.into(),
        });
    }
    Ok(())
}
pub(super) fn restore(
    db: &Connection,
    dir: &Path,
    item: &Candidate,
    package: &Package,
) -> Result<()> {
    let objects = Objects::profile(dir)?;
    let history = PackageHistory::import_into(&objects, &package.root)?;
    ensure!(
        history.current_digest() == package.digest,
        "Skill 备份在保存后发生变化"
    );
    ensure!(
        history.current().body()? == item.body(),
        "备份包与资源正文不一致"
    );
    let (slug, _) = resources::skill_meta(item.title(), item.body(), &item.doc);
    crate::skill_packages::valid_slug(&slug)?;
    skill_store::ensure_package_schema(db)?;
    db.execute("INSERT INTO dingdong_skill_packages_v2(section,id,slug,source,history,active_digest,bindings,ledger,version)
        VALUES('library',?1,?2,?3,?4,?5,'[]',?6,1)",params![item.id(),slug,package.root.to_string_lossy().as_ref(),
        history.to_header()?,history.current_digest(),serde_json::to_string(&DeliveryLedger::default())?])?;
    resources::skill_saved(db, item.id(), history.current_digest(), &[], &[])?;
    Ok(())
}
