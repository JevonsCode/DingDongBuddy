//! Both public Rust betas and internal previews used Rust-R10. Keep existing
//! attachments and installed integrations at their original absolute paths.
use crate::store::Store;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{
    fs,
    path::{Path, PathBuf},
};
const BETA: &str = "DingDong GPUI Preview/Rust-R10";
const NATIVE: &str = "DingDong Native";
const DB: &str = "dingdong.sqlite3";
const BACKED_UP: &str = "upgrade.rust-beta.before-v2";

pub(crate) fn resolve(root: &Path, preview: bool) -> Result<(PathBuf, bool)> {
    let native = root.join(NATIVE);
    let beta = root.join(BETA);
    if preview {
        return Ok((root.join("DingDong GPUI Preview/Rust-R11"), false));
    }
    if native.join(DB).try_exists()? || !beta.join(DB).try_exists()? {
        return Ok((native, false));
    }
    let _guard = crate::skill_packages::pin_selected_directory(&beta)?;
    ensure!(
        fs::symlink_metadata(beta.join(DB))?.is_file(),
        "Beta 资料库不是普通文件"
    );
    let db = Store::reader(&beta)?;
    if db.only_demo()? {
        return Ok((native, false));
    }
    Ok((beta, true))
}

// Run before startup trim/schema changes. Only mark completion after a
// WAL-aware SQLite snapshot has passed the existing integrity check.
pub(crate) fn backup_once(profile: &Path) -> Result<()> {
    let _guard = crate::skill_packages::pin_selected_directory(profile)?;
    let mut db = Connection::open_with_flags(
        profile.join(DB),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::from_secs(3))?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key=? AND value='true')",
        [BACKED_UP],
        |r| r.get::<_, bool>(0),
    )? {
        crate::legacy::upgrade::backup(profile)?;
        tx.execute(
            "INSERT OR REPLACE INTO settings VALUES(?,'true')",
            [BACKED_UP],
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_upgrade_uses_the_original_library_and_backs_up_committed_wal_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let beta = root.join(BETA);
        assert_eq!(resolve(&root, false)?, (root.join(NATIVE), false));
        let store = Store::open(&beta, false)?;
        store.set_setting("fixture", "before")?;
        assert_eq!(resolve(&root, false)?, (beta.clone(), true));
        backup_once(&beta)?;
        store.set_setting("fixture", "after")?;
        backup_once(&beta)?;
        let mut backups = fs::read_dir(beta.join("Migration Backups"))?;
        let old = Store::reader(&backups.next().unwrap()?.path())?;
        assert!(backups.next().is_none());
        assert_eq!(old.setting("fixture").as_deref(), Some("before"));
        assert_eq!(old.setting(BACKED_UP), None);
        assert_eq!(store.setting("fixture").as_deref(), Some("after"));
        let native = root.join(NATIVE);
        Store::open(&native, false)?;
        assert_eq!(resolve(&root, false)?, (native, false));
        assert_ne!(resolve(&root, true)?.0, beta);
        Ok(())
    }

    #[test]
    fn beta_with_a_flutter_import_is_not_a_demo() -> Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let beta = root.join(BETA);
        let mut store = Store::open(&beta, false)?;
        let old = tempfile::tempdir()?;
        fs::write(
            old.path().join("shared_preferences.json"),
            r#"{"dingdong.agentActivity.countHours":190}"#,
        )?;
        crate::legacy::import(&mut store, &old.path().canonicalize()?)?;
        assert_eq!(store.setting("preview1-seeded").as_deref(), Some("true"));
        assert_eq!(resolve(&root, false)?, (beta.clone(), true));
        backup_once(&beta)?;
        assert_eq!(
            store
                .setting("dingdong.agentActivity.countHours")
                .as_deref(),
            Some("190")
        );
        Ok(())
    }

    #[test]
    fn seeded_demo_is_not_the_stable_library() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let store = Store::open(&root.join(BETA), true)?;
        assert_eq!(resolve(&root, false)?, (root.join(NATIVE), false));
        store
            .db
            .execute("UPDATE items SET body='edited' WHERE id='handoff'", [])?;
        assert_eq!(resolve(&root, false)?, (root.join(BETA), true));
        Ok(())
    }
}
