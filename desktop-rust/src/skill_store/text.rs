//! Editable Skills use the same immutable snapshots as packages, but never
//! acquire a package source, delivery bindings or a managed head by editing.
use crate::skill_packages::{Objects, PackageHistory};
#[cfg(test)]
use crate::store::{Section, Store};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub(crate) struct TextRecord {
    pub id: String,
    pub history: PackageHistory,
    pub(super) token: String,
}

pub(crate) fn recover(
    db: &Connection,
    profile: &Path,
    selected: &Path,
    id: &str,
    body: &str,
) -> Result<Option<usize>> {
    let title:Option<String>=db.prepare_cached("SELECT i.title FROM items i JOIN imported USING(section,id) JOIN item_meta m USING(section,id)
        WHERE i.section='library' AND i.id=?1 AND i.kind='skill' AND i.body=?2 AND json_extract(m.document,'$.id')=?1
        AND json_extract(m.document,'$.type')='skill' AND json_extract(m.document,'$.skillPackageDigest') IS NULL
        AND NOT EXISTS(SELECT 1 FROM managed_skill_heads WHERE id=?1)
        AND NOT EXISTS(SELECT 1 FROM skill_text_history WHERE id=?1)")?.query_row(params![id,body],|r|r.get(0)).optional()?;
    let Some(title) = title else {
        return Ok(Some(0));
    };
    let history = match PackageHistory::flutter_text(profile, selected, id, body) {
        Ok(Some(h)) => h,
        Ok(None) => return Ok(Some(0)),
        Err(_) => return Ok(None),
    };
    let n = history.revision_digests().len();
    if history.text_title(n - 1) != Some(&title) {
        return Ok(None);
    }
    db.execute(
        "INSERT INTO skill_text_history(id,history) VALUES(?1,?2)",
        params![id, history.to_header()?],
    )?;
    Ok(Some(n))
}

pub(crate) fn load(db: &Connection, profile: &Path, id: &str) -> Result<Option<TextRecord>> {
    let row:Option<(String,String)>=db.prepare_cached("SELECT h.token,h.history FROM skill_text_history h JOIN items i USING(section,id)
        WHERE h.id=?1 AND i.kind='skill' AND NOT EXISTS(SELECT 1 FROM managed_skill_heads WHERE id=?1)")?
        .query_row([id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let Some((token, json)) = row else {
        return Ok(None);
    };
    let objects = Objects::open_profile(profile)?;
    let history = PackageHistory::from_header(&objects, &json)?;
    ensure!(history.text_only(history.revision_digests().len() - 1));
    Ok(Some(TextRecord {
        id: id.to_owned(),
        history,
        token,
    }))
}

pub(crate) struct TextVersion {
    title: String,
    body: String,
    updated: i64,
}

pub(crate) fn before(db: &Connection, id: &str) -> Result<Option<TextVersion>> {
    Ok(db.prepare_cached("SELECT title,body,updated FROM items WHERE section='library' AND id=?1 AND kind='skill'")?
        .query_row([id],|r|Ok(TextVersion{title:r.get(0)?,body:r.get(1)?,updated:r.get(2)?})).optional()?)
}

pub(super) fn matches(history: &PackageHistory, title: &str, body: &str) -> Result<bool> {
    Ok(
        history.text_title(history.revision_digests().len() - 1) == Some(title)
            && history.current().body()? == body,
    )
}

pub(crate) fn record(
    db: &Connection,
    id: &str,
    old: Option<TextVersion>,
    title: &str,
    body: &str,
    updated: i64,
) -> Result<()> {
    if old
        .as_ref()
        .is_some_and(|o| o.title == title && o.body == body)
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM managed_skill_heads WHERE id=?1)",
            [id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(());
    }
    let profile = db
        .path()
        .map(Path::new)
        .and_then(Path::parent)
        .context("Skill 资料目录不可用")?;
    let mut history = match (load(db, profile, id)?, old) {
        (Some(record), Some(previous)) => {
            ensure!(
                matches(&record.history, &previous.title, &previous.body)?,
                "版本记录已变化，请重新打开"
            );
            record.history
        }
        (None, Some(previous)) => {
            PackageHistory::first_text(profile, &previous.title, &previous.body, previous.updated)?
        }
        (None, None) => {
            let history = PackageHistory::first_text(profile, title, body, updated)?;
            return write(db, id, &history);
        }
        (Some(_), None) => anyhow::bail!("资源已被替换，请重新打开"),
    };
    history.append_text(title, body, updated, None)?;
    write(db, id, &history)
}

pub(super) fn write(db: &Connection, id: &str, history: &PackageHistory) -> Result<()> {
    db.execute(
        "INSERT INTO skill_text_history(id,history) VALUES(?1,?2)
        ON CONFLICT(id) DO UPDATE SET history=excluded.history,token=excluded.token",
        params![id, history.to_header()?],
    )?;
    Ok(())
}

pub(crate) fn attach_previous(
    db: &Connection,
    profile: &Path,
    id: &str,
    title: &str,
    history: &mut PackageHistory,
    capture_missing: bool,
) -> Result<bool> {
    let Some(prior) = load(db, profile, id)? else {
        // Old native profiles predate the history table. Capture their first
        // document before attaching a folder, never synthesize an extra version
        // for a freshly imported Flutter package or a missing managed source.
        if capture_missing && let Some(current)=before(db,id)? && !current.body.trim().is_empty()
            && !db.query_row("SELECT EXISTS(SELECT 1 FROM item_meta WHERE section='library' AND id=?1 AND
            (coalesce(json_extract(document,'$.packagePath'),'')<>'' OR coalesce(json_extract(document,'$.skillPackageDigest'),'')<>''))",[id],|r|r.get::<_,bool>(0))?{
            let baseline=PackageHistory::first_text(profile,&current.title,&current.body,current.updated)?;
            history.adopt_text(baseline,title)?;
            return Ok(true)
        }
        return Ok(false);
    };
    let current = before(db, id)?.context("资源已被删除或替换，请重新打开")?;
    ensure!(
        matches(&prior.history, &current.title, &current.body)?,
        "版本记录已变化，请重新打开"
    );
    history.adopt_text(prior.history, title)?;
    ensure!(
        db.execute(
            "DELETE FROM skill_text_history WHERE id=?1 AND token=?2",
            params![id, prior.token]
        )? == 1
    );
    Ok(true)
}

#[cfg(test)]
fn restore(
    store: &Store,
    expected: &TextRecord,
    target: usize,
) -> Result<(TextRecord, crate::store::Item)> {
    use super::revision::{self, Expected, Restored};
    match revision::restore(store, Expected::Text(expected), target)? {
        Restored::Text(record, item) => Ok((record, item)),
        _ => anyhow::bail!("expected editable Skill"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::library_api::document;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::fs;

    fn load_text(store: &Store) -> Result<TextRecord> {
        load(&store.db, &store.dir, "t")?.context("missing text history")
    }

    #[test]
    fn text_upgrade_retry_restore_and_delete_keep_the_plain_editor() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let old = tmp.path().join("old");
        let profile = tmp.path().join("profile");
        let root = old.join("Skill History");
        fs::create_dir_all(root.join("manifests"))?;
        fs::create_dir_all(root.join("snapshots"))?;
        let mut versions = Vec::new();
        for (i, (title, body)) in [
            ("初稿", "旧的说明"),
            ("新标题", "旧的说明"),
            ("完成", "最终正文"),
        ]
        .into_iter()
        .enumerate()
        {
            let bytes = serde_json::to_vec(
                &json!({"title":title,"document":body,"hasPackage":false,"sourceUrl":null,"directories":[],"files":{}}),
            )?;
            let key = format!("{:x}", Sha256::digest(&bytes));
            versions.push(json!({"number":i+1,"createdAt":"2026-12-29T01:02:03.000Z","source":"manual","snapshotId":key}));
            fs::write(root.join(format!("snapshots/{key}.json")), bytes)?;
        }
        let index = root.join(format!("manifests/{:x}.json", Sha256::digest(b"t")));
        let original =
            serde_json::to_vec(&json!({"resourceId":"t","versions":versions,"format":1}))?;
        fs::write(&index, b"{}")?;
        fs::write(
            old.join("resource-library.json"),
            serde_json::to_vec(&json!([{
                "type":"skill","title":"完成","id":"t","content":"最终正文","group":"资料","tags":["文稿"],"pinned":true,
                "scope":{"agents":["codex"]},"triggerGroupIds":["daily"],"enabled":true,
            }]))?,
        )?;
        let source = crate::legacy::upgrade::Source::selected(old.clone());
        let first = source.run(&profile)?;
        assert_eq!(
            (
                first.resources,
                first.skill_versions,
                first.deferred_skill_histories
            ),
            (1, 0, 1)
        );
        fs::write(&index, original)?;
        let retry = source.run(&profile)?;
        assert_eq!(
            (
                retry.resources,
                retry.skill_versions,
                retry.skill_packages,
                retry.unavailable_skills
            ),
            (0, 3, 0, 0)
        );
        assert_eq!(source.run(&profile)?.skill_versions, 0);
        {
            let store = Store::open(&profile, false)?;
            assert!(super::super::load(&store, "t")?.is_none());
            let text = load_text(&store)?;
            let (next, item) = restore(&store, &text, 1)?;
            assert_eq!(item.title, "新标题");
            assert_eq!(item.body, "旧的说明");
            assert!(item.pinned && !item.enabled);
            assert_eq!(item.groups, ["资料", "文稿"]);
            assert_eq!(next.history.revision_digests().len(), 4);
            assert!(restore(&store, &text, 0).is_err());
            let (_, item) = restore(&store, &next, 0)?;
            assert_eq!(item.title, "初稿");
            assert_eq!(item.body, "旧的说明");
            let d = document::get(&store.db, "t")?.unwrap();
            assert_eq!(d["scope"]["agents"], json!(["codex"]));
            assert_eq!(d["triggerGroupIds"], json!(["daily"]));
            assert!(d["skillPackageDigest"].is_null());
        }
        assert_eq!(source.run(&profile)?.skill_versions, 0);
        {
            let store = Store::open(&profile, false)?;
            let doc = load_text(&store)?;
            assert_eq!(doc.history.revision_digests().len(), 5);
            assert_eq!(doc.history.current().body()?, "旧的说明");
            store.remove(Section::Library, "t")?;
            assert!(restore(&store, &doc, 2).is_err());
            assert_eq!(
                store
                    .db
                    .query_row("SELECT count(*) FROM skill_text_history", [], |r| r
                        .get::<_, i64>(0))?,
                0
            );
        }
        assert_eq!(source.run(&profile)?.skill_versions, 0);
        assert!(document::get(&Store::open(&profile, false)?.db, "t")?.is_none());
        Ok(())
    }

    #[test]
    fn api_or_editor_edits_share_history_but_policy_changes_do_not_create_versions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path(), false)?;
        let mut d = json!({"id":"t","type":"skill","title":"A","content":"alpha","updatedAt":"2026-12-30T01:02:03Z"});
        document::insert_resource(&store.db, &d)?;
        let first = load_text(&store)?;
        d["title"] = json!("B");
        document::replace_resource(&store.db, &d)?;
        let second = load_text(&store)?;
        assert_ne!(first.token, second.token);
        assert_eq!(second.history.revision_digests().len(), 2);
        assert_eq!(
            second.history.revision_digests()[0],
            second.history.revision_digests()[1]
        );
        d["enabled"] = json!(false);
        document::replace_resource(&store.db, &d)?;
        assert_eq!(load_text(&store)?.token, second.token);
        d["content"] = json!("beta");
        document::replace_resource(&store.db, &d)?;
        let third = load_text(&store)?;
        assert_eq!(third.history.revision_digests().len(), 3);
        assert!(restore(&store, &second, 0).is_err());
        let file = third.history.revision(0)?.files()["SKILL.md"].clone();
        fs::write(
            store.dir.join("skill-objects-v2/blobs").join(file.hash),
            b"wrong",
        )?;
        assert!(restore(&store, &third, 0).is_err());
        assert_eq!(load_text(&store)?.token, third.token);
        assert_eq!(document::get(&store.db, "t")?.unwrap()["content"], "beta");
        // A failed snapshot write cannot leave an API caller with a newer item.
        d["content"] = json!("alpha");
        assert!(document::replace_resource(&store.db, &d).is_err());
        assert_eq!(document::get(&store.db, "t")?.unwrap()["content"], "beta");
        assert_eq!(load_text(&store)?.token, third.token);
        Ok(())
    }
}
