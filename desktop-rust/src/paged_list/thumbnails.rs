//! A single, bounded queue follows the actual viewport. Its read-only connection
//! never competes for the page reader's mutex. No decoded image or file name is
//! written to the profile when a shell file is previewed.
mod load;
mod local;
#[cfg(test)]
mod tests;

use super::{Context, Item, PagedList, Section, Store};
use gpui::RenderImage;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const KEEP: usize = 64;
const VISIBLE_LIMIT: usize = 48;
const BATCH: usize = 6;

#[derive(Default)]
pub(crate) struct ImagePreview {
    pub image: Option<Arc<RenderImage>>,
    pub size: Option<(u32, u32)>,
    pub format: &'static str,
    pub bytes: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    section: Section,
    id: String,
    updated: i64,
}
impl Key {
    fn new(item: &Item) -> Self {
        Self {
            section: item.section,
            id: item.id.clone(),
            updated: item.updated,
        }
    }
    fn matches(&self, item: &Item) -> bool {
        self.updated == item.updated && self.section == item.section && self.id == item.id
    }
}

#[derive(Default)]
pub(super) struct Cache {
    entries: VecDeque<(Key, ImagePreview, Instant)>,
    bounds: Option<(usize, usize)>,
    queue: VecDeque<Key>,
    revision: Arc<AtomicU64>,
    reader: Option<Store>,
    busy: bool,
    cleanup_registered: bool,
}

impl Cache {
    pub(super) fn cancel(&mut self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.queue.clear();
        self.invalidate_view();
    }
    pub(super) fn invalidate_view(&mut self) {
        self.bounds = None;
    }

    fn find(&self, item: &Item) -> Option<&ImagePreview> {
        self.entries
            .iter()
            .find(|(key, _, _)| key.matches(item))
            .map(|(_, v, _)| v)
    }

    fn remember(&mut self, key: Key, v: ImagePreview) -> Option<Arc<RenderImage>> {
        if self.entries.iter().any(|(k, _, _)| *k == key) {
            return None;
        }
        self.entries.push_front((key, v, Instant::now()));
        if self.entries.len() <= KEEP {
            return None;
        }
        self.entries.pop_back()?.1.image
    }

    fn touch(&mut self, item: &Item) -> bool {
        let Some(pos) = self
            .entries
            .iter()
            .position(|(key, _, _)| key.matches(item))
        else {
            return false;
        };
        let entry = self.entries.remove(pos).unwrap();
        // Missing local images can become available again after transfer.
        // Only retry on revisiting the row, never via a periodic timer.
        if entry.1.image.is_none() && entry.2.elapsed() >= Duration::from_secs(4) {
            return false;
        }
        self.entries.push_front(entry);
        true
    }
}

impl PagedList {
    pub(crate) fn image_preview(&self, item: &Item) -> Option<&super::ImagePreview> {
        (item.kind == "image")
            .then(|| self.thumbnails.find(item))
            .flatten()
    }

    pub(super) fn preview_visible(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        if self.section == Section::Library || self.thumbnails.bounds == Some((start, end)) {
            return;
        }
        // UniformList measures a single cell before requesting a range. Never
        // let that internal sizing pass displace work for the actual viewport.
        if end.saturating_sub(start) == 1 && self.len > 1 {
            return;
        }
        let mut pending = VecDeque::new();
        for index in start..end.min(start.saturating_add(VISIBLE_LIMIT)) {
            if let Some(item) = self.get_shared(index)
                && item.kind == "image"
                && !self.thumbnails.touch(&item)
            {
                pending.push_back(Key::new(&item));
            }
        }
        if !pending.is_empty() && !self.thumbnails.cleanup_registered {
            // Each thumbnail has its own RenderImage ID, even if another
            // window shows the same source. Release just our own atlas tiles.
            cx.on_release(|s, c| {
                s.thumbnails.cancel();
                for (_, v, _) in s.thumbnails.entries.drain(..) {
                    if let Some(image) = v.image {
                        c.drop_image(image, None);
                    }
                }
            })
            .detach();
            self.thumbnails.cleanup_registered = true;
        }
        self.thumbnails.bounds = Some((start, end));
        if pending == self.thumbnails.queue {
            return;
        }
        self.thumbnails.revision.fetch_add(1, Ordering::AcqRel);
        self.thumbnails.queue = pending;
        self.next_previews(true, cx);
    }

    fn next_previews(&mut self, settle: bool, cx: &mut Context<Self>) {
        let cache = &mut self.thumbnails;
        if cache.busy || cache.queue.is_empty() {
            return;
        }
        cache.busy = true;
        let revision = cache.revision.clone();
        let ticket = revision.load(Ordering::Acquire);
        let dir = self.dir.clone();
        let mut reader = cache.reader.take();
        let keys = cache.queue.iter().take(BATCH).cloned().collect::<Vec<_>>();
        cx.spawn(async move |this, c| {
            if settle {
                c.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
            }
            let (reader, previews) = c
                .background_executor()
                .spawn(async move {
                    let live = || {
                        revision.load(Ordering::Acquire) == ticket
                            && Arc::strong_count(&revision) > 1
                    };
                    let mut previews = Vec::new();
                    if live() && reader.is_none() {
                        reader = Store::reader(&dir).ok();
                        if let Some(db) = &reader {
                            let _ = db.db.busy_timeout(Duration::from_millis(60));
                        }
                    }
                    for key in keys {
                        if !live() {
                            break;
                        }
                        let v = reader
                            .as_ref()
                            .and_then(|store| load::preview(&store.db, &key).ok());
                        previews.push((key, v.unwrap_or_default()));
                    }
                    (reader, previews)
                })
                .await;
            let _ = this.update(c, |s, c| {
                let cache = &mut s.thumbnails;
                cache.reader = reader;
                cache.busy = false;
                let changed = cache.revision.load(Ordering::Acquire) != ticket;
                let mut refresh = false;
                for (key, preview) in previews {
                    if changed && !cache.queue.contains(&key) {
                        continue;
                    }
                    cache.queue.retain(|k| *k != key);
                    refresh = true;
                    if let Some(image) = cache.remember(key, preview) {
                        c.drop_image(image, None);
                    }
                }
                if refresh {
                    c.notify();
                }
                s.next_previews(changed, c);
            });
        })
        .detach();
    }
}
