//! Commit verified Skill revisions before reconciling configured native installations.
use super::{
    SkillRecord, WriteAction,
    text::{self, TextRecord},
};
use crate::{
    bridge::library_api::{cache_snapshot, document},
    store::{self, Item, Section, Store},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Transaction, TransactionBehavior, params};
use serde_json::Value;

pub(crate) enum Expected<'a> {
    Text(&'a TextRecord),
    Package(&'a SkillRecord),
}
pub(crate) enum Restored {
    Text(TextRecord, Item),
    Package(SkillRecord),
}

fn requires_package(
    tx: &Transaction<'_>,
    id: &str,
    doc: &Value,
    package: Option<&SkillRecord>,
) -> Result<bool> {
    if package.is_some_and(|p| !p.bindings.is_empty() || !p.ledger.rows().is_empty())
        || doc["skillDeliveryByAgent"]
            .as_object()
            .is_some_and(|m| m.values().any(|mode| mode != "dynamic"))
    {
        return Ok(true);
    }
    // A stored target list (even []) narrows access compared with a plain
    // resource. Keep it intact unless scope is already read from the document.
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM managed_skill_heads WHERE id=?1 AND bindings<>'null')
        OR EXISTS(SELECT 1 FROM api_skill_targets WHERE resource_id=?1)",
        [id],
        |r| r.get(0),
    )?)
}

