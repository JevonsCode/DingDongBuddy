use crate::store::clip_groups::GroupReview;
use crate::{
    design::*,
    locale::ui,
    store::{
        Section, Store,
        clip_rules::{CategoryRule, KINDS},
    },
    workspace::Workspace,
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::{rc::Rc, sync::Arc};

mod categories;
mod priority;
mod reconcile;
mod view;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Groups,
    Rules,
}

pub struct RuleInputs {
    is_new: bool,
    name: Entity<InputState>,
    content: Entity<InputState>,
    source: Entity<InputState>,
    min: Entity<InputState>,
    max: Entity<InputState>,
    // Keep the actual label shown when the form opened. A language change
    // in another window must not turn an untouched default into a rename.
    initial_name: String,
    original: CategoryRule,
    draft: CategoryRule,
}

#[derive(Clone, PartialEq)]
enum Confirm {
    Group(Arc<GroupReview>),
    Rule(String),
    DiscardRule,
}

pub struct ClipOrganizer {
    language: &'static str,
    list_scroll: ScrollHandle,
    form_scroll: ScrollHandle,
    store: Rc<Store>,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    tab: Tab,
    modal: Option<FocusHandle>,
    groups: Vec<String>,
    rules: Vec<CategoryRule>,
    rule_revision: u64,
    group_name: Entity<InputState>,
    selected_group: Option<String>,
    clear_group_name: bool,
    editor: Option<RuleInputs>,
    confirm: Option<Confirm>,
    busy: bool,
    limited: usize,
    notice: String,
}

enum Change {
    AddGroup(String),
    RenameGroup(String, String),
    DeleteGroup(Arc<GroupReview>),
    MoveGroup(String, isize),
    Rules(Vec<CategoryRule>),
}

impl ClipOrganizer {
    pub fn new(
        store: Rc<Store>,
        owner: WeakEntity<Workspace>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let group_name = Self::input("", "新分组名称", w, cx);
        cx.subscribe(
            &group_name,
            |s: &mut Self, _, event: &gpui_component::input::InputEvent, c| {
                use gpui_component::input::InputEvent;
                match event {
                    InputEvent::PressEnter { .. } if s.tab == Tab::Groups => s.save_group(c),
                    InputEvent::Change => {
                        s.notice.clear();
                        s.confirm = None;
                        c.notify();
                    }
                    _ => {}
                }
            },
        )
        .detach();
        let mut this = Self {
            language: crate::locale::language_code(),
            list_scroll: Default::default(),
            form_scroll: Default::default(),
            store,
            owner,
            appearance,
            tab: Tab::Groups,
            modal: None,
            groups: Vec::new(),
            rules: Vec::new(),
            rule_revision: 0,
            group_name,
            selected_group: None,
            clear_group_name: false,
            editor: None,
            confirm: None,
            busy: false,
            limited: 0,
            notice: String::new(),
        };
        this.reload(cx);
        this
    }

    pub(crate) fn paging(&self, event: &KeyDownEvent) -> bool {
        self.confirm.is_none()
            && scroll_page(
                if self.editor.is_some() {
                    &self.form_scroll
                } else {
                    &self.list_scroll
                },
                event,
            )
    }

    pub(crate) fn changed(&self, cx: &App) -> bool {
        self.group_name.read(cx).value().as_ref()
            != self.selected_group.as_deref().unwrap_or_default()
            || self.editor.as_ref().is_some_and(|input| input.changed(cx))
    }

    pub(crate) fn saving(&self) -> bool {
        self.busy
    }

