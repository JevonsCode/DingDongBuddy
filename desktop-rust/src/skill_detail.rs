use crate::{
    design::*,
    skill_packages::{DeliveryMode, DeliveryStatus, Review},
    skill_store::{self, Binding, SkillRecord, WriteAction},
    store::{Item, Section, Store},
};
use anyhow::Result;
use gpui::{prelude::*, *};
use std::{path::PathBuf, sync::Arc};

#[path = "skill_detail/actions.rs"]
mod actions;
mod history;
#[path = "skill_detail/view.rs"]
mod view;

#[derive(Clone, Copy)]
enum Pick {
    Source,
    Project,
    Folder,
}

enum Outcome {
    Loaded(Option<SkillRecord>, bool),
    Text(skill_store::text::TextRecord, Option<Item>),
    Draft(SkillRecord),
    Checked(Review, PathBuf),
    Saved(SkillRecord, Option<bool>),
    Retried(bool),
}

pub(crate) struct SkillSaved(pub Item);

impl EventEmitter<SkillSaved> for SkillDetail {}

pub(crate) struct SkillDetail {
    tab: view::PackageTab,
    history: Option<Entity<history::History>>,
    scroll: [ScrollHandle; 3],
    saved_bindings: Vec<Binding>,
    dir: PathBuf,
    appearance: Appearance,
    item: Option<Item>,
    record: Option<Arc<SkillRecord>>,
    text: Option<Arc<skill_store::text::TextRecord>>,
    editor_dirty: bool,
    review: Option<Arc<Review>>,
    review_source: Option<PathBuf>,
    agent: &'static str,
    mode: DeliveryMode,
    project: Option<PathBuf>,
    folder: Option<PathBuf>,
    busy: bool,
    native_pending: bool,
    show_files: bool,
    notice: String,
    generation: u64,
}

impl SkillDetail {
    pub(crate) fn paging(&self, e: &KeyDownEvent) -> bool {
        (self.record.is_some() || self.text.is_some())
            && scroll_page(&self.scroll[self.tab as usize], e)
    }

    pub(crate) fn new(dir: PathBuf, appearance: Appearance) -> Self {
        Self {
            tab: Default::default(),
            history: None,
            scroll: Default::default(),
            saved_bindings: Vec::new(),
            dir,
            appearance,
            item: None,
            record: None,
            text: None,
            editor_dirty: false,
            review: None,
            review_source: None,
            agent: "Codex",
            mode: DeliveryMode::OnDemand,
            project: None,
            folder: None,
            busy: false,
            native_pending: false,
            show_files: false,
            notice: String::new(),
            generation: 0,
        }
    }

    pub(crate) fn dirty(&self) -> bool {
        self.record
            .as_ref()
            .is_some_and(|doc| doc.version == 0 || doc.bindings != self.saved_bindings)
    }

    pub(crate) fn select(
        &mut self,
        item: Option<Item>,
        editor_dirty: bool,
        cx: &mut Context<Self>,
    ) {
        self.history = None;
        self.tab = Default::default();
        self.scroll = Default::default();
        self.saved_bindings.clear();
        self.generation += 1;
        self.busy = false;
        self.record = None;
        self.text = None;
        self.editor_dirty = editor_dirty;
        self.show_files = false;
        self.native_pending = false;
        self.review = None;
        self.review_source = None;
        self.project = None;
        self.folder = None;
        self.notice = String::new();
        self.item = item.clone();

        if let Some(item) = item {
            let dir = self.dir.clone();
            let id = item.id.clone();
            self.work(cx, move || {
                let store = Store::reader(&dir)?;
                let doc = skill_store::load(&store, &id)?;
                if doc.is_none()
                    && let Some(text) = skill_store::text::load(&store.db, &dir, &id)?
                {
                    return Ok(Outcome::Text(text, None));
                }
                let pending =
                    doc.is_some() && crate::bridge::library_api::delivery_pending(&store.db, &id)?;
                Ok(Outcome::Loaded(doc, pending))
            });
        } else {
            cx.notify();
        }
    }

    fn work<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce() -> Result<Outcome> + Send + 'static,
    {
        if self.busy {
            return;
        }
        self.busy = true;
        let generation = self.generation;
        cx.notify();

        let task = cx.background_executor().spawn(async move { f() });

        cx.spawn(async move |this, c| {
            let outcome = task.await;
            let _ = this.update(c, |s, c| {
                if s.generation != generation {
                    return;
                }
                s.busy = false;
                match outcome {
                    Ok(value) => s.finished(value, c),
                    Err(e) => s.notice = format!("{e:#}"),
                }
                c.notify();
            });
        })
        .detach();
    }

    fn finished(&mut self, value: Outcome, cx: &mut Context<Self>) {
        match value {
            Outcome::Loaded(record, pending) => {
                self.native_pending = pending;
                if let Some(doc) = &record {
                    self.saved_bindings = doc.bindings.clone();
                }
                self.record = record.map(Arc::new);
            }
            Outcome::Text(text, item) => {
                self.record = None;
                self.saved_bindings.clear();
                self.text = Some(Arc::new(text));
                self.tab = view::PackageTab::History;
                self.open_history(cx);
                if let Some(item) = item {
                    self.item = Some(item.clone());
                    self.notice = "已恢复为新版本".into();
                    cx.emit(SkillSaved(item));
                }
            }
            Outcome::Draft(record) => {
                self.text = None;
                self.history = None;
                self.tab = Default::default();
                self.record = Some(Arc::new(record));
            }
            Outcome::Checked(review, source) => {
                self.review = Some(Arc::new(review));
                self.review_source = Some(source);
                self.notice = "已检查".to_string();
            }
            Outcome::Saved(record, pending) => {
                if let Some(value) = pending {
                    self.native_pending = value;
                }
                self.accept_saved(record, cx)
            }
            Outcome::Retried(pending) => {
                self.native_pending = pending;
                self.notice = String::new();
            }
        }
    }
    fn accept_saved(&mut self, doc: SkillRecord, cx: &mut Context<Self>) {
        self.text = None;
        self.saved_bindings = doc.bindings.clone();
        let mut item = self.item.clone().unwrap_or_else(|| Item {
            section: Section::Library,
            id: doc.id.clone(),
            kind: "skill".into(),
            title: doc.title.clone(),
            body: String::new(),
            groups: vec![],
            source: String::new(),
            updated: 0,
            pinned: false,
            enabled: true,
            copies: 1,
        });
        item.id = doc.id.clone();
        item.title = doc.title.clone();
        item.source = doc.source.display().to_string();
        item.updated = chrono::Utc::now().timestamp_millis();
        item.body = doc.body.clone();
        self.item = Some(item.clone());
        self.record = Some(Arc::new(doc));
        self.review = None;
        self.review_source = None;
        if self.tab == view::PackageTab::History {
            self.open_history(cx);
            self.notice = "已恢复为新版本".into();
        } else {
            self.notice = "已保存".into();
        }
        cx.emit(SkillSaved(item));
    }
}