pub(crate) fn restore(store: &Store, expected: Expected<'_>, target: usize) -> Result<Restored> {
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let id = match expected {
        Expected::Text(v) => &v.id,
        Expected::Package(v) => &v.id,
    };
    let current = document::get(&tx, id)?
        .filter(|v| v["type"] == "skill")
        .context("资源已被删除或替换，请重新打开")?;
    let current_title = current["title"]
        .as_str()
        .context("资源已被替换，请重新打开")?;
    let current_body = current["content"]
        .as_str()
        .context("资源已被替换，请重新打开")?;
    let (mut prior, history) = match expected {
        Expected::Text(v) => {
            let saved = text::load(&tx, &store.dir, id)?.context("版本记录已变化，请重新打开")?;
            ensure!(
                saved.token == v.token
                    && saved.history.to_header()? == v.history.to_header()?
                    && text::matches(&saved.history, current_title, current_body)?,
                "版本记录已变化，请重新打开"
            );
            (None, &v.history)
        }
        Expected::Package(v) => {
            let saved = super::load(store, id)?.context("版本记录已变化，请重新打开")?;
            ensure!(
                saved.version == v.version
                    && saved.title == v.title
                    && saved.body == v.body
                    && saved.history.to_header()? == v.history.to_header()?
                    && saved.history.current().body()? == current_body,
                "版本记录已变化，请重新打开"
            );
            (Some(saved), &v.history)
        }
    };
    ensure!(
        history.is_distinct_version(target, current_title, prior.is_some()),
        "版本记录已变化，请重新打开"
    );
    let managed =
        !history.text_only(target) || requires_package(&tx, id, &current, prior.as_ref())?;
    let restored = history
        .restored_event(target, current_title, managed)
        .map_err(|_| anyhow::anyhow!("版本校验失败，未恢复。请检查正文和附件。"))?;
    let body = restored.current().body()?;
    let title = restored
        .text_title(restored.revision_digests().len() - 1)
        .unwrap_or(current_title)
        .to_owned();
    ensure!(
        !title.trim().is_empty() && !body.trim().is_empty(),
        "版本校验失败，未恢复。请检查正文和附件。"
    );
    let now = chrono::Utc::now();
    let stamp = now.timestamp_millis();
    let mut metadata = current.clone();
    let fields = metadata.as_object_mut().context("资源元数据无效")?;
    for key in [
        "content",
        "summaryLength",
        "skillPackageDigest",
        "packagePath",
    ] {
        fields.remove(key);
    }
    if let Some(url) = history.update_source(target) {
        if url.is_empty() {
            fields.remove("updateURL");
        } else {
            crate::bridge::library_api::verify_history_source(&tx, id, url)?;
            fields.insert("updateURL".into(), Value::String(url.to_owned()));
        }
    }
    metadata["title"] = Value::String(title.clone());
    metadata["updatedAt"] = Value::String(now.to_rfc3339());
    let result = if managed {
        let cache = cache_snapshot(&store.dir, restored.current())?;
        metadata["packagePath"] = serde_json::json!(cache);
        metadata["skillPackageDigest"] = serde_json::json!(restored.current_digest());
        let mut record = if let Some(mut record) = prior.take() {
            if record.source.parent() == cache.parent() {
                record.source = cache;
            }
            record.title = title.clone();
            record.history = restored;
            record
        } else {
            ensure!(tx.execute("DELETE FROM skill_text_history WHERE id=?1", [id])? == 1);
            crate::legacy::managed_skills::preserve_resource_scope(&tx, id, &[])?;
            let name = store::resources::skill_meta(&title, &body, &metadata).0;
            let slug = if crate::skill_packages::valid_slug(&name).is_ok() {
                name
            } else {
                format!("skill-{}", &restored.current_digest()[..16])
            };
            SkillRecord {
                id: id.clone(),
                title: title.clone(),
                slug,
                source: cache,
                body: body.clone(),
                history: restored,
                bindings: Vec::new(),
                ledger: Default::default(),
                version: 0,
            }
        };
        super::save_in(&tx, &mut record, WriteAction::Content)?;
        Restored::Package(record)
    } else {
        if let Some(package) = prior {
            super::ensure_package_schema(&tx)?;
            tx.execute(
                "INSERT INTO detached_skill_versions(id,version) VALUES(?1,?2)
                ON CONFLICT(id) DO UPDATE SET version=excluded.version",
                params![id, package.version],
            )?;
            ensure!(tx.execute("DELETE FROM dingdong_skill_packages_v2 WHERE section='library' AND id=?1 AND version=?2",params![id,package.version])?==1);
            ensure!(tx.execute("DELETE FROM managed_skill_heads WHERE id=?1", [id])? == 1);
            tx.execute("DELETE FROM legacy_managed_skill_import WHERE id=?1", [id])?;
            tx.execute(
                "UPDATE items SET source='本地' WHERE section='library' AND id=?1 AND source=?2",
                params![id, package.source.to_str()],
            )?;
        }
        // Keep a restored local document editable. No downloaded URL is opened.
        metadata.as_object_mut().unwrap().remove("updateURL");
        text::write(&tx, id, &restored)?;
        let token = tx.query_row(
            "SELECT token FROM skill_text_history WHERE id=?1",
            [id],
            |r| r.get(0),
        )?;
        let item=tx.query_row("SELECT groups,source,pinned,enabled,copies FROM items WHERE section='library' AND id=?1",[id],|r|Ok(Item{
            section:Section::Library,id:id.clone(),kind:"skill".into(),body:body.clone(),title:title.clone(),
            updated:stamp,groups:serde_json::from_str(r.get_ref(0)?.as_str()?).unwrap_or_default(),
            source:r.get(1)?,pinned:r.get(2)?,enabled:r.get(3)?,copies:r.get(4)?,
        }))?;
        Restored::Text(
            TextRecord {
                id: id.clone(),
                history: restored,
                token,
            },
            item,
        )
    };
    ensure!(tx.execute("UPDATE items SET title=?2,body=?3,updated=?4 WHERE section='library' AND id=?1 AND kind='skill'",params![id,title,body,stamp])?==1);
    tx.execute("INSERT INTO item_meta(section,id,document,tags) VALUES('library',?1,?2,'[]') ON CONFLICT(section,id) DO UPDATE SET document=excluded.document",params![id,metadata.to_string()])?;
    store::resources::project(&tx, id)?;
    store::refresh_search(&tx)?;
    check_destination(store, id)?;
    tx.commit()?;
    Ok(result)
}

