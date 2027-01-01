mod modules;
mod search_terms;

use crate::clipboard_mode::Modules;

use super::*;
use gpui_component::input::InputEvent;
use gpui_component::slider::{Slider, SliderEvent, SliderState, SliderValue};

use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

fn settings_layout(w: &Window) -> (bool, f32, f32) {
    let rail = match crate::locale::language_code() {
        "zh" => 174.,
        "es" => 228.,
        _ => 208.,
    };
    let compact = w.viewport_size().width < px(rail + 584.);
    let margin = if compact { 16. } else { 22. };
    (compact, margin, rail)
}

pub(crate) fn settings_width(w: &Window) -> Pixels {
    let (compact, margin, rail) = settings_layout(w);
    let available = w.viewport_size().width - px(if compact { 0. } else { rail });
    available - px(2. * margin)
}

// Native names stay readable even if the current UI language is unfamiliar.
// Return owned text so a second catalog lookup cannot turn 中文 into Chinese.
fn language_option(translated: &str, native: &str, short: bool) -> String {
    if short || translated == native {
        native.to_owned()
    } else {
        format!("{translated} · {native}")
    }
}

// A page can own multiple related sections. Filtering still operates on individual
// sections, so a search for a paste permission takes you to just that control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pane {
    title: &'static str,
    icon: &'static str,
    group: u8,
}

fn pane_for(section: &'static str) -> Pane {
    let (title, icon, group) = match section {
        "通用" | "外观" => ("通用与外观", "settings", 0),
        "键盘快捷键" | "快捷粘贴权限" => ("快捷键", "keyboard", 0),
        "剪贴板历史" => (section, "clipboard", 0),
        "通知（声音）" => ("通知与声音", "bell", 1),
        "最近通知" => (section, "history", 1),
        "Agent 回复尾部" => ("回复尾部", "text", 1),
        "Agent API" => (section, "plug", 1),
        "占用" => ("系统占用", "database", 2),
        _ => (section, "refresh", 2),
    };
    Pane { title, icon, group }
}

fn is_available(section: &str, modules: Modules) -> bool {
    match section {
        "剪贴板历史" | "快捷粘贴权限" => modules.clipboard,
        "键盘快捷键" => modules.count() > 0,
        "最近通知" | "通知（声音）" => modules.notifications,
        "Agent 回复尾部" => modules.library,
        "Agent API" => modules.library || modules.notifications,
        _ => true,
    }
}

fn selected_pane(available: &[Pane], requested: &str) -> Option<Pane> {
    available
        .iter()
        .find(|pane| pane.title == requested)
        .or_else(|| available.first())
        .copied()
}

fn settings_link(
    id: &'static str,
    text: &'static str,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    focusable_control(row().id(id), p)
        .h(px(32.))
        .gap(px(5.))
        .px(px(6.))
        .rounded(px(7.))
        .cursor_pointer()
        .hover(move |v| v.bg(rgb(p.selection)))
        .child(label(text, 13., p.accent))
        .child(icon("chevron-right", p.accent, 14.))
        .on_click(click)
}

fn theme_option(
    key: &'static str,
    caption: &'static str,
    selected: bool,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let glyph = match key {
        "light" => "sun",
        "dark" => "moon",
        _ => "monitor",
    };
    let tint = if selected { p.accent } else { p.sub };
    focusable_control(row().id(key), p)
        .h(px(31.))
        .px(px(11.))
        .gap(px(6.))
        .rounded(px(7.))
        .cursor_pointer()
        .when(selected, |v| v.bg(rgb(p.surface)).shadow_sm())
        .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.selection))))
        .child(icon(glyph, tint, 15.))
        .child(label(caption, 13., tint))
        .on_click(click)
}

pub(super) struct Navigation {
    break_time: Entity<modules::BreakTime>,
    usage: Entity<storage_usage::StorageUsage>,
    pub(super) recent: Entity<activity_history::ActivityHistory>,
    footer: Entity<footer::FooterSettings>,
    pub(super) search: Entity<InputState>,
    port: Entity<InputState>,
    opacity: Entity<SliderState>,
    _opacity_watch: Subscription,
    _port_watch: Subscription,
    launch_at_login: Result<bool, String>,
    pub(super) scroll: ScrollHandle,
    directory: ScrollHandle,
    panes: std::cell::RefCell<Vec<Pane>>,
    active: &'static str,
    filtered: Option<&'static str>,
    visible: std::cell::Cell<Option<Pane>>,
    _watch: Subscription,
}

impl Navigation {
    pub(super) fn showing_reminders(&self) -> bool {
        self.visible.get() == Some(pane_for("通知（声音）"))
    }

