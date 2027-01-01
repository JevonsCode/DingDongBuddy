//! On-demand comparison of two verified Skill revisions. No source folder
//! access is needed. The UI only holds the two manifests and one preview.
use super::*;
use crate::{
    locale::{message, ui},
    resource_manager::comparison::{DiffBlock, compare_text, comparison_block},
    skill_packages::{ChangeKind, FileChange, PackageHistory, Snapshot, diff},
};
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

mod render;
#[cfg(test)]
mod tests;

const PREVIEW_BYTES: u64 = 128 * 1024;

struct Pair {
    sides: [Snapshot; 2],
    changes: Vec<FileChange>,
}

enum Preview {
    Directory,
    Binary,
    Large,
    LineEndings,
    Text(Vec<DiffBlock>),
}

impl Pair {
    fn load(history: &PackageHistory, indexes: [usize; 2]) -> Result<Self> {
        let sides = [
            history.comparison_snapshot(indexes[0])?,
            history.comparison_snapshot(indexes[1])?,
        ];
        let changes = diff(&sides[0], &sides[1]);
        Ok(Self { sides, changes })
    }

    fn preview(&self, path: &str) -> Result<Preview> {
        if path.ends_with('/') {
            return Ok(Preview::Directory);
        }
        let mut parts = [String::new(), String::new()];
        for (side, text) in self.sides.iter().zip(&mut parts) {
            if let Some(blob) = side.files().get(path) {
                if blob.bytes > PREVIEW_BYTES {
                    return Ok(Preview::Large);
                }
                let mut bytes = Vec::with_capacity(blob.bytes as usize);
                side.copy_file(path, &mut bytes)?;
                let Ok(body) = String::from_utf8(bytes) else {
                    return Ok(Preview::Binary);
                };
                if body.contains('\0') {
                    return Ok(Preview::Binary);
                }
                *text = body;
            }
        }
        let [left, right] = parts;
        let blocks = compare_text(&left, &right);
        if left != right && blocks.iter().all(|v| v.equal) {
            return Ok(Preview::LineEndings);
        }
        Ok(Preview::Text(blocks))
    }
}

struct Restore(usize);
#[derive(Clone)]
enum Source {
    Package(Arc<SkillRecord>),
    Text(Arc<skill_store::text::TextRecord>),
}
impl Source {
    fn history(&self) -> &PackageHistory {
        match self {
            Self::Package(doc) => &doc.history,
            Self::Text(doc) => &doc.history,
        }
    }
    fn is_text(&self) -> bool {
        matches!(self, Self::Text(_))
    }
    fn can_restore(&self, index: usize) -> bool {
        let h = self.history();
        match self {
            Self::Package(doc) => doc.version > 0 && h.is_distinct_version(index, &doc.title, true),
            Self::Text(_) => h.is_distinct_version(
                index,
                h.text_title(h.revision_digests().len() - 1)
                    .unwrap_or_default(),
                false,
            ),
        }
    }
    fn restore(&self, store: &Store, target: usize) -> Result<Outcome> {
        use crate::skill_store::revision::{self, Expected, Restored};
        let expected = match self {
            Self::Package(doc) => Expected::Package(doc),
            Self::Text(doc) => Expected::Text(doc),
        };
        Ok(match revision::restore(store, expected, target)? {
            Restored::Text(record, item) => Outcome::Text(record, Some(item)),
            Restored::Package(record) => {
                let pending = crate::bridge::library_api::revision_pending(store, &record.id);
                Outcome::Saved(record, Some(pending))
            }
        })
    }
}
impl EventEmitter<Restore> for History {}

pub(super) struct History {
    appearance: Appearance,
    record: Source,
    indexes: [usize; 2],
    pair: Option<Arc<Pair>>,
    file: Option<usize>,
    preview: Option<Preview>,
    loading: bool,
    error: Option<&'static str>,
    scroll: ScrollHandle,
    files: UniformListScrollHandle,
    confirm: bool,
    focus: FocusHandle,
    unsaved: bool,
    pending: Option<Task<()>>,
}

impl SkillDetail {
    pub(crate) fn is_text(&self) -> bool {
        self.text.is_some()
    }
    fn has_pending_update(&self) -> bool {
        self.review
            .as_ref()
            .is_some_and(|review| !review.changes().is_empty())
    }

    pub(crate) fn close_history(&mut self, c: &mut Context<Self>) {
        if self.history.take().is_some() {
            self.tab = view::PackageTab::Files;
            c.notify();
        }
    }

