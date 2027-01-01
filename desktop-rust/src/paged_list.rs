use crate::store::{Filters, Item, ListCursor, Section, Store};
use gpui::{Context, Task};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
mod clipboard;
pub(crate) use clipboard::{ClipboardKey, ClipboardPages};
mod thumbnails;
pub(crate) use thumbnails::ImagePreview;

pub const PAGE: usize = 50;
const KEPT_PAGES: usize = 8;

/// The primary key of a list item. A clipboard group can span history and
/// archive. Keep neither the page offset nor the body when remembering focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowKey {
    section: Section,
    id: String,
}

impl RowKey {
    pub(crate) fn new(item: &Item) -> Self {
        Self {
            section: item.section,
            id: item.id.clone(),
        }
    }

    pub(crate) fn matches(&self, item: &Item) -> bool {
        self.section == item.section && self.id == item.id
    }
}

enum PageDetails {
    Resources(BTreeMap<String, crate::store::resource_cards::CardDetails>),
    Clipboard(BTreeMap<usize, crate::store::resource_cards::ClipboardCardDetails>),
}

struct LoadedPage {
    receipts: Option<u64>,
    items: Vec<Arc<Item>>,
    details: PageDetails,
    context: BTreeMap<usize, String>,
}

// Only cursor keys survive eviction. Jumping back restores the corresponding page from its key.
pub struct PagedList {
    pub(crate) library: crate::store::library_overview::LibraryOverview,
    library_dirty: bool,
    pub len: usize,
    pub loading: bool,
    pub error: Option<String>,
    section: Section,
    filter: Filters,
    dir: PathBuf,
    reader: Arc<Mutex<Option<Store>>>,
    interrupt: Arc<OnceLock<rusqlite::InterruptHandle>>,
    revision: Arc<AtomicU64>,
    pending_input: Option<Task<()>>,
    pages: BTreeMap<usize, LoadedPage>,
    anchors: Vec<Option<ListCursor>>,
    clipboard: Option<ClipboardPages>,
    scheduled: BTreeSet<usize>,
    more: bool,
    viewport: usize,
    receipts: Option<u64>,
    thumbnails: thumbnails::Cache,
}
impl PagedList {
    pub fn new(dir: PathBuf, section: Section) -> Self {
        Self {
            library: Default::default(),
            library_dirty: true,
            len: 0,
            loading: false,
            error: None,
            section,
            dir,
            filter: Filters::default(),
            reader: Default::default(),
            interrupt: Default::default(),
            revision: Default::default(),
            pending_input: None,
            pages: BTreeMap::new(),
            anchors: vec![None],
            clipboard: None,
            scheduled: BTreeSet::new(),
            more: true,
            viewport: 0,
            receipts: None,
            thumbnails: Default::default(),
        }
    }
    // Remain dirty if a search cancels a pending first page. A stale
    // worker cannot install its counts after the revision changes.
    pub fn invalidate_library(&mut self) {
        self.library_dirty = true;
    }

    pub fn clipboard_manager(dir: PathBuf) -> Self {
        let mut list = Self::new(dir, Section::Clipboard);
        list.clipboard = Some(ClipboardPages::default());
        list
    }