    fn select(&mut self, pane: Pane, cx: &App) {
        if self.search.read(cx).value().trim().is_empty() {
            self.active = pane.title;
        } else {
            self.filtered = Some(pane.title);
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(super) fn usage_mode_changed(&self, on: Modules, cx: &mut App) {
        self.usage
            .update(cx, |v, c| v.clipboard_mode_changed(on, c));
    }
    pub(super) fn new(
        store: Rc<Store>,
        mode: crate::clipboard_mode::Mode,
        owner: WeakEntity<Workspace>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Panel>,
    ) -> Self {
        let search = cx.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("搜索设置")));
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(82.)
                .max(100.)
                .step(1.)
                .default_value(f32::from(saved_opacity(&store)))
        });
        let opacity_watch = cx.subscribe(&opacity, |s, _, ev: &SliderEvent, c| {
            if let SliderEvent::Change(SliderValue::Single(n)) = ev {
                let n = n.round().clamp(82., 100.) as u8;
                match s
                    .store
                    .set_setting(OPACITY_KEY, &(f32::from(n) / 100.).to_string())
                {
                    Ok(()) => s.status.opacity.set(n),
                    Err(e) => s.error = e.to_string(),
                }
                c.refresh_windows();
            }
        });
        let port = cx.new(|c| {
            InputState::new(w, c).default_value(
                crate::api_port::preference(&store)
                    .unwrap_or(crate::api_port::DEFAULT)
                    .to_string(),
            )
        });
        let port_watch = cx.subscribe(&port, |s, field, ev: &InputEvent, c| {
            if matches!(ev, InputEvent::Change) {
                if let Ok(value) = crate::api_port::parse(&field.read(c).value())
                    && let Err(err) = s
                        .store
                        .set_setting(crate::api_port::KEY, &value.to_string())
                {
                    s.error = err.to_string();
                }
                c.notify();
            }
        });
        let scroll = ScrollHandle::new();
        let watch = cx.subscribe(&search, |s, _, ev: &InputEvent, c| {
            if matches!(ev, InputEvent::Change) {
                if let Some(nav) = &mut s.settings_nav {
                    nav.filtered = None;
                    nav.scroll.set_offset(point(px(0.), px(0.)));
                }
                if s.shortcut_recording.take().is_some() {
                    s.error.clear();
                }
                c.notify();
            }
        });
        Self {
            break_time: cx.new(|_| modules::BreakTime::new(appearance.clone())),
            usage: cx.new(|_| {
                storage_usage::StorageUsage::new(
                    store.dir.clone(),
                    mode,
                    appearance.clone(),
                    owner.clone(),
                )
            }),
            recent: cx.new(|c| {
                activity_history::ActivityHistory::new(
                    store.clone(),
                    owner,
                    appearance.clone(),
                    w,
                    c,
                )
            }),
            footer: cx.new(|c| footer::FooterSettings::new(store, appearance, w, c)),
            search,
            port,
            opacity,
            _opacity_watch: opacity_watch,
            _port_watch: port_watch,
            launch_at_login: crate::startup_preferences::launch_at_login()
                .map_err(|e| e.to_string()),
            scroll,
            directory: Default::default(),
            panes: Default::default(),
            active: pane_for("通用").title,
            filtered: None,
            visible: Default::default(),
            _watch: watch,
        }
    }
}

const DEVICES: &str = "管理设备";
const IMPORT_FOLDER: &str = "从目录导入";
const IMPORT_LOCAL: &str = "本机旧版资料";
const ADD_MISSING: &str = "备份并补导";
const IMPORT_CONFIRM: &str = "备份并导入";
const IMPORT_INFO: &str = "请退出旧版。先备份再补导，超量转归档，超龄暂缓。资源默认停用，不导入配对、授权、凭据、适配器和用量。";
const FIND_AGENT: &str = "发现 Agent";
const AGENT_CENTER: &str = "Agent 连接中心";
const AGENT_ADAPTERS: &str = "Agent 适配器";
const AGENT_CLIENTS: &str = "Agent 客户端";
const READ_CLIPBOARD: &str = "允许 Agent 读取剪贴板正文";

fn section_description(title: &str, modules: Modules) -> Option<&'static str> {
    match title {
        "快捷粘贴权限" => Some("使用全局快捷键后，DingDong 可返回原应用并粘贴所选内容。"),
        "剪贴板历史" => Some(if !modules.library {
            "剪贴板历史保存在此设备上。"
        } else {
            "历史仅保存在本机；是否允许 Agent 读取正文由下方开关控制。"
        }),
        "键盘快捷键" if modules == Modules::legacy(true) => {
            Some("设置打开剪贴板的全局快捷键。")
        }
        "最近通知" => Some("完成详情仅保存在本机；用于统计的元数据只包含完成时间。"),
        "Agent API" => Some("DingDong 仅监听本机回环地址。"),
        _ => None,
    }
}

