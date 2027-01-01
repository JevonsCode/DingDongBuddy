use crate::{library_folder::LinkedSource, locale::ui, store::Store};
use anyhow::{Result, ensure};
use rusqlite::Connection;
use std::collections::BTreeMap;

const CHANGED: &str = "所选资源或安装位置已变化，请重新确认。";

/// Keep the selection and its visible consequences together from the first
/// click to the confirmation. No resource bodies or credentials are read.
#[derive(Clone)]
pub(crate) struct Removal {
    pub(super) ids: Vec<String>,
    items: Vec<ItemState>,
    managed: BTreeMap<String, Vec<(String, String)>>,
    linked: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct ItemState {
    updated: i64,
    kind: String,
    title: String,
    enabled: bool,
    pinned: bool,
    scope: String,
}

fn items(db: &Connection, encoded: &str) -> Result<Vec<ItemState>> {
    let mut query = db.prepare_cached(
        "SELECT i.updated,i.kind,i.title,i.enabled,
                json_quote(json_extract(m.document,'$.scope')),i.pinned
         FROM json_each(?1) j JOIN items i ON i.section='library' AND i.id=j.value
         LEFT JOIN item_meta m ON m.section=i.section AND m.id=i.id
         WHERE i.kind IN ('prompt','skill','mcp','knowledge') ORDER BY j.key",
    )?;
    Ok(query
        .query_map([encoded], |r| {
            Ok(ItemState {
                updated: r.get(0)?,
                kind: r.get(1)?,
                title: r.get(2)?,
                enabled: r.get(3)?,
                scope: r.get(4)?,
                pinned: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

impl Removal {
    pub(crate) fn for_card(store: &Store, item: &crate::store::Item) -> Result<Self> {
        let review = Self::review(store, vec![item.id.clone()])?;
        let row = &review.items[0];
        ensure!(
            item.section == crate::store::Section::Library
                && item.kind == row.kind
                && item.updated == row.updated
                && item.enabled == row.enabled
                && item.pinned == row.pinned,
            "{CHANGED}"
        );
        Ok(review)
    }
    pub(crate) fn execute(&self, dir: &std::path::Path) -> Result<()> {
        let store = Store::open(dir, false)?;
        super::catalog::remove_selected(&store, self)?;
        Ok(())
    }
    pub(super) fn includes_skills(&self) -> bool {
        self.items.iter().any(|i| i.kind == "skill")
    }

    pub(crate) fn review(store: &Store, ids: Vec<String>) -> Result<Self> {
        let encoded = serde_json::to_string(&ids)?;
        let tx = store.db.unchecked_transaction()?;
        let items = items(&tx, &encoded)?;
        ensure!(!ids.is_empty() && items.len() == ids.len(), "{CHANGED}");
        let linked = LinkedSource::selected_count(store, &encoded)?;
        let mut managed = BTreeMap::<String, Vec<(String, String)>>::new();
        {
            let mut query = tx.prepare_cached(
                "SELECT t.resource_id,t.key,t.destination FROM json_each(?1) j
                 JOIN api_skill_targets t ON t.resource_id=j.value
                 WHERE t.owned IS NOT NULL OR t.operation IS NOT NULL
                 ORDER BY t.resource_id,t.key",
            )?;
            let mut rows = query.query([&encoded])?;
            while let Some(row) = rows.next()? {
                managed
                    .entry(row.get(0)?)
                    .or_default()
                    .push((row.get(1)?, row.get(2)?));
            }
        }
        tx.commit()?;
        Ok(Self {
            ids,
            items,
            managed,
            linked,
        })
    }

    pub(crate) fn verify(&self, store: &Store) -> Result<()> {
        let fresh = Self::review(store, self.ids.clone())?;
        ensure!(
            fresh.items == self.items
                && fresh.managed == self.managed
                && fresh.linked == self.linked,
            "{CHANGED}"
        );
        Ok(())
    }

    pub(super) fn verify_items(&self, db: &Connection) -> Result<()> {
        ensure!(
            items(db, &serde_json::to_string(&self.ids)?)? == self.items,
            "{CHANGED}"
        );
        Ok(())
    }

    pub(super) fn managed_ids(&self) -> impl Iterator<Item = &String> {
        self.managed.keys()
    }

    pub(crate) fn title(&self) -> Option<&str> {
        (self.items.len() == 1).then(|| self.items[0].title.as_str())
    }

    pub(crate) fn effects(&self) -> Option<String> {
        let mut parts = vec![];
        if self.items.iter().any(|s| s.enabled) {
            parts.push(ui("启用中的资源将停止提供。"));
        }
        if !self.managed.is_empty() {
            parts.push(ui("将从客户端撤下由叮咚管理的 Skill 副本。"));
        }
        if self.linked > 0 {
            parts.push(ui("资源文件夹里的原文件会保留，可在文件夹中重新导入。"));
        }
        (!parts.is_empty()).then(|| parts.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::Removal;
    use crate::{resource_manager::catalog, store::Store};
    use anyhow::Result;

    #[test]
    fn removal_review_rejects_later_edits_and_has_no_delivery_side_effects() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        for (id, kind) in [("p", "prompt"), ("s", "skill")] {
            store.db.execute(
                "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies)
                 VALUES('library',?1,?2,'QA','','[]','QA',100,0,0,1)",(id,kind)
            )?;
        }
        let inspect = || Removal::review(&store, vec!["p".into(), "s".into()]);
        let initial = inspect()?;
        assert_eq!(initial.effects(), None);
        store
            .db
            .execute("UPDATE items SET title='New title' WHERE id='p'", [])?;
        assert!(catalog::remove_selected(&store, &initial).is_err());
        let pin_check = inspect()?;
        store
            .db
            .execute("UPDATE items SET pinned=1 WHERE id='p'", [])?;
        assert!(catalog::remove_selected(&store, &pin_check).is_err());
        let next = inspect()?;
        store.db.execute("INSERT INTO item_meta(section,id,document) VALUES('library','s',json_object('scope',json_object('agents',json_array('QA'))))",[])?;
        assert!(next.verify(&store).is_err());
        let before_target = inspect()?;
        store.db.execute("INSERT INTO api_skill_targets(key,resource_id,destination,target,owned) VALUES('qa','s','temporary','{}','{}')",[])?;
        assert!(before_target.verify(&store).is_err());
        let linked = inspect()?;
        assert_eq!(linked.managed_ids().count(), 1);
        assert!(linked.effects().is_some());
        store.db.execute(
            "UPDATE api_skill_targets SET destination='another' WHERE key='qa'",
            [],
        )?;
        assert!(linked.verify(&store).is_err());
        store
            .db
            .execute("DELETE FROM api_skill_targets WHERE key='qa'", [])?;
        let ready = inspect()?;
        assert_eq!(catalog::remove_selected(&store, &ready)?, 2);
        assert!(ready.verify(&store).is_err());
        Ok(())
    }
}
