use super::Store;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub(crate) const ITEMS: &str = "dingdong.clipboard.maxItems";
pub(crate) const DAYS: &str = "dingdong.clipboard.maxAgeDays";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Retention {
    pub items: i64,
    pub days: i64,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            items: 5000,
            days: 120,
        }
    }
}

impl Retention {
    pub fn validate(self) -> Result<Self> {
        ensure!(
            (20..=5000).contains(&self.items),
            "保留条数可设为 20 到 5000"
        );
        ensure!((1..=730).contains(&self.days), "保留天数可设为 1 到 730");
        Ok(self)
    }

    pub(crate) fn read(db: &Connection) -> Result<Self> {
        let mut stmt = db.prepare_cached("SELECT value FROM settings WHERE key=?")?;
        let mut get = |key: &str, default: i64| -> Result<i64> {
            let raw = stmt
                .query_row([key], |r| r.get::<_, String>(0))
                .optional()?;
            Ok(raw.and_then(|v| v.parse().ok()).unwrap_or(default))
        };
        let defaults = Self::default();
        Ok(Self {
            items: get(ITEMS, defaults.items)?.clamp(20, 5000),
            days: get(DAYS, defaults.days)?.clamp(1, 730),
        })
    }
}

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("
        CREATE INDEX IF NOT EXISTS clip_retention_time ON items(updated DESC,id) WHERE section='clip' AND pinned=0;
        CREATE INDEX IF NOT EXISTS phone_share_item ON phone_shares(section,item);
        CREATE TRIGGER IF NOT EXISTS forget_deleted_phone_share AFTER DELETE ON items
        WHEN old.section IN ('clip','archive') BEGIN
          DELETE FROM phone_shares WHERE section=old.section AND item=old.id;
        END;")?;
    Ok(())
}

pub(super) fn trim(tx: &Transaction<'_>, now: i64) -> Result<usize> {
    apply(tx, Retention::read(tx)?, now)
}

fn apply(tx: &Transaction<'_>, policy: Retention, now: i64) -> Result<usize> {
    let cutoff = now.saturating_sub(policy.days * 86_400_000);
    let expired = tx
        .prepare_cached("DELETE FROM items WHERE section='clip' AND pinned=0 AND updated<?")?
        .execute([cutoff])?;
    let overflow = tx.prepare_cached("DELETE FROM items WHERE rowid IN (
        SELECT rowid FROM items WHERE section='clip' AND pinned=0 ORDER BY updated DESC,id LIMIT -1 OFFSET ?)")?.execute([policy.items])?;
    Ok(expired + overflow)
}

impl Store {
    pub fn save_retention(&self, expected: Retention, policy: Retention) -> Result<usize> {
        let policy = policy.validate()?;
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        ensure!(
            Retention::read(&tx)? == expected,
            "保留设置已更改，请重新打开设置"
        );
        for (key, value) in [(ITEMS, policy.items), (DAYS, policy.days)] {
            tx.execute("INSERT INTO settings VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key,value.to_string()])?;
        }
        let removed = apply(&tx, policy, chrono::Utc::now().timestamp_millis())?;
        tx.commit()?;
        Ok(removed)
    }
}

#[cfg(test)]
mod tests;
