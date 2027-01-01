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
    pub(crate) fn checked(items: Option<i64>, days: Option<i64>) -> Result<Self, &'static str> {
        Ok(Self {
            items: items
                .filter(|n| (20..=5000).contains(n))
                .ok_or("保留条数可设为 20 到 5000")?,
            days: days
                .filter(|n| (1..=730).contains(n))
                .ok_or("保留天数可设为 1 到 730")?,
        })
    }

    pub fn validate(self) -> Result<Self> {
        Self::checked(Some(self.items), Some(self.days)).map_err(anyhow::Error::msg)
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Update {
    Saved(usize),
    Review(usize),
}

impl Store {
    pub(crate) fn save_retention(
        &self,
        expected: Retention,
        policy: Retention,
        confirmed: Option<usize>,
    ) -> Result<Update> {
        let policy = policy.validate()?;
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        ensure!(
            Retention::read(&tx)? == expected,
            "保留设置已更改，请重新打开设置"
        );
        // Count inside the same write transaction as the eventual trim. An
        // expired record is always in the oldest suffix, so the limits overlap.
        let now = chrono::Utc::now().timestamp_millis();
        let cutoff = now.saturating_sub(policy.days * 86_400_000);
        let affected = usize::try_from(tx.query_row(
            "SELECT max(count(*) FILTER (WHERE updated < ?1), count(*) - ?2)
             FROM items WHERE section='clip' AND pinned=0",
            params![cutoff, policy.items],
            |r| r.get::<_, i64>(0),
        )?)?;
        if affected != 0 && confirmed != Some(affected) {
            return Ok(Update::Review(affected));
        }
        for (key, value) in [(ITEMS, policy.items), (DAYS, policy.days)] {
            tx.execute("INSERT INTO settings VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key,value.to_string()])?;
        }
        let removed = if affected == 0 {
            0
        } else {
            apply(&tx, policy, now)?
        };
        ensure!(removed == affected, "保留设置已更改，请重新打开设置");
        tx.commit()?;
        Ok(Update::Saved(removed))
    }
}

#[cfg(test)]
mod tests;
