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
mod thumbnails;
pub(crate) use thumbnails::ImagePreview;

pub const PAGE: usize = 50;
const KEPT_PAGES: usize = 8;

struct LoadedPage {
    items: Vec<Arc<Item>>,
    details: BTreeMap<String, crate::store::resource_cards::CardDetails>,
    context: BTreeMap<usize, String>,
}

// Only cursor keys survive eviction. Jumping back restores the corresponding page from its key.
pub struct PagedList {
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
    scheduled: BTreeSet<usize>,
    more: bool,
    viewport: usize,
    thumbnails: thumbnails::Cache,
}
impl PagedList {
    pub fn new(dir: PathBuf, section: Section) -> Self {
        Self {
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
            scheduled: BTreeSet::new(),
            more: true,
            viewport: 0,
            thumbnails: Default::default(),
        }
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
        self.pages.get(&(index / PAGE))?.details.get(id)
    }
    pub fn context(&self, index: usize) -> Option<&str> {
        self.pages
            .get(&(index / PAGE))?
            .context
            .get(&(index % PAGE))
            .map(String::as_str)
    }
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.pages.iter().find_map(|(page, rows)| {
            rows.items
                .iter()
                .position(|i| i.id == id)
                .map(|ix| page * PAGE + ix)
        })
    }
    pub fn has_more(&self) -> bool {
        self.more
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
            self.len = 0;
            self.pages.clear();
        }
        self.section = section;
        self.filter = filter;
        self.loading = true;
        self.error = None;
        self.viewport = 0;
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
            if !self.pages.contains_key(&page) {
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
        let filter = self.filter.clone();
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
                    let result = store.page(section, &filter, after.as_ref(), PAGE)?;
                    let cancelled = || token.load(Ordering::Acquire) != version;
                    if cancelled() {
                        return Ok(None);
                    }
                    let details = if section == Section::Library {
                        store.resource_card_details(&result.rows)?
                    } else {
                        store.clipboard_card_details(section, &result.rows)?
                    };
                    let Some(excerpts) =
                        store.result_context(&result.rows, &filter.text, cancelled)?
                    else {
                        return Ok(None);
                    };
                    tx.commit()?;
                    Ok(Some((result, details, excerpts)))
                })
                .await;
            let _ = this.update(c, |s, c| {
                if s.revision.load(Ordering::Acquire) != version {
                    return;
                }
                s.scheduled.remove(&page);
                match output {
                    Ok(Some((result, details, context))) => {
                        if page == 0 && s.loading {
                            s.pages.clear();
                            s.len = 0;
                            s.loading = false;
                        }
                        let frontier = page + 1 == s.anchors.len();
                        if frontier {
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
