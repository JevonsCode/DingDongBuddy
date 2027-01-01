use super::{external, inspect};
use crate::{agent_adapters::Repository, resource_transfer::backup_resource, store::Store};
use anyhow::{Context, Result, ensure};
use rusqlite::TransactionBehavior;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Conflict {
    Local,
    Skill {
        client: String,
        path: PathBuf,
        plugin: Option<String>,
    },
    Mcp {
        client: String,
        path: PathBuf,
        table: &'static str,
        key: String,
        proof: [u8; 32],
    },
}
#[derive(Clone)]
pub(in crate::resource_manager) struct Choice {
    pub id: String,
    pub title: String,
    pub name: String,
    pub version: String,
    pub backup: bool,
    pub(super) conflict: Conflict,
    pub(super) remove_external: bool,
}
pub(super) fn remove(store: &Store, choice: &Choice) -> Result<Option<PathBuf>> {
    remove_with(store, &Repository::for_profile(&store.dir)?, choice)
}
pub(super) fn remove_with(
    store: &Store,
    repo: &Repository,
    choice: &Choice,
) -> Result<Option<PathBuf>> {
    let tx = rusqlite::Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    ensure!(
        crate::clipboard_mode::Modules::read(&tx)?.library,
        "内容管理已关闭"
    );
    let still_matches = if choice.conflict == Conflict::Local {
        library_pair_exists(&tx, choice)?
    } else {
        inspect::collect_in(&tx, repo)?
            .into_iter()
            .filter_map(|i| i.duplicate)
            .any(|current| {
                current.id == choice.id
                    && current.version == choice.version
                    && current.title == choice.title
                    && current.name == choice.name
                    && current.conflict == choice.conflict
            })
    };
    ensure!(still_matches, "重复项已变化，请重新检查");
    if choice.remove_external {
        let Conflict::Mcp {
            path,
            table,
            key,
            proof,
            ..
        } = &choice.conflict
        else {
            anyhow::bail!("外部 Skill 由 Agent 管理")
        };
        // Hold the read-only immediate transaction through the file change to keep scope and version stable.
        return external::remove_entry(&store.dir, path, table, key, proof, choice.backup);
    }
    ensure!(
        !choice.id.contains(['/', '\\'])
            && std::path::Path::new(&choice.id).file_name()
                == Some(std::ffi::OsStr::new(&choice.id)),
        "资源 ID 必须是单一包名"
    );
    let backup = choice
        .backup
        .then(|| backup_resource(store, &choice.id))
        .transpose()?;
    ensure!(
        tx.execute(
            "DELETE FROM items WHERE section='library' AND id=?1 AND kind=?2",
            [
                choice.id.as_str(),
                if matches!(&choice.conflict, Conflict::Mcp { .. }) {
                    "mcp"
                } else {
                    "skill"
                }
            ]
        )? == 1,
        "资源已更改"
    );
    crate::store::refresh_search(&tx)?;
    // Publish the durable recovery folder before committing the deletion.
    let path = backup.map(|dir| dir.keep());
    tx.commit().context("无法完成重复资源清理")?;
    Ok(path)
}
fn library_pair_exists(db: &rusqlite::Connection, choice: &Choice) -> Result<bool> {
    let mut statement = db.prepare(
        "SELECT i.id,i.body,p.version,i.title FROM items i JOIN resource_policy p ON p.id=i.id
        WHERE i.section='library' AND i.enabled=1 AND i.kind='skill' AND p.skill_name=?",
    )?;
    let mut rows = statement.query([&choice.name])?;
    let (mut selected, mut peer) = (false, false);
    while let Some(row) = rows.next()? {
        if inspect::skill::skill_name(row.get_ref(1)?.as_str()?).as_ref() != Ok(&choice.name) {
            continue;
        }
        if row.get_ref(0)?.as_str()? == choice.id {
            selected = row.get_ref(2)?.as_str()? == choice.version
                && row.get_ref(3)?.as_str()? == choice.title;
        } else {
            peer = true
        }
        if selected && peer {
            return Ok(true);
        }
    }
    Ok(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        resource_manager::issues::inspect,
        skill_store::{self, SkillRecord, WriteAction},
    };
    #[test]
    fn rechecks_duplicate_before_delete_and_preserves_other_record_and_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(&tmp.path().join("profile"), false)?;
        let repo = Repository {
            profile: store.dir.clone(),
            home: tmp.path().to_owned(),
        };
        let mut records = Vec::new();
        for folder in ["first", "second"] {
            let source = tmp.path().join(folder);
            std::fs::create_dir(&source)?;
            std::fs::write(
                source.join("SKILL.md"),
                format!("---\nname: same\ndescription: test\n---\n{folder}"),
            )?;
            let mut record = SkillRecord::draft(&store, None, &source)?;
            skill_store::save(&store, &mut record, WriteAction::Save)?;
            records.push(record);
        }
        let issue = inspect::collect_with(&store, &repo)?
            .into_iter()
            .filter_map(|i| i.duplicate)
            .find(|v| v.id == records[0].id)
            .unwrap();
        store
            .db
            .execute("UPDATE items SET enabled=0 WHERE id=?", [&records[1].id])?;
        assert!(remove_with(&store, &repo, &issue).is_err());
        assert!(!store.dir.join("issue-backups").exists());
        store
            .db
            .execute("UPDATE items SET enabled=1 WHERE id=?", [&records[1].id])?;
        let backup = remove_with(&store, &repo, &issue)?.unwrap();
        assert!(backup.join("restore-bundle.json").is_file());
        assert!(skill_store::load(&store, &records[1].id)?.is_some());
        assert_eq!(store.count(crate::store::Section::Library)?, 1);
        assert!(records[0].source.join("SKILL.md").is_file());
        assert!(inspect::collect_with(&store, &repo)?.is_empty());
        Ok(())
    }
}