    pub(super) fn open_history(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self
            .record
            .clone()
            .map(Source::Package)
            .or_else(|| self.text.clone().map(Source::Text))
        else {
            return;
        };
        self.notice.clear();
        let latest = doc.history().revision_digests().len() - 1;
        let unsaved = self.editor_dirty || self.dirty() || self.has_pending_update();
        let generation = self.generation;
        let entity = cx.new(|c| {
            let mut state = History {
                appearance: self.appearance.clone(),
                record: doc,
                indexes: [latest.saturating_sub(1), latest],
                pair: None,
                file: None,
                preview: None,
                loading: false,
                scroll: self.scroll[view::PackageTab::History as usize].clone(),
                files: Default::default(),
                confirm: false,
                focus: c.focus_handle(),
                unsaved,
                error: None,
                pending: None,
            };
            state.compare(c);
            state
        });
        cx.subscribe(&entity, move |s, sender, event: &Restore, c| {
            if !s.busy
                && s.generation == generation
                && s.history.as_ref() == Some(&sender)
                && !s.dirty()
                && !s.has_pending_update()
            {
                if s.editor_dirty {
                    return;
                }
                let source = sender.read(c).record.clone();
                let dir = s.dir.clone();
                let target = event.0;
                s.work(c, move || {
                    source.restore(&Store::open(&dir, false)?, target)
                });
            }
        })
        .detach();
        self.history = Some(entity);
    }

    pub(crate) fn cancel_history_restore(&self, cx: &mut Context<Self>) -> bool {
        self.history.as_ref().is_some_and(|view| {
            view.update(cx, |s, c| {
                if !s.confirm {
                    return false;
                }
                s.confirm = false;
                c.notify();
                true
            })
        })
    }
}

impl History {
    fn compare(&mut self, cx: &mut Context<Self>) {
        self.confirm = false;
        let prior = self.selected_path().map(str::to_owned);
        self.file = None;
        self.pair = None;
        self.preview = None;
        self.loading = true;
        self.error = None;
        self.files = Default::default();
        let indexes = self.indexes;
        let doc = self.record.clone();
        let job = cx
            .background_executor()
            .spawn(async move { Pair::load(doc.history(), indexes) });
        // Replacing the UI task drops the previous request. Never install
        // a stale response, including a response for a previously selected file.
        self.pending = Some(cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                if s.indexes != indexes {
                    return;
                }
                match result {
                    Ok(pair) => {
                        let index = prior
                            .and_then(|name| pair.changes.iter().position(|f| f.path == name))
                            .or_else(|| pair.changes.iter().position(|f| f.path == "SKILL.md"))
                            .or_else(|| (!pair.changes.is_empty()).then_some(0));
                        s.pair = Some(Arc::new(pair));
                        if let Some(i) = index {
                            s.files.scroll_to_item(i, ScrollStrategy::Top);
                        }
                        s.select_file(index, c);
                    }
                    Err(_) => {
                        s.loading = false;
                        s.error = Some("版本记录缺失或损坏，无法比较。");
                        c.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    fn selected_path(&self) -> Option<&str> {
        let pair = self.pair.as_ref()?;
        match self.file {
            Some(i) => Some(pair.changes.get(i)?.path.as_str()),
            None if pair.changes.is_empty() => Some("SKILL.md"),
            None => None,
        }
    }

    fn select_file(&mut self, file: Option<usize>, cx: &mut Context<Self>) {
        let Some(pair) = self.pair.clone() else {
            return;
        };
        self.file = file;
        self.confirm = false;
        let Some(path) = self.selected_path().map(str::to_owned) else {
            return;
        };
        self.preview = None;
        self.error = None;
        self.loading = true;
        self.scroll.set_offset(Point::default());
        let indexes = self.indexes;
        let job = cx
            .background_executor()
            .spawn(async move { pair.preview(&path) });
        self.pending = Some(cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                if s.indexes != indexes || s.file != file {
                    return;
                }
                s.loading = false;
                match result {
                    Ok(preview) => s.preview = Some(preview),
                    Err(_) => s.error = Some("文件缺失或损坏，无法预览。"),
                }
                c.notify();
            });
        }));
        cx.notify();
    }

    fn can_restore(&self) -> bool {
        !self.loading
            && !self.unsaved
            && self.error.is_none()
            && self.preview.is_some()
            && self.record.can_restore(self.indexes[1])
    }
}
