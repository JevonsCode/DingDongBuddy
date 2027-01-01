mod ordering;
mod sources;
use crate::store::reminders::sources::Sources;
use crate::{design::*, panel::DialogRequest, store::Store};
use gpui::{prelude::*, *};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use ordering::ProfileDrag;
use serde_json::{Value, json};
use std::rc::Rc;

fn local_error(error: anyhow::Error) -> String {
    let message = error.to_string();
    crate::locale::search_term(&message).map_or(message, str::to_owned)
}

fn sound_title(id: &str) -> &'static str {
    crate::sound_bank::options()
        .find(|(key, _)| *key == id)
        .map_or("其他铃声", |(_, label)| label)
}
fn display_name<'a>(id: &str, name: &'a str) -> &'a str {
    match (id, name) {
        ("completion", "完成提醒") => crate::locale::ui("完成提醒"),
        ("attention", "需要处理") => crate::locale::ui("需要处理"),
        _ => name,
    }
}

// Editing the sound should not convert an untouched built-in name into
// permanent user text in whatever language was active when the form opened.
fn saved_name<'a>(base: &'a str, initial: &str, draft: &'a str) -> &'a str {
    if draft == initial { base } else { draft }
}

const COLORS: [(&str, &str); 6] = [
    ("orange", "橙色"),
    ("pink", "粉色"),
    ("blue", "蓝色"),
    ("green", "绿色"),
    ("purple", "紫色"),
    ("amber", "琥珀"),
];
const STYLES: [(&str, &str); 2] = [("staticMarker", "静态标记"), ("softPulse", "柔和闪动")];
const STYLE_LABEL: &str = if cfg!(target_os = "macos") {
    "菜单栏样式"
} else {
    "任务栏样式"
};

struct Edit {
    base: Value,
    id: String,
    name: Entity<InputState>,
    initial_name: String,
    description: Entity<InputState>,
    kind: String,
    sound: String,
    color: String,
    style: String,
    custom: String,
    temporary: bool,
}
pub(crate) struct ReminderPanel {
    list_scroll: ScrollHandle,
    editor_scroll: ScrollHandle,
    store: Rc<Store>,
    appearance: Appearance,
    embedded: bool,
    attention_only: bool,
    sources: Sources,
    check: Option<Entity<crate::panel::reminder_check::ReminderCheck>>,
    voices: Option<(
        WindowHandle<gpui_component::Root>,
        WeakEntity<crate::voice_catalog::VoiceCatalog>,
    )>,
    entries: Vec<Value>,
    timing: Option<Entity<crate::reminder_timing_editor::TimingEditor>>,
    audio: Vec<Value>,
    edit: Option<Edit>,
    notice: String,
    delete_check: bool,
    pending_delete: Option<Value>,
    order_issue: Option<(usize, String)>,
    picking: bool,
}
pub(crate) struct ProfilesChanged;
struct RefreshTiming;
impl EventEmitter<RefreshTiming> for ReminderPanel {}
impl EventEmitter<ProfilesChanged> for ReminderPanel {}
impl EventEmitter<DialogRequest> for ReminderPanel {}
impl ReminderPanel {
    pub(crate) fn draft_focus(&self, w: &Window, c: &App) -> Option<FocusHandle> {
        self.edit.as_ref().map(|f| {
            let description = f.description.focus_handle(c);
            if description.is_focused(w) {
                description
            } else {
                f.name.focus_handle(c)
            }
        })
    }
    pub(crate) fn paging(&self, e: &KeyDownEvent, cx: &App) -> bool {
        if self.picking || self.embedded {
            return false;
        }
        let scroll = if let Some(timing) = &self.timing {
            &timing.read(cx).scroll
        } else if self.edit.is_some() {
            &self.editor_scroll
        } else {
            &self.list_scroll
        };
        scroll_page(scroll, e)
    }

