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

/// Remember only a deliberate archive-group selection. Search text, device
/// names, and temporary filters must not be persisted with the selection.
#[derive(Clone, Copy)]
pub(crate) enum GroupView {
    Popup,
    Manager,
}

impl GroupView {
    fn key(self) -> &'static str {
        match self {
            Self::Popup => "clipboard-group-popup-v1",
            Self::Manager => "clipboard-group-manager-v1",
        }
    }

    pub fn load(self, store: &Store) -> String {
        store
            .setting(self.key())
            .filter(|g| is_custom(g))
            .map(|g| format!(":group:{g}"))
            .unwrap_or_default()
    }

    pub fn remember(self, store: &Store, previous: &str, next: &str) -> Result<()> {
        let name = next.strip_prefix(":group:");
        if previous != next && (name.is_some() || previous.starts_with(":group:")) {
            store.set_setting(self.key(), name.unwrap_or_default())?;
        }
        Ok(())
    }

    /// Both views can be open when the organizer renames or removes a group.
    /// Resolve only invalidated selections; an unrelated refresh must not
    /// reapply a filter that the user cleared.
    pub fn reconcile(self, store: &Store, scope: &mut String, groups: &[String]) {
        let exists = |value: &str| {
            value
                .strip_prefix(":group:")
                .is_some_and(|name| groups.iter().any(|g| g == name))
        };
        if scope.starts_with(":group:") && !exists(scope) {
            let saved = self.load(store);
            *scope = if exists(&saved) { saved } else { String::new() };
        }
    }
}

fn update_selections(tx: &Connection, old_key: &str, next: &str) -> Result<()> {
    tx.execute(
        "UPDATE settings SET value=?1 WHERE key IN (?2,?3) AND case_fold(value)=?4",
        params![
            next,
            GroupView::Popup.key(),
            GroupView::Manager.key(),
            old_key
        ],
    )?;
    Ok(())
}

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
    let requested = normalize_in_order(&mut order, groups)?;
    if order.len() != start {
        store_order(db, &order)?;
    }
    Ok(requested)
}

// A batch owns one ordered catalog for the duration of its write transaction.
pub(crate) fn normalize_in_order(
    order: &mut Vec<String>,
    groups: &[String],
) -> Result<Vec<String>> {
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
    Ok(requested)
}

// Review only archive identities and metadata. Never load clipboard bodies or
// attachments to display a count. Include all memberships: a shared copy may
// become the last copy without changing this group's total.
#[derive(Debug, PartialEq)]
struct Member {
    id: String,
    groups: String,
    updated: i64,
    row: i64,
}

#[derive(Debug, PartialEq)]
pub(crate) struct GroupReview {
    name: String,
    members: Vec<Member>,
}

