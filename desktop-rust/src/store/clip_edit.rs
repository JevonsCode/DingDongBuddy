use super::{Item, Section, Store, refresh_search};
use anyhow::Result;
use rusqlite::{Transaction, TransactionBehavior, params};

use super::clipboard_edit::update_text_formats;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClipEdit {
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub groups: Vec<String>,
}

fn is_origin(tag: &str) -> bool {
    tag == "device-origin-computer" || tag.starts_with("device-origin:")
}

impl Store {
    pub(crate) fn clip_edit(&self, item: &Item) -> Result<ClipEdit> {
        anyhow::ensure!(
            matches!(item.section, Section::Clipboard | Section::Archive),
            "请选择剪贴板条目"
        );
        let (kind,title,body,raw,groups):(String,String,String,String,String)=self.db.query_row(
             "SELECT i.kind,i.title,CASE WHEN i.kind='sensitive' THEN '' ELSE i.body END,coalesce(m.tags,'[]'),i.groups
              FROM items i LEFT JOIN item_meta m USING(section,id) WHERE i.section=?1 AND i.id=?2",
             params![item.section.key(),item.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        anyhow::ensure!(kind != "sensitive", "敏感内容已隐藏，可使用编辑分组");
        let tags: Vec<String> = serde_json::from_str(&raw)?;
        let shown: Vec<String> = tags.iter().filter(|t| !is_origin(t)).cloned().collect();
        Ok(ClipEdit {
            title,
            body,
            tags: shown,
            groups: if item.section == Section::Archive {
                serde_json::from_str(&groups)?
            } else {
                self.editable_groups(item)?
            },
        })
    }

    pub(crate) fn organize_clip(
        &self,
        item: &Item,
        expected: &ClipEdit,
        next: &ClipEdit,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let current = self.clip_edit(item)?;
        if current.title != expected.title
            || current.body != expected.body
            || current.tags != expected.tags
            || current.groups != expected.groups
        {
            return Err(anyhow::anyhow!("记录已在其他窗口修改，请重新打开"));
        }

        if next.title.trim().is_empty() || next.body.trim().is_empty() {
            return Err(anyhow::anyhow!("标题和内容不能为空"));
        }
        let groups_changed = next.groups != expected.groups;
        if next.title != current.title || next.body != current.body {
            let protected = crate::classify::private_title(&next.body);
            let title = protected
                .or_else(|| crate::classify::private_title(&next.title))
                .unwrap_or(next.title.trim());
            tx.execute("UPDATE items SET title=?1,body=?2,kind=CASE WHEN ?3 THEN 'sensitive' ELSE kind END WHERE section=?4 AND id=?5",
                params![title,next.body,protected.is_some(),item.section.key(),item.id])?;
            if next.body != current.body {
                update_text_formats(&tx, item, &next.body, protected.is_some())?;
            }
        }
        if current.tags != next.tags {
            let raw: String = tx.query_row(
                "SELECT coalesce((SELECT tags FROM item_meta WHERE section=?1 AND id=?2),'[]')",
                params![item.section.key(), item.id],
                |r| r.get(0),
            )?;
            let mut tags: Vec<String> = serde_json::from_str(&raw)?;
            tags.retain(|t| is_origin(t));
            let mut seen = tags
                .iter()
                .cloned()
                .collect::<std::collections::HashSet<_>>();
            for tag in &next.tags {
                if !is_origin(tag) && !tag.trim().is_empty() && seen.insert(tag.trim().to_owned()) {
                    tags.push(tag.trim().to_owned());
                }
            }
            tx.execute("INSERT INTO item_meta(section,id,tags) VALUES(?,?,?) ON CONFLICT(section,id) DO UPDATE SET tags=excluded.tags",params![item.section.key(),item.id,serde_json::to_string(&tags)?])?;
        }
        if current != *next {
            let now = chrono::Local::now().timestamp_millis();
            tx.execute(
                "UPDATE items SET updated=?1 WHERE section=?2 AND id=?3",
                params![now, item.section.key(), item.id],
            )?;
        }
        if groups_changed {
            if item.section == Section::Clipboard {
                if !next.groups.is_empty() {
                    let mut combined = current.groups.clone();
                    combined.extend(next.groups.iter().cloned());
                    self.assign_groups_in(&tx, item, &combined)?;
                }
            } else {
                self.assign_groups_in(&tx, item, &next.groups)?;
            }
        }
        refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }
}
