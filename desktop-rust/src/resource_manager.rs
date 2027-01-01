mod catalog;
mod categories;
use categories::{AfterLeave, ManageCategories};
mod chrome;
mod clipboard_page;
pub(crate) use clipboard_page::ClipRecord;
mod columns;
mod commands;
pub(crate) mod comparison;
mod inventory;
mod issues;
pub(crate) use issues::{current_failure_count, initial_header_counts};
mod modules;
mod navigation;
mod plugin_pages;
#[cfg(test)]
mod query_tests;
mod records;
mod removal;
pub(crate) use removal::Removal;
mod screens;
mod selection;
mod title;
mod toolbar;
mod usage;
pub(crate) mod widgets;
use crate::activity_feed::ActivityFeed;
use crate::clipboard_mode::Modules;
use crate::panel::{EditorExit, EditorSignature, Panel};
use crate::{
    design::*,
    paged_list::PagedList,
    panel::Page,
    store::{Filters, Item, Section, Store, resources::Evidence},
    workspace::Workspace,
};
use clipboard_page::ClipboardWorkspace;
use columns::Columns;
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{
    Sizable, WindowExt as _,
    button::{Button, ButtonVariants},
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
};
pub(crate) use navigation::Destination;
use selection::Marked;
use std::rc::Rc;
#[derive(Default)]
struct Info {
    usage: Option<crate::store::usage::Usage>,
    source: Option<crate::library_folder::LinkedSource>,
    projects: Vec<String>,
    agents: Vec<String>,
    receipts: Vec<Evidence>,
    error: String,
}
#[derive(Default)]
struct Facets {
    open: bool,
    projects: Vec<String>,
    agents: Vec<String>,
    project: String,
    agent: String,
    issues: bool,
}

