use std::collections::HashSet;

use anyhow::Result;
use rusqlite::TransactionBehavior;
use rusqlite::{Connection, OptionalExtension, params};

use super::{Store, refresh_search};

const BUILTINS: &[&str] = &[
    "archive",
    "clipboard",
    "code",
    "commands",
    "email",
    "files",
    "images",
    "json",
    "paths",
    "sensitive",
    "urls",
];

pub(crate) fn is_custom(s: &str) -> bool {
    if s.trim().is_empty() {
        return false;
    }
    let lower = s.trim().to_lowercase();
    !BUILTINS.contains(&lower.as_str())
}

pub(crate) fn unique(values: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            result.push(trimmed.to_string());
        }
    }
    result
}

pub(crate) const KEY: &str = "clipboard-group-order-v1";

pub(crate) fn ordered(db: &Connection) -> Result<Vec<String>> {
    let stored: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()?;

    let mut order = if let Some(json) = stored {
        serde_json::from_str::<Vec<String>>(&json)?
    } else {
        Vec::new()
    };

    let discovered: Vec<String> = db
        .prepare("SELECT DISTINCT label FROM list_labels WHERE section = 'archive' AND category = 'group' ORDER BY label")?
        .query_map(params![], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    order.extend(discovered);
    Ok(unique(&order)
        .into_iter()
        .filter(|name| is_custom(name))
        .collect())
}

pub(crate) fn store_order(db: &Connection, values: &[String]) -> Result<()> {
    let json = serde_json::to_string(values)?;
    db.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
        params![KEY, json],
    )?;
    Ok(())
}

pub(crate) fn normalize_membership(db: &Connection, groups: &[String]) -> Result<Vec<String>> {
    let mut order = ordered(db)?;
    let start = order.len();
    let mut requested = Vec::new();
    for name in unique(groups) {
        anyhow::ensure!(is_custom(&name), "不能使用系统分组名称：{name}");
        let key = name.to_lowercase();
        if let Some(existing) = order.iter().find(|v| v.to_lowercase() == key) {
            requested.push(existing.clone());
        } else {
            order.push(name.clone());
            requested.push(name);
        }
    }
    if order.len() != start {
        store_order(db, &order)?;
    }
    Ok(requested)
}

impl Store {
    pub(crate) fn create_clip_group(&self, name: &str) -> Result<()> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() || !is_custom(&trimmed) {
            return Err(anyhow::anyhow!("分组名称为空或与系统分组重复"));
        }

        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;

        let current_order = ordered(&tx)?;
        let key = trimmed.to_lowercase();
        if current_order.iter().any(|o| o.to_lowercase() == key) {
            return Err(anyhow::anyhow!("分组名称已存在"));
        }

        let mut new_order = current_order;
        new_order.push(trimmed);
        store_order(&tx, &new_order)?;

        tx.commit()?;
        Ok(())
    }

    pub(crate) fn move_clip_group(&self, name: &str, delta: isize) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;

        let current_order = ordered(&tx)?;
        let key = name.to_lowercase();
        let idx = current_order
            .iter()
            .position(|o| o.to_lowercase() == key)
            .ok_or_else(|| anyhow::anyhow!("分组已不存在"))?;

        let new_idx = (idx as isize).saturating_add(delta);
        if new_idx < 0 || new_idx >= current_order.len() as isize {
            return Err(anyhow::anyhow!("分组已在列表边缘"));
        }

        let mut new_order = current_order;
        let item = new_order.remove(idx);
        new_order.insert(new_idx as usize, item);
        store_order(&tx, &new_order)?;

        tx.commit()?;
        Ok(())
    }

    pub(crate) fn rename_clip_group(&self, name: &str, next: &str) -> Result<()> {
        let next_trimmed = next.trim().to_string();
        if next_trimmed.is_empty() || !is_custom(&next_trimmed) {
            return Err(anyhow::anyhow!("新名称为空或与系统分组重复"));
        }

        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;

        let current_order = ordered(&tx)?;
        let old_key = name.to_lowercase();
        let new_key = next_trimmed.to_lowercase();

        if !current_order.iter().any(|o| o.to_lowercase() == old_key) {
            return Err(anyhow::anyhow!("分组已不存在"));
        }

        if new_key != old_key && current_order.iter().any(|o| o.to_lowercase() == new_key) {
            return Err(anyhow::anyhow!("分组名称已存在"));
        }

        // Resolve affected archive keys.
        let affected: Vec<(String, String)> = tx
            .prepare(
                "SELECT DISTINCT c.id, c.groups_text FROM list_labels l JOIN list_cards c USING(rid) \
                 WHERE l.section = 'archive' AND l.category = 'group' AND case_fold(l.label) = ?1",
            )?
            .query_map(params![old_key], |row| {
                let id: String = row.get(0)?;
                let groups_json: String = row.get(1)?;
                Ok((id, groups_json))
            })?
            .collect::<rusqlite::Result<_>>()?;

        for (id, groups_json) in affected {
            let groups: Vec<String> = serde_json::from_str(&groups_json)?;
            let mut updated = Vec::new();
            for g in &groups {
                if g.to_lowercase() == old_key {
                    updated.push(next_trimmed.clone());
                } else {
                    updated.push(g.clone());
                }
            }
            updated = unique(&updated);
            let new_json = serde_json::to_string(&updated)?;
            tx.execute(
                "UPDATE items SET groups = ?1 WHERE section = 'archive' AND id = ?2",
                params![new_json, id],
            )?;
        }

        // Update stored order.
        let mut new_order = current_order;
        let idx = new_order
            .iter()
            .position(|o| o.to_lowercase() == old_key)
            .unwrap();
        new_order[idx] = next_trimmed;
        store_order(&tx, &new_order)?;

        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn delete_clip_group(&self, name: &str) -> Result<()> {
        let key = name.to_lowercase();

        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;

        let current_order = ordered(&tx)?;
        if !current_order.iter().any(|o| o.to_lowercase() == key) {
            return Err(anyhow::anyhow!("分组已不存在"));
        }

        // Resolve affected archive keys.
        let affected: Vec<(String, String)> = tx
            .prepare(
                "SELECT DISTINCT c.id, c.groups_text FROM list_labels l JOIN list_cards c USING(rid) \
                 WHERE l.section = 'archive' AND l.category = 'group' AND case_fold(l.label) = ?1",
            )?
            .query_map(params![key], |row| {
                let id: String = row.get(0)?;
                let groups_json: String = row.get(1)?;
                Ok((id, groups_json))
            })?
            .collect::<rusqlite::Result<_>>()?;

        for (id, groups_json) in affected {
            let groups: Vec<String> = serde_json::from_str(&groups_json)?;
            let mut updated: Vec<String> = groups
                .iter()
                .filter(|g| g.to_lowercase() != key)
                .cloned()
                .collect();
            updated = unique(&updated);

            if updated.is_empty() {
                // Delete archive only if last membership removed.
                tx.execute(
                    "DELETE FROM items WHERE section = 'archive' AND id = ?1",
                    params![id],
                )?;
            } else {
                let new_json = serde_json::to_string(&updated)?;
                tx.execute(
                    "UPDATE items SET groups = ?1 WHERE section = 'archive' AND id = ?2",
                    params![new_json, id],
                )?;
            }
        }

        // Update stored order.
        let mut new_order = current_order;
        new_order.retain(|o| o.to_lowercase() != key);
        store_order(&tx, &new_order)?;

        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
}