    pub fn clipboard_pages(&self) -> Option<&ClipboardPages> {
        if self.loading || self.error.is_some() {
            return None;
        }
        self.clipboard.as_ref()
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn resource_manager(dir: PathBuf) -> Self {
        let mut list = Self::new(dir, Section::Library);
        list.receipts = Some(0);
        list
    }

    // Keep the cursor, scroll position and rendered rows on receipt-only
    // changes. Visible stale pages reload in place, others wait until visible.
    pub fn invalidate_receipts(&mut self) {
        self.receipts = self.receipts.map(|n| n.wrapping_add(1));
    }

    pub fn get(&self, index: usize) -> Option<&Item> {
        self.pages
            .get(&(index / PAGE))?
            .items
            .get(index % PAGE)
            .map(AsRef::as_ref)
    }
    pub fn get_shared(&self, index: usize) -> Option<Arc<Item>> {
        self.pages
            .get(&(index / PAGE))?
            .items
            .get(index % PAGE)
            .cloned()
    }
    pub fn card_details(
        &self,
        index: usize,
        id: &str,
    ) -> Option<&crate::store::resource_cards::CardDetails> {
        let page = self.pages.get(&(index / PAGE))?;
        match &page.details {
            PageDetails::Resources(values) => values.get(id),
            PageDetails::Clipboard(_) => None,
        }
    }

    pub fn clipboard_details(
        &self,
        index: usize,
        item: &Item,
    ) -> Option<&crate::store::resource_cards::ClipboardCardDetails> {
        let page = self.pages.get(&(index / PAGE))?;
        let PageDetails::Clipboard(values) = &page.details else {
            return None;
        };
        let offset = index % PAGE;
        let row = page.items.get(offset)?;
        if row.section != item.section || row.id != item.id {
            return None;
        }
        values.get(&offset)
    }
    pub fn context(&self, index: usize) -> Option<&str> {
        self.pages
            .get(&(index / PAGE))?
            .context
            .get(&(index % PAGE))
            .map(String::as_str)
    }
    pub(crate) fn index_of(&self, key: &RowKey) -> Option<usize> {
        self.pages.iter().find_map(|(page, rows)| {
            rows.items
                .iter()
                .position(|item| key.matches(item))
                .map(|ix| page * PAGE + ix)
        })
    }
    pub fn has_more(&self) -> bool {
        self.more
    }
    pub(crate) fn fetching_row(&self, index: usize) -> bool {
        self.error.is_none() && self.scheduled.contains(&(index / PAGE))
    }
    // Use immediately before reset when the caller already knows that the
    // current rows are unsafe to display while refreshing the same query.
    pub(crate) fn discard_rows(&mut self) {
        self.len = 0;
        self.pages.clear();
        if let Some(keys) = &mut self.clipboard {
            *keys = ClipboardPages::default();
        }
    }

    pub fn reset(
        &mut self,
        section: Section,
        filter: Filters,
        typing: bool,
        cx: &mut Context<Self>,
    ) {
        if typing && section == self.section && filter == self.filter {
            return;
        }
        self.thumbnails.cancel();
        self.revision.fetch_add(1, Ordering::AcqRel);
        if let Some(running) = self.interrupt.get() {
            running.interrupt();
        }
        self.pending_input.take();
        // A retained page may be acted on while the new search is being
        // debounced. Only keep it for an in-place refresh of the same query.
        if section != self.section || filter != self.filter {
            self.discard_rows();
        }
        self.section = section;
        self.filter = filter;
        self.loading = true;
        self.error = None;
        if self.clipboard.is_none() || self.len <= PAGE {
            self.viewport = 0;
        }
        self.scheduled.clear();
        self.anchors = vec![None];
        self.more = true;
        self.request(0, typing, cx);
    }
    pub fn ensure_visible(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        if self.loading || self.error.is_some() {
            return;
        }
        self.preview_visible(start, end, cx);
        self.viewport = start / PAGE;
        let last = end.saturating_sub(1) / PAGE;
        for page in self.viewport..=last {
            if self
                .pages
                .get(&page)
                .is_none_or(|p| p.receipts != self.receipts)
            {
                self.request(page, false, cx);
            }
        }
        if self.more && end + 5 >= self.len {
            self.request(self.len / PAGE, false, cx);
        }
    }
    fn request(&mut self, page: usize, typing: bool, cx: &mut Context<Self>) {
        let Some(after) = self.anchors.get(page).cloned() else {
            return;
        };
        if !self.scheduled.insert(page) {
            return;
        }
        let reader = self.reader.clone();
        let interrupt = self.interrupt.clone();
        let dir = self.dir.clone();
        let section = self.section;
        let receipts = self.receipts;
        let overview =
            page == 0 && self.library_dirty && section == Section::Library && receipts.is_none();
        let filter = self.filter.clone();
        let clipboard_manager = self.clipboard.is_some();
        let restore = (self.loading && clipboard_manager && self.len > PAGE)
            .then_some((self.len, self.viewport));
        let token = self.revision.clone();
        let version = token.load(Ordering::Acquire);
        let task = cx.spawn(async move |this, c| {
            if typing {
                c.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
            }
            if token.load(Ordering::Acquire) != version {
                return;
            }
            let output = c
                .background_executor()
                .spawn(async move {
                    let mut slot = reader
                        .lock()
                        .map_err(|_| anyhow::anyhow!("查询连接不可用"))?;
                    if token.load(Ordering::Acquire) != version {
                        return Ok::<_, anyhow::Error>(None);
                    }
                    if slot.is_none() {
                        *slot = Some(Store::reader(&dir)?);
                    }
                    let store = slot.as_ref().unwrap();
                    interrupt.get_or_init(|| store.db.get_interrupt_handle());
                    if token.load(Ordering::Acquire) != version {
                        return Ok(None);
                    }
                    // One snapshot for classification, projected rows and optional search context.
                    let tx = store.db.unchecked_transaction()?;
                    let refreshed = restore
                        .map(|(len, viewport)| clipboard::refresh(store, &filter, len, viewport))
                        .transpose()?;
                    let after = match &refreshed {
                        Some(window) => window.anchors[window.page].as_ref(),
                        None => after.as_ref(),
                    };
                    let result = store.page(section, &filter, after, PAGE)?;
                    let cancelled = || token.load(Ordering::Acquire) != version;
                    if cancelled() {
                        return Ok(None);
                    }
                    let details = if section == Section::Library {
                        PageDetails::Resources(
                            store.resource_card_details(&result.rows, receipts.is_some())?,
                        )
                    } else {
                        PageDetails::Clipboard(
                            store.clipboard_card_details(&result.rows, clipboard_manager)?,
                        )
                    };
                    let excerpts = if let Some(context) =
                        store.result_context(&result.rows, &filter.text, cancelled)?
                    {
                        context
                    } else {
                        return Ok(None);
                    };
                    let library = overview.then(|| store.library_overview()).transpose()?;
                    tx.commit()?;
                    Ok(Some((result, details, excerpts, refreshed, library)))
                })
                .await;
            let _ = this.update(c, |s, c| {
                if s.revision.load(Ordering::Acquire) != version {
                    return;
                }
                s.scheduled.remove(&page);
                // There can only be one in-flight request per page per query.
                // If a receipt arrived mid-read, don't replace an already
                // displayed page with obsolete counts. The next render requests
                // the latest version only if the page is still visible.
                if receipts != s.receipts && !s.loading && s.pages.contains_key(&page) {
                    c.notify();
                    return;
                }
                match output {
                    Ok(Some((result, details, context, refreshed, library))) => {
                        if let Some(library) = library {
                            s.library = library;
                            s.library_dirty = false;
                        }
                        let page = refreshed.as_ref().map_or(page, |window| window.page);
                        if s.loading {
                            s.pages.clear();
                            s.len = 0;
                            s.loading = false;
                            if let Some(keys) = &mut s.clipboard {
                                *keys = ClipboardPages::default();
                            }
                        }
                        if let Some(window) = refreshed {
                            s.len = window.len;
                            s.more = window.more;
                            s.viewport = window.page;
                            s.anchors = window.anchors;
                            s.clipboard = Some(window.keys);
                        } else if s
                            .clipboard
                            .as_mut()
                            .is_some_and(|keys| !keys.accept(page * PAGE, &result.rows))
                        {
                            // The page no longer agrees with the loaded keys. Invalidate
                            // outstanding reads and rebuild the loaded range as one snapshot.
                            s.reset(s.section, s.filter.clone(), false, c);
                            c.notify();
                            return;
                        } else if page + 1 == s.anchors.len() {
                            s.more = result.next.is_some();
                            if let Some(next) = result.next {
                                s.anchors.push(Some(next));
                            }
                            s.len = page * PAGE + result.rows.len();
                        }
                        s.thumbnails.invalidate_view();
                        s.pages.insert(
                            page,
                            LoadedPage {
                                receipts,
                                items: result.rows.into_iter().map(Arc::new).collect(),
                                details,
                                context,
                            },
                        );
                        if s.pages.len() > KEPT_PAGES {
                            let remote = s
                                .pages
                                .keys()
                                .copied()
                                .max_by_key(|p| p.abs_diff(s.viewport));
                            if let Some(key) = remote {
                                s.pages.remove(&key);
                            }
                        }
                    }
                    Ok(None) => return,
                    Err(e) => {
                        s.error = Some(e.to_string());
                        s.loading = false;
                    }
                }
                c.notify();
            });
        });
        if typing {
            self.pending_input = Some(task);
        } else {
            task.detach();
        }
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;

    fn load(list: &mut PagedList, page: usize, rows: Vec<Item>) {
        list.pages.insert(
            page,
            LoadedPage {
                receipts: None,
                items: rows.into_iter().map(Arc::new).collect(),
                details: PageDetails::Clipboard(BTreeMap::new()),
                context: BTreeMap::new(),
            },
        );
    }

    #[test]
    fn mixed_group_focus_survives_a_page_boundary_without_matching_the_other_section()
    -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        for n in 1..PAGE {
            tx.execute(
                r#"INSERT INTO items VALUES('clip',?1,'text','Filler','Sample','["Work"]','QA',20,0,1,2)"#,
                [format!("prior-{n}")],
            )?;
        }
        tx.execute_batch(
            r#"INSERT INTO items VALUES('archive','same','text','Beta','Archive','["Work"]','QA',10,0,1,1);
               INSERT INTO items VALUES('clip','same','text','Alpha','History','["Work"]','QA',10,0,1,1);"#,
        )?;
        crate::store::refresh_search(&tx)?;
        tx.commit()?;
        let mut list = PagedList::new(dir.path().into(), Section::Clipboard);
        for copies_first in [false, true] {
            let filter = Filters {
                category: ":group:Work".into(),
                copies_first,
                ..Default::default()
            };
            let first = store.page(Section::Clipboard, &filter, None, PAGE)?;
            let next = store.page(Section::Clipboard, &filter, first.next.as_ref(), PAGE)?;
            assert_eq!(next.rows.len(), 1);
            load(&mut list, 0, first.rows);
            load(&mut list, 1, next.rows);
            let a = RowKey::new(list.get(PAGE - 1).unwrap());
            let b = RowKey::new(list.get(PAGE).unwrap());
            assert_eq!(a.id, b.id);
            assert_ne!(a.section, b.section);
            assert_eq!(list.index_of(&a), Some(PAGE - 1));
            assert_eq!(list.index_of(&b), Some(PAGE));
            assert!(!b.matches(list.get(PAGE - 1).unwrap()));
            list.pages.remove(&1);
            assert_eq!(list.index_of(&b), None);
        }
        Ok(())
    }

    #[test]
    fn a_missing_target_only_waits_for_its_own_in_flight_page() {
        let mut list = PagedList::new(PathBuf::new(), Section::Clipboard);
        list.scheduled.extend([0, 1]);
        assert!(list.fetching_row(PAGE));
        assert!(!list.fetching_row(PAGE * 2));
        list.scheduled.remove(&1);
        load(&mut list, 1, vec![]);
        assert!(list.get(PAGE).is_none());
        assert!(!list.fetching_row(PAGE));
        assert!(list.fetching_row(PAGE - 1));
        list.error = Some("failed".into());
        assert!(!list.fetching_row(PAGE - 1));
    }

    #[test]
    fn focus_follows_a_reordered_item_but_never_a_resource_with_the_same_id() {
        let mut list = PagedList::new(PathBuf::new(), Section::Clipboard);
        let mut row = Item {
            section: Section::Archive,
            id: "same".into(),
            kind: "text".into(),
            title: String::new(),
            body: String::new(),
            groups: vec![],
            source: String::new(),
            updated: 5,
            pinned: false,
            enabled: true,
            copies: 1,
        };
        let archived = RowKey::new(&row);
        let mut history = row.clone();
        history.section = Section::Clipboard;
        load(&mut list, 0, vec![history.clone(), row.clone()]);
        assert_eq!(list.index_of(&archived), Some(1));
        row.pinned = true;
        row.updated += 1;
        load(&mut list, 0, vec![row.clone(), history]);
        assert_eq!(list.index_of(&archived), Some(0));
        row.section = Section::Library;
        load(&mut list, 0, vec![row]);
        assert_eq!(list.index_of(&archived), None);
    }
}