    pub(crate) fn key(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return true;
        }
        if self.confirm.is_some() {
            if !save {
                self.confirm = None;
                cx.notify();
            }
            return true;
        }
        if self.editor.is_some() {
            if save {
                self.save_rule(cx)
            } else {
                self.cancel_rule(cx)
            }
            return true;
        }
        if self.tab == Tab::Groups {
            if save {
                self.save_group(cx);
                return true;
            }
            if self.selected_group.is_some() && !self.changed(cx) {
                self.edit_group(None, w, cx);
                return true;
            }
        }
        false
    }

    fn cancel_rule(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.confirm != Some(Confirm::DiscardRule)
            && self.editor.as_ref().is_some_and(|input| input.changed(cx))
        {
            self.confirm = Some(Confirm::DiscardRule);
        } else {
            self.editor = None;
            self.confirm = None;
        }
        self.notice.clear();
        cx.notify();
    }

    fn save_group(&mut self, cx: &mut Context<Self>) {
        let name = self.group_name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.notice = ui("分组名称为空或与系统分组重复").into();
            cx.notify();
            return;
        }
        let action = if let Some(old) = &self.selected_group {
            Change::RenameGroup(old.clone(), name)
        } else {
            Change::AddGroup(name)
        };
        self.run(action, cx)
    }

    fn allow_switch(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return false;
        }
        if self.changed(cx) {
            self.notice = ui("先保存或取消当前编辑。").to_owned();
            cx.notify();
            return false;
        }
        self.notice.clear();
        self.confirm = None;
        true
    }

    // An edit in the popup should not discard an open rule or rename draft.
    pub(crate) fn refresh_groups(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            if matches!(self.confirm, Some(Confirm::Group(_))) {
                self.confirm = None;
            }
            // Inputs keep their own original values. Refresh the list behind
            // them so Cancel returns to the latest order.
            self.reload(cx);
        }
    }

    fn review_delete(&mut self, name: String, cx: &mut Context<Self>) {
        self.busy = true;
        let dir = self.store.dir.clone();
        cx.notify();
        cx.spawn(async move |weak, c| {
            let result = c
                .background_executor()
                .spawn(async move { Store::reader(&dir)?.review_clip_group(&name) })
                .await;
            let _ = weak.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(snapshot) => s.confirm = Some(Confirm::Group(Arc::new(snapshot))),
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        match self.store.groups(Section::Clipboard).and_then(|groups| {
            Ok((
                groups,
                self.store.clip_rules()?,
                self.store.clip_rule_limited()?,
            ))
        }) {
            Ok((groups, rules, limited)) => {
                self.groups = groups;
                self.install_rules(rules);
                self.limited = limited;
            }
            Err(e) => self.notice = e.to_string(),
        }
        cx.notify();
    }
    fn input(
        value: &str,
        placeholder: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        cx.new(|c| {
            InputState::new(w, c)
                .placeholder(ui(placeholder))
                .default_value(value.to_owned())
        })
    }

    fn edit_group(&mut self, name: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let target = name.unwrap_or_default();
        self.group_name.update(cx, |input, cx| {
            input.set_value(target.clone(), w, cx);
            input.focus(w, cx);
        });
        if target.is_empty() {
            self.selected_group = None;
        } else {
            self.selected_group = Some(target);
        }
        self.confirm = None;
        cx.notify();
    }

    fn edit_rule(&mut self, rule: Option<CategoryRule>, w: &mut Window, cx: &mut Context<Self>) {
        let is_new = rule.is_none();
        let draft = if let Some(r) = rule {
            r
        } else {
            let id = match self.store.new_id() {
                Ok(v) => v,
                Err(e) => {
                    self.notice = e.to_string();
                    cx.notify();
                    return;
                }
            };
            CategoryRule {
                id,
                name: String::new(),
                enabled: true,
                kinds: Vec::new(),
                content_pattern: String::new(),
                source_pattern: String::new(),
                min_characters: None,
                max_characters: None,
                case_sensitive: false,
            }
        };
        let inputs = RuleInputs {
            is_new,
            initial_name: draft.display_name().to_owned(),
            name: Self::input(draft.display_name(), "名称", w, cx),
            content: Self::input(&draft.content_pattern, "内容", w, cx),
            source: Self::input(&draft.source_pattern, "来源", w, cx),
            min: Self::input(
                &draft
                    .min_characters
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
                "最小",
                w,
                cx,
            ),
            max: Self::input(
                &draft
                    .max_characters
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
                "最大",
                w,
                cx,
            ),
            original: draft.clone(),
            draft,
        };
        for input in [
            &inputs.name,
            &inputs.content,
            &inputs.source,
            &inputs.min,
            &inputs.max,
        ] {
            cx.subscribe(input, |s, _, e: &gpui_component::input::InputEvent, c| {
                if matches!(e, gpui_component::input::InputEvent::Change)
                    && (!s.notice.is_empty() || s.confirm.is_some())
                {
                    s.notice.clear();
                    s.confirm = None;
                    c.notify();
                }
            })
            .detach();
        }
        inputs.name.update(cx, |f, c| f.focus(w, c));
        self.form_scroll.set_offset(Point::default());
        self.editor = Some(inputs);
        self.confirm = None;
        self.notice.clear();
        cx.notify();
    }

    fn run(&mut self, op: Change, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let dir = self.store.dir.clone();
        let expected = self.rules.clone();
        self.notice.clear();
        cx.notify();
        cx.spawn(async move |weak, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    let store = Store::open(&dir, false)?;
                    match &op {
                        Change::AddGroup(name) => store.create_clip_group(name),
                        Change::RenameGroup(old, new) => store.rename_clip_group(old, new),
                        Change::DeleteGroup(review) => store.delete_reviewed_group(review),
                        Change::MoveGroup(name, delta) => store.move_clip_group(name, *delta),
                        Change::Rules(new) => store.replace_clip_rules(&expected, new),
                    }
                })
                .await;
            let _ = weak.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(()) => {
                        s.editor = None;
                        s.clear_group_name = true;
                        s.selected_group = None;
                        s.confirm = None;
                        s.notice.clear();
                        s.reload(c);
                        let _ = s.owner.update(c, |w, c| {
                            w.groups_changed(c);
                        });
                    }
                    Err(e) => {
                        // A notification may have arrived while the write was
                        // pending. Keep the inputs, but resync before retrying.
                        s.reload(c);
                        let message = e.to_string();
                        s.notice = crate::locale::search_term(&message)
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("{e:#}"));
                        c.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn save_rule(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let mut draft = editor.draft.clone();
        let name = editor.name.read(cx).value().trim().to_owned();
        if name != editor.initial_name {
            draft.name = name;
        }
        draft.content_pattern = editor.content.read(cx).value().trim().to_owned();
        draft.source_pattern = editor.source.read(cx).value().trim().to_owned();
        let length = |field: &Entity<InputState>| -> anyhow::Result<Option<u32>> {
            let raw = field.read(cx).value();
            if raw.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(raw.trim().parse()?))
            }
        };
        match (length(&editor.min), length(&editor.max)) {
            (Ok(Some(min)), Ok(Some(max))) if min > max => {
                self.notice = ui("最少字符不能大于最多字符。").into();
                cx.notify();
                return;
            }
            (Ok(min), Ok(max)) => {
                draft.min_characters = min;
                draft.max_characters = max;
            }
            _ => {
                self.notice = ui("请输入非负整数长度").into();
                cx.notify();
                return;
            }
        }
        self.commit_draft(draft, cx);
    }

    fn move_rule(&mut self, index: usize, delta: isize, cx: &mut Context<Self>) {
        let mut rules = self.rules.clone();
        if index >= rules.len() {
            return;
        }
        let target = (index as isize + delta)
            .max(0)
            .min(rules.len() as isize - 1) as usize;
        if target == index {
            return;
        }
        let item = rules.remove(index);
        rules.insert(target, item);
        self.run(Change::Rules(rules), cx);
    }
}

impl RuleInputs {
    fn changed(&self, cx: &App) -> bool {
        let original = &self.original;
        original != &self.draft
            || self.name.read(cx).value().as_ref() != self.initial_name
            || self.source.read(cx).value().as_ref() != original.source_pattern
            || self.content.read(cx).value().as_ref() != original.content_pattern
            || self.min.read(cx).value().as_ref()
                != original
                    .min_characters
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            || self.max.read(cx).value().as_ref()
                != original
                    .max_characters
                    .map(|n| n.to_string())
                    .unwrap_or_default()
    }
}