impl GroupReview {
    fn read(db: &Connection, name: &str) -> Result<Self> {
        let members = db
            .prepare(
                "SELECT DISTINCT c.id,c.groups_text,c.updated,c.rid
             FROM list_labels l JOIN list_cards c USING(rid)
             WHERE l.section='archive' AND l.category='group' AND case_fold(l.label)=?1
             ORDER BY c.rid",
            )?
            .query_map([name.to_lowercase()], |r| {
                Ok(Member {
                    id: r.get(0)?,
                    groups: r.get(1)?,
                    updated: r.get(2)?,
                    row: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            name: name.into(),
            members,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    pub(crate) fn count(&self) -> usize {
        self.members.len()
    }
}

impl Store {
    pub(crate) fn review_clip_group(&self, name: &str) -> Result<GroupReview> {
        let tx = self.db.unchecked_transaction()?;
        anyhow::ensure!(
            ordered(&tx)?.iter().any(|g| g == name),
            crate::locale::ui("分组已不存在")
        );
        let result = GroupReview::read(&tx, name)?;
        tx.commit()?;
        Ok(result)
    }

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
        self.move_clip_group_checked(name, delta, None)
    }

    pub(crate) fn move_clip_group_checked(
        &self,
        name: &str,
        delta: isize,
        expected: Option<&[String]>,
    ) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;

        let current_order = ordered(&tx)?;
        anyhow::ensure!(
            expected.is_none_or(|snapshot| snapshot == current_order),
            crate::locale::ui("条目已变化，请重新选择")
        );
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

        for Member {
            id,
            groups: groups_json,
            ..
        } in GroupReview::read(&tx, name)?.members
        {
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
        update_selections(&tx, &old_key, &next_trimmed)?;
        new_order[idx] = next_trimmed;
        store_order(&tx, &new_order)?;

        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn delete_clip_group(&self, name: &str) -> Result<()> {
        self.delete_reviewed_group(&self.review_clip_group(name)?)
    }

    pub(crate) fn delete_reviewed_group(&self, review: &GroupReview) -> Result<()> {
        let name = &review.name;
        let key = name.to_lowercase();

        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;

        let current_order = ordered(&tx)?;
        let current = GroupReview::read(&tx, name)?;
        anyhow::ensure!(
            current_order.contains(name) && &current == review,
            crate::locale::ui("条目已变化，请重新选择")
        );

        for Member {
            id,
            groups: groups_json,
            ..
        } in current.members
        {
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
        update_selections(&tx, &key, "")?;
        new_order.retain(|o| o.to_lowercase() != key);
        store_order(&tx, &new_order)?;

        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{GroupView::*, *};
    use crate::store::Section;

    #[test]
    fn reviewed_deletion_rejects_even_an_unchanged_count_if_other_memberships_changed() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        let other = Store::open(dir.path(), false)?;
        s.create_clip_group("Trips")?;
        let empty = Store::reader(dir.path())?.review_clip_group("Trips")?;
        assert_eq!(empty.count(), 0);
        s.capture("example", "text", "Editor")?;
        let item = s.list(Section::Clipboard, "", "", 1)?.remove(0);
        other.assign_groups(&item, &["Trips".into(), "Abroad".into()])?;
        assert!(s.delete_reviewed_group(&empty).is_err());
        let review = s.review_clip_group("Trips")?;
        assert_eq!(review.count(), 1);
        other.delete_clip_group("Abroad")?;
        assert_eq!(s.review_clip_group("Trips")?.count(), 1);
        assert!(s.delete_reviewed_group(&review).is_err());
        assert_eq!(s.list(Section::Clipboard, "", ":group:Trips", 2)?.len(), 1);
        s.delete_clip_group("Trips")?;
        assert!(s.groups(Section::Clipboard)?.is_empty());
        assert!(s.list(Section::Clipboard, "", ":archive", 2)?.is_empty());
        assert_eq!(s.body(Section::Clipboard, &item.id)?, "example");
        Ok(())
    }

    #[test]
    fn reviewed_delete_keeps_shared_copies_and_rolls_back_failed_order_update() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        for (text, groups) in [
            ("keep", vec!["Solo".into(), "Other".into()]),
            ("remove", vec!["Solo".into()]),
        ] {
            s.capture(text, "text", "App")?;
            let item = s.list(Section::Clipboard, text, "", 1)?.remove(0);
            s.assign_groups(&item, &groups)?;
        }
        for v in [Popup, Manager] {
            v.remember(&s, "", ":group:Solo")?;
        }
        let review = Store::reader(dir.path())?.review_clip_group("Solo")?;
        assert_eq!(review.count(), 2);
        s.db.execute_batch("CREATE TEMP TRIGGER fail_order BEFORE INSERT ON settings WHEN NEW.key='clipboard-group-order-v1' BEGIN SELECT RAISE(ABORT,'test rollback'); END")?;
        assert!(s.delete_reviewed_group(&review).is_err());
        assert_eq!(s.review_clip_group("Solo")?, review);
        assert_eq!(Manager.load(&s), ":group:Solo");
        s.db.execute_batch("DROP TRIGGER fail_order")?;
        s.delete_reviewed_group(&review)?;
        assert!(s.review_clip_group("Solo").is_err());
        assert_eq!(s.groups(Section::Clipboard)?, ["Other"]);
        assert_eq!(
            s.list(Section::Clipboard, "keep", ":group:Other", 4)?.len(),
            1
        );
        assert!(
            s.list(Section::Clipboard, "remove", ":archive", 4)?
                .is_empty()
        );
        assert_eq!(s.list(Section::Clipboard, "", "", 4)?.len(), 2);
        assert_eq!(Popup.load(&s), "");
        assert_eq!(Manager.load(&s), "");
        Ok(())
    }

    #[test]
    fn rename_keeps_each_view_and_archive_identity_after_reopen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let original = {
            let s = Store::open(dir.path(), false)?;
            for name in ["Before", "Team", "After"] {
                s.create_clip_group(name)?;
            }
            s.capture("sentinel", "text", "Editor")?;
            let item = s.list(Section::Clipboard, "", "", 1)?.remove(0);
            s.assign_groups(&item, &["Team".into(), "After".into()])?;
            let original = s.list(Section::Clipboard, "", ":group:Team", 1)?.remove(0);
            Popup.remember(&s, "", ":group:Team")?;
            Manager.remember(&s, "", ":group:After")?;
            for invalid in [" ", " BEFORE ", "Archive", "URLS"] {
                assert!(s.rename_clip_group("Team", invalid).is_err());
                assert_eq!(s.groups(Section::Clipboard)?, ["Before", "Team", "After"]);
                assert_eq!(Popup.load(&s), ":group:Team");
            }
            s.rename_clip_group("tEam", " Project ")?;
            let mut open = ":group:Team".to_owned();
            Popup.reconcile(&s, &mut open, &s.groups(Section::Clipboard)?);
            assert_eq!(open, ":group:Project");
            original
        };
        let s = Store::open(dir.path(), false)?;
        assert_eq!(
            s.groups(Section::Clipboard)?,
            ["Before", "Project", "After"]
        );
        assert_eq!(Popup.load(&s), ":group:Project");
        assert_eq!(Manager.load(&s), ":group:After");
        let archived = s
            .list(Section::Clipboard, "", &Popup.load(&s), 1)?
            .remove(0);
        assert_eq!(archived.id, original.id);
        assert_eq!(s.body(Section::Archive, &archived.id)?, "sentinel");
        assert!(s.list(Section::Clipboard, "", ":group:Team", 1)?.is_empty());
        s.delete_clip_group("Project")?;
        assert!(Popup.load(&s).is_empty());
        assert_eq!(
            s.list(Section::Clipboard, "", &Manager.load(&s), 1)?[0].id,
            original.id
        );
        Manager.remember(&s, ":group:After", ":archive")?;
        assert!(Manager.load(&s).is_empty());
        Ok(())
    }

    #[test]
    fn failed_rename_rolls_back_membership_order_and_both_views() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let s = Store::open(dir.path(), false)?;
        s.capture("sentinel", "text", "Editor")?;
        let item = s.list(Section::Clipboard, "", "", 1)?.remove(0);
        s.assign_groups(&item, &["Shared".into()])?;
        for surface in [Popup, Manager] {
            surface.remember(&s, "", ":group:Shared")?;
        }
        s.db.execute_batch("CREATE TEMP TRIGGER fail_order BEFORE INSERT ON settings WHEN NEW.key='clipboard-group-order-v1' BEGIN SELECT RAISE(ABORT,'test rollback'); END")?;
        assert!(s.rename_clip_group("Shared", "Other").is_err());
        assert_eq!(s.groups(Section::Clipboard)?, ["Shared"]);
        assert_eq!(s.list(Section::Clipboard, "", ":group:Shared", 2)?.len(), 1);
        s.db.execute_batch("DROP TRIGGER fail_order")?;
        for surface in [Popup, Manager] {
            assert_eq!(surface.load(&s), ":group:Shared");
        }
        s.rename_clip_group("Shared", "SHARED")?;
        for surface in [Popup, Manager] {
            assert_eq!(surface.load(&s), ":group:SHARED");
        }
        Ok(())
    }
}
