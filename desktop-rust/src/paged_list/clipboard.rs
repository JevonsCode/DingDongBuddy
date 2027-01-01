use super::{Filters, Item, ListCursor, PAGE, Section, Store};
use crate::store::clipboard_edit::{CardStamp, Projection};
use anyhow::{Result, ensure};
use indexmap::IndexMap;
use rusqlite::params_from_iter;
use std::sync::Arc;

#[derive(Clone, Debug, Hash, Ord, PartialOrd, Eq, PartialEq)]
pub(crate) struct ClipboardKey {
    pub archived: bool,
    pub id: String,
}

impl ClipboardKey {
    pub fn section(&self) -> Section {
        if self.archived {
            Section::Archive
        } else {
            Section::Clipboard
        }
    }

    pub fn from_item(item: &Item) -> Self {
        Self {
            archived: item.section == Section::Archive,
            id: item.id.clone(),
        }
    }
}

// Only the manager needs selection across evicted pages. Keep keys and stamps, not
// clipboard contents, thumbnail handles or excerpts. A pending Select Loaded
// action can hold a snapshot of these pages while the next page is arriving.
#[derive(Clone, Default)]
pub(crate) struct ClipboardPages(Arc<IndexMap<ClipboardKey, CardStamp>>);

impl ClipboardPages {
    #[cfg(test)]
    pub fn keys(&self) -> impl Iterator<Item = &ClipboardKey> {
        self.0.keys()
    }

    pub fn entries(&self) -> impl Iterator<Item = (&ClipboardKey, &CardStamp)> {
        self.0.iter()
    }

    pub fn stamp(&self, key: &ClipboardKey) -> Option<CardStamp> {
        self.0.get(key).copied()
    }

    pub fn key_at(&self, index: usize) -> Option<&ClipboardKey> {
        self.0.get_index(index).map(|(key, _)| key)
    }

    pub fn position(&self, key: &ClipboardKey) -> Option<usize> {
        self.0.get_index_of(key)
    }

    pub(crate) fn accept(&mut self, start: usize, rows: &[Item]) -> bool {
        let len = self.0.len();
        if start < len {
            // A refetched page must not silently replace rows in a selection.
            let previous = &self.0[start..len.min(start + PAGE)];
            return previous.len() == rows.len()
                && previous.iter().zip(rows).all(|((key, stamp), item)| {
                    key.section() == item.section
                        && key.id == item.id
                        && *stamp == Projection::from_item(item).stamp()
                });
        }
        if start != len {
            return false;
        }
        // An unpin or manual reorder can move an earlier row past the cursor.
        // Reject the entire page and let the caller refresh from one snapshot.
        let keys = Arc::make_mut(&mut self.0);
        for item in rows {
            let key = ClipboardKey::from_item(item);
            if keys.contains_key(&key) {
                keys.truncate(len);
                return false;
            }
            keys.insert(key, Projection::from_item(item).stamp());
        }
        true
    }
}

pub(super) struct Refreshed {
    pub keys: ClipboardPages,
    pub anchors: Vec<Option<ListCursor>>,
    pub len: usize,
    pub more: bool,
    pub page: usize,
}