/// Only an explicit, reviewed package update uses this path. Passive folder
/// scans and "save to library only" never deploy external files.
pub(crate) fn apply_reviewed(store: &Store, record: &mut SkillRecord) -> Result<()> {
    let cache = cache_snapshot(&store.dir, record.history.current())?;
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let saved = super::load(store, &record.id)?.context("资源已被删除或替换，请重新打开")?;
    ensure!(
        saved.version == record.version && saved.title == record.title && saved.body == record.body,
        "版本记录已变化，请重新打开"
    );
    super::save_in(&tx, record, WriteAction::Content)?;
    tx.execute(
        "INSERT INTO item_meta(section,id,document,tags)
         VALUES('library',?1,json_object('skillPackageDigest',?2,'packagePath',?3),'[]')
         ON CONFLICT(section,id) DO UPDATE SET document=json_set(
            json_remove(document,'$.summaryLength','$.content'),'$.skillPackageDigest',?2,'$.packagePath',?3)",
        params![&record.id,record.history.current_digest(),cache.to_str().context("Skill 资料目录不可用")?],
    )?;
    store::resources::project(&tx, &record.id)?;
    check_destination(store, &record.id)?;
    tx.commit()?;
    Ok(())
}

fn check_destination(store: &Store, id: &str) -> Result<()> {
    use crate::bridge::library_api::{COLLISION, skill_destination_occupied};
    let doc = document::get(&store.db, id)?.context("资源已被删除或替换，请重新打开")?;
    ensure!(!skill_destination_occupied(store, &doc)?, "{COLLISION}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::library_api::{retry_pending, revision_pending};
    use crate::skill_packages::DeliveryMode;
    use crate::skill_store::{self, Binding};
    use serde_json::json;
    use std::fs;

    fn package_fixture(store: &Store, project: &std::path::Path) -> Result<SkillRecord> {
        let source = store.dir.join("reviewer");
        fs::create_dir(&source)?;
        fs::write(
            source.join("SKILL.md"),
            "---\nname: reviewer\ndescription: Example\n---\nOld",
        )?;
        fs::write(source.join("file.bin"), [0, 1, 2])?;
        let mut doc = SkillRecord::draft(store, None, &source)?;
        doc.id = "qa".into();
        skill_store::save(store, &mut doc, WriteAction::Save)?;
        let mut info = document::get(&store.db, "qa")?.unwrap();
        info["skillPackageDigest"] = json!(doc.history.current_digest());
        info["skillProjectPaths"] = json!([project]);
        info["skillDeliveryByAgent"] = json!({"codex":"nativeProject"});
        info["enabled"] = json!(true);
        info["pinned"] = json!(true);
        document::replace_resource(&store.db, &info)?;
        assert!(!revision_pending(store, "qa"));
        Ok(doc)
    }

    fn reviewed(mut doc: SkillRecord, name: &str) -> Result<SkillRecord> {
        fs::write(
            doc.source.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Example\n---\nNew"),
        )?;
        fs::write(doc.source.join("file.bin"), [3, 4, 5])?;
        let review = doc.history.check_selected(&doc.source)?;
        assert!(doc.history.apply_reviewed(&review, review.digest())?);
        Ok(doc)
    }

    #[test]
    fn review_sync_and_restore_keep_native_bytes_and_history_consistent() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path();
        let store = Store::open(&project.join("profile"), false)?;
        let original = package_fixture(&store, project)?;
        let file = project.join(".agents/skills/reviewer/file.bin");
        assert_eq!(fs::read(&file)?, [0, 1, 2]);
        let mut updated = reviewed(original.clone(), "reviewer")?;
        fs::write(updated.source.join("file.bin"), [6, 7, 8])?;
        apply_reviewed(&store, &mut updated)?;
        assert!(!revision_pending(&store, "qa"));
        assert_eq!(fs::read(&file)?, [3, 4, 5]);
        let current = document::get(&store.db, "qa")?.unwrap();
        assert_eq!(
            current["skillPackageDigest"],
            updated.history.current_digest()
        );
        assert_eq!(
            fs::read(
                std::path::Path::new(current["packagePath"].as_str().unwrap()).join("file.bin")
            )?,
            [3, 4, 5]
        );
        assert_eq!(current["pinned"], true);
        assert!(apply_reviewed(&store, &mut reviewed(original, "reviewer")?).is_err());
        fs::write(&file, b"local")?;
        let Restored::Package(reverted) = restore(&store, Expected::Package(&updated), 0)? else {
            panic!()
        };
        assert!(revision_pending(&store, "qa"));
        assert_eq!(fs::read(&file)?, b"local");
        fs::write(&file, [3, 4, 5])?;
        assert!(!retry_pending(&store, "qa"));
        assert_eq!(fs::read(&file)?, [0, 1, 2]);
        assert_eq!(
            skill_store::load(&store, "qa")?.unwrap().version,
            reverted.version
        );
        Ok(())
    }

    #[test]
    fn changed_destination_rejects_update_and_restore_before_commit() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path();
        let store = Store::open(&project.join("profile"), false)?;
        let mut updated = reviewed(package_fixture(&store, project)?, "second")?;
        let mut peer = document::get(&store.db, "qa")?.unwrap();
        peer["id"] = json!("peer");
        peer["content"] = json!(updated.history.current().body()?);
        document::insert_resource(&store.db, &peer)?;
        let mut failed = updated.clone();
        assert_eq!(
            apply_reviewed(&store, &mut failed).unwrap_err().to_string(),
            crate::bridge::library_api::COLLISION
        );
        assert_eq!(
            skill_store::load(&store, "qa")?.unwrap().version,
            updated.version
        );
        peer["enabled"] = json!(false);
        document::replace_resource(&store.db, &peer)?;
        apply_reviewed(&store, &mut updated)?;
        assert!(!revision_pending(&store, "qa"));
        peer["enabled"] = json!(true);
        peer["content"] = json!("---\nname: reviewer\ndescription: Example\n---\nPeer");
        document::replace_resource(&store.db, &peer)?;
        assert!(restore(&store, Expected::Package(&updated), 0).is_err());
        let saved = skill_store::load(&store, "qa")?.unwrap();
        assert_eq!(saved.version, updated.version);
        assert_eq!(
            saved.history.current_digest(),
            updated.history.current_digest()
        );
        assert_eq!(
            fs::read(project.join(".agents/skills/second/file.bin"))?,
            [3, 4, 5]
        );
        Ok(())
    }

    #[test]
    fn inactive_update_does_not_retry_a_prior_withdrawal() -> Result<()> {
        for disabled in [true, false] {
            let tmp = tempfile::tempdir()?;
            let project = tmp.path();
            let store = Store::open(&project.join("profile"), false)?;
            let mut updated = reviewed(package_fixture(&store, project)?, "reviewer")?;
            let file = project.join(".agents/skills/reviewer/file.bin");
            fs::write(&file, b"changed")?;
            let mut info = document::get(&store.db, "qa")?.unwrap();
            if disabled {
                info["enabled"] = json!(false);
            } else {
                info["skillDeliveryByAgent"] = json!({});
            }
            document::replace_resource(&store.db, &info)?;
            assert!(retry_pending(&store, "qa"));
            fs::write(&file, [0, 1, 2])?;
            apply_reviewed(&store, &mut updated)?;
            assert!(revision_pending(&store, "qa"));
            assert_eq!(fs::read(&file)?, [0, 1, 2]);
            assert!(!retry_pending(&store, "qa"));
            assert!(!file.exists());
        }
        Ok(())
    }

    #[test]
    fn revision_only_refreshes_still_selected_project() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::create_dir(&a)?;
        fs::create_dir(&b)?;
        let store = Store::open(&tmp.path().join("profile"), false)?;
        let mut updated = reviewed(package_fixture(&store, &a)?, "reviewer")?;
        let mut info = document::get(&store.db, "qa")?.unwrap();
        info["skillProjectPaths"] = json!([a, b]);
        document::replace_resource(&store.db, &info)?;
        assert!(!retry_pending(&store, "qa"));
        let path = ".agents/skills/reviewer/file.bin";
        fs::write(b.join(path), b"edit")?;
        info["skillProjectPaths"] = json!([a]);
        document::replace_resource(&store.db, &info)?;
        assert!(retry_pending(&store, "qa"));
        fs::write(b.join(path), [0, 1, 2])?;
        apply_reviewed(&store, &mut updated)?;
        assert!(revision_pending(&store, "qa"));
        assert_eq!(fs::read(a.join(path))?, [3, 4, 5]);
        assert_eq!(fs::read(b.join(path))?, [0, 1, 2]);
        assert!(!retry_pending(&store, "qa"));
        assert!(!b.join(path).exists());
        Ok(())
    }

    fn with_package(store: &Store, extra: bool) -> Result<SkillRecord> {
        let raw = json!({"id":"mix","type":"skill","title":"海风","content":"first","group":"qa","tags":["tag"],"pinned":true,"enabled":false,
            "updatedAt":"2026-12-29T01:02:03Z","triggerGroupIds":["local"],"scope":{"agents":["codex"]}});
        document::insert_resource(&store.db, &raw)?;
        let folder = store.dir.join("sample");
        fs::create_dir_all(&folder)?;
        fs::write(
            folder.join("SKILL.md"),
            if extra { "second" } else { "first" },
        )?;
        if extra {
            fs::create_dir_all(folder.join("empty"))?;
            fs::write(folder.join("p.bin"), [0, 255, 5])?;
        }
        let mut doc = SkillRecord::draft(store, None, &folder)?;
        doc.id = "mix".into();
        doc.title = "海风".into();
        skill_store::save(store, &mut doc, WriteAction::Save)?;
        assert_eq!(doc.history.revision_digests().len(), 2);
        assert!(doc.history.text_only(0));
        assert!(!doc.history.text_only(1));
        assert!(text::load(&store.db, &store.dir, "mix")?.is_none());
        Ok(doc)
    }

    #[test]
    fn text_package_text_round_trip_survives_edits_reopening_and_same_bytes() -> Result<()> {
        for extra in [false, true] {
            let tmp = tempfile::tempdir()?;
            let store = Store::open(tmp.path(), false)?;
            let original = with_package(&store, extra)?;
            assert_eq!(
                original.history.revision_digests()[0] != original.history.current_digest(),
                extra
            );
            fs::rename(&original.source, store.dir.join("offline"))?;
            let Restored::Text(text, item) = restore(&store, Expected::Package(&original), 0)?
            else {
                panic!("missing text")
            };
            assert_eq!(item.body, "first");
            assert!(item.pinned && !item.enabled);
            assert_eq!(item.groups, ["qa", "tag"]);
            assert!(skill_store::load(&store, "mix")?.is_none());
            assert_eq!(text.history.revision_digests().len(), 3);
            let mut doc = document::get(&store.db, "mix")?.unwrap();
            assert!(doc["packagePath"].is_null() && doc["skillPackageDigest"].is_null());
            doc["content"] = json!("edited");
            doc["title"] = json!("Edited");
            document::replace_resource(&store.db, &doc)?;
            assert!(restore(&store, Expected::Text(&text), 1).is_err());
            drop(store);
            let store = Store::open(tmp.path(), false)?;
            let current = text::load(&store.db, &store.dir, "mix")?.unwrap();
            let Restored::Package(pack) = restore(&store, Expected::Text(&current), 1)? else {
                panic!("missing package")
            };
            assert_eq!(pack.history.revision_digests().len(), 5);
            assert_eq!(pack.title, "海风");
            assert!(pack.bindings.is_empty());
            assert!(pack.source.starts_with(&store.dir));
            assert_eq!(
                pack.history.current_digest(),
                original.history.current_digest()
            );
            if extra {
                assert_eq!(fs::read(pack.source.join("p.bin"))?, [0, 255, 5]);
                assert!(pack.source.join("empty").is_dir());
            }
            let saved = document::get(&store.db, "mix")?.unwrap();
            assert_eq!(saved["scope"], json!({"agents":["codex"]}));
            assert_eq!(saved["triggerGroupIds"], json!(["local"]));
            assert_eq!(saved["skillPackageDigest"], pack.history.current_digest());
            assert_eq!(saved["packagePath"], json!(pack.source));
            assert!(restore(&store, Expected::Package(&original), 0).is_err());
            let Restored::Text(text, item) = restore(&store, Expected::Package(&pack), 3)? else {
                panic!("lost edited version")
            };
            assert_eq!(text.history.revision_digests().len(), 6);
            assert_eq!(
                (item.title.as_str(), item.body.as_str()),
                ("Edited", "edited")
            );
        }
        Ok(())
    }

    #[test]
    fn bound_targets_stay_managed_without_external_delivery() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path(), false)?;
        let mut pack = with_package(&store, true)?;
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside)?;
        pack.bind(Binding {
            agent: "codex".into(),
            mode: DeliveryMode::NativeGlobal,
            project: None,
            folder: Some(outside.clone()),
        })?;
        skill_store::save(&store, &mut pack, WriteAction::Save)?;
        let Restored::Package(next) = restore(&store, Expected::Package(&pack), 0)? else {
            panic!("lost bindings")
        };
        assert_eq!(next.bindings, pack.bindings);
        assert_eq!(next.history.current().files().len(), 1);
        assert_eq!(next.body, "first");
        assert_eq!(fs::read_dir(outside)?.count(), 0);
        assert_eq!(fs::read(pack.source.join("p.bin"))?, [0, 255, 5]);
        Ok(())
    }

    #[test]
    fn damaged_attachment_or_interrupted_promotion_keeps_text_authoritative() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path(), false)?;
        let pack = with_package(&store, true)?;
        let Restored::Text(text, _) = restore(&store, Expected::Package(&pack), 0)? else {
            panic!("expected text")
        };
        let hash = &pack.history.current().files()["p.bin"].hash;
        let blob = store.dir.join("skill-objects-v2/blobs").join(hash);
        fs::write(&blob, [1, 1, 1])?;
        assert!(restore(&store, Expected::Text(&text), 1).is_err());
        assert!(skill_store::load(&store, "mix")?.is_none());
        fs::write(&blob, [0, 255, 5])?;
        store.db.execute_batch("CREATE TEMP TRIGGER fail_promote BEFORE INSERT ON managed_skill_heads BEGIN SELECT RAISE(ABORT,'simulated conflict'); END;")?;
        assert!(restore(&store, Expected::Text(&text), 1).is_err());
        assert_eq!(
            text::load(&store.db, &store.dir, "mix")?.unwrap().token,
            text.token
        );
        assert!(skill_store::load(&store, "mix")?.is_none());
        assert_eq!(
            document::get(&store.db, "mix")?.unwrap()["content"],
            "first"
        );
        store.db.execute_batch("DROP TRIGGER fail_promote")?;
        assert!(matches!(
            restore(&store, Expected::Text(&text), 1)?,
            Restored::Package(_)
        ));
        Ok(())
    }

    #[test]
    fn first_attachment_captures_unversioned_text_and_rejects_an_old_pending_save() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path(), false)?;
        let input = json!({"id":"pre","type":"skill","title":"Old","content":"previous text","updatedAt":"2026-12-29T01:02:03Z"});
        document::insert_resource(&store.db, &input)?;
        store
            .db
            .execute("DELETE FROM skill_text_history WHERE id='pre'", [])?;
        let dir = tmp.path().join("bundle");
        fs::create_dir(&dir)?;
        fs::write(dir.join("SKILL.md"), "new content")?;
        fs::write(dir.join("extra"), [1, 2, 3])?;
        let attach = || -> Result<SkillRecord> {
            let mut next = SkillRecord::draft(&store, None, &dir)?;
            next.id = "pre".into();
            next.title = "Old".into();
            skill_store::save(&store, &mut next, WriteAction::Save)?;
            Ok(next)
        };
        let mut first = attach()?;
        assert_eq!(first.history.revision_digests().len(), 2);
        let Restored::Text(_, item) = restore(&store, Expected::Package(&first), 0)? else {
            panic!("expected local text")
        };
        assert_eq!(item.body, "previous text");
        let next = attach()?;
        assert_eq!(next.history.revision_digests().len(), 4);
        assert_ne!(first.version, next.version);
        assert!(skill_store::save(&store, &mut first, WriteAction::Save).is_err());
        Ok(())
    }
}