// Match the same localized control labels the user sees, including labels
// containing spaces. Do not index profile details or the manual folder path.
struct SettingsFilter<'a> {
    query: &'a str,
    language: &'a str,
    modules: Modules,
    local: bool,
    manual: bool,
}
impl SettingsFilter<'_> {
    fn matches(&self, title: &str, keywords: &str, pane: &str) -> bool {
        if !is_available(title, self.modules) {
            return false;
        }
        if self.query.trim().is_empty() {
            return true;
        }
        let mut terms = String::with_capacity(title.len() + pane.len() + keywords.len() + 96);
        let mut include = |label: &str| {
            terms.push(' ');
            terms.push_str(label);
            if self.language != "zh"
                && let Some(translated) = crate::locale::search_term_in(self.language, label)
            {
                terms.push(' ');
                terms.push_str(translated);
            }
        };
        include(title);
        if pane != title {
            include(pane);
        }
        for keyword in keywords.split_whitespace() {
            include(keyword);
        }
        if let Some(description) = section_description(title, self.modules) {
            include(description);
        }
        match title {
            "通用" => {
                include(modules::HEADING);
                include(modules::HINT);
                include(modules::SHORTCUT_HINT);
                for (title, detail, _) in modules::OPTIONS {
                    include(title);
                    include(detail);
                }
                if self.modules.count() == 0 {
                    include(modules::QUIP);
                }
                if self.modules.count() > 0 {
                    include(DEVICES);
                    include("设备");
                    include("配对");
                }
                include(IMPORT_FOLDER);
                include(IMPORT_INFO);
                if self.local {
                    include(IMPORT_LOCAL);
                    include(ADD_MISSING);
                }
                if self.manual {
                    include(IMPORT_CONFIRM);
                }
            }
            "外观" | "键盘快捷键" => {
                if title == "键盘快捷键" || self.modules.count() > 1 {
                    for (index, name) in ["动态", "资源库", "剪贴板"].into_iter().enumerate()
                    {
                        if self.modules.allows(index) {
                            include(name);
                        }
                    }
                }
                if title == "外观" && self.modules.count() > 1 {
                    include("默认页面");
                    include("工作区");
                }
                if title == "键盘快捷键" && self.modules.clipboard {
                    include("系统范围");
                    include("全局唤起");
                    include(if self.modules.count() == 1 {
                        "打开剪贴板"
                    } else {
                        "打开主面板"
                    });
                }
            }
            "剪贴板历史" => {
                for label in super::retention::LABELS {
                    include(label);
                }
                if self.modules.library {
                    include(READ_CLIPBOARD);
                }
            }
            "占用" => {
                storage_usage::search_labels(self.modules, &mut include);
                search_terms::storage(self.language, self.modules, &mut include);
            }
            "Agent API" => {
                for action in [AGENT_CENTER, AGENT_CLIENTS, FIND_AGENT, AGENT_ADAPTERS] {
                    include(action);
                }
            }
            _ => {}
        }
        let terms = terms.to_lowercase();
        // Legacy full search text contains all three workspace names. Partial
        // configurations only index the choices that were rendered above.
        let (common, mode) = match title {
            "键盘快捷键" if !self.modules.clipboard => ("", ""),
            "键盘快捷键" if self.modules.count() == 2 => {
                (search_terms::phrases(title, self.language, false).0, "")
            }
            "外观" => search_terms::phrases(title, self.language, self.modules.count() < 3),
            "剪贴板历史" => search_terms::phrases(title, self.language, !self.modules.library),
            _ => search_terms::phrases(
                title,
                self.language,
                !self.modules.notifications && !self.modules.library,
            ),
        };
        self.query
            .split_whitespace()
            .all(|word| terms.contains(word) || common.contains(word) || mode.contains(word))
    }
}

// Keep the searchable labels separate from construction. Rendering a different
// pane should not query preferences or build controls for the hidden sections.
type SettingsSection<'a> = (
    &'static str,
    &'a str,
    &'a dyn Fn(&mut Context<Panel>) -> AnyElement,
);

impl Panel {
    pub(crate) fn focus_updates(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.focus_settings_section("更新", w, c);
    }

    pub(crate) fn focus_shortcuts(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.focus_settings_section("键盘快捷键", w, c);
    }