    pub(crate) fn editing(&self) -> bool {
        self.pending_delete.is_some()
            || self.edit.is_some()
            || !self.embedded && self.timing.is_some()
    }
    pub(crate) fn dirty(&self, c: &App) -> bool {
        if let Some(f) = &self.edit {
            return f.name.read(c).value().as_ref() != f.initial_name
                || f.description.read(c).value().as_ref()
                    != f.base["description"].as_str().unwrap_or("")
                || f.kind != f.base["kind"].as_str().unwrap_or("attention")
                || f.style
                    != f.base["style"]
                        .as_str()
                        .unwrap_or(crate::store::tray::default_appearance(&f.id).1)
                || f.color
                    != f.base["color"]
                        .as_str()
                        .unwrap_or(crate::store::tray::default_appearance(&f.id).0)
                || f.sound != f.base["sound"].as_str().unwrap_or("default")
                || f.sound == "custom"
                    && f.custom != f.base["customSoundPath"].as_str().unwrap_or("")
                || f.temporary != (f.base["temporary"] == true);
        }
        !self.embedded && self.timing.as_ref().is_some_and(|v| v.read(c).dirty(c))
    }
    pub(crate) fn cancel(&mut self, c: &mut Context<Self>) {
        self.notice.clear();
        self.edit = None;
        self.pending_delete = None;
        self.delete_check = false;
        if !self.embedded {
            self.timing = None;
        }
        c.notify();
    }
    pub(crate) fn save(&mut self, c: &mut Context<Self>) {
        if let Some(f) = &self.edit {
            if self.picking {
                return;
            }
            let name = f.name.read(c).value();
            let args = json!({
                "id": f.id,
                "name": saved_name(f.base["name"].as_str().unwrap_or(""),&f.initial_name,&name),
                "description": f.description.read(c).value().as_ref(),
                "temporary": f.temporary,
                "kind":f.kind,
                "sound":f.sound,
                "color":f.color,
                "style":f.style,
                "customSoundPath":f.custom,
                "expected":f.base,
            });
            self.apply(args, true, c);
        } else if !self.embedded
            && let Some(timing) = &self.timing
        {
            timing.update(c, |v, c| v.save(c));
        }
    }

