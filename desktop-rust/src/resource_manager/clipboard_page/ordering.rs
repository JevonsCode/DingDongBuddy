use super::*;
use anyhow::{Result, ensure};
use rusqlite::{TransactionBehavior, params};
#[derive(Clone)]
pub(super) struct ClipDrag {
    pub key: ClipboardKey,
    pub group: String,
    pub view: EntityId,
}
impl Render for ClipDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = gpui_component::Theme::global(cx);
        div()
            .rounded(px(4.))
            .px(px(8.))
            .py(px(4.))
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .child(crate::locale::ui("调整顺序"))
    }
}
pub(super) fn allowed(filter: &Filters) -> bool {
    (filter.category == ":archive" || filter.category.starts_with(":group:"))
        && filter.text.trim().is_empty()
        && filter.rule_id.is_empty()
        && filter.clip_kind.is_empty()
        && filter.sources.is_empty()
        && filter.source.is_empty()
        && filter.computer.is_empty()
        && !filter.copies_first
}
fn reorder(
    store: &Store,
    filter: &Filters,
    moved: &ClipboardKey,
    target: &ClipboardKey,
) -> Result<()> {
    ensure!(allowed(filter), "请在未筛选的归档分组中调整顺序");
    if moved == target {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    ensure!(
        crate::clipboard_mode::Modules::read(&tx)?.clipboard,
        "剪贴板已关闭"
    );
    let (query, binds) = store.page_query(Section::Clipboard, filter, None, usize::MAX)?;
    let mut list = tx.prepare(&format!("SELECT id,section,pinned FROM ({query})"))?;
    let mut visible = list
        .query_map(rusqlite::params_from_iter(binds), |r| {
            Ok((
                ClipboardKey {
                    id: r.get(0)?,
                    archived: r.get_ref(1)?.as_str()? == "archive",
                },
                r.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(list);
    let from = visible
        .iter()
        .position(|(k, _)| k == moved)
        .ok_or_else(|| anyhow::anyhow!("拖动的条目已变化"))?;
    let to = visible
        .iter()
        .position(|(k, _)| k == target)
        .ok_or_else(|| anyhow::anyhow!("目标条目已变化"))?;
    ensure!(visible[from].1 == visible[to].1, "不能跨越置顶分界调整顺序");
    let record = visible.remove(from);
    visible.insert(to, record);
    let keys: BTreeSet<_> = visible.iter().map(|(k, _)| k).collect();
    let mut order = visible.iter().map(|(k, _)| k);
    // Ungrouped live clipboard entries never participate in archive order.
    let mut all=tx.prepare("SELECT c.id,c.section,c.sort_key FROM list_cards c WHERE c.section='archive' OR (c.section='clip' AND EXISTS(SELECT 1 FROM list_labels g WHERE g.rid=c.rid AND g.category='group') AND NOT EXISTS(SELECT 1 FROM item_meta a WHERE a.section='archive' AND a.origin=c.id)) ORDER BY c.pin_key,CASE WHEN c.pin_key=0 AND c.sort_key=9223372036854775807 THEN -9223372036854775808 ELSE c.sort_key END,c.time_key,c.id,c.section")?;
    let active = all
        .query_map([], |r| {
            Ok((
                ClipboardKey {
                    id: r.get(0)?,
                    archived: r.get_ref(1)?.as_str()? == "archive",
                },
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(all);
    {
        let mut is_pending =
            tx.prepare("SELECT EXISTS(SELECT 1 FROM list_pending WHERE section=?1 AND id=?2)")?;
        let mut save_order=tx.prepare("INSERT INTO item_meta(section,id,document) VALUES(?1,?2,json_object('sortOrder',?3)) ON CONFLICT(section,id) DO UPDATE SET document=json_set(item_meta.document,'$.sortOrder',?3)")?;
        let mut save_rank =
            tx.prepare("UPDATE list_cards SET sort_key=?3 WHERE section=?1 AND id=?2")?;
        let mut clear = tx.prepare("DELETE FROM list_pending WHERE section=?1 AND id=?2")?;
        for (index, (old_key, old_rank)) in active.into_iter().enumerate() {
            let rank = i64::try_from(index)?;
            let key = if keys.contains(&old_key) {
                order
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("归档顺序已变化"))?
            } else {
                &old_key
            };
            if &old_key == key && old_rank == rank {
                continue;
            }
            let section = key.section().key();
            let pending: bool = is_pending.query_row(params![section, key.id], |r| r.get(0))?;
            save_order.execute(params![section, key.id, rank])?;
            save_rank.execute(params![section, key.id, rank])?;
            // Reordering changes no searchable data. Preserve pending work that predated this write.
            if !pending {
                clear.execute(params![section, key.id])?;
            }
        }
    }
    ensure!(order.next().is_none(), "归档顺序已变化");
    tx.commit()?;
    Ok(())
}
impl ClipboardWorkspace {
    pub(super) fn move_item(&mut self, drag: &ClipDrag, dest: ClipboardKey, c: &mut Context<Self>) {
        if !self.selection_ready(c)
            || drag.view != c.entity_id()
            || drag.group != self.category
            || !allowed(&self.filters())
        {
            return;
        }
        let dir = self.store.dir.clone();
        let filter = self.filters();
        let key = drag.key.clone();
        let Some(index) = self
            .list
            .read(c)
            .clipboard_pages()
            .and_then(|pages| pages.position(&key))
        else {
            return;
        };
        self.active = Some((index, key.clone()));
        self.busy = true;
        c.notify();
        c.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move { reorder(&Store::open(&dir, false)?, &filter, &key, &dest) })
                .await;
            let _ = view.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(()) => {
                        s.reload(false, c);
                        let _ = s.owner.update(c, |o, c| o.reload(c));
                    }
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    use super::{ClipboardKey, Filters, Section, Store, reorder};
    use anyhow::Result;
    use rusqlite::params;
    use std::collections::BTreeSet;
    #[test]
    fn archive_drag_preserves_other_group_positions_and_pin_boundary_across_pages() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        for n in 0..126 {
            let id = format!("archive-{n:03}");
            let group = if n % 5 == 0 { "Other" } else { "Work" };
            let groups = serde_json::to_string(&[group])?;
            tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned) VALUES('archive',?,'text','同名','Synthetic',?,'QA',?,?)",params![id,groups,n,n<3])?;
            if n % 4 == 0 {
                tx.execute("INSERT INTO item_meta(section,id,document) VALUES('archive',?1,json_object('sortOrder',?2,'untouched',1))",params![id,150-n])?;
            }
        }
        crate::store::refresh_search(&tx)?;
        tx.commit()?;
        let all = Filters {
            category: ":archive".into(),
            ..Default::default()
        };
        let f = Filters {
            category: ":group:Work".into(),
            ..Default::default()
        };
        let ordered = |filter: &Filters| -> Result<Vec<ClipboardKey>> {
            let mut result = vec![];
            let mut after = None;
            loop {
                let page = store.page(Section::Clipboard, filter, after.as_ref(), 13)?;
                result.extend(page.rows.iter().map(ClipboardKey::from_item));
                match page.next {
                    Some(c) => after = Some(c),
                    None => break,
                }
            }
            Ok(result)
        };
        let before = ordered(&all)?;
        let group = ordered(&f)?;
        assert_eq!(before.len(), 126);
        let typed = Filters {
            clip_kind: "image".into(),
            ..f.clone()
        };
        assert!(!super::allowed(&typed));
        assert!(group.len() > 75);
        assert!(reorder(&store, &f, &group[0], &group[71]).is_err());
        reorder(&store, &f, &group[4], &group[72])?;
        let after = ordered(&all)?;
        let mut expected = group.clone();
        let moved = expected.remove(4);
        expected.insert(72, moved);
        assert_eq!(ordered(&f)?, expected);
        let set: BTreeSet<_> = group.into_iter().collect();
        for (i, key) in before.iter().enumerate().filter(|(_, k)| !set.contains(k)) {
            assert_eq!(&after[i], key);
        }
        let (preserved,ts):(i64,i64)=store.db.query_row("SELECT json_extract(m.document,'$.untouched'),i.updated FROM items i JOIN item_meta m USING(section,id) WHERE i.id='archive-004'",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
        assert_eq!((preserved, ts), (1, 4));
        Ok(())
    }
}