    fn focus_settings_section(
        &mut self,
        section: &'static str,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        if let Some(nav) = &mut self.settings_nav {
            if !nav.search.read(c).value().is_empty() {
                nav.search.update(c, |v, c| v.set_value("", w, c));
            }
            w.focus(&self.focus);
            nav.active = pane_for(section).title;
            nav.filtered = None;
            nav.scroll.set_offset(point(px(0.), px(0.)));
            self.shortcut_recording = None;
            c.notify();
        }
    }
    fn general_settings(
        &self,
        nav: &Navigation,
        modules: Modules,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let only = modules == Modules::legacy(true);
        let preview = self.status.upgrade.preview(&self.store, cx);
        let general = form_card(p)
            .child(described_form_row(
                p,
                "仅剪贴板模式",
                modules::SHORTCUT_HINT,
                false,
                switch_control(
                    "clipboard-only-mode",
                    only,
                    p,
                    cx.listener(move |s, _, _, c| {
                        let current = s.status.clipboard_mode.modules();
                        s.save_modules(Modules::legacy(current != Modules::legacy(true)), c);
                    }),
                ),
            ))
            .when(cfg!(windows), |card| match &nav.launch_at_login {
                Ok(on) => {
                    let on = *on;
                    card.child(described_form_row(
                        p,
                        "开机启动",
                        "登录此电脑后自动启动 DingDong。",
                        true,
                        switch_control(
                            "launch-at-login",
                            on,
                            p,
                            cx.listener(move |s, _, _, c| {
                                match crate::startup_preferences::set_launch_at_login(&s.store, !on)
                                {
                                    Ok(()) => {
                                        if let Some(nav) = &mut s.settings_nav {
                                            nav.launch_at_login = Ok(!on);
                                        }
                                    }
                                    Err(err) => s.error = err.to_string(),
                                }
                                c.notify();
                            }),
                        ),
                    ))
                }
                Err(err) => card.child(form_row(
                    p,
                    "开机启动",
                    false,
                    label(err.clone(), 12., p.danger),
                )),
            })
            .when(modules.count() > 0, |card| {
                card.child(form_row(
                    p,
                    "设备",
                    true,
                    settings_link(
                        "open-devices",
                        DEVICES,
                        p,
                        cx.listener(|s, _, w, c| s.present(Page::Devices, w, c)),
                    ),
                ))
            })
            .when_some(self.status.upgrade.source.clone(), |card, source| {
                card.child(form_row(
                    p,
                    IMPORT_LOCAL,
                    true,
                    settings_link(
                        "upgrade-local",
                        if self.status.upgrade.running.get() {
                            "读取中…"
                        } else {
                            ADD_MISSING
                        },
                        p,
                        cx.listener(move |s, _, _, c| {
                            let _ = s
                                .owner
                                .update(c, |owner, c| owner.start_upgrade(source.clone(), c));
                        }),
                    ),
                ))
            })
            .child(form_row(
                p,
                "旧版数据",
                true,
                settings_link(
                    "import-legacy",
                    if self.importing || self.status.upgrade.running.get() {
                        "读取中…"
                    } else {
                        IMPORT_FOLDER
                    },
                    p,
                    cx.listener(|s, _, _, c| s.import_legacy(c)),
                ),
            ));

        column()
            .child(self.module_controls(nav, modules, p, cx))
            .child(general)
            .gap(px(10.))
            .when_some(preview, |v, text| v.child(label(text, 12., p.sub)))
            .when_some(self.manual_upgrade.as_ref(), |v, (_, preview)| {
                v.child(
                    column()
                        .gap(px(6.))
                        .child(label(preview.clone(), 13., p.ink))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(button(
                                    "folder-cancel",
                                    "取消",
                                    false,
                                    p,
                                    cx.listener(|s, _, _, c| {
                                        s.manual_upgrade = None;
                                        c.notify();
                                    }),
                                ))
                                .child(button(
                                    "folder-confirm",
                                    IMPORT_CONFIRM,
                                    true,
                                    p,
                                    cx.listener(|s, _, _, c| {
                                        if !s.status.upgrade.running.get()
                                            && let Some((source, _)) = s.manual_upgrade.take()
                                        {
                                            let _ = s
                                                .owner
                                                .update(c, |o, c| o.start_upgrade(source, c));
                                        }
                                    }),
                                )),
                        ),
                )
            })
            .child(label(IMPORT_INFO, 12., p.sub).line_height(px(18.)))
            .when(!self.status.upgrade.message.borrow().is_empty(), |v| {
                v.child(
                    label(self.status.upgrade.message.borrow().clone(), 13., p.ink)
                        .line_height(px(19.)),
                )
            })
            .into_any_element()
    }

    fn appearance_settings(
        &self,
        nav: &Navigation,
        modules: Modules,
        p: Palette,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.appearance.mode();
        let default_tab = modules.active(self.status.default_tab.get());
        let mut workspaces = segment_strip(p);
        for (index, name) in ["动态", "资源库", "剪贴板"].into_iter().enumerate() {
            if !modules.allows(index) {
                continue;
            }
            workspaces = workspaces.child(segment(
                ("default-workspace", index),
                name,
                default_tab == Some(index),
                p,
                cx.listener(move |s, _, _, c| {
                    match s.store.set_setting("default_tab", &index.to_string()) {
                        Ok(()) => s.status.default_tab.set(index),
                        Err(e) => s.error = e.to_string(),
                    }
                    c.notify();
                }),
            ));
        }
        let mut themes = segment_strip(p);
        for (k, l) in [("system", "跟随系统"), ("light", "浅色"), ("dark", "深色")] {
            themes = themes.child(theme_option(
                k,
                l,
                k == theme,
                p,
                cx.listener(move |s, _, window, c| {
                    if let Err(e) = s.store.set_setting("theme", k) {
                        s.error = e.to_string();
                    } else {
                        let _ = s.owner.update(c, |v, c| {
                            v.theme.set(k);
                            apply_appearance(k, Some(window), c);
                            c.notify();
                        });
                    }
                    c.refresh_windows();
                }),
            ));
        }
        let appearance = form_card(p)
            .child(form_row(p, "主题", false, themes))
            .child(form_row(p, "语言", true, {
                use crate::locale::Preference;
                let active = Preference::read(&self.store);
                let short = settings_width(w) < px(510.);
                let mut choices = segment_strip(p);
                for (i, (language, key, native)) in [
                    (Preference::System, "跟随系统", None),
                    (Preference::English, "英语", Some("English")),
                    (Preference::Chinese, "中文", Some("中文")),
                    (Preference::Spanish, "西班牙语", Some("Español")),
                ]
                .into_iter()
                .enumerate()
                {
                    let name = crate::locale::ui(key);
                    let caption = native.map_or_else(
                        || name.to_owned(),
                        |native| language_option(name, native, short),
                    );
                    choices = choices.child(segment(
                        ("appearance-language", i),
                        caption,
                        active == language,
                        p,
                        cx.listener(move |s, _, _, c| {
                            if let Err(e) = crate::locale::save(&s.store, language) {
                                s.error = e.to_string();
                            }
                            c.refresh_windows();
                        }),
                    ));
                }
                choices
            }))
            .child(form_row(
                p,
                crate::locale::message(
                    "窗口透明度 · {opacity}%",
                    &[("opacity", &self.status.opacity.get().to_string())],
                ),
                true,
                div().w(px(220.)).child(Slider::new(&nav.opacity)),
            ))
            .when(modules.count() > 1, |card| {
                card.child(form_row(p, "默认页面", true, workspaces))
            });

        appearance.into_any_element()
    }

    fn history_settings(&self, modules: Modules, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = self.status.monitoring.get();
        let permitted = self
            .store
            .setting(crate::store::clipboard_api::PERMISSION)
            .as_deref()
            == Some("true");
        let monitor = switch_control(
            "monitor",
            on,
            p,
            cx.listener(move |s, _, _, c| {
                let current = s.status.monitoring.get();
                if let Err(err) = s
                    .owner
                    .update(c, |v, c| v.set_monitoring(!current, c))
                    .and_then(|saved| saved)
                {
                    s.error = err.to_string();
                }
                c.notify();
            }),
        );

        let data = form_card(p)
            .child(described_form_row(
                p,
                "监听系统剪贴板",
                "DingDong 运行期间捕获文本、文件和图片。",
                false,
                monitor,
            ))
            .when(modules.library, |card| {
                card.child(described_form_row(
                    p,
                    READ_CLIPBOARD,
                    "默认关闭。关闭时只返回元数据；开启后，敏感记录仍需调用方明确请求。",
                    true,
                    switch_control(
                        "agent-clipboard-body",
                        permitted,
                        p,
                        cx.listener(move |s, _, _, c| {
                            if let Err(err) = s.store.set_setting(
                                crate::store::clipboard_api::PERMISSION,
                                if permitted { "false" } else { "true" },
                            ) {
                                s.error = err.to_string();
                            }
                            c.refresh_windows();
                        }),
                    ),
                ))
            });
        let history = column()
            .gap(px(18.))
            .child(data)
            .when_some(self.retention_form.clone(), |v, form| v.child(form));

        history.into_any_element()
    }

    fn agent_settings(&self, nav: &Navigation, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let port_value = crate::api_port::parse(&nav.port.read(cx).value());
        let needs_restart = port_value
            .as_ref()
            .is_ok_and(|v| *v != self.status.loaded_port_preference);
        let agents = form_card(p)
            .child(form_row(
                p,
                "本地端口",
                false,
                row()
                    .gap(px(8.))
                    .child(div().w(px(120.)).child(Input::new(&nav.port)))
                    .when(needs_restart, |r| {
                        r.child(button(
                            "restart-api-port",
                            "重新启动",
                            true,
                            p,
                            cx.listener(|s, _, _, c| match crate::api_port::restart() {
                                Ok(()) => c.quit(),
                                Err(err) => {
                                    s.error = err.to_string();
                                    c.notify();
                                }
                            }),
                        ))
                    }),
            ))
            .child(form_row(
                p,
                AGENT_CENTER,
                true,
                settings_link(
                    "agent-api-center",
                    "打开",
                    p,
                    cx.listener(|s, _, w, c| s.present(Page::AgentApi, w, c)),
                ),
            ))
            .child(form_row(
                p,
                AGENT_CLIENTS,
                true,
                settings_link(
                    "scan",
                    FIND_AGENT,
                    p,
                    cx.listener(|s, _, w, c| s.present(Page::Agents, w, c)),
                ),
            ))
            .child(form_row(
                p,
                AGENT_ADAPTERS,
                true,
                settings_link(
                    "settings-agent-adapters",
                    "高级配置",
                    p,
                    cx.listener(|s, _, w, c| s.present(Page::AgentAdapters, w, c)),
                ),
            ));

        column()
            .gap(px(8.))
            .child(agents)
            .child(label(
                port_value.err().map(|e| e.to_string()).unwrap_or_else(|| {
                    crate::locale::ui("更改端口将在下次启动叮咚时生效。").into()
                }),
                12.,
                p.sub,
            ))
            .into_any_element()
    }

    pub(super) fn options(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let nav = self.settings_nav.as_ref().expect("settings navigation");

        let query = nav.search.read(cx).value().to_lowercase();
        let modules = self.status.clipboard_mode.modules();
        let reminders = self
            .reminder_panel
            .as_ref()
            .expect("settings reminder panel");
        let notification_terms = if !modules.notifications || query.trim().is_empty() {
            String::new()
        } else {
            format!(
                "通知与声音 这条消息会提醒我吗？ 试一下 预判 等待授权 进度更新 任务完成 声音方案 通知与铃声 提醒 声音 社区声音 语音 音效 试听 网站与投稿 免打扰 静默 静默时段 时段 完成 仅在需要我时提醒 确认 授权 接手 attention {}",
                reminders.read(cx).search_terms()
            )
        };
        let sections: &[SettingsSection<'_>] = &[
            (
                "通用",
                "仅剪贴板模式 开机启动 开机自启 登录此电脑后自动启动 DingDong 导入 旧版数据 迁移",
                &|cx| self.general_settings(nav, modules, p, cx),
            ),
            (
                "外观",
                "主题 语言 英语 English 中文 西班牙语 Español 窗口透明度 跟随系统 浅色 深色",
                &|cx| self.appearance_settings(nav, modules, p, w, cx),
            ),
            ("键盘快捷键", "快捷键 组合键 恢复", &|cx| {
                self.shortcut_group(p, cx)
            }),
            #[cfg(windows)]
            ("快捷粘贴权限", "权限已授予 刷新状态", &|cx| {
                // Windows has no separate accessibility grant for sending paste input.
                form_card(p)
                    .child(form_row(
                        p,
                        "权限已授予",
                        false,
                        settings_link(
                            "refresh-paste-permission",
                            "刷新状态",
                            p,
                            cx.listener(|_, _, _, c| c.notify()),
                        ),
                    ))
                    .into_any_element()
            }),
            (
                "剪贴板历史",
                "监听系统剪贴板 保留天数 最多条数 记录",
                &|cx| self.history_settings(modules, p, cx),
            ),
            ("通知（声音）", notification_terms.as_str(), &|_| {
                reminders.clone().into_any_element()
            }),
            (
                "最近通知",
                "Agent 动态 合并同会话提醒 重启后保留记录 详细记录上限 计数时间范围 记录与计数 小时",
                &|_| nav.recent.clone().into_any_element(),
            ),
            (
                "Agent 回复尾部",
                "会话 Token 用量 Prompt Skill MCP 符号 恢复默认 预览",
                &|_| nav.footer.clone().into_any_element(),
            ),
            (
                "Agent API",
                "手动设置 接入 本地端口 重启 适配器 高级配置 YAML Adapter",
                &|cx| self.agent_settings(nav, p, cx),
            ),
            (
                "占用",
                "系统占用 空间 内存 存储 清理 数据目录",
                &|_| nav.usage.clone().into_any_element(),
            ),
            (
                "更新",
                "版本 允许安装测试版 Beta 匿名安装与更新统计 版本发布 上报问题 提出需求 官方网站 检查更新 检查新版本 下载并安装 安装向导 校验更新",
                &|_| self.status.release.clone().into_any_element(),
            ),
        ];
        let (compact, margin, rail) = settings_layout(w);
        let mut panes = Vec::new();
        let filter = SettingsFilter {
            query: &query,
            language: crate::locale::language_code(),
            modules,
            local: self.status.upgrade.source.is_some(),
            manual: self.manual_upgrade.is_some(),
        };
        let visible = sections
            .iter()
            .filter_map(|&(title, keywords, build)| {
                let pane = pane_for(title);
                if !filter.matches(title, keywords, pane.title) {
                    return None;
                }
                if !panes.contains(&pane) {
                    panes.push(pane);
                }
                Some((pane, title, build))
            })
            .collect::<Vec<_>>();
        let requested = if query.trim().is_empty() {
            nav.active
        } else {
            nav.filtered.unwrap_or("")
        };
        let active = selected_pane(&panes, requested);
        // A filtered result may be shown before it is explicitly selected.
        // Keyboard commands must follow the pane actually rendered.
        nav.visible.set(active);
        nav.panes.replace(panes.clone());
        let mut directory = column()
            .id("settings-directory")
            .track_scroll(&nav.directory)
            .overflow_y_scroll()
            .w(px(rail - 1.))
            .h_full()
            .flex_none()
            .px(px(10.))
            .pb(px(18.))
            .gap(px(3.))
            .child(
                row()
                    .h(px(61.))
                    .map(zoomable_title)
                    .pl(px(12.))
                    .flex_none()
                    .child(label("设置", 18., p.ink)),
            );
        let mut last_group = None;
        for (index, &pane) in panes.iter().enumerate() {
            if query.trim().is_empty() && last_group.is_some_and(|group| group != pane.group) {
                directory = directory.child(
                    div()
                        .h(px(1.))
                        .mx(px(10.))
                        .my(px(7.))
                        .bg(rgb(p.divider))
                        .flex_none(),
                );
            }
            last_group = Some(pane.group);
            let current = active == Some(pane);
            directory = directory.child(
                focusable_control(row().id(("settings-anchor", index)), p)
                    .w_full()
                    .flex_none()
                    .min_h(px(38.))
                    .py(px(8.))
                    .gap(px(if pane.icon == "bell" { 6. } else { 9. }))
                    .pl(px(if pane.icon == "bell" { 7. } else { 10. }))
                    .pr(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(current, |d| d.bg(rgb(p.selection)))
                    .when(!current, |d| d.hover(move |d| d.bg(rgb(p.field))))
                    .child(if pane.icon == "bell" {
                        // Same static light/dark character as the notification settings.
                        notification_symbol(p.dark).into_any_element()
                    } else {
                        icon(pane.icon, if current { p.accent } else { p.sub }, 16.)
                    })
                    .child(
                        label(pane.title, 14., if current { p.accent } else { p.ink })
                            .min_w_0()
                            .flex_1(),
                    )
                    .on_click(cx.listener(move |s, _, w, c| s.select_pane(pane, w, c))),
            );
        }
        let heading = active.map(|pane| pane.title).unwrap_or("搜索设置");
        let header = if compact && !panes.is_empty() {
            let view = cx.weak_entity();
            Button::new("settings-compact-nav")
                .ghost()
                .child(
                    row()
                        .gap(px(8.))
                        .child(label(heading, 16., p.ink).font_weight(FontWeight::NORMAL))
                        .child(icon("chevron-down", p.sub, 16.)),
                )
                .dropdown_menu(move |mut menu, _, _| {
                    menu = menu.scrollable(true).max_h(px(360.));
                    for &pane in &panes {
                        let view = view.clone();
                        menu = menu.item(
                            PopupMenuItem::new(crate::locale::ui(pane.title))
                                .checked(Some(pane) == active)
                                .on_click(move |_, w, c| {
                                    let _ = view.update(c, |s, c| s.select_pane(pane, w, c));
                                }),
                        );
                    }
                    menu
                })
                .into_any_element()
        } else {
            label(heading, 18., p.ink).into_any_element()
        };
        let mut content = column()
            .id("preferences-scroll")
            .track_scroll(&nav.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(margin))
            .pb(px(20.))
            .gap(px(18.));
        for (pane, title, build) in visible {
            if Some(pane) != active {
                continue;
            }
            content = content.child(
                column()
                    .w_full()
                    .flex_none()
                    .gap(px(8.))
                    .when(matches!(title, "外观" | "快捷粘贴权限"), |v| {
                        v.child(label(title, 15., p.ink).pl(px(2.)))
                    })
                    .when_some(section_description(title, modules), |v, explanation| {
                        v.child(label(explanation, 12., p.sub))
                    })
                    .child(build(cx)),
            );
        }
        if active.is_none() {
            content = content.child(
                column()
                    .items_center()
                    .pt(px(60.))
                    .gap(px(12.))
                    .child(icon("search", p.dim, 24.))
                    .child(label("没有匹配的设置，试试其他关键词。", 14., p.sub))
                    .child(choice(
                        "reset-settings-filter",
                        "清除搜索",
                        true,
                        p,
                        cx.listener(|s, _, w, c| s.clear_filter(w, c)),
                    )),
            );
        }
        row()
            .size_full()
            .items_start()
            .bg(rgb(p.bg))
            .when(!compact, |r| {
                r.child(
                    scroll_region(&nav.directory, directory)
                        .id("settings-directory-viewport")
                        .w(px(rail))
                        .h_full()
                        .border_r_1()
                        .border_color(rgb(p.divider))
                        .flex_none(),
                )
            })
            .child(
                column()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .child(
                        row()
                            .h(px(64.))
                            .flex_none()
                            .px(px(margin))
                            .gap(px(12.))
                            .child(if compact {
                                row()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .child(header)
                                    .child(div().flex_1().h_full().map(zoomable_title))
                            } else {
                                row()
                                    .min_w_0()
                                    .flex_1()
                                    .h_full()
                                    .map(zoomable_title)
                                    .child(header)
                            })
                            .child(
                                div()
                                    .w(px(if compact { 176. } else { 202. }))
                                    .min_w_0()
                                    .child(search_input(&nav.search, p, cx)),
                            )
                            .when(cfg!(windows), |v| {
                                v.child(close_control(
                                    p,
                                    cx.listener(|s, _, w, c| s.request_close(w, c)),
                                ))
                            }),
                    )
                    .child(scroll_region(&nav.scroll, content).id("settings-body-viewport")),
            )
            .into_any_element()
    }

    pub(super) fn move_settings_pane(
        &mut self,
        forward: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(nav) = self.settings_nav.as_ref() else {
            return false;
        };
        let next = {
            let panes = nav.panes.borrow();
            let Some(index) = panes.iter().position(|p| Some(*p) == nav.visible.get()) else {
                return false;
            };
            if forward {
                panes[(index + 1) % panes.len()]
            } else {
                panes[(index + panes.len() - 1) % panes.len()]
            }
        };
        self.select_pane(next, w, cx);
        true
    }

    fn select_pane(&mut self, pane: Pane, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav) = &mut self.settings_nav {
            nav.select(pane, cx);
            w.focus(&self.focus);
            if self.shortcut_recording.take().is_some() {
                self.error.clear();
            }
            cx.notify();
        }
    }

    pub(super) fn clear_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav) = &self.settings_nav {
            nav.search.update(cx, |s, c| s.set_value("", w, c));
            w.focus(&self.focus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Modules, SettingsFilter, is_available, language_option, pane_for, search_terms,
        selected_pane,
    };

    #[test]
    fn language_names_keep_the_native_spelling_without_repeating_it() {
        for (local, native, expected) in [
            ("英语", "English", "英语 · English"),
            ("English", "English", "English"),
            ("Inglés", "English", "Inglés · English"),
            ("中文", "中文", "中文"),
            ("Chinese", "中文", "Chinese · 中文"),
            ("Chino", "中文", "Chino · 中文"),
            ("西班牙语", "Español", "西班牙语 · Español"),
            ("Spanish", "Español", "Spanish · Español"),
            ("Español", "Español", "Español"),
        ] {
            assert_eq!(language_option(local, native, false), expected);
            assert_eq!(language_option(local, native, true), native);
        }
    }

    #[test]
    fn related_controls_keep_one_pane_and_search_falls_back_only_among_matches() {
        assert_eq!(pane_for("通用"), pane_for("外观"));
        assert_eq!(pane_for("快捷粘贴权限"), pane_for("键盘快捷键"));
        let panes = [pane_for("剪贴板历史"), pane_for("通知（声音）")];
        assert_eq!(selected_pane(&panes, "通知与声音"), Some(panes[1]));
        assert_eq!(selected_pane(&panes, "更新"), Some(panes[0]));
        assert_eq!(selected_pane(&[], "更新"), None);
    }

    #[test]
    fn clipboard_mode_never_lists_agent_or_notification_settings() {
        for section in ["最近通知", "通知（声音）", "Agent 回复尾部", "Agent API"] {
            assert!(!is_available(section, Modules::legacy(true)));
            assert!(is_available(section, Modules::default()));
        }
        for section in ["外观", "占用", "剪贴板历史", "更新", "键盘快捷键"] {
            assert!(is_available(section, Modules::legacy(true)));
        }
    }

    #[test]
    fn original_localized_descriptions_follow_the_visible_clipboard_mode() {
        for (lang, term) in [
            ("zh", "敏感记录"),
            ("en", "sensitive records"),
            ("es", "registros confidenciales"),
        ] {
            let (_, compact) = search_terms::phrases("剪贴板历史", lang, true);
            let (_, full) = search_terms::phrases("剪贴板历史", lang, false);
            assert!(full.contains(term));
            assert!(!compact.contains(term));
        }
    }
    #[test]
    fn retention_search_matches_visible_field_names_in_each_language() {
        for (language, query) in [
            ("zh", "最大条数"),
            ("zh", "最大条目数"),
            ("en", "maximum items"),
            ("es", "máximo de elementos"),
            ("es", "días de retención"),
        ] {
            for modules in [Modules::default(), Modules::legacy(true)] {
                let filter = SettingsFilter {
                    query,
                    language,
                    modules,
                    local: false,
                    manual: false,
                };
                assert!(
                    filter.matches("剪贴板历史", "", "剪贴板历史"),
                    "{language} {query}"
                );
            }
        }
    }
    #[test]
    fn multiword_search_preserves_whole_sections_and_ignores_case() {
        let search = |query: &str| {
            SettingsFilter {
                query,
                language: "zh",
                modules: Modules::default(),
                local: false,
                manual: false,
            }
            .matches("剪贴板历史", "监听系统剪贴板", "剪贴板历史")
        };
        assert!(search(" agent  剪贴板 "));
        assert!(!search("剪贴板 帆船"));
        assert!(search("  "));
    }

    #[test]
    fn general_search_tracks_localized_actions_and_their_availability() {
        for (language, folder, devices, archive, local, confirm) in [
            (
                "zh",
                "从目录导入",
                "管理设备",
                "导入 归档",
                "备份并补导",
                "备份并导入",
            ),
            (
                "en",
                "import from folder",
                "manage devices",
                "archive folder",
                "back up and add missing data",
                "back up and import",
            ),
            (
                "es",
                "importar desde una carpeta",
                "gestionar dispositivos",
                "carpeta archivará",
                "copiar y añadir lo que falta",
                "copiar e importar",
            ),
        ] {
            for only in [false, true] {
                let matches = |query: &str, available, manual| {
                    SettingsFilter {
                        query,
                        language,
                        modules: Modules::legacy(only),
                        local: available,
                        manual,
                    }
                    .matches("通用", "", "通用与外观")
                };
                for query in [folder, devices, archive] {
                    assert!(matches(query, false, false), "{language} {query}");
                }
                assert!(!matches(local, false, false));
                assert!(matches(local, true, false));
                // Other visible English/Spanish labels can contain every
                // individual word of this action, even without the action.
                if language == "zh" {
                    assert!(!matches(confirm, false, false));
                }
                assert!(matches(confirm, false, true));
            }
        }
    }
    #[test]
    fn localized_multiword_settings_labels_do_not_leak_into_clipboard_only_mode() {
        let matches = |section, query: &str, only| {
            SettingsFilter {
                query,
                language: "en",
                modules: Modules::legacy(only),
                local: false,
                manual: false,
            }
            .matches(section, "", pane_for(section).title)
        };
        assert!(matches("剪贴板历史", "allow agents", false));
        assert!(!matches("剪贴板历史", "allow agents", true));
        assert!(matches("Agent API", "discover agents", false));
        assert!(!matches("Agent API", "discover agents", true));
    }

    #[test]
    fn settings_reveal_only_the_enabled_workspaces_and_their_permissions() {
        for bits in 0..8 {
            let modules = Modules {
                notifications: bits & 1 != 0,
                library: bits & 2 != 0,
                clipboard: bits & 4 != 0,
            };
            let matches = |section, language, query| {
                SettingsFilter {
                    query,
                    language,
                    modules,
                    local: false,
                    manual: false,
                }
                .matches(section, "", pane_for(section).title)
            };
            for (section, visible) in [
                ("通用", true),
                ("更新", true),
                ("占用", true),
                ("键盘快捷键", bits != 0),
                ("快捷粘贴权限", modules.clipboard),
                ("剪贴板历史", modules.clipboard),
                ("最近通知", modules.notifications),
                ("通知（声音）", modules.notifications),
                ("Agent API", modules.notifications || modules.library),
                ("Agent 回复尾部", modules.library),
            ] {
                assert_eq!(matches(section, "zh", ""), visible, "{bits} {section}");
            }
            for (lang, feature, workspaces) in [
                ("zh", "内容管理", ["动态", "资源库", "剪贴板"]),
                (
                    "en",
                    "content management",
                    ["activity", "library", "clipboard"],
                ),
                (
                    "es",
                    "gestión de contenido",
                    ["actividad", "biblioteca", "portapapeles"],
                ),
            ] {
                for (index, label) in workspaces.iter().enumerate() {
                    assert_eq!(
                        matches("占用", lang, label),
                        modules.allows(index),
                        "usage {bits} {lang} {label}"
                    );
                }
                // Module switches must remain searchable even when all are off.
                assert!(matches("通用", lang, feature), "{bits} {lang}");
                for (i, label) in workspaces.into_iter().enumerate() {
                    assert_eq!(
                        matches("键盘快捷键", lang, label),
                        modules.allows(i),
                        "{bits} {lang} {label}"
                    );
                    assert_eq!(
                        matches("外观", lang, label),
                        modules.count() > 1 && modules.allows(i),
                        "{bits} {lang} {label}"
                    );
                }
            }
            assert_eq!(
                matches("剪贴板历史", "en", "allow agents"),
                modules.clipboard && modules.library
            );
            assert!(matches("占用", "zh", "受保护的数据 打开目录"));
            assert!(matches("占用", "es", "refrescar memoria"));
            assert_eq!(matches("占用", "en", "clipboard images"), modules.clipboard);
            assert_eq!(
                matches("占用", "en", "adapter history"),
                modules.library || modules.notifications
            );
            assert_eq!(matches("占用", "zh", "任务完成记录"), modules.notifications);
            assert_eq!(matches("占用", "es", "recursos mcp"), modules.library);
            assert_eq!(matches("通用", "zh", "卸载"), bits == 0);
            assert_eq!(matches("通用", "zh", "管理设备"), bits != 0);
            assert_eq!(matches("键盘快捷键", "zh", "全局唤起"), modules.clipboard);
        }
    }
}
