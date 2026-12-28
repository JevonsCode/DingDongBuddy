mod activity_history;
mod agent_api;
mod clipboard;
pub(crate) mod development;
mod footer;
mod placement;
pub(crate) mod reminder_check;
mod resource_fields;
mod retention;
mod secondary;
pub(crate) use secondary::{
    DialogRequest, close_control, fitted_line, focus_group, list_focus, secondary_header,
};
mod settings;
pub(crate) use settings::settings_width;
mod shortcuts;
mod storage_usage;
use crate::store::clipboard_edit::EditField;
use crate::{
    design::*,
    resource_manager::ResourceManager,
    store::{self, Item, Section, Store},
    workspace::{Workspace, WorkspaceStatus},
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::{rc::Rc, sync::Arc};

#[derive(Clone)]
pub enum Page {
    Detail(Item),
    Qr(String, Section),
    Settings,
    Development,
    Scope(Item),
    Reminders,
    Voice(u32),
    Agents,
    AgentApi,
    AgentAdapters,
    Manager,
    ManagerAt(crate::resource_manager::Destination),
    New,
    Edit(Item),
    SavePrompt(Item),
    Delete(Section, Item),
    Group(Item),
    ClipOrganizer,
    OrganizeClip(Item),
    ClipboardEdit(Item, EditField),
    Devices,
    Share(Item),
}
impl Page {
    pub(crate) fn immersive_preview(&self) -> bool {
        self.editor_dialog()
            || matches!(self, Self::Detail(_) | Self::Qr(..))
            || cfg!(windows)
                && matches!(
                    self,
                    Self::Manager
                        | Self::ManagerAt(_)
                        | Self::Development
                        | Self::Agents
                        | Self::AgentApi
                        | Self::AgentAdapters
                        | Self::Reminders
                        | Self::Voice(_)
                        | Self::Settings
                        | Self::Devices
                )
    }

    pub(crate) fn available_in_clipboard_mode(&self) -> bool {
        match self {
            Self::Settings
            | Self::Development
            | Self::Manager
            | Self::ClipOrganizer
            | Self::Devices => true,
            Self::Detail(i)
            | Self::Group(i)
            | Self::OrganizeClip(i)
            | Self::ClipboardEdit(i, _)
            | Self::Share(i) => i.section != Section::Library,
            Self::Delete(section, _) | Self::Qr(_, section) => *section != Section::Library,
            _ => false,
        }
    }
    pub fn slot(&self) -> &'static str {
        match self {
            Self::Detail(_) => "detail",
            Self::Qr(..) => "qr",
            Self::Settings => "settings",
            Self::Development => "development",

            Self::Scope(_) => "scope",
            Self::Reminders | Self::Voice(_) => "reminders",
            Self::Agents => "agents",
            Self::AgentApi => "agent-api",
            Self::AgentAdapters => "agent-adapters",
            Self::Manager | Self::ManagerAt(_) => "manager",
            Self::New | Self::Edit(_) => "editor",
            Self::SavePrompt(_) => "clip-prompt",
            Self::Delete(..) => "delete",
            Self::Group(_) => "actions",
            Self::ClipOrganizer => "clip-organization",
            Self::OrganizeClip(_) => "organize-clip",
            Self::ClipboardEdit(_, EditField::Title) => "clip-title",
            Self::ClipboardEdit(_, EditField::Text) => "clip-edit",
            Self::Devices => "devices",
            Self::Share(_) => "share",
        }
    }
    pub fn caption(&self) -> &'static str {
        match self {
            Self::Detail(i) if i.section == Section::Library => "资源详情",
            Self::Detail(_) => "剪贴板详情",
            Self::Qr(..) => "二维码",
            Self::Settings => "设置",
            Self::Development => "DingDong DEV · 测试面板",

            Self::Scope(_) => "适用范围",
            Self::Reminders => "提醒",
            Self::Voice(_) => "社区声音",
            Self::Agents => "发现 Agent",
            Self::AgentApi => "Agent 连接中心",
            Self::AgentAdapters => "Agent 适配器",
            Self::Manager | Self::ManagerAt(_) => "资源管理",
            Self::New => "新建资源",
            Self::SavePrompt(_) => "存为 Prompt",
            Self::Edit(_) => "编辑资源",
            Self::Delete(..) => "删除条目",
            Self::Group(_) => "编辑分组",
            Self::ClipOrganizer => "剪贴板分组和分类",
            Self::OrganizeClip(_) => "整理剪贴板条目",
            Self::ClipboardEdit(_, field) => field.caption(),
            Self::Devices => "设备",
            Self::Share(_) => "发送到设备",
        }
    }
    pub fn size(&self) -> (f32, f32) {
        match self {
            Self::Detail(i) if i.kind == "mcp" => (440., 510.),
            Self::Detail(i) if i.kind == "image" => (316., 364.),
            Self::Detail(_) => (368., 468.),
            Self::Qr(..) => (520., 540.),
            Self::Delete(..) => (392., 204.),
            Self::Group(_) => (460., 256.),
            Self::ClipOrganizer => (604., 600.),
            Self::OrganizeClip(_) => (562., 540.),
            Self::ClipboardEdit(_, EditField::Title) => (440., 174.),
            Self::ClipboardEdit(_, EditField::Text) => (536., 420.),
            Self::Share(_) => (464., 444.),
            Self::SavePrompt(_) => (580., 655.),

            Self::Manager | Self::ManagerAt(_) => (1080., 752.),
            Self::Settings => (872., 640.),
            Self::Development => (640., 730.),
            Self::AgentAdapters => (890., 650.),
            Self::AgentApi => (640., 680.),
            Self::Agents => (570., 620.),
            Self::Reminders | Self::Voice(_) => (492., 544.),
            Self::Devices => (560., 462.),
            Self::New | Self::Edit(_) => (590., 665.),
            Self::Scope(_) => (510., 610.),
        }
    }
}
pub(crate) use resource_fields::Removed as EditorGroupRemoved;
#[derive(PartialEq)]
pub(crate) struct EditorSignature {
    title: SharedString,
    fields: resource_fields::storage::Fields,
    trigger_draft: bool,
    kind: String,
    body: SharedString,
    options: Option<(crate::templates::Template, String)>,
}
pub(crate) struct EditorExit {
    pub saved: bool,
}
impl EventEmitter<EditorExit> for Panel {}
pub(crate) struct EditorSourceSynced {
    title: Option<SharedString>,
    visible: SharedString,
    link: String,
}
impl EventEmitter<EditorSourceSynced> for Panel {}
impl EditorSourceSynced {
    pub(crate) fn apply(&self, baseline: &mut EditorSignature) {
        if let Some(title) = &self.title {
            baseline.title = title.clone();
        }
        baseline.body = self.visible.clone();
        baseline.fields.update_url = self.link.clone();
        if let Some((template, _)) = &mut baseline.options {
            template.body = self.visible.to_string();
        }
    }
}
pub(crate) struct EditorReset;
impl EventEmitter<EditorReset> for Panel {}
pub(crate) struct EditorHistoryRestored;
impl EventEmitter<EditorHistoryRestored> for Panel {}
pub struct Panel {
    language: &'static str,
    embedded_editor: bool,
    status: Rc<WorkspaceStatus>,
    page: Page,
    owner: WeakEntity<Workspace>,
    store: Rc<Store>,
    appearance: Appearance,
    focus: FocusHandle,
    form: Option<Form>,
    manager: Option<Entity<ResourceManager>>,
    mcp_view: Option<Entity<crate::mcp_detail::McpDetail>>,
    reminder_panel: Option<Entity<crate::reminder_panel::ReminderPanel>>,
    retention_form: Option<Entity<retention::RetentionForm>>,
    device_screen: Option<Entity<crate::device_panel::DeviceScreen>>,
    scope_editor: Option<Entity<crate::scope_editor::ScopeEditor>>,
    prompt_options: Option<Entity<crate::prompt_options::PromptOptions>>,
    group_input: Option<Entity<InputState>>,
    clip_organizer: Option<Entity<crate::clip_organizer::ClipOrganizer>>,
    clip_edit: Option<Entity<crate::clip_edit_panel::ClipEditPanel>>,
    clip_input: Option<Entity<InputState>>,
    clip_state: clipboard::State,
    dialog: secondary::State,
    code: Option<Arc<qrcode::QrCode>>,
    show_qr: bool,
    clients: Option<Vec<agent_discovery::Client>>,
    batch: Option<Entity<crate::agent_install::BatchView>>,
    manual_connection: bool,
    api_center: agent_api::State,
    adapters: Option<Entity<crate::agent_adapters::AdapterView>>,
    adapter_revision: u64,
    picture: Option<Arc<Image>>,
    scan_id: u64,
    error: String,
    dev_running: bool,
    dev_result: String,
    import_status: String,
    settings_nav: Option<settings::Navigation>,
    shortcut_recording: Option<crate::shortcuts::Target>,
    importing: bool,
    connecting: bool,
    pending_connection: Option<(crate::mcp::config::Client, std::path::PathBuf)>,
    connect_note: String,
}
struct Form {
    confirm_remove: Option<crate::resource_manager::Removal>,
    title: Entity<InputState>,
    body: Entity<InputState>,
    extra: resource_fields::Draft,
    mcp: Option<resource_fields::mcp::McpForm>,
    skill: Option<resource_fields::skill::SkillForm>,
    kind: String,
}
impl EditorSignature {
    pub(crate) fn remove_group(&mut self, id: &str) {
        self.fields.detach_group(id);
    }
}
impl Panel {
    pub(crate) fn available_in_clipboard_mode(&self) -> bool {
        self.page.available_in_clipboard_mode()
    }
    pub fn new(
        page: Page,
        owner: WeakEntity<Workspace>,
        store: Rc<Store>,
        appearance: Appearance,
        status: Rc<WorkspaceStatus>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self {
            language: "",
            embedded_editor: false,
            status,
            page: page.clone(),
            owner,
            store,
            appearance,
            focus: cx.focus_handle(),
            form: None,
            manager: None,
            mcp_view: None,
            scope_editor: None,
            reminder_panel: None,
            retention_form: None,
            device_screen: None,
            prompt_options: None,
            group_input: None,
            clip_organizer: None,
            clip_edit: None,
            clip_input: None,
            clip_state: Default::default(),
            dialog: Default::default(),
            code: None,
            show_qr: false,
            clients: None,
            batch: None,
            manual_connection: false,
            api_center: Default::default(),
            adapters: None,
            adapter_revision: 0,
            picture: None,
            scan_id: 0,
            error: String::new(),
            dev_running: false,
            dev_result: String::new(),
            import_status: String::new(),
            settings_nav: None,
            shortcut_recording: None,
            importing: false,
            connecting: false,
            pending_connection: None,
            connect_note: String::new(),
        };
        panel.replace(page, w, cx);
        panel
    }
    pub fn replace(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        self.adapters = matches!(page, Page::AgentAdapters).then(|| {
            cx.new(|c| {
                crate::agent_adapters::AdapterView::new(
                    &self.store.dir,
                    self.appearance.clone(),
                    w,
                    c,
                )
            })
        });
        self.mcp_view = match &page {
            Page::Detail(item) if item.kind == "mcp" => Some(cx.new(|c| {
                crate::mcp_detail::McpDetail::new(
                    item.id.clone(),
                    item.title.clone(),
                    self.store.dir.clone(),
                    self.appearance.clone(),
                    w,
                    c,
                )
            })),
            _ => None,
        };
        self.device_screen = match &page {
            Page::Devices | Page::Share(_) => {
                let item = if let Page::Share(item) = &page {
                    Some(item.clone())
                } else {
                    None
                };
                let view = cx.new(|c| {
                    crate::device_panel::DeviceScreen::new(
                        self.status.devices.clone(),
                        item,
                        self.appearance.clone(),
                        c,
                    )
                });
                cx.subscribe_in(&view, w, |s, _, request: &DialogRequest, w, c| {
                    s.dialog_request(*request, w, c)
                })
                .detach();
                Some(view)
            }
            _ => None,
        };
        self.settings_nav = matches!(page, Page::Settings).then(|| {
            settings::Navigation::new(
                self.store.clone(),
                self.owner.clone(),
                self.appearance.clone(),
                w,
                cx,
            )
        });
        self.retention_form = matches!(page, Page::Settings).then(|| {
            cx.new(|c| {
                retention::RetentionForm::new(
                    &self.store,
                    self.owner.clone(),
                    self.appearance.clone(),
                    w,
                    c,
                )
            })
        });
        self.shortcut_recording = None;
        self.show_qr = false;
        self.error.clear();
        self.clip_state = clipboard::State::default();
        self.dialog = secondary::State::default();
        self.clip_organizer = if matches!(page, Page::ClipOrganizer) {
            Some(cx.new(|c| {
                crate::clip_organizer::ClipOrganizer::new(
                    self.store.clone(),
                    self.owner.clone(),
                    self.appearance.clone(),
                    w,
                    c,
                )
            }))
        } else {
            None
        };
        self.clip_edit = if let Page::OrganizeClip(item) = &page {
            match self.store.clip_edit(item) {
                Ok(expected) => Some(cx.new(|c| {
                    crate::clip_edit_panel::ClipEditPanel::new(
                        self.store.clone(),
                        self.appearance.clone(),
                        item.clone(),
                        expected,
                        w,
                        c,
                    )
                })),
                Err(e) => {
                    self.error = e.to_string();
                    None
                }
            }
        } else {
            None
        };
        self.form = None;
        self.prompt_options = None;
        self.code = None;
        self.picture = None;
        if let Page::Detail(i) = &page
            && i.kind == "image"
        {
            self.picture = self
                .store
                .picture(i)
                .ok()
                .flatten()
                .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
        }
        self.scan_id += 1;
        if matches!(page, Page::New | Page::Edit(_) | Page::SavePrompt(_)) {
            let item = if let Page::Edit(ref i) | Page::SavePrompt(ref i) = page {
                Some(i)
            } else {
                None
            };
            let input = |v: String,
                         hint: &'static str,
                         multi: bool,
                         w: &mut Window,
                         cx: &mut Context<Self>| {
                cx.new(|c| {
                    InputState::new(w, c)
                        .placeholder(crate::locale::ui(hint))
                        .multi_line(multi)
                        .default_value(v)
                })
            };
            let current = match &page {
                Page::Edit(i) => Some(i.id.as_str()),
                _ => None,
            };
            let kind = if matches!(&page, Page::SavePrompt(_)) {
                "prompt"
            } else {
                item.map_or("prompt", |i| i.kind.as_str())
            };
            let extra = resource_fields::storage::load(&self.store, current)
                .and_then(|base| Ok((base, resource_fields::storage::group_choices(&self.store)?)));
            let (base, choices) = match extra {
                Ok(values) => values,
                Err(e) => {
                    self.error = e.to_string();
                    self.page = page;
                    cx.notify();
                    return;
                }
            };
            self.form = Some(Form {
                confirm_remove: None,
                title: input(
                    item.map_or_else(String::new, |i| i.title.clone()),
                    "标题",
                    false,
                    w,
                    cx,
                ),
                body: input(
                    item.map_or_else(String::new, |i| {
                        if i.kind == "mcp" {
                            crate::mcp::masked::template(&i.body).unwrap_or_default()
                        } else {
                            i.body.clone()
                        }
                    }),
                    if item.is_some_and(|i| i.kind == "mcp") {
                        "输入有效配置，保留占位符会保留原凭据"
                    } else {
                        "内容"
                    },
                    true,
                    w,
                    cx,
                ),
                skill: if kind == "skill" {
                    item.map(|i| {
                        resource_fields::skill::SkillForm::new(
                            &i.title,
                            &i.body,
                            &base.update_url,
                            resource_fields::skill::has_package(&self.store.db, &i.id)
                                .unwrap_or(true),
                            w,
                            cx,
                        )
                    })
                } else {
                    None
                },
                mcp: if kind == "mcp" {
                    Some(resource_fields::mcp::McpForm::new(
                        &item
                            .and_then(|i| crate::mcp::masked::template(&i.body).ok())
                            .unwrap_or_default(),
                        true,
                        w,
                        cx,
                    ))
                } else {
                    None
                },
                extra: resource_fields::Draft::new(base, choices, kind, w, cx),
                kind: kind.to_string(),
            });
        }
        if let Some(form) = &self.form {
            cx.subscribe(
                &form.title,
                |_, _, event: &gpui_component::input::InputEvent, c| {
                    if matches!(event, gpui_component::input::InputEvent::Change) {
                        c.notify()
                    }
                },
            )
            .detach();
            let id = match &page {
                Page::Edit(i) if i.kind == "prompt" => Some(i.id.clone()),
                _ => None,
            };
            let options = cx.new(|c| {
                crate::prompt_options::PromptOptions::new(
                    self.store.clone(),
                    id,
                    form.body.clone(),
                    self.appearance.clone(),
                    w,
                    c,
                )
            });
            cx.observe(&options, |_, _, c| c.notify()).detach();
            cx.subscribe(&options, |s, _, _: &crate::prompt_options::Restored, c| {
                if let Some(f) = s.form.as_mut() {
                    f.extra.tab = resource_fields::EditorTab::Content;
                }
                if !s.embedded_editor
                    && let Some(current) = s.editor_signature(c)
                    && let Some(baseline) = s.dialog.baseline.as_mut()
                {
                    baseline.body = current.body;
                    baseline.options = current.options;
                }
                c.emit(EditorHistoryRestored);
                s.changed(c)
            })
            .detach();
            self.prompt_options = Some(options);
        }
        self.group_input = if let Page::Group(item) = &page {
            Some(cx.new(|c| {
                InputState::new(w, c)
                    .placeholder(crate::locale::ui("多个分组用逗号分隔"))
                    .default_value(item.groups.join("，"))
            }))
        } else {
            None
        };
        if matches!(page, Page::Manager | Page::ManagerAt(_)) && self.manager.is_none() {
            self.manager = Some(cx.new(|c| {
                ResourceManager::new(
                    self.owner.clone(),
                    self.store.clone(),
                    self.appearance.clone(),
                    w,
                    c,
                )
            }));
        }
        if let Page::ManagerAt(destination) = page
            && let Some(manager) = &self.manager
        {
            manager.update(cx, |s, c| s.navigate(destination, w, c));
        }
        if matches!(page, Page::Reminders | Page::Voice(_) | Page::Settings) {
            if let Some(panel) = &self.reminder_panel {
                panel.update(cx, |s, c| {
                    s.refresh();
                    c.notify();
                });
            } else {
                let view = cx.new(|c| {
                    let mut panel = crate::reminder_panel::ReminderPanel::new(
                        self.store.clone(),
                        self.appearance.clone(),
                    );
                    if let Some(nav) = &self.settings_nav {
                        panel.embed(&nav.scroll, w, c);
                    }
                    panel
                });
                cx.subscribe_in(&view, w, |s, _, request: &DialogRequest, w, c| {
                    s.dialog_request(*request, w, c)
                })
                .detach();
                self.reminder_panel = Some(view);
            }
        }
        if let Page::Voice(issue) = &page
            && let Some(panel) = &self.reminder_panel
        {
            panel.update(cx, |s, c| s.open_voices(Some(*issue), w, c));
        }
        self.scope_editor = None;
        if let Page::Scope(item) = &page {
            let draft = self.store.local_scope(&item.id);
            match draft {
                Ok(base) => {
                    let view = cx.new(|c| {
                        crate::scope_editor::ScopeEditor::new(
                            self.store.clone(),
                            item.id.clone(),
                            item.title.clone(),
                            self.appearance.clone(),
                            base,
                            c,
                        )
                    });
                    cx.subscribe_in(&view, w, |s, _, action, w, c| {
                        use crate::scope_editor::ScopeAction;
                        match action {
                            ScopeAction::Saved => s.changed(c),
                            ScopeAction::Cancel => s.request_close(w, c),
                        }
                    })
                    .detach();
                    self.scope_editor = Some(view);
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        self.clip_input = match &page {
            Page::ClipboardEdit(item, field) => {
                let value = match field {
                    EditField::Title => &item.title,
                    EditField::Text => &item.body,
                };
                Some(cx.new(|c| {
                    InputState::new(w, c)
                        .multi_line(*field == EditField::Text)
                        .default_value(value.clone())
                }))
            }
            _ => None,
        };
        if self.page.caption() != page.caption() {
            self.language = "";
        }
        self.page = page;
        self.bind_clipboard(w, cx);
        self.bind_dialog(cx);
        if matches!(self.page, Page::AgentApi) {
            self.check_api(false, cx);
        }
        if matches!(self.page, Page::Agents | Page::AgentApi) {
            self.batch = Some(cx.new(|_| {
                crate::agent_install::BatchView::new(
                    self.store.dir.clone(),
                    self.appearance.clone(),
                )
            }));
            self.manual_connection = false;
            self.scan(cx);
        }
        if let Some(field) = self.clip_input.as_ref().or(self.group_input.as_ref()) {
            field.update(cx, |s, c| s.focus(w, c));
        } else if let Some(edit) = &self.clip_edit {
            edit.read(cx).focus(w, cx);
        } else if matches!(self.page, Page::New | Page::SavePrompt(_))
            && let Some(form) = &self.form
        {
            form.title.update(cx, |s, c| s.focus(w, c));
        } else {
            w.focus(&self.focus);
        }
        cx.notify();
    }
    fn connect_agent(&mut self, client: crate::mcp::config::Client, cx: &mut Context<Self>) {
        if self.connecting {
            return;
        }
        self.connecting = true;
        self.connect_note.clear();
        self.pending_connection = None;
        let profile = self.store.dir.clone();
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if cfg!(feature = "preview") {
                    "选择目录，预览 DingDong 配置改动"
                } else if client.global() {
                    client.global_hint()
                } else {
                    "选择项目，预览 DingDong MCP 配置"
                }
                .into(),
            ),
        });
        cx.notify();
        cx.spawn(async move |this, c| {
            let result = async {
                let Some(project) = selected.await??.and_then(|p| p.into_iter().next()) else {
                    return Ok::<_, anyhow::Error>(None);
                };
                c.background_executor()
                    .spawn(async move {
                        let note = crate::agent_setup::install(
                            &std::env::current_exe()?,
                            &profile,
                            &project,
                            client,
                            true,
                        )?;
                        Ok(Some((project, note)))
                    })
                    .await
            }
            .await;
            let _ = this.update(c, |s, c| {
                s.connecting = false;
                s.connect_note = match result {
                    Ok(Some((dir, note))) if cfg!(feature = "preview") => {
                        format!("DEV 预览 · {note}\n{}", dir.display())
                    }
                    Ok(Some((dir, note))) => {
                        let message = format!("{note}\n{}", dir.display());
                        s.pending_connection = Some((client, dir));
                        message
                    }
                    Ok(None) => String::new(),
                    Err(e) => e.to_string(),
                };
                c.notify();
            });
        })
        .detach();
    }
    fn apply_connection(&mut self, cx: &mut Context<Self>) {
        if self.connecting || cfg!(feature = "preview") {
            return;
        }
        let Some((client, project)) = self.pending_connection.take() else {
            return;
        };
        self.connecting = true;
        let profile = self.store.dir.clone();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::agent_setup::install(
                        &std::env::current_exe()?,
                        &profile,
                        &project,
                        client,
                        false,
                    )
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                s.connecting = false;
                s.connect_note = match result {
                    Ok(note) => format!(
                        "{note}。重新打开{}即可加载。",
                        if client.global() {
                            "客户端"
                        } else {
                            "该项目"
                        }
                    ),
                    Err(error) => error.to_string(),
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn scan(&mut self, cx: &mut Context<Self>) {
        self.clients = None;
        self.error.clear();
        self.adapter_revision = crate::agent_adapters::change_number();
        let profile = self.store.dir.clone();
        self.scan_id += 1;
        let id = self.scan_id;
        let task = cx
            .background_executor()
            .spawn(async move { crate::agent_adapters::discover(&profile) });
        cx.spawn(async move |this, c| {
            let clients = task.await;
            let _ = this.update(c, |s, c| {
                if s.scan_id == id {
                    match clients {
                        Ok(clients) => {
                            if let Some(view) = &s.batch {
                                view.update(c, |v, c| v.scanned(clients.clone(), c));
                            }
                            s.clients = Some(clients);
                        }
                        Err(error) => {
                            if let Some(view) = &s.batch {
                                view.update(c, |v, c| v.failed_scan(c));
                            }
                            s.clients = Some(Vec::new());
                            s.error = error.to_string();
                        }
                    }
                    c.notify()
                }
            });
        })
        .detach();
    }
    fn present(&self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |s, c| s.present(page, w, c));
    }
    fn changed(&self, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |s, c| {
            s.reload(c);
            s.refresh_manager(c);
        });
        cx.refresh_windows();
    }
    pub(crate) fn rebase_restored(&self, baseline: &mut EditorSignature, cx: &App) {
        if let Some(current) = self.editor_signature(cx) {
            baseline.body = current.body;
            baseline.options = current.options;
        }
    }
    pub(crate) fn editor_signature(&self, cx: &App) -> Option<EditorSignature> {
        let f = self.form.as_ref()?;
        Some(EditorSignature {
            title: f.title.read(cx).value(),
            fields: f.extra.values(cx),
            trigger_draft: f
                .extra
                .picker
                .as_ref()
                .is_some_and(|picker| picker.read(cx).changed(cx)),
            kind: f.kind.clone(),
            body: if f.kind == "mcp" {
                f.mcp.as_ref()?.signature(cx)
            } else if f.kind == "skill" {
                f.skill.as_ref()?.signature(cx)
            } else {
                f.body.read(cx).value()
            },
            options: self
                .prompt_options
                .as_ref()
                .filter(|_| f.kind == "prompt")
                .map(|v| {
                    let (template, activation, _) = v.read(cx).settings(cx);
                    (template, activation)
                }),
        })
    }
    pub(crate) fn embed_editor(&mut self) {
        self.embedded_editor = true;
    }
    fn exit_editor(&mut self, saved: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.embedded_editor {
            cx.emit(EditorExit { saved });
        } else if saved {
            w.remove_window();
        } else {
            self.request_close(w, cx);
        }
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.form else { return };
        if f.kind == "skill" && f.skill.as_ref().is_some_and(|s| s.online && !s.installed) {
            self.sync_editor_skill(true, w, cx);
            return;
        }
        let title = f.title.read(cx).value().trim().to_owned();
        let entered = if f.kind == "mcp" {
            f.mcp
                .as_ref()
                .ok_or_else(|| "缺少 MCP 配置字段".to_owned())
                .and_then(|m| m.encoded(cx))
        } else if f.kind == "skill" {
            let original = if let Page::Edit(i) = &self.page {
                Some((i.title.as_str(), i.body.as_str()))
            } else {
                None
            };
            f.skill
                .as_ref()
                .ok_or_else(|| "缺少 Skill 字段".to_owned())
                .and_then(|v| v.encoded(&title, original, cx).map_err(|e| e.to_string()))
        } else {
            Ok(f.body.read(cx).value().to_string())
        };
        let body = match entered {
            Ok(v) => v,
            Err(e) => {
                self.error = e;
                cx.notify();
                return;
            }
        };
        if title.is_empty() || body.trim().is_empty() {
            self.error = "请填写标题和内容".into();
            cx.notify();
            return;
        }
        let result = (|| -> anyhow::Result<()> {
            let (id, pinned, enabled) = if let Page::Edit(item) = &self.page {
                (item.id.clone(), item.pinned, item.enabled)
            } else {
                (self.store.new_id()?, false, true)
            };
            let body = if f.kind == "mcp" {
                let previous = if let Page::Edit(original) = &self.page {
                    original.body.as_str()
                } else {
                    ""
                };
                let value =
                    crate::mcp::masked::edited(previous, &body).map_err(anyhow::Error::msg)?;
                crate::mcp::Server::parse(&value, "resource-editor")
                    .map_err(|_| anyhow::anyhow!("请填写有效的 MCP 配置"))?;
                value
            } else {
                body
            };
            let item = Item {
                section: Section::Library,
                id,
                kind: f.kind.clone(),
                title,
                body,
                groups: Vec::new(),
                source: if let Page::Edit(i) = &self.page {
                    i.source.clone()
                } else {
                    "本地".into()
                },
                updated: chrono::Local::now().timestamp_millis(),
                pinned,
                enabled,
                copies: 1,
            };
            let options = if item.kind == "prompt" {
                Some(
                    self.prompt_options
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("缺少提示词设置"))?
                        .read(cx)
                        .settings(cx),
                )
            } else {
                None
            };
            let original = if let Page::Edit(i) = &self.page {
                Some(i)
            } else {
                None
            };
            resource_fields::storage::save(
                &self.store,
                original,
                &item,
                &f.extra.baseline,
                &f.extra.values(cx),
                options,
            )
        })();
        match result {
            Ok(()) => {
                self.changed(cx);
                self.exit_editor(true, w, cx);
            }
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
            }
        }
    }
    fn import_legacy(&mut self, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择旧版 DingDong 数据目录".into()),
        });
        let destination = self.store.dir.clone();
        self.importing = true;
        self.error.clear();
        self.import_status.clear();
        cx.notify();
        cx.spawn(async move |this, c| {
            let outcome = async {
                let Some(mut folders) = picker.await?? else {
                    return Ok::<_, anyhow::Error>(None);
                };
                let Some(folder) = folders.pop() else {
                    return Ok(None);
                };
                let _ = this.update(c, |s, c| {
                    s.import_status = "正在读取剪贴板和资源库…".into();
                    c.notify();
                });
                let result = c
                    .background_executor()
                    .spawn(async move {
                        let mut store = Store::open(&destination, false)?;
                        crate::legacy::import(&mut store, &folder)
                    })
                    .await?;
                Ok(Some(result))
            }
            .await;
            let _ = this.update(c, |s, c| {
                s.importing = false;
                match outcome {
                    Ok(Some(report)) => {
                        s.import_status = report.to_string();
                        if report.device_identity || report.device_links > 0 {
                            s.status.devices.update(c, |model, c| model.imported(c));
                        }
                        if report.presentation_count > 0 {
                            crate::locale::load(&s.store);
                            s.status.release.update(c, |v, c| v.reload_preferences(c));
                            let only = crate::clipboard_mode::enabled(&s.store);
                            if only != s.status.clipboard_mode.get() {
                                s.status.clipboard_mode.set(only);
                                if let Some(nav) = &s.settings_nav {
                                    nav.usage_mode_changed(only, c);
                                }
                                let _ = s
                                    .status
                                    .events
                                    .try_send(crate::platform::Event::ClipboardModeChanged);
                            }
                            if let Some(form) = &s.retention_form
                                && let Ok(policy) = store::retention::Retention::read(&s.store.db)
                            {
                                form.update(c, |s, c| s.imported(policy, c));
                            }
                            if let Some(theme) = s.store.setting("theme") {
                                s.appearance.set(&theme);
                                apply_appearance(&theme, None, c);
                            }
                            if let Some(tab) = s
                                .store
                                .setting("default_tab")
                                .and_then(|value| value.parse().ok())
                            {
                                s.status.default_tab.set(tab);
                            }
                            c.refresh_windows();
                        }
                        if report.shortcut_global_written || report.shortcut_workspaces_written {
                            let result = s.status.shortcuts.borrow_mut().apply_imported(
                                &s.store,
                                report.shortcut_global_written,
                                report.shortcut_workspaces_written,
                            );
                            if let Err(err) = result {
                                s.error = format!("{err:#}");
                            }
                        }
                        s.changed(c);
                    }
                    Ok(None) => s.import_status.clear(),
                    Err(e) => {
                        s.import_status.clear();
                        s.error = format!("{e:#}");
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
    pub fn refresh_reminders(&self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.reminder_panel {
            panel.update(cx, |s, c| {
                s.refresh();
                c.notify()
            });
        }
    }
    pub fn refresh_receipts(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.manager {
            view.update(cx, |s, c| s.refresh_receipts(c));
        }
    }
    pub(crate) fn create_first_resource(&self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(manager) = &self.manager {
            manager.update(cx, |view, cx| view.create_first_resource(w, cx));
        }
    }
    pub fn refresh_manager(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.manager {
            view.update(cx, |s, c| s.refresh(c));
        }
    }
}
impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let language = crate::locale::language_code();
        if language != self.language {
            self.language = language;
            if !self.embedded_editor && !matches!(self.page, Page::Manager | Page::ManagerAt(_)) {
                w.set_window_title(crate::locale::ui(self.page.caption()));
            }
            if let Some(nav) = &self.settings_nav {
                nav.search.update(cx, |f, c| {
                    f.set_placeholder(crate::locale::ui("搜索设置"), w, c)
                });
            }
        }
        let p = self.appearance.colors(w);
        if matches!(self.page, Page::Agents | Page::AgentApi)
            && self.adapter_revision != crate::agent_adapters::change_number()
        {
            self.scan(cx);
        }
        let page = match &self.page {
            Page::AgentAdapters => self
                .adapters
                .as_ref()
                .expect("adapter view initialized")
                .clone()
                .into_any_element(),
            Page::Detail(i) if i.kind == "mcp" => self
                .mcp_view
                .as_ref()
                .expect("MCP detail initialized")
                .clone()
                .into_any_element(),
            Page::Detail(i) => self.detail(i, p, w, cx),
            Page::ClipboardEdit(_, field) => self.clipboard_editor(*field, p, cx),
            Page::Qr(..) => {
                let mut out = column()
                    .size_full()
                    .items_center()
                    .p(px(14.))
                    .gap(px(10.))
                    .child(preview_header(label("二维码", 16., p.ink), p))
                    .child(div().flex_1());
                if let Some(code) = &self.code {
                    let side = (f32::from(w.viewport_size().width) - 36.)
                        .min(f32::from(w.viewport_size().height) - 120.)
                        .clamp((code.width() + 8) as f32 / w.scale_factor(), 520.);
                    out = out
                        .child(
                            div()
                                .id("qr-close")
                                .size(px(side))
                                .cursor_pointer()
                                .on_click(|_, w, _| w.remove_window())
                                .child(qr_art(code.clone())),
                        )
                        .child(label("点击二维码或按 Esc 关闭", 11., p.sub))
                        .child(div().flex_1());
                }
                out.into_any_element()
            }
            Page::Scope(_) => self
                .scope_editor
                .as_ref()
                .map(|v| v.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            Page::Reminders | Page::Voice(_) => self
                .reminder_panel
                .as_ref()
                .expect("reminders initialized")
                .clone()
                .into_any_element(),

            Page::Settings => self.options(p, w, cx),
            Page::Development => self.development(p, w, cx),
            Page::Manager | Page::ManagerAt(_) => self
                .manager
                .as_ref()
                .expect("manager initialized")
                .clone()
                .into_any_element(),
            Page::New | Page::Edit(_) | Page::SavePrompt(_) => self.resource_editor(p, w, cx),
            Page::AgentApi => self.connection_center(p, cx),
            Page::Agents => self.discover_agents(p, w, cx),
            Page::Delete(_, i) => self.delete_dialog(i, p, cx),
            Page::ClipOrganizer => self
                .clip_organizer
                .as_ref()
                .expect("clip organizer initialized")
                .clone()
                .into_any_element(),
            Page::OrganizeClip(_) => self
                .clip_edit
                .as_ref()
                .map(|e| e.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            Page::Group(i) => self.group_dialog(i, p, cx),
            Page::Devices | Page::Share(_) => self
                .device_screen
                .as_ref()
                .expect("device screen initialized")
                .clone()
                .into_any_element(),
        };
        let page = self.frame_editor(page, p, w, cx);
        column()
            .size_full()
            .font(crate::design::panel_font(w.text_system()))
            .bg(rgb(p.bg))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, win, c| {
                if s.dialog_key(e, win, c) {
                    c.stop_propagation();
                } else if e.keystroke.modifiers.control
                    && !e.keystroke.modifiers.alt
                    && !e.keystroke.modifiers.shift
                    && e.keystroke.key == "s"
                {
                    if let Some(scope) = s.scope_editor.as_ref() {
                        c.stop_propagation();
                        scope.update(c, |editor, c| editor.save(win, c));
                    } else if s.editor_can_save() {
                        c.stop_propagation();
                        s.save(win, c);
                    }
                } else if matches!(s.page, Page::Settings) && s.shortcut_key(e, win, c) {
                    c.stop_propagation();
                } else if e.keystroke.key == "escape" {
                    c.stop_propagation();
                    if s.editor_overlay_escape(c) {
                        return;
                    }
                    if s.back_from_agent_page(c) {
                        return;
                    }
                    if let Some(view) = &s.adapters {
                        view.update(c, |v, c| v.close(win, c));
                        return;
                    }
                    if matches!(s.page, Page::Manager | Page::ManagerAt(_))
                        && s.manager
                            .as_ref()
                            .is_some_and(|v| v.update(c, |m, c| m.handle_escape(c)))
                    {
                        return;
                    }
                    s.exit_editor(false, win, c)
                }
            }))
            .child(div().flex_1().min_h_0().child(page))
            .when(!self.error.is_empty() && !self.dialog.confirming(), |v| {
                let error = if matches!(
                    self.page,
                    Page::New | Page::Edit(_) | Page::SavePrompt(_) | Page::Scope(_)
                ) {
                    crate::resource_manager::widgets::error(&self.error, p)
                } else {
                    label(self.error.clone(), 12., p.danger)
                };
                v.child(error.px(px(18.)).pb(px(10.)))
            })
    }
}
pub(crate) fn qr_art(code: Arc<qrcode::QrCode>) -> impl IntoElement {
    canvas(
        |bounds, _, _| bounds,
        move |_, b, w, _| {
            w.paint_quad(fill(b, rgb(0xffffff)));
            let n = code.width();
            let scale = w.scale_factor();
            let unit = ((f32::from(b.size.width.min(b.size.height)) * scale) / (n + 8) as f32)
                .floor()
                .max(1.)
                / scale;
            let off = point(
                px(((f32::from(b.size.width) - n as f32 * unit) * 0.5 * scale).round() / scale),
                px(((f32::from(b.size.height) - n as f32 * unit) * 0.5 * scale).round() / scale),
            );
            for y in 0..n {
                let mut x = 0;
                while x < n {
                    if code[(x, y)] == qrcode::Color::Light {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < n && code[(x, y)] == qrcode::Color::Dark {
                        x += 1;
                    }
                    w.paint_quad(fill(
                        Bounds::new(
                            b.origin + off + point(px(start as f32 * unit), px(y as f32 * unit)),
                            size(px((x - start) as f32 * unit), px(unit)),
                        ),
                        rgb(0x172329),
                    ));
                }
            }
        },
    )
    .size_full()
}