pub struct ResourceManager {
    language: &'static str,
    skill_view: Entity<crate::skill_detail::SkillDetail>,
    skill_key: Option<String>,
    mcp_detail: Option<(String, i64, Entity<crate::mcp_detail::McpDetail>)>,
    new_skill: bool,
    skill_package: bool,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    list: Entity<PagedList>,
    input: Entity<InputState>,
    manager_focus: FocusHandle,
    confirmation_focus: Option<FocusHandle>,
    list_focus: FocusHandle,
    focus_list_on_render: bool,
    active_row: Option<usize>,
    row_hints: widgets::RowHints,
    collapsed: bool,
    trail: title::Trail,
    scroll: UniformListScrollHandle,
    nav_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    issues_scroll: UniformListScrollHandle,
    cleanup_scroll: ScrollHandle,
    inventory_scroll: ScrollHandle,
    plugins_scroll: ScrollHandle,
    kind: &'static str,
    search: String,
    selected: Option<Item>,
    store: Rc<Store>,
    info: Info,
    facets: Facets,
    destination: Destination,
    marked: Marked,
    total: usize,
    matched_marks: Option<usize>,
    inbox_count: usize,
    count_epoch: u64,
    count_task: Option<Task<()>>,
    notice: String,
    pending_leave: Option<Destination>,
    pending_source: Option<crate::library_folder::LinkedSource>,
    after_leave: AfterLeave,
    categories: Option<Entity<crate::clip_organizer::ClipOrganizer>>,
    pending_close: bool,
    modules: Modules,
    resync_mode: bool,
    confirm_delete: Option<Removal>,
    batch_removing: bool,
    editor: Option<Entity<Panel>>,
    baseline: Option<EditorSignature>,
    editor_saved: bool,
    activity: Option<Entity<ActivityFeed>>,
    tokens: Option<Entity<crate::manager_tokens::ManagerTokens>>,
    companion: Option<Entity<crate::manager_companion::ManagerCompanion>>,
    agents: Option<Entity<Panel>>,
    clip: Option<Entity<ClipboardWorkspace>>,
    issues: Vec<issues::Issue>,
    issue_cleanup: Option<issues::cleanup::Choice>,
    cleanup_receipt: Option<String>,
    cleaning: bool,
    issue_check_running: bool,
    issue_check_again: bool,
    show_inventory: bool,
    inventory: Option<inventory::Inventory>,
    inventory_busy: bool,
    plugin: Option<&'static str>,
    screenshot_view: Option<Entity<crate::screenshot_plugin::ScreenshotView>>,
    selection_view: Option<Entity<crate::selection_plugin::SelectionSettings>>,
    folder: Option<Entity<crate::library_folder::FolderView>>,
    transfer: Option<Entity<crate::resource_transfer::TransferView>>,
    export_feedback: Option<(usize, Task<()>)>,
}
impl ResourceManager {
    pub fn new(
        owner: WeakEntity<Workspace>,
        store: Rc<Store>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let skill_view = cx
            .new(|_| crate::skill_detail::SkillDetail::new(store.dir.clone(), appearance.clone()));
        cx.observe(&skill_view, |_, _, c| c.notify()).detach();
        cx.subscribe_in(
            &skill_view,
            w,
            |s, _, ev: &crate::skill_detail::SkillSaved, w, c| {
                // A save can finish after navigation. Never replace another resource's editor.
                if s.destination == Destination::Resources
                    && (s.new_skill || s.skill_key.as_ref() == Some(&ev.0.id))
                {
                    s.new_skill = false;
                    s.skill_key = Some(ev.0.id.clone());
                    s.select(Some(ev.0.clone()));
                    if let Some(panel) = &s.editor {
                        let clean = panel.read(c).editor_signature(c) == s.baseline;
                        if clean {
                            panel.update(c, |p, c| p.replace(Page::Edit(ev.0.clone()), w, c));
                            s.baseline = panel.read(c).editor_signature(c);
                        } else {
                            panel.update(c, |p, c| p.refresh_package(&ev.0, w, c));
                        }
                    }
                }
                s.load(false, c);
                let _ = s.owner.update(c, |owner, c| owner.reload(c));
            },
        )
        .detach();
        let list = cx.new(|_| PagedList::resource_manager(store.dir.clone()));
        let input =
            cx.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("搜索名称或内容")));
        cx.subscribe(&input, |s, i, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                s.search = i.read(c).value().to_string();
                s.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                s.load(true, c);
            }
        })
        .detach();
        cx.observe(&list, |_, _, c| c.notify()).detach();
        let mut view = Self {
            language: "",
            skill_view,
            skill_key: None,
            mcp_detail: None,
            new_skill: false,
            skill_package: false,
            owner,
            appearance,
            list,
            input,
            manager_focus: cx.focus_handle(),
            confirmation_focus: None,
            list_focus: cx.focus_handle(),
            focus_list_on_render: true,
            active_row: None,
            row_hints: Default::default(),
            collapsed: false,
            trail: Default::default(),
            scroll: Default::default(),
            nav_scroll: Default::default(),
            detail_scroll: Default::default(),
            issues_scroll: Default::default(),
            cleanup_scroll: Default::default(),
            inventory_scroll: Default::default(),
            plugins_scroll: Default::default(),
            kind: ":configurable",
            search: String::new(),
            selected: None,
            inbox_count: 0,
            store,
            info: Info::default(),
            facets: Facets::default(),
            destination: Destination::from_route("resources"),
            marked: Default::default(),
            total: 0,
            matched_marks: None,
            count_epoch: 0,
            count_task: None,
            notice: String::new(),
            pending_leave: None,
            pending_source: None,
            after_leave: AfterLeave::Navigate,
            categories: None,
            pending_close: false,
            modules: Modules::default(),
            resync_mode: false,
            confirm_delete: None,
            batch_removing: false,
            editor: None,
            baseline: None,
            editor_saved: false,
            activity: None,
            tokens: None,
            companion: None,
            agents: None,
            clip: None,
            issues: Vec::new(),
            issue_cleanup: None,
            cleanup_receipt: None,
            cleaning: false,
            issue_check_running: false,
            issue_check_again: false,
            show_inventory: false,
            inventory: None,
            inventory_busy: false,
            plugin: None,
            screenshot_view: None,
            selection_view: None,
            folder: None,
            transfer: None,
            export_feedback: None,
        };
        cx.observe_window_activation(w, |s, w, c| {
            if w.is_window_active() {
                s.sync_mode(w, c);
                if s.destination == Destination::Folder
                    && let Some(folder) = &s.folder
                {
                    folder.update(c, |s, c| s.resume_editor(c));
                }
            }
        })
        .detach();
        view.sync_mode(w, cx);
        w.set_window_title(crate::locale::ui(if view.clipboard_only() {
            "剪贴板"
        } else {
            "DingDong · 资源管理"
        }));
        view.refresh_issues(cx);
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |w, c| {
            let _ = weak.update(c, |s, c| s.request_exit(w, c));
            false
        });
        view.refresh(cx);
        view
    }
    pub fn refresh_receipts(&mut self, cx: &mut Context<Self>) {
        if self.resync_required(cx) {
            return;
        }
        if let Some(view) = &self.activity {
            view.update(cx, |s, c| s.refresh(c));
        }
        if !self.modules.library {
            return;
        }
        self.list.update(cx, |list, _| list.invalidate_receipts());
        if self.destination == Destination::Issues {
            self.refresh_issues(cx);
        }
        self.select(self.selected.clone());
        if let Some((_, _, view)) = &self.mcp_detail {
            view.update(cx, |s, c| s.refresh_status(c));
        }
        if self.facets.open {
            self.read_facets();
        }
        if self.facets.issues || !self.facets.project.is_empty() || !self.facets.agent.is_empty() {
            self.load(false, cx);
        }
        cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.resync_required(cx) {
            return;
        }
        if let Some(clip) = &self.clip {
            clip.update(cx, |s, c| s.reload(false, c));
            if let Some(editor) = &self.categories
                && editor.read(cx).needs_rules(&clip.read(cx).rules)
            {
                editor.update(cx, |s, c| s.refresh_groups(c));
            }
        }
        if !self.modules.library {
            cx.notify();
            return;
        }
        if self.destination == Destination::Folder
            && let Some(view) = &self.folder
        {
            view.update(cx, |s, c| s.refresh(c));
        }
        self.inbox_count = crate::resource_transfer::inbox::count(&self.store).unwrap_or_default();
        if let Some(view) = &self.transfer {
            view.update(cx, |v, c| v.reload_inbox(c));
        }

        if self.facets.open {
            self.read_facets();
        }
        if let Some(item) = self.selected.as_ref() {
            self.info.usage =
                crate::store::usage::one(&self.store.db, &item.id).unwrap_or_default();
        }
        self.load(false, cx);
    }
    fn filters(&self) -> Filters {
        Filters {
            text: self.search.clone(),
            category: self.kind.to_string(),
            project: self.facets.project.clone(),
            agent: self.facets.agent.clone(),
            issues_only: self.facets.issues,
            inspected_issue_ids: if self.facets.issues {
                self.issues
                    .iter()
                    .map(|v| v.id.clone())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect()
            } else {
                Vec::new()
            },
            ..Default::default()
        }
    }
    fn load(&mut self, typing: bool, cx: &mut Context<Self>) {
        if !self.modules.library {
            return;
        }
        self.active_row = None;
        self.refresh_counts(cx);
        let filter = self.filters();
        self.list
            .update(cx, |s, c| s.reset(Section::Library, filter, typing, c));
        cx.notify();
    }
    fn read_facets(&mut self) {
        self.facets.projects = self
            .store
            .resource_scopes(None, "project")
            .unwrap_or_default();
        self.facets.agents = self
            .store
            .resource_scopes(None, "agent")
            .unwrap_or_default();
    }
    fn select(&mut self, item: Option<Item>) {
        self.info = Info::default();
        if let Some(item) = &item {
            let result = (|| -> anyhow::Result<Info> {
                Ok(Info {
                    usage: crate::store::usage::one(&self.store.db, &item.id)?,
                    source: crate::library_folder::LinkedSource::find(&self.store, &item.id)
                        .unwrap_or_default(),
                    projects: self.store.resource_scopes(Some(&item.id), "project")?,
                    agents: self.store.resource_scopes(Some(&item.id), "agent")?,
                    receipts: self.store.evidence(&item.id)?,
                    error: String::new(),
                })
            })();
            match result {
                Ok(info) => self.info = info,
                Err(e) => self.info.error = e.to_string(),
            }
        }
        self.selected = item;
    }
    fn facet_menu(&self, projects: bool, cx: &mut Context<Self>) -> AnyElement {
        let (current, values, all, key) = if projects {
            (
                &self.facets.project,
                &self.facets.projects,
                "全部项目",
                "manager-project",
            )
        } else {
            (
                &self.facets.agent,
                &self.facets.agents,
                "全部 Agent",
                "manager-agent",
            )
        };
        let active = current.clone();
        let choices = values.clone();
        let owner = cx.weak_entity();
        let caption = if current.is_empty() {
            crate::locale::ui(all).to_owned()
        } else {
            current
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(current)
                .to_owned()
        };
        Button::new(key)
            .small()
            .ghost()
            .dropdown_caret(true)
            .max_w(px(180.))
            .overflow_hidden()
            .tooltip(caption.clone())
            .label(caption)
            .dropdown_menu(move |mut menu, _, _| {
                for value in std::iter::once(String::new()).chain(choices.iter().cloned()) {
                    let owner = owner.clone();
                    let label = if value.is_empty() {
                        crate::locale::ui(all).to_owned()
                    } else {
                        value.clone()
                    };
                    menu = menu.item(PopupMenuItem::new(label).checked(value == active).on_click(
                        move |_, _, c| {
                            let _ = owner.update(c, |s, c| {
                                if projects {
                                    s.facets.project = value.clone();
                                } else {
                                    s.facets.agent = value.clone();
                                }
                                s.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                                s.load(false, c);
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }
    fn local_card(&self, id: &str) -> rusqlite::Result<Item> {
        Self::local_resource(&self.store, id, false).map(|(card, _)| card)
    }
    fn local_resource(store: &Store, id: &str, editor: bool) -> rusqlite::Result<(Item, String)> {
        store.db.query_row(
            // Read the committed revision in one snapshot. Only the editor
            // receives a body, never the selected card or its MCP previews.
            "SELECT id,kind,title,groups,source,updated,pinned,enabled,copies,
             CASE WHEN ?2 THEN body ELSE '' END
             FROM items WHERE section='library' AND id=?1 AND kind<>'sensitive'",
            rusqlite::params![id, editor],
            |r| {
                Ok((
                    Item {
                        section: Section::Library,
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        title: r.get(2)?,
                        body: String::new(),
                        groups: serde_json::from_str(r.get_ref(3)?.as_str()?).unwrap_or_default(),
                        source: r.get(4)?,
                        updated: r.get(5)?,
                        pinned: r.get(6)?,
                        enabled: r.get(7)?,
                        copies: r.get(8)?,
                    },
                    r.get(9)?,
                ))
            },
        )
    }

    fn open(&self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |s, c| s.present(page, w, c));
    }
    fn master(&self, p: Palette, cols: Columns, cx: &mut Context<Self>) -> AnyElement {
        let model = self.list.read(cx);
        if let Some(e) = &model.error {
            return label(e.clone(), 12., p.danger).into_any_element();
        }
        if model.len == 0 {
            let filtered = !self.search.is_empty()
                || self.kind != ":configurable"
                || !self.facets.project.is_empty()
                || !self.facets.agent.is_empty()
                || self.facets.issues;
            if model.loading {
                return column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(label("加载中…", 13., p.sub))
                    .into_any_element();
            }
            if filtered {
                return widgets::empty_state("search", "没有匹配的资源", p.accent, p.selection, p)
                    .child(button(
                        "manager-reset",
                        "清除搜索和筛选",
                        false,
                        p,
                        cx.listener(|s, _, w, c| s.reset_filters(w, c)),
                    ))
                    .into_any_element();
            }
            return widgets::empty_state("library", "尚未添加资源", p.accent, p.selection, p)
                .child(
                    label(
                        "集中保存可复用的 Prompt、Skill 和 MCP 引用，从添加第一个资源开始。",
                        13.,
                        p.sub,
                    )
                    .text_center()
                    .max_w(px(440.)),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .justify_center()
                        .child(button(
                            "empty-create",
                            "创建资源",
                            true,
                            p,
                            cx.listener(|s, _, w, c| s.create_first_resource(w, c)),
                        ))
                        .child(button(
                            "empty-import",
                            "导入 JSON 文件",
                            false,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.start_transfer(
                                    crate::resource_transfer::TransferAction::ImportFile,
                                    c,
                                );
                            }),
                        ))
                        .child(button(
                            "empty-import-link",
                            "从链接导入",
                            false,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.start_transfer(
                                    crate::resource_transfer::TransferAction::ImportLink,
                                    c,
                                )
                            }),
                        )),
                )
                .into_any_element();
        }
        let list = uniform_list(
            "manager-records",
            model.len,
            cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                s.list
                    .update(c, |v, c| v.ensure_visible(range.start, range.end, c));
                let search = Matches::new(&s.search).for_width(cols.text_width);
                range
                    .map(|index| {
                        let item = s.list.read(c).get_shared(index);
                        match item {
                            Some(item) => s.record(index, item, cols, &search, p, c),
                            None => div().w_full().h(px(widgets::ROW_HEIGHT)).into_any_element(),
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.scroll.clone())
        .flex_1()
        .h_full()
        .min_h_0();
        scroll_region(&self.scroll, list)
            .id("manager-records-viewport")
            .into_any_element()
    }
    fn detail(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = &self.selected else {
            return div().flex_1().into_any_element();
        };
        let action = item.clone();
        let scope_item = item.clone();
        let overview = column()
            .id("resource-overview")
            .track_scroll(&self.detail_scroll)
            .h_full()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_y_scroll()
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgb(p.border))
            .rounded(px(10.))
            .p(px(15.))
            .gap(px(11.))
            .child(
                row()
                    .justify_between()
                    .gap(px(4.))
                    .child(kind_tag(&item.kind, p))
                    .child(button(
                        "manager-edit",
                        "编辑",
                        false,
                        p,
                        cx.listener(move |s, _, w, c| s.edit_resource(Some(action.clone()), w, c)),
                    )),
            )
            .child(label(item.title.clone(), 17., p.ink).font_weight(FontWeight::SEMIBOLD))
            .child(row().child(button(
                "resource-scope",
                "适用范围…",
                false,
                p,
                cx.listener(move |s, _, w, c| s.open(Page::Scope(scope_item.clone()), w, c)),
            )))
            .child(
                row()
                    .gap(px(7.))
                    .child(label(
                        if item.enabled {
                            "已启用"
                        } else {
                            "已停用"
                        },
                        11.,
                        if item.enabled { p.success } else { p.sub },
                    ))
                    .when(!item.source.is_empty(), |v| {
                        v.child(
                            label(item.source.clone(), 11., p.sub)
                                .line_clamp(1)
                                .text_ellipsis(),
                        )
                    }),
            )
            .when(!item.groups.is_empty(), |v| {
                v.child(
                    row()
                        .gap(px(4.))
                        .flex_wrap()
                        .children(item.groups.iter().map(|g| tag(g.clone(), p.sub, p.field))),
                )
            })
            .when(!self.info.projects.is_empty(), |v| {
                v.child(label(
                    crate::locale::message(
                        "关联项目　{names}",
                        &[("names", &self.info.projects.join(" · "))],
                    ),
                    11.,
                    p.sub,
                ))
            })
            .when(!self.info.agents.is_empty(), |v| {
                v.child(label(
                    crate::locale::message(
                        "关联 Agent　{names}",
                        &[("names", &self.info.agents.join(" · "))],
                    ),
                    11.,
                    p.sub,
                ))
            })
            .when(!self.info.error.is_empty(), |v| {
                v.child(widgets::error(&self.info.error, p))
            })
            .when(!self.info.receipts.is_empty() && item.kind != "mcp", |v| {
                v.children(self.info.receipts.iter().take(6).map(|e| {
                    use chrono::TimeZone;
                    let time = chrono::Local
                        .timestamp_millis_opt(e.at)
                        .single()
                        .map(|t| t.format("%m/%d %H:%M").to_string())
                        .unwrap_or_default();
                    let state = match e.event.as_str() {
                        "loaded" => "正文加载",
                        "delivered" => "文件交付",
                        "configured" => "配置写入",
                        "connected" => "连接检测",
                        "invoked" => "实际调用",
                        _ => "目录提供",
                    };
                    let project = e.project.rsplit(['/', '\\']).next().unwrap_or("");
                    label(
                        crate::locale::message(
                            "{state} · {client} · {project} · {time} · {count}次　{detail}",
                            &[
                                ("state", crate::locale::ui(state)),
                                ("client", &e.client),
                                ("project", project),
                                ("time", &time),
                                ("count", &e.count.to_string()),
                                ("detail", &e.detail),
                            ],
                        ),
                        11.,
                        if e.ok { p.sub } else { p.danger },
                    )
                }))
            })
            .child(div().w_full().h(px(1.)).bg(rgb(p.border)))
            .child(
                label(
                    if item.kind == "mcp" {
                        item.summary()
                    } else {
                        item.body.clone()
                    },
                    13.,
                    p.ink,
                )
                .line_height(px(20.)),
            );
        scroll_region(&self.detail_scroll, overview)
            .id("resource-overview-viewport")
            .into_any_element()
    }
}
impl ResourceManager {
    fn resource_detail(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(editor) = self.editor.as_ref().filter(|_| !self.skill_package) {
            return editor.clone().into_any_element();
        }
        let p = self.appearance.colors(w);
        let selected_skill = if self.new_skill {
            Some(None)
        } else {
            self.selected
                .as_ref()
                .filter(|i| i.kind == "skill")
                .cloned()
                .map(Some)
        };
        let mcp = self
            .selected
            .as_ref()
            .filter(|i| !self.new_skill && i.kind == "mcp");
        if let Some(item) = mcp {
            let same = self
                .mcp_detail
                .as_ref()
                .is_some_and(|(id, time, _)| id == &item.id && *time == item.updated);
            if !same {
                let view = cx.new(|c| {
                    crate::mcp_detail::McpDetail::new(
                        item.id.clone(),
                        item.title.clone(),
                        self.store.dir.clone(),
                        self.appearance.clone(),
                        w,
                        c,
                    )
                    .embedded()
                });
                self.mcp_detail = Some((item.id.clone(), item.updated, view));
            }
        } else {
            self.mcp_detail = None;
        }
        match selected_skill {
            Some(item) => {
                let key = item.as_ref().map(|i| i.id.clone()).unwrap_or_default();
                if self.skill_key.as_ref() != Some(&key) {
                    self.skill_key = Some(key);
                    let dirty = self
                        .editor
                        .as_ref()
                        .is_some_and(|p| p.read(cx).editor_signature(cx) != self.baseline);
                    self.skill_view.update(cx, |s, c| s.select(item, dirty, c));
                }
                self.skill_view.clone().into_any_element()
            }
            None => {
                if self.skill_key.take().is_some() {
                    self.skill_view.update(cx, |s, c| s.select(None, false, c));
                }
                if let Some((_, _, view)) = &self.mcp_detail {
                    view.clone().into_any_element()
                } else {
                    self.detail(p, cx)
                }
            }
        }
    }

    fn page_content(&self, e: &KeyDownEvent, w: &mut Window, c: &mut App) -> bool {
        if !self.screen_available(self.modules)
            || !matches!(
                e.keystroke.key.as_str(),
                "pageup" | "pagedown" | "home" | "end"
            )
            || e.keystroke.modifiers.modified()
            || self.pending_leave.is_some()
            || self.pending_close
            || self.confirm_delete.is_some()
            || self.transfer.is_some()
            || w.has_active_dialog(c)
            || w.focused_input(c)
                .is_some_and(|v| v.focus_handle(c).is_focused(w))
        {
            return false;
        }
        match self.destination {
            Destination::Resources if self.show_inventory => scroll_page(&self.inventory_scroll, e),
            Destination::Resources if self.skill_package || self.new_skill => {
                self.skill_view.read(c).paging(e)
            }
            Destination::Resources if self.editor.is_some() => false,
            Destination::Resources if self.selected.is_some() => {
                if let Some((_, _, view)) = &self.mcp_detail {
                    scroll_page(&view.read(c).scroll, e)
                } else if self.skill_key.is_some() {
                    self.skill_view.read(c).paging(e)
                } else {
                    scroll_page(&self.detail_scroll, e)
                }
            }
            Destination::Resources => scroll_page(&self.scroll.0.borrow().base_handle, e),
            Destination::Issues if self.issue_cleanup.is_some() => {
                scroll_page(&self.cleanup_scroll, e)
            }
            Destination::Issues => scroll_page(&self.issues_scroll.0.borrow().base_handle, e),
            Destination::Plugins if self.show_inventory => scroll_page(&self.inventory_scroll, e),
            Destination::Plugins => match self.plugin {
                Some("截图") => self
                    .screenshot_view
                    .as_ref()
                    .is_some_and(|v| v.read(c).paging(e)),
                Some("系统级划词工具") => self
                    .selection_view
                    .as_ref()
                    .is_some_and(|v| v.read(c).paging(e)),
                _ => scroll_page(&self.plugins_scroll, e),
            },
            Destination::Tokens => self
                .tokens
                .as_ref()
                .is_some_and(|v| scroll_page(&v.read(c).scroll, e)),
            Destination::Companion => self
                .companion
                .as_ref()
                .is_some_and(|v| scroll_page(&v.read(c).scroll, e)),
            Destination::Clipboard => self.clip.as_ref().is_some_and(|v| v.read(c).paging(e)),
            _ => false,
        }
    }

    pub(crate) fn handle_escape(&mut self, c: &mut Context<Self>) -> bool {
        if self.removing(c) {
            return true;
        }
        if !self.screen_available(self.modules)
            && self.pending_leave.is_none()
            && !self.pending_close
        {
            return true;
        }
        if self.skill_package
            && self
                .skill_view
                .update(c, |s, c| s.cancel_history_restore(c))
        {
            return true;
        }
        if self.destination == Destination::Folder
            && self
                .folder
                .as_ref()
                .is_some_and(|view| view.update(c, |v, c| v.handle_escape(c)))
        {
            return true;
        }
        if self.destination == Destination::Clipboard
            && self
                .clip
                .as_ref()
                .is_some_and(|view| view.update(c, |v, c| v.handle_escape(c)))
        {
            return true;
        }

        if self.pending_leave.is_some() || self.pending_close || self.confirm_delete.is_some() {
            self.trail.cancel();
            self.pending_leave = None;
            self.pending_source = None;
            self.after_leave = AfterLeave::Navigate;
            self.pending_close = false;

            self.confirm_delete = None;
        } else if self.destination == Destination::Companion {
            if self.dirty(c) {
                self.pending_leave = Some(Destination::Companion);
            } else {
                return self
                    .companion
                    .as_ref()
                    .is_some_and(|v| v.update(c, |s, c| s.cancel(c)));
            }
        } else if self.transfer.is_some() {
            self.transfer = None;
            self.focus_list_on_render = true;
        } else if self.plugin.is_some() && self.destination == Destination::Plugins {
            if self
                .selection_view
                .as_ref()
                .is_some_and(|view| view.update(c, |v, c| v.cancel_overlay(c)))
            {
                return true;
            }
            if self
                .screenshot_view
                .as_ref()
                .is_some_and(|view| view.update(c, |view, c| view.cancel_recording(c)))
            {
                return true;
            }
            if self.dirty(c) {
                self.pending_leave = Some(Destination::Plugins);
            } else {
                self.clear_plugin();
            }
        } else if !self.skill_package
            && self
                .editor
                .as_ref()
                .is_some_and(|ed| ed.update(c, |s, c| s.editor_overlay_escape(c)))
        {
            return true;
        } else if self.editor.is_some()
            || self.selected.is_some()
            || self.show_inventory
            || self.new_skill
        {
            self.back(c);
        } else if self.destination == Destination::Resources && self.facets.open {
            self.facets.open = false;
        } else if self.destination == Destination::Resources && self.marked.len() > 0 {
            self.marked.clear();
            self.refresh_counts(c);
        } else if self.destination == Destination::Issues && self.issue_cleanup.is_some() {
            if !self.cleaning {
                self.issue_cleanup = None;
            }
        } else if self.destination == Destination::Issues && self.cleanup_receipt.is_some() {
            self.cleanup_receipt = None;
        } else {
            return false;
        }
        c.notify();
        true
    }
    fn removing(&self, cx: &App) -> bool {
        self.batch_removing
            || self
                .editor
                .as_ref()
                .is_some_and(|view| view.read(cx).removing)
    }

    fn dirty(&self, cx: &App) -> bool {
        self.category_draft(cx)
            || (self.destination == Destination::Plugins
                && self
                    .selection_view
                    .as_ref()
                    .is_some_and(|v| v.read(cx).changed(cx)))
            || (self.destination == Destination::Companion
                && self
                    .companion
                    .as_ref()
                    .is_some_and(|v| v.read(cx).changed(cx)))
            || (self.skill_key.is_some() && self.skill_view.read(cx).dirty())
            || self
                .editor
                .as_ref()
                .is_some_and(|p| p.read(cx).editor_signature(cx) != self.baseline)
    }
    fn clear_detail(&mut self) {
        self.skill_package = false;
        self.editor = None;
        self.baseline = None;
        self.editor_saved = false;
        self.new_skill = false;
        self.skill_key = None;
        self.mcp_detail = None;
        self.select(None);
        self.show_inventory = false;
    }
    fn back(&mut self, cx: &mut Context<Self>) {
        if self.removing(cx) {
            return;
        }
        if self.skill_package {
            if self.skill_view.read(cx).is_text() {
                self.skill_key = None;
            }
            self.skill_view.update(cx, |s, c| s.close_history(c));
            self.skill_package = false;
            cx.notify();
            return;
        }
        if self.dirty(cx) {
            self.pending_leave = Some(Destination::Resources);
        } else {
            self.clear_detail();
            self.focus_list_on_render = true;
        }
        cx.notify();
    }
}
impl Render for ResourceManager {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let language = crate::locale::language_code();
        if self.language != language {
            self.language = language;
            w.set_window_title(crate::locale::ui(if self.clipboard_only() {
                "剪贴板"
            } else {
                "DingDong · 资源管理"
            }));
            self.input.update(cx, |input, c| {
                input.set_placeholder(crate::locale::ui("搜索名称或内容"), w, c)
            });
        }
        if std::mem::take(&mut self.resync_mode) {
            self.sync_mode(w, cx);
        }
        let p = self.appearance.colors(w);
        let removing = self.removing(cx);
        let confirming = removing
            || self.pending_leave.is_some()
            || self.pending_close
            || self.confirm_delete.is_some();
        if confirming && self.confirmation_focus.is_none() {
            self.confirmation_focus = Some(
                w.focused_input(cx)
                    .filter(|v| v.focus_handle(cx).is_focused(w))
                    .map(|v| v.focus_handle(cx))
                    .unwrap_or_else(|| self.manager_focus.clone()),
            );
            w.focus(&self.manager_focus);
        } else if !confirming && let Some(previous) = self.confirmation_focus.take() {
            w.focus(&previous);
        }
        let content = if removing {
            widgets::removing(p)
        } else if confirming {
            self.confirmation(p, cx)
        } else if !self.screen_available(self.modules) {
            self.paused_editor(p)
        } else {
            self.screen(w, cx)
        };
        column()
            .size_full()
            .when(cfg!(windows), |v| v.w(w.viewport_size().width))
            .relative()
            .min_h_0()
            .items_start()
            .bg(rgb(p.surface))
            .track_focus(&self.manager_focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, c| {
                let mods = e.keystroke.modifiers;
                let key = e.keystroke.key.as_str();
                if cfg!(windows)
                    && mods.alt
                    && !mods.shift
                    && !mods.control
                    && !mods.platform
                    && matches!(key, "left" | "right")
                    && !s.clipboard_only()
                    && !w
                        .focused_input(c)
                        .is_some_and(|field| field.focus_handle(c).is_focused(w))
                {
                    if !e.is_held {
                        s.travel(key == "right", w, c);
                    }
                    c.stop_propagation();
                } else if key == "escape" && s.handle_escape(c) {
                    c.stop_propagation();
                } else if s.page_content(e, w, c) {
                    c.stop_propagation();
                    c.notify();
                }
            }))
            .when(cfg!(windows), |v| {
                v.child(self.title_row(p, w, confirming, cx))
            })
            .child(
                row()
                    .w_full()
                    .when(cfg!(windows), |v| v.w(w.viewport_size().width))
                    .min_h_0()
                    .flex_1()
                    .items_start()
                    .bg(rgb(p.bg))
                    .when(!self.clipboard_only(), |v| v.child(self.sidebar(w, p, cx)))
                    .child(
                        column()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .flex_1()
                            .bg(rgb(p.surface))
                            .when(cfg!(windows) && !self.clipboard_only(), |v| {
                                v.rounded_tl(px(15.)).overflow_hidden()
                            })
                            .child(content)
                            .when(!self.notice.is_empty(), |v| {
                                v.child(widgets::error(&self.notice, p).px(px(16.)).py(px(5.)))
                            }),
                    ),
            )
            .when(self.modules.clipboard && !confirming, |v| {
                v.children(self.categories.clone())
            })
    }
}