    pub(crate) fn new(store: Rc<Store>, appearance: Appearance) -> Self {
        let mut panel = Self {
            list_scroll: Default::default(),
            editor_scroll: Default::default(),
            store,
            appearance,
            embedded: false,
            attention_only: true,
            sources: Sources::default(),
            check: None,
            voices: None,
            entries: vec![],
            timing: None,
            audio: vec![],
            edit: None,
            notice: String::new(),
            delete_check: false,
            pending_delete: None,
            order_issue: None,
            picking: false,
        };
        panel.refresh();
        panel
    }
    pub(crate) fn refresh_audio(&mut self, c: &mut Context<Self>) {
        self.refresh();
        if let Some(timing) = &self.timing {
            timing.update(c, |s, c| s.set_attention_only(self.attention_only, c));
            c.emit(RefreshTiming);
        }
        c.notify();
    }
    pub(crate) fn open_voices(
        &mut self,
        issue: Option<u32>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        if let Some((handle, view)) = &self.voices
            && let Some(view) = view.upgrade()
            && handle
                .update(c, |_, win, app| {
                    win.activate_window();
                    if let Some(n) = issue {
                        view.update(app, |s, c| s.lookup(n, c));
                    }
                })
                .is_ok()
        {
            return;
        }
        let owner = c.weak_entity();
        let store = self.store.clone();
        let appearance = self.appearance.clone();
        let display_id = w.display(c).map(|d| d.id());
        let bounds = Bounds::centered(display_id, size(px(660.), px(540.)), c);
        let mut opened = None;
        match c.open_window(
            WindowOptions {
                display_id,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(popup_titlebar(crate::locale::ui("社区声音"))),
                window_min_size: Some(size(px(416.), px(370.))),
                ..Default::default()
            },
            |win, app| {
                #[cfg(windows)]
                win.on_window_should_close(app, |w, _| {
                    w.remove_window();
                    false
                });
                let v = app.new(|c| {
                    crate::voice_catalog::VoiceCatalog::new(owner, store, appearance, issue, win, c)
                });
                opened = Some(v.downgrade());
                app.new(|c| gpui_component::Root::new(v, win, c))
            },
        ) {
            Ok(handle) => self.voices = opened.map(|v| (handle, v)),
            Err(e) => self.notice = e.to_string(),
        }
        c.notify();
    }
    pub(crate) fn embed(&mut self, scroll: &ScrollHandle, w: &mut Window, cx: &mut Context<Self>) {
        self.list_scroll = scroll.clone();
        self.embedded = true;
        self.open_timing(w, cx);
    }
    pub(crate) fn search_terms(&self) -> String {
        let mut terms = self
            .entries
            .iter()
            .flat_map(|entry| {
                ["id", "name", "description"]
                    .iter()
                    .filter_map(|k| entry[*k].as_str())
            })
            .chain(self.audio.iter().filter_map(|item| item["name"].as_str()))
            .collect::<Vec<_>>();
        for title in [
            STYLE_LABEL,
            "调整顺序",
            "提醒来源",
            "Codex 语音任务提醒",
            "子智能体提醒",
            "颜色",
            "任务栏",
            "菜单栏",
            "托盘",
            "轻闪",
        ]
        .into_iter()
        .map(crate::locale::ui)
        .chain(
            COLORS
                .into_iter()
                .chain(STYLES)
                .map(|(_, name)| crate::locale::ui(name)),
        )
        .chain(crate::sound_bank::options().map(|(_, title)| crate::locale::ui(title)))
        {
            terms.push(title);
        }
        terms.join(" ")
    }
    pub(crate) fn refresh(&mut self) {
        self.pending_delete = None;
        self.order_issue = None;
        match self.store.reminder_profiles().and_then(|items| {
            Ok((
                items,
                self.store.sound_catalog()?,
                self.store.attention_only()?,
                Sources::read(&self.store.db)?,
            ))
        }) {
            Ok((entries, audio, attention_only, sources)) => {
                self.sources = sources;
                self.attention_only = attention_only;
                self.entries = entries;
                self.audio = audio;
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
    fn open_timing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.pending_delete = None;
        let base = match self.store.reminder_timing() {
            Ok(value) => value,
            Err(error) => {
                self.notice = error.to_string();
                cx.notify();
                return;
            }
        };
        let owner = cx.entity();
        let edit = cx.new(|c| {
            c.subscribe_in(
                &owner,
                w,
                |editor: &mut crate::reminder_timing_editor::TimingEditor,
                 _,
                 _: &RefreshTiming,
                 w,
                 c| editor.reload(false, w, c),
            )
            .detach();
            let mut v = crate::reminder_timing_editor::TimingEditor::new(
                self.store.clone(),
                self.appearance.clone(),
                base,
                w,
                c,
            );
            if self.embedded {
                v.embed(w, c);
            }
            v
        });
        cx.subscribe(
            &edit,
            |s, _, _: &crate::reminder_timing_editor::TimingDone, c| {
                if !s.embedded {
                    s.timing = None;
                }
                c.emit(ProfilesChanged);
                c.notify();
            },
        )
        .detach();
        cx.subscribe(&edit, |_, _, request: &DialogRequest, c| c.emit(*request))
            .detach();
        self.timing = Some(edit);
        cx.notify();
    }
    fn edit(&mut self, data: Option<Value>, w: &mut Window, cx: &mut Context<Self>) {
        self.pending_delete = None;
        let base = data.unwrap_or(Value::Null);
        let id = match base["id"]
            .as_str()
            .map(str::to_owned)
            .map(Ok)
            .unwrap_or_else(|| self.store.new_id())
        {
            Ok(id) => id,
            Err(e) => {
                self.notice = e.to_string();
                cx.notify();
                return;
            }
        };
        let initial_name = display_name(&id, base["name"].as_str().unwrap_or("")).to_owned();
        let name = cx.new(|c| {
            InputState::new(w, c)
                .placeholder(crate::locale::ui("提醒名称"))
                .default_value(initial_name.clone())
        });
        let description = cx.new(|c| {
            InputState::new(w, c)
                .placeholder(crate::locale::ui("例如，构建完成后通知我"))
                .default_value(base["description"].as_str().unwrap_or("").to_owned())
        });
        let kind = base["kind"].as_str().unwrap_or("attention").to_string();
        let sound = base["sound"].as_str().unwrap_or("default").to_string();
        let custom = base["customSoundPath"].as_str().unwrap_or("").to_string();
        let temporary = base["temporary"] == true;
        if base.is_null() {
            name.update(cx, |field, c| field.focus(w, c));
        }
        self.editor_scroll.set_offset(Point::default());
        let (hue, style) = crate::store::tray::default_appearance(&id);
        self.edit = Some(Edit {
            temporary,
            color: base["color"].as_str().unwrap_or(hue).into(),
            style: base["style"].as_str().unwrap_or(style).into(),
            base,
            id,
            name,
            initial_name,
            description,
            kind,
            sound,
            custom,
        });
        self.notice.clear();
        self.delete_check = false;
        cx.notify();
    }
    fn apply(&mut self, request: Value, close: bool, cx: &mut Context<Self>) {
        match self.store.change_reminder(&request) {
            Ok(_) => {
                if close {
                    self.edit = None;
                }
                self.delete_check = false;
                self.notice.clear();
                self.refresh();
                cx.emit(ProfilesChanged);
            }
            Err(e) => {
                self.notice = local_error(e);
                // Reload quick controls after a competing edit instead of
                // repeatedly sending the previous snapshot. Keep drafts intact.
                if !close {
                    self.refresh();
                }
            }
        }
        cx.notify();
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        let Some(edit) = &self.edit else {
            return;
        };
        let id = edit.id.clone();
        self.picking = true;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::locale::ui("选择 PCM WAV 铃声（最多 15 秒）").into()),
        });
        let dir = self.store.dir.clone();
        cx.spawn(async move |this, c| {
            let result = async {
                let Some(path) = paths.await??.and_then(|v| v.into_iter().next()) else {
                    return Ok::<_, anyhow::Error>(None);
                };
                c.background_executor()
                    .spawn(async move {
                        let store = Store::open(&dir, false)?;
                        let name = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(crate::locale::ui("本地铃声"))
                            .chars()
                            .take(64)
                            .collect::<String>();
                        store.import_sound(&path, &name).map(Some)
                    })
                    .await
            }
            .await;
            let _ = this.update(c, |s, c| {
                s.picking = false;
                match result {
                    Ok(Some(v)) => {
                        s.refresh();
                        if let Some(f) = &mut s.edit
                            && f.id == id
                        {
                            f.sound = "custom".into();
                            f.custom = v["sound"]["path"].as_str().unwrap_or("").into();
                        }
                    }
                    Err(e) => s.notice = e.to_string(),
                    _ => {}
                }
                c.notify();
            });
        })
        .detach();
    }
    fn toggle_focus(&mut self, cx: &mut Context<Self>) {
        let next = !self.attention_only;
        match self.store.set_attention_only(next) {
            Ok(()) => {
                self.attention_only = next;
                cx.emit(ProfilesChanged);
                if let Some(timing) = &self.timing {
                    timing.update(cx, |v, c| v.set_attention_only(next, c));
                }
                self.notice.clear();
            }
            Err(error) => self.notice = error.to_string(),
        }
        cx.notify();
    }
    fn audition(&mut self, sound: &str, path: &str, c: &mut Context<Self>) {
        match self.store.resolve_sound(sound, path, "") {
            Ok((id, _)) if id == "muted" => {
                #[cfg(target_os = "macos")]
                crate::sounds::preview("muted", None);
                self.notice = crate::locale::ui("当前铃声为静音").into()
            }
            Ok((id, custom)) => {
                self.notice.clear();
                #[cfg(any(windows, target_os = "macos"))]
                crate::sounds::preview(&id, custom);
                #[cfg(not(any(windows, target_os = "macos")))]
                let _ = (id, custom);
            }
            Err(e) => self.notice = e.to_string(),
        }
        c.notify();
    }
    // Selecting a sound in the list commits just that field. The editor keeps
    // its draft until Save, using the same optimistic snapshot in both paths.
    fn sound_menu(
        &self,
        profile: &str,
        selected: &str,
        custom: &str,
        saved: Option<&Value>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self
            .audio
            .iter()
            .find(|item| selected == "custom" && item["path"].as_str() == Some(custom))
            .and_then(|item| item["name"].as_str())
            .unwrap_or_else(|| crate::locale::ui(sound_title(selected)));
        let hint = current.to_owned();
        let current = short_caption(current, if self.embedded { 22 } else { 16 });
        let selected = selected.to_string();
        let custom = custom.to_string();
        let profile = profile.to_owned();
        let expected = saved.cloned();
        let view = cx.weak_entity();
        Button::new(SharedString::from(format!("reminder-sound-{profile}")))
            .small()
            .ghost()
            .when(selected == "custom", |v| v.tooltip(hint))
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        label(current, 13., p.sub)
                            .max_w(px(if self.embedded { 176. } else { 146. }))
                            .truncate(),
                    )
                    .child(icon("chevron-down", p.sub, 14.)),
            )
            .dropdown_menu(move |mut menu, w, c| {
                let Some(panel) = view.upgrade() else {
                    return menu;
                };
                let builtin = crate::sound_bank::options()
                    .filter(|(id, _)| {
                        *id != "custom" && (*id != "sameAsCompletion" || profile == "attention")
                    })
                    .map(|(id, name)| (id, crate::locale::ui(name), ""));
                let files = panel.read(c).audio.iter().filter_map(|item| {
                    Some(("custom", item["name"].as_str()?, item["path"].as_str()?))
                });
                let width = (w.viewport_size().width - px(90.)).clamp(px(264.), px(314.));
                let height = (w.viewport_size().height - px(77.)).clamp(px(224.), px(358.));
                menu = menu
                    .scrollable(true)
                    .min_w(width)
                    .max_w(width)
                    .max_h(height);
                let mut custom_group = false;
                for (id, name, path) in builtin.chain(files) {
                    if id == "dingDeep" || (id == "custom" && !custom_group) {
                        menu = menu.separator();
                        custom_group = id == "custom";
                    }
                    let view = view.clone();
                    let checked = id == selected && (id != "custom" || path == custom);
                    let (id, path, expected, profile) = (
                        id.to_owned(),
                        path.to_owned(),
                        expected.clone(),
                        profile.clone(),
                    );
                    menu = menu.item(sound_option(&id, name, width, p).checked(checked).on_click(
                        move |_, _, c| {
                            #[cfg(target_os = "macos")]
                            if id == "muted" {
                                crate::sounds::preview("muted", None);
                            }
                            if checked {
                                return;
                            }
                            let _ = view.update(c, |s, c| {
                                if let Some(base) = &expected {
                                    let mut change =
                                        json!({"id":profile,"sound":id,"expected":base});
                                    if id == "custom" {
                                        change["customSoundPath"] = json!(path);
                                    }
                                    s.apply(change, false, c);
                                } else if let Some(f) = &mut s.edit
                                    && f.id == profile
                                {
                                    f.sound = id.clone();
                                    if id == "custom" {
                                        f.custom = path.clone();
                                    }
                                    s.notice.clear();
                                    c.notify();
                                }
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }

    fn preview(
        &self,
        id: impl Into<ElementId>,
        sound: String,
        file: String,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if sound == "muted" {
            return row()
                .size(px(30.))
                .justify_center()
                .child(icon("bell-off", p.dim, 16.))
                .into_any_element();
        }
        tile(
            id,
            "circle-play",
            "试听",
            p.accent,
            p.surface,
            p,
            cx.listener(move |s, _, _, c| s.audition(&sound, &file, c)),
        )
        .into_any_element()
    }

    fn editor(&self, f: &Edit, p: Palette, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let built_in = matches!(f.id.as_str(), "completion" | "attention");
        let sound = self.sound_menu(&f.id, &f.sound, &f.custom, None, p, cx);
        let mut kinds = segment_strip(p);
        for (kind, name) in [("attention", "需要处理"), ("completion", "完成提醒")] {
            kinds = kinds.child(segment(
                kind,
                name,
                f.kind == kind,
                p,
                cx.listener(move |s, _, _, c| {
                    if let Some(f) = &mut s.edit {
                        f.kind = kind.to_owned();
                    }
                    c.notify();
                }),
            ));
        }
        let mut styles = segment_strip(p);
        for (key, caption) in STYLES {
            styles = styles.child(segment(
                key,
                caption,
                f.style == key,
                p,
                cx.listener(move |s, _, _, c| {
                    if let Some(edit) = &mut s.edit {
                        edit.style = key.into();
                        c.notify();
                    }
                }),
            ));
        }
        let mut colors = row().gap(px(3.));
        for (key, caption) in COLORS {
            let selected = f.color == key;
            let swatch = crate::store::tray::color(key);
            colors = colors.child(
                focusable_control(row().id(key), p)
                    .size(px(28.))
                    .rounded_full()
                    .justify_center()
                    .cursor_pointer()
                    .border_2()
                    .border_color(rgb(if selected { swatch } else { p.surface }))
                    .hover(move |v| v.bg(rgb(p.field)))
                    .tooltip(move |w, c| {
                        gpui_component::tooltip::Tooltip::new(crate::locale::ui(caption))
                            .build(w, c)
                    })
                    .child(
                        row()
                            .size(px(20.))
                            .rounded_full()
                            .justify_center()
                            .bg(rgb(swatch))
                            .when(selected, |v| v.child(icon("check", 0xffffff, 14.))),
                    )
                    .on_click(cx.listener(move |s, _, _, c| {
                        if let Some(edit) = &mut s.edit {
                            edit.color = key.into();
                            c.notify();
                        }
                    })),
            );
        }
        let options = form_card(p)
            .when(!built_in, |v| {
                v.child(form_row(p, "提醒类型", false, kinds))
                    .child(form_row(
                        p,
                        "只提醒一次",
                        true,
                        switch_control(
                            "reminder-once",
                            f.temporary,
                            p,
                            cx.listener(|s, _, _, c| {
                                if let Some(edit) = &mut s.edit {
                                    edit.temporary = !edit.temporary;
                                }
                                c.notify();
                            }),
                        ),
                    ))
            })
            .child(form_row(
                p,
                "铃声",
                !built_in,
                row().gap(px(5.)).child(sound).child(self.preview(
                    "preview-draft",
                    f.sound.clone(),
                    f.custom.clone(),
                    p,
                    cx,
                )),
            ))
            .child(
                row()
                    .flex_wrap()
                    .px(px(12.))
                    .pb(px(10.))
                    .gap(px(6.))
                    .child(choice(
                        "add-local-audio",
                        if self.picking {
                            "导入中…"
                        } else {
                            "导入本地铃声…"
                        },
                        false,
                        p,
                        cx.listener(|s, _, _, c| s.import(c)),
                    ))
                    .child(label(
                        "仅支持 PCM WAV，最长 15 秒，最大 5 MiB。",
                        12.,
                        p.sub,
                    )),
            )
            .child(form_row(p, STYLE_LABEL, true, styles))
            .child(form_row(p, "颜色", true, colors));
        let form = column()
            .id("reminder-form")
            .when(!self.embedded, |v| {
                v.flex_1()
                    .min_h_0()
                    .pr(px(10.))
                    .track_scroll(&self.editor_scroll)
                    .overflow_y_scroll()
            })
            .gap(px(12.))
            .child(
                column()
                    .gap(px(5.))
                    .child(label("名称", 13., p.ink))
                    .child(Input::new(&f.name)),
            )
            .child(
                column()
                    .gap(px(5.))
                    .child(label("说明", 13., p.ink))
                    .child(Input::new(&f.description)),
            )
            .child(options)
            .when(!f.base.is_null(), |v| {
                v.child(label(
                    crate::locale::message("提醒 ID · {id}", &[("id", &f.id)]),
                    12.,
                    p.sub,
                ))
            });
        let title = if f.base.is_null() {
            "新建提醒"
        } else {
            "编辑提醒"
        };
        column()
            .when(!self.embedded, |v| {
                v.size_full().px(px(18.)).pb(px(16.)).child(
                    crate::panel::secondary_header(
                        title,
                        div(),
                        p,
                        cx.listener(|_, _, _, c| c.emit(DialogRequest::Close)),
                    )
                    .w(w.viewport_size().width - px(36.)),
                )
            })
            .when(self.embedded, |v| {
                v.child(label(title, 18., p.ink).font_weight(FontWeight::SEMIBOLD))
            })
            .gap(px(12.))
            .child(if self.embedded {
                form.into_any_element()
            } else {
                scroll_region(&self.editor_scroll, form)
                    .w(w.viewport_size().width - px(26.))
                    .into_any_element()
            })
            .when(!self.notice.is_empty(), |v| {
                v.child(label(self.notice.clone(), 12., p.danger))
            })
            .child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .gap(px(8.))
                    .when(!built_in && !f.base.is_null(), |v| {
                        v.child(button(
                            "delete-reminder",
                            if self.delete_check {
                                "确认删除"
                            } else {
                                "删除"
                            },
                            self.delete_check,
                            p.destructive(),
                            cx.listener(|s, _, _, c| {
                                if !s.delete_check {
                                    s.delete_check = true;
                                    c.notify();
                                    return;
                                }
                                if let Some(f) = &s.edit {
                                    s.apply(
                                        json!({"action":"delete","id":f.id,"expected":f.base}),
                                        true,
                                        c,
                                    );
                                }
                            }),
                        ))
                    })
                    .child(div().flex_1())
                    .child(choice(
                        "cancel-reminder",
                        "取消",
                        false,
                        p,
                        cx.listener(|_, _, _, c| c.emit(DialogRequest::Cancel)),
                    ))
                    .child(button(
                        "save-reminder",
                        "保存提醒",
                        true,
                        p,
                        cx.listener(|s, _, _, c| s.save(c)),
                    )),
            )
            .into_any_element()
    }

    fn profile_row(
        &self,
        item: &Value,
        divider: bool,
        drag: &ProfileDrag,
        stacked: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = item["id"].as_str().unwrap_or_default();
        let title = item["name"].as_str().unwrap_or_default();
        let title = display_name(id, title);
        let enabled = item["enabled"] == true;
        let sound = item["sound"].as_str().unwrap_or("default");
        let file = item["customSoundPath"].as_str().unwrap_or_default();
        let status = if !enabled {
            Some("已停用")
        } else if self.attention_only && id == "completion" {
            Some("仅记录")
        } else if item["temporary"] == true {
            Some("只提醒一次")
        } else {
            None
        };
        let detail = item["description"].as_str().filter(|v| !v.is_empty());
        let args = json!({"id":id,"enabled":!enabled,"expected":item});
        let entry = item.clone();
        let title_block = column()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(
                label(title.to_owned(), 14., if enabled { p.ink } else { p.sub })
                    .font_weight(FontWeight::MEDIUM)
                    .truncate(),
            )
            .when_some(status, |v, caption| {
                v.child(label(caption, 12., if enabled { p.accent } else { p.sub }))
            })
            .when_some(detail, |v, caption| {
                v.child(label(caption.to_owned(), 12., p.sub).truncate())
            });
        let built_in = matches!(id, "completion" | "attention");
        let controls = if !built_in && self.pending_delete.as_ref() == Some(item) {
            // Cancel occupies the original trash button, so a double click
            // cannot confirm a deletion. Revalidate the snapshot at commit.
            row()
                .gap(px(8.))
                .flex_none()
                .child(button(
                    "confirm-row-delete",
                    "确认删除",
                    true,
                    p.destructive(),
                    cx.listener(move |s, _, _, c| {
                        if s.pending_delete.as_ref() == Some(&entry) {
                            s.pending_delete = None;
                            let expected = &entry;
                            s.apply(
                                json!({"action":"delete","id":expected["id"],"expected":expected}),
                                false,
                                c,
                            );
                        }
                    }),
                ))
                .child(button(
                    "cancel-row-delete",
                    "取消",
                    false,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.pending_delete = None;
                        c.notify();
                    }),
                ))
        } else {
            row()
                .gap(px(5.))
                .flex_none()
                .child(self.sound_menu(id, sound, file, Some(item), p, cx))
                .child(self.preview(
                    SharedString::from(format!("audition-{id}")),
                    sound.to_owned(),
                    file.to_owned(),
                    p,
                    cx,
                ))
                .child(tile(
                    SharedString::from(format!("reminder-edit-{id}")),
                    "edit",
                    "编辑",
                    p.sub,
                    p.surface,
                    p,
                    cx.listener(move |s, _, w, c| s.edit(Some(entry.clone()), w, c)),
                ))
                .child(switch_control(
                    SharedString::from(format!("reminder-toggle-{id}")),
                    enabled,
                    p,
                    cx.listener(move |s, _, _, c| s.apply(args.clone(), false, c)),
                ))
                .when(built_in, |v| v.child(div().size(px(TOOL_SIZE)).flex_none()))
                .when(!built_in, |v| {
                    let snapshot = item.clone();
                    v.child(tile(
                        SharedString::from(format!("remove-reminder-{id}")),
                        "delete",
                        "删除",
                        p.danger,
                        p.surface,
                        p,
                        cx.listener(move |s, _, _, c| {
                            s.pending_delete = Some(snapshot.clone());
                            c.notify();
                        }),
                    ))
                })
        };
        row()
            .w_full()
            .min_h(px(64.))
            .flex_none()
            .gap(px(8.))
            .when(stacked, |v| v.flex_col().items_start())
            .px(px(16.))
            .py(px(11.))
            .when(divider, |r| r.border_t_1().border_color(rgb(p.divider)))
            .child(
                drag.heading(title_block)
                    .when(stacked, |v| v.w_full().flex_none()),
            )
            .child(controls.when(stacked, |v| v.w_full().justify_end()))
    }
}

/// Keep native arrow-key navigation, scrolling, and the selection mark.
/// Only the content inside each item is custom.
fn sound_option(id: &str, name: &str, width: Pixels, p: Palette) -> PopupMenuItem {
    let id = id.to_owned();
    let name = name.to_owned();
    PopupMenuItem::element(move |w, _| {
        let preview = crate::sound_bank::built_in_preview(&id, p);
        let row_width = width - px(50.);
        let max = row_width - px(if preview.is_some() { 100. } else { 26. });
        let caption = crate::panel::fitted_line(&name, max, 13., FontWeight::NORMAL, w);
        let line = row()
            .w(row_width)
            .h(px(30.))
            .gap(px(8.))
            .justify_between()
            .child(label(caption, 13., p.ink).min_w_0().flex_1().truncate());
        if let Some(preview) = preview {
            line.child(preview)
        } else {
            let glyph = match id.as_str() {
                "muted" => "bell-off",
                "random" => "wand-sparkles",
                "queueCall" => "list-checks",
                "system" => "monitor",
                "custom" => "file",
                "sameAsCompletion" => "link-2",
                _ => "bell",
            };
            line.child(icon(glyph, p.dim, 15.))
        }
    })
}

fn short_caption(name: &str, limit: usize) -> String {
    if name.chars().count() <= limit {
        return name.to_owned();
    }
    let mut caption = name
        .chars()
        .take(limit.saturating_sub(1))
        .collect::<String>();
    caption.push('…');
    caption
}

impl Render for ReminderPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        if !self.embedded
            && let Some(timing) = &self.timing
        {
            return timing.clone().into_any_element();
        }
        if let Some(f) = &self.edit {
            return self.editor(f, p, w, cx);
        }
        let check = self
            .check
            .get_or_insert_with(|| {
                cx.new(|c| {
                    crate::panel::reminder_check::ReminderCheck::new(
                        self.store.clone(),
                        self.appearance.clone(),
                        w,
                        c,
                    )
                })
            })
            .clone();
        // Explicitly reserve space for the icon, two gaps and the switch.
        // GPUI otherwise measures long translated text at the whole card width.
        let content_width = if self.embedded {
            crate::panel::settings_width(w)
        } else {
            w.viewport_size().width - px(36.)
        };
        let caption_width = content_width - px(2. * 16. + 36. + 2. * 12. + 42.);
        let focus = row()
            .w(content_width)
            .px(px(16.))
            .py(px(16.))
            .gap(px(12.))
            .flex_none()
            .rounded(px(14.))
            .bg(rgb(if self.attention_only {
                p.selection
            } else {
                p.surface
            }))
            .child(
                row()
                    .size(px(36.))
                    .flex_none()
                    .rounded(px(12.))
                    .bg(rgb(p.surface))
                    .justify_center()
                    .child(notification_symbol(p.dark)),
            )
            .child(
                column()
                    .gap(px(5.))
                    .w(caption_width)
                    .flex_none()
                    .child(label("仅在需要我时提醒", 15., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        label(
                            if self.attention_only {
                                "确认、授权或补充信息时提醒。普通完成只记录，指定提醒照常。"
                            } else {
                                "任务完成和需要处理时，分别按下方配置提醒。"
                            },
                            13.,
                            p.sub,
                        )
                        .w(caption_width),
                    ),
            )
            .child(switch_control(
                "attention-only",
                self.attention_only,
                p,
                cx.listener(|s, _, _, c| s.toggle_focus(c)),
            ));
        let mut rows = form_card(p).on_drag_move(cx.listener(Self::scroll_drag));
        let ids: Rc<[String]> = self
            .entries
            .iter()
            .map(|v| v["id"].as_str().unwrap_or_default().to_owned())
            .collect();
        let stacked = !self.embedded || content_width < px(530.);
        for (index, item) in self.entries.iter().enumerate() {
            let drag = ProfileDrag::new(cx.entity_id(), ids.clone(), index, item, p);
            let row = crate::panel::focus_group(
                self.profile_row(item, index > 0, &drag, stacked, p, cx),
                ("profile-focus", index),
                &self.list_scroll,
                w,
                cx,
            );
            rows = rows.child(drag.target(row, cx));
            if let Some((at, message)) = &self.order_issue
                && *at == index
            {
                rows = rows.child(label(message.clone(), 12., p.danger).px(px(16.)).pb(px(9.)));
            }
        }
        let actions = row()
            .gap(px(6.))
            .child(choice(
                "public-voices",
                "社区声音",
                false,
                p,
                cx.listener(|s, _, w, c| s.open_voices(None, w, c)),
            ))
            .child(button(
                "new-reminder",
                "新建提醒",
                true,
                p,
                cx.listener(|s, _, w, c| s.edit(None, w, c)),
            ));
        let focus =
            crate::panel::focus_group(focus, ("reminder-focus", 0), &self.list_scroll, w, cx);
        let check = crate::panel::focus_group(
            column().child(check),
            ("reminder-focus", 1),
            &self.list_scroll,
            w,
            cx,
        );
        let actions =
            crate::panel::focus_group(actions, ("reminder-focus", 2), &self.list_scroll, w, cx);
        let list = column()
            .id("reminder-list")
            .gap(px(18.))
            .when(!self.embedded, |v| {
                v.min_h_0()
                    .flex_1()
                    .pr(px(10.))
                    .track_scroll(&self.list_scroll)
                    .overflow_y_scroll()
            })
            .child(column().gap(px(6.)).flex_none().child(focus).child(check))
            .child(
                column()
                    .flex_none()
                    .gap(px(10.))
                    .child(
                        row()
                            .flex_wrap()
                            .gap(px(6.))
                            .justify_between()
                            .child(label("声音方案", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                            .child(actions),
                    )
                    .child(rows),
            )
            .child(self.source_options(p, w, cx))
            .when(self.embedded, |v| {
                v.when_some(self.timing.clone(), |v, t| v.child(t))
            });
        column()
            .when(!self.embedded, |v| v.size_full().p(px(18.)))
            .gap(px(14.))
            .when(!self.embedded, |v| {
                v.pt_0().child(
                    crate::panel::secondary_header(
                        "提醒",
                        button(
                            "reminder-timing",
                            "提醒时段…",
                            false,
                            p,
                            cx.listener(|s, _, w, c| s.open_timing(w, c)),
                        ),
                        p,
                        cx.listener(|_, _, _, c| c.emit(DialogRequest::Close)),
                    )
                    .w(w.viewport_size().width - px(36.))
                    .mb(px(-8.)),
                )
            })
            .child(if self.embedded {
                list.into_any_element()
            } else {
                scroll_region(&self.list_scroll, list)
                    .w(w.viewport_size().width - px(26.))
                    .into_any_element()
            })
            .when(!self.notice.is_empty(), |v| {
                v.child(label(self.notice.clone(), 12., p.danger))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{saved_name, short_caption};
    #[test]
    fn translated_system_titles_remain_translatable_after_a_sound_edit() {
        assert_eq!(
            saved_name("完成提醒", "Task complete", "Task complete"),
            "完成提醒"
        );
        assert_eq!(
            saved_name("完成提醒", "Task complete", "Build done"),
            "Build done"
        );
        assert_eq!(saved_name("", "", "Check status"), "Check status");
    }

    #[test]
    fn sound_labels_fit_compact_windows_without_splitting_unicode() {
        assert_eq!(short_caption("低沉提示音", 5), "低沉提示音");
        assert_eq!(short_caption("🎵木琴铃声", 3), "🎵木…");
    }
}
