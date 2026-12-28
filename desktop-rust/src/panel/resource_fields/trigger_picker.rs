mod form;
mod view;
use crate::{
    bridge::library_api::editor_groups,
    design::{
        Appearance, Palette, button, check_mark, column, focusable_control, icon, label, row,
        search_input, tile,
    },
    locale::{message, ui},
    resource_manager::widgets,
    store::{Store, resources::Rule},
};
use anyhow::{Context as _, Result, ensure};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};
#[derive(Clone, Deserialize)]
struct Group {
    id: String,
    name: String,
    rules: Vec<Rule>,
    #[serde(rename = "updatedAt")]
    revision: String,
    #[serde(skip)]
    lookup: String,
}
pub(in crate::panel) enum Event {
    Done(Option<Vec<String>>),
    Changed(Option<String>),
}
pub(in crate::panel) struct Picker {
    list_scroll: UniformListScrollHandle,
    form_scroll: ScrollHandle,
    dir: PathBuf,
    appearance: Appearance,
    entries: Vec<Group>,
    selected: Vec<String>,
    initial: Vec<String>,
    focus: FocusHandle,
    regain_focus: bool,
    exact: bool,
    search: Entity<InputState>,
    draft: Option<form::GroupForm>,
    confirm: bool,
    discard: bool,
    busy: bool,
    notice: String,
}
impl EventEmitter<Event> for Picker {}
fn exact_rule(r: &Rule) -> bool {
    let p = Path::new(&r.value);
    r.field == "projectPath"
        && r.operator == "equals"
        && p.is_absolute()
        && p.parent().is_some()
        && p.is_dir()
}
fn fetch(store: &Store, exact: bool) -> Result<Vec<Group>> {
    let data = editor_groups(store, "GET", None, &Value::Null, None)?;
    let mut entries: Vec<Group> = serde_json::from_value(data["groups"].clone())?;
    if exact {
        entries.retain(|g| !g.rules.is_empty() && g.rules.iter().all(exact_rule));
    }
    for g in &mut entries {
        g.lookup = format!(
            "{} {}",
            g.name,
            g.rules
                .iter()
                .map(|r| format!(
                    "{} {} {} {} {}",
                    field(&r.field),
                    operator(&r.operator),
                    ui(field(&r.field)),
                    ui(operator(&r.operator)),
                    r.value
                ))
                .collect::<Vec<_>>()
                .join(" ")
        )
        .to_lowercase()
    }
    entries.sort_by_cached_key(|g| (g.name.to_lowercase(), g.id.clone()));
    Ok(entries)
}
fn field(v: &str) -> &'static str {
    match v {
        "projectPath" => "项目路径",
        "repositoryUrl" => "仓库地址",
        "source" => "Agent 来源",
        _ => "其他条件",
    }
}
fn operator(v: &str) -> &'static str {
    if v == "equals" { "等于" } else { "包含" }
}
impl Picker {
    pub(in crate::panel) fn new(
        store: Rc<Store>,
        mut selected: Vec<String>,
        exact: bool,
        appearance: Appearance,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Self {
        let (entries, notice) = match fetch(&store, exact) {
            Ok(v) => (v, String::new()),
            Err(e) => (vec![], e.to_string()),
        };
        if exact {
            selected.retain(|id| entries.iter().any(|g| g.id == *id));
        }
        let search =
            c.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("搜索名称或规则")));
        c.subscribe(&search, |s, _, e: &InputEvent, c| {
            if matches!(e, InputEvent::Change) {
                s.list_scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                c.notify()
            }
        })
        .detach();
        Self {
            dir: store.dir.clone(),
            list_scroll: Default::default(),
            form_scroll: Default::default(),
            appearance,
            entries,
            initial: selected.clone(),
            selected,
            focus: c.focus_handle(),
            regain_focus: true,
            exact,
            search,
            draft: None,
            confirm: false,
            discard: false,
            busy: false,
            notice,
        }
    }
    pub(in crate::panel) fn paging(&self, e: &KeyDownEvent) -> bool {
        if self.busy || self.confirm || self.discard {
            return false;
        }
        if self.draft.is_some() {
            crate::design::scroll_page(&self.form_scroll, e)
        } else {
            crate::design::scroll_page(&self.list_scroll.0.borrow().base_handle, e)
        }
    }
    pub(in crate::panel) fn changed(&self, c: &App) -> bool {
        self.selected != self.initial
            || self
                .draft
                .as_ref()
                .is_some_and(|form| form.changed(self.exact, c))
    }
    pub(in crate::panel) fn back(&mut self, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.regain_focus = true;
        if self.discard {
            self.discard = false;
        } else if self.confirm {
            self.confirm = false;
        } else if let Some(draft) = &self.draft {
            if draft.changed(self.exact, c) {
                self.discard = true;
            } else {
                self.draft = None;
            }
        } else if self.initial != self.selected {
            self.discard = true;
        } else {
            c.emit(Event::Done(None));
        }
        self.notice.clear();
        c.notify();
    }
    fn edit(&mut self, entry: Option<Group>, w: &mut Window, c: &mut Context<Self>) {
        self.draft = Some(form::GroupForm::new(entry, self.exact, w, c));
        self.confirm = false;
        self.discard = false;
        self.notice.clear();
        c.notify();
    }
    fn save(&mut self, deleting: bool, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(draft) = &self.draft else { return };
        let id = draft.original.as_ref().map(|g| g.id.clone());
        let revision = draft.original.as_ref().map(|g| g.revision.clone());
        let body = if deleting {
            Value::Null
        } else {
            match draft.payload(self.exact, c) {
                Ok(v) => v,
                Err(e) => {
                    self.notice = e.to_string();
                    c.notify();
                    return;
                }
            }
        };
        let verb = if deleting {
            "DELETE"
        } else if id.is_some() {
            "PATCH"
        } else {
            "POST"
        };
        let dir = self.dir.clone();
        let exact = self.exact;
        self.busy = true;
        self.notice.clear();
        c.notify();
        let task = c.background_executor().spawn(async move {
            let store = Store::open(&dir, false)?;
            let v = editor_groups(&store, verb, id.as_deref(), &body, revision.as_deref())?;
            let target = v["group"]["id"]
                .as_str()
                .or_else(|| v["id"].as_str())
                .context("触发分组没有返回 ID")?
                .to_owned();
            Ok::<_, anyhow::Error>((
                target,
                fetch(&store, exact),
                v["deliveryWarning"].as_str().map(str::to_owned),
            ))
        });
        c.spawn(async move |this, c| {
            let result = task.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                s.regain_focus = true;
                s.confirm = false;
                match result {
                    Ok((id, entries, warning)) => {
                        match entries {
                            Ok(entries) => s.entries = entries,
                            Err(e) => {
                                s.notice = message(
                                    "分组已保存，重新打开可刷新列表。{error}",
                                    &[("error", &e.to_string())],
                                )
                            }
                        }
                        if let Some(warning) = warning {
                            s.notice = warning;
                        }

                        s.draft = None;
                        if deleting {
                            s.initial.retain(|v| v != &id);
                            s.selected.retain(|v| v != &id);
                        } else if verb == "POST" && !s.selected.contains(&id) {
                            s.selected.push(id.clone());
                        }
                        c.emit(Event::Changed(deleting.then_some(id)));
                    }
                    Err(e) => {
                        s.notice = e.to_string();
                        if let Ok(store) = Store::reader(&s.dir)
                            && let Ok(items) = fetch(&store, s.exact)
                        {
                            s.entries = items;
                        }
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