// Like 1.12, keep up to 5,000 loaded rows on an in-place refresh. Rebuild the
// cursors and review stamps in one scan in the visible page transaction.
// Borrow the projected fields and discard each row immediately.
pub(super) fn refresh(
    store: &Store,
    filters: &Filters,
    len: usize,
    viewport: usize,
) -> Result<Refreshed> {
    let limit = len.clamp(PAGE, 5_000).div_ceil(PAGE) * PAGE;
    let (sql, binds) = store.page_query(Section::Clipboard, filters, None, limit)?;
    let mut stmt = store.db.prepare_cached(&sql)?;
    let mut rows = stmt.query(params_from_iter(binds))?;
    let mut keys = IndexMap::with_capacity(limit);
    let mut anchors = vec![None];
    let mut more = false;
    while let Some(row) = rows.next()? {
        if keys.len() == limit {
            more = true;
            break;
        }
        let section = row.get_ref(11)?.as_str()?;
        ensure!(matches!(section, "clip" | "archive"), "无法识别的列表分类");
        let key = ClipboardKey {
            id: row.get(0)?,
            archived: section == "archive",
        };
        if (keys.len() + 1).is_multiple_of(PAGE) {
            anchors.push(Some(ListCursor::new(
                key.section(),
                key.id.clone(),
                row.get(10)?,
                row.get(7)?,
                row.get(9)?,
                row.get(6)?,
            )));
        }
        ensure!(
            keys.insert(key, Projection::from_row(row)?.stamp())
                .is_none(),
            "列表中有重复条目，请刷新"
        );
    }
    let len = keys.len();
    if !more && len > 0 && len.is_multiple_of(PAGE) {
        anchors.pop();
    }
    let page = viewport.min(len.saturating_sub(1) / PAGE);
    Ok(Refreshed {
        keys: ClipboardPages(Arc::new(keys)),
        anchors,
        len,
        more,
        page,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use std::collections::BTreeSet;

    fn populate(store: &Store, count: usize) -> Result<()> {
        let tx = store.db.unchecked_transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,copies)
              VALUES(?,?,'text','标题','Synthetic','[\"Work\"]','QA',?,?,?)",
            )?;
            for n in 0..count {
                let section = if n % 2 == 0 { "clip" } else { "archive" };
                insert.execute(params![
                    section,
                    format!("shared-{:05}", n / 2),
                    (n / 6) as i64,
                    n % 7 == 0,
                    (n % 5 + 1) as i64
                ])?;
            }
        }
        crate::store::refresh_search(&tx)?;
        tx.commit()?;
        Ok(())
    }

    #[test]
    fn in_place_refresh_rebuilds_evicted_pages_without_changing_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        populate(&store, 1107)?;
        for copies_first in [true, false] {
            for category in [":group:Work", ":archive", ""] {
                let filter = Filters {
                    category: category.into(),
                    copies_first,
                    ..Default::default()
                };
                let all = store.page(Section::Clipboard, &filter, None, 1200)?;
                assert!(all.rows.len() > 500, "{category}");
                let refreshed = refresh(&store, &filter, 500, 8)?;
                assert_eq!(
                    (refreshed.len, refreshed.page, refreshed.more),
                    (500, 8, true)
                );
                assert_eq!(refreshed.anchors.len(), 11);
                assert!(
                    refreshed.keys.keys().cloned().eq(all
                        .rows
                        .iter()
                        .take(500)
                        .map(ClipboardKey::from_item))
                );
                for (index, anchor) in refreshed.anchors.iter().enumerate() {
                    let page = store.page(Section::Clipboard, &filter, anchor.as_ref(), PAGE)?;
                    assert!(
                        page.rows.iter().map(ClipboardKey::from_item).eq(all
                            .rows
                            .iter()
                            .skip(index * PAGE)
                            .take(PAGE)
                            .map(ClipboardKey::from_item))
                    );
                }
                let end = refresh(&store, &filter, 6_000, 999)?;
                assert_eq!(end.len, all.rows.len());
                assert_eq!(end.page + 1, end.anchors.len());
                assert!(!end.more);
                assert_eq!(
                    end.keys.keys().collect::<BTreeSet<_>>().len(),
                    all.rows.len()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_pin_moving_past_the_cursor_must_not_be_loaded_twice() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        populate(&store, 180)?;
        let f = Filters::default();
        let mut first = refresh(&store, &f, PAGE, 0)?;
        let snapshot = first.keys.clone();
        let pinned = snapshot.key_at(0).unwrap();
        let tx = store.db.unchecked_transaction()?;
        assert_eq!(
            tx.execute(
                "UPDATE items SET pinned=0, updated=1 WHERE section='clip' AND id=? AND pinned=1",
                [&pinned.id]
            )?,
            1
        );
        crate::store::refresh_search(&tx)?;
        tx.commit()?;
        let second = store.page(Section::Clipboard, &f, first.anchors[1].as_ref(), PAGE)?;
        assert!(second.rows.iter().any(|item| item.id == pinned.id));
        assert!(!first.keys.accept(PAGE, &second.rows));
        assert!(first.keys.keys().eq(snapshot.keys()));
        let restored = refresh(&store, &f, PAGE * 2, 1)?;
        assert_eq!(restored.len, 90);
        assert!(restored.keys.position(pinned).unwrap() >= PAGE);
        Ok(())
    }

    #[test]
    fn select_loaded_never_swaps_in_a_newer_copy_or_the_same_id_in_another_section() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        populate(&store, 200)?;
        let f = Filters::default();
        let mut window = refresh(&store, &f, 100, 1)?;
        assert_eq!(
            (window.len, window.anchors.len(), window.more),
            (100, 2, false)
        );
        let click = window.keys.clone();
        let original: Vec<_> = click.keys().cloned().collect();
        assert!(original.iter().all(|k| !k.archived));
        let tx = store.db.unchecked_transaction()?;
        tx.execute("INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned) VALUES('clip','incoming','text','new','new','[]','QA',999,1)",[])?;
        crate::store::refresh_search(&tx)?;
        tx.commit()?;
        let first = store.page(Section::Clipboard, &f, None, PAGE)?;
        assert_eq!(first.rows[0].id, "incoming");
        assert!(!window.keys.accept(0, &first.rows));
        assert!(click.keys().eq(original.iter()));
        let next = refresh(&store, &f, 100, 1)?;
        assert!(next.more);
        assert_eq!(next.keys.keys().next().unwrap().id, "incoming");
        let focused = click.key_at(54).unwrap();
        assert_eq!(next.keys.position(focused), Some(55));
        let mut twin = focused.clone();
        twin.archived = true;
        assert_eq!(next.keys.position(&twin), None);
        assert_eq!(next.keys.position(click.key_at(99).unwrap()), None);
        let missing = Filters {
            text: "no such value".into(),
            ..f
        };
        let empty = refresh(&store, &missing, 100, 2)?;
        assert_eq!(
            (empty.len, empty.anchors.len(), empty.page, empty.more),
            (0, 1, 0, false)
        );
        Ok(())
    }
}
