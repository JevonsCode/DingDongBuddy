use gpui::{prelude::*, *};
use gpui_component::{
    input::{Input, InputState},
    tooltip::Tooltip,
};
use std::{cell::RefCell, sync::Arc};
/// GPUI expects BGRA with straight alpha. A distinct render ID lets the
/// owning view release dynamic clipboard textures as soon as they go away.
pub(crate) fn clipboard_image(mut pixels: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

mod glyphs;
mod spot;
pub(crate) use spot::Spot;
mod back_to_top;
mod matches;
mod scroll;
pub(crate) use back_to_top::{BackToTop, top_button};
pub(crate) use glyphs::{Glyphs, path as symbol_path};
pub(crate) use matches::Matches;
pub(crate) use scroll::{
    fixed_scroll_region, page_target, scroll_drag_edge, scroll_page, scroll_region,
};

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub surface: u32,
    pub field: u32,
    pub border: u32,
    pub divider: u32,
    pub ink: u32,
    pub sub: u32,
    pub dim: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub accent_hover: u32,
    pub selection: u32,
    pub success: u32,
    pub success_bg: u32,
    pub attention: u32,
    pub attention_bg: u32,
    pub match_bg: u32,
    pub danger_bg: u32,
    pub danger: u32,
    pub dark: bool,
}
#[derive(Clone)]
pub struct Appearance(std::rc::Rc<RefCell<String>>);
impl Appearance {
    pub fn new(mode: String) -> Self {
        Self(std::rc::Rc::new(RefCell::new(mode)))
    }
    pub fn mode(&self) -> String {
        self.0.borrow().clone()
    }
    pub fn set(&self, mode: &str) {
        *self.0.borrow_mut() = mode.to_owned()
    }
    pub fn colors(&self, w: &Window) -> Palette {
        palette(match self.0.borrow().as_str() {
            "dark" => true,
            "system" => matches!(
                w.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            _ => false,
        })
    }
}
// Scope the override to DingDong. Clearing it restores live system changes.
#[cfg(target_os = "macos")]
fn apply_native_appearance(mode: &str) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    };

    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    // SAFETY: Both names are immutable AppKit constants on supported macOS versions.
    let selected = match mode {
        "system" => None,
        "dark" => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }),
        _ => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }),
    };
    if app.appearance().as_deref() != selected.as_deref() {
        app.setAppearance(selected.as_deref());
    }
}

pub fn apply_appearance(mode: &str, window: Option<&mut Window>, cx: &mut App) {
    #[cfg(target_os = "macos")]
    apply_native_appearance(mode);
    use gpui_component::{Theme, ThemeMode};
    match mode {
        "system" => Theme::sync_system_appearance(window, cx),
        "dark" => Theme::change(ThemeMode::Dark, window, cx),
        _ => Theme::change(ThemeMode::Light, window, cx),
    }
    // GPUI Component paints its own inputs, sliders, popups and focus rings.
    // Keep those surfaces in step with the custom panels after every mode change.
    let theme = Theme::global_mut(cx);
    let p = palette(theme.is_dark());
    theme.radius = px(10.);
    theme.shadow = false;
    theme.scrollbar_show = gpui_component::scroll::ScrollbarShow::Hover;
    let colors = &mut theme.colors;
    colors.scrollbar = gpui::transparent_black();
    colors.scrollbar_thumb = Hsla::from(rgb(p.dim)).opacity(0.53);
    colors.scrollbar_thumb_hover = Hsla::from(rgb(p.sub)).opacity(0.85);
    colors.background = rgb(p.surface).into();
    colors.foreground = rgb(p.ink).into();
    colors.border = rgb(p.border).into();
    colors.input = rgb(p.border).into();
    colors.muted = rgb(p.field).into();
    colors.muted_foreground = rgb(p.dim).into();
    colors.popover = colors.background;
    colors.popover_foreground = colors.foreground;
    colors.primary = rgb(p.accent).into();
    colors.primary_foreground = rgb(p.on_accent).into();
    colors.primary_hover = rgb(p.accent_hover).into();
    colors.primary_active = colors.primary_hover;
    colors.secondary = colors.muted;
    colors.secondary_foreground = colors.foreground;
    colors.secondary_hover = rgb(p.selection).into();
    colors.secondary_active = colors.secondary_hover;
    colors.accent = colors.secondary_hover;
    colors.accent_foreground = colors.primary;
    colors.link = colors.primary;
    colors.link_hover = colors.primary_hover;
    colors.link_active = colors.primary_active;
    colors.ring = colors.primary;
    colors.caret = colors.primary;
    colors.selection = colors.primary.opacity(if p.dark { 0.28 } else { 0.18 });
    colors.slider_bar = colors.primary;
    colors.slider_thumb = colors.background;
    colors.list = colors.background;
    colors.list_hover = colors.muted;
    colors.list_active = colors.accent;
    colors.list_active_border = colors.primary;
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: 0x14191f,
            surface: 0x1c232c,
            field: 0x272f39,
            border: 0x414d5b,
            divider: 0x303944,
            ink: 0xf3f6fa,
            sub: 0xc6d0dd,
            dim: 0xacbac9,
            accent: 0x75baff,
            on_accent: 0x0c1b2a,
            accent_hover: 0xabd5ff,
            selection: 0x1c3852,
            success: 0x82dbb3,
            success_bg: 0x183d35,
            attention: 0xffb165,
            attention_bg: 0x492e1a,
            match_bg: 0x50351c,
            danger: 0xffaba5,
            danger_bg: 0x4b2c39,
            dark,
        }
    } else {
        Palette {
            bg: 0xffffff,
            surface: 0xffffff,
            field: 0xf4f6f8,
            border: 0xdce2e9,
            divider: 0xe9edf1,
            ink: 0x202833,
            sub: 0x4d5b6b,
            dim: 0x5f6c7b,
            accent: 0x0865c6,
            on_accent: 0xffffff,
            accent_hover: 0x054e9f,
            selection: 0xedf6ff,
            success: 0x107354,
            success_bg: 0xe6f6ef,
            attention: 0xac4800,
            attention_bg: 0xfff1e3,
            match_bg: 0xffebc6,
            danger: 0xb63d43,
            danger_bg: 0xffebeb,
            dark,
        }
    }
}

/// The same resource identity follows a card into the table and editor.
#[derive(Clone, Copy)]
pub struct KindColors {
    pub ink: u32,
    pub badge: u32,
    pub card: u32,
}

impl Palette {
    /// Use with either a plain delete action or its filled confirmation button.
    pub fn destructive(self) -> Self {
        Self {
            ink: self.danger,
            field: self.danger_bg,
            accent: self.danger,
            accent_hover: if self.dark { 0xffc2bd } else { 0x903432 },
            ..self
        }
    }

    // A hovered tile must stay visible when its parent already has the
    // selection fill. Preserve the success and destructive color families.
    pub(crate) fn resource_action(self, tint: u32) -> Self {
        let selection = if tint == self.success {
            if self.dark { 0x215244 } else { 0xcdeee0 }
        } else if self.dark {
            0x264c6c
        } else {
            0xdeeeff
        };
        Self { selection, ..self }
    }

    /// A bright signal for small icons and dots. Body text uses attention for contrast.
    pub fn marker(self) -> u32 {
        if self.dark { 0xffac55 } else { 0xf47715 }
    }

    pub fn kind(self, kind: &str) -> KindColors {
        let card = self.surface;
        let (ink, badge) = match kind {
            "prompt" => (self.attention, self.attention_bg),
            "mcp" => (self.sub, self.field),
            _ => (self.accent, self.selection),
        };
        KindColors { ink, badge, card }
    }
}

pub fn kind_tag(kind: &str, p: Palette) -> impl IntoElement {
    let colors = p.kind(kind);
    tag(kind_name(kind), colors.ink, colors.badge)
}

pub fn kind_tile(kind: &str, p: Palette, size: f32) -> Div {
    let colors = p.kind(kind);
    row()
        .size(px(size))
        .flex_shrink_0()
        .rounded(px(10.))
        .justify_center()
        .bg(rgb(colors.badge))
        .child(icon(kind_icon(kind), colors.ink, size * 0.62))
}
pub(crate) fn panel_font(text: &TextSystem) -> Font {
    if !cfg!(windows) {
        return font(".SystemUIFont");
    }
    static CJK: std::sync::OnceLock<Option<FontFallbacks>> = std::sync::OnceLock::new();
    let fonts = CJK.get_or_init(|| {
        let available = text.all_font_names();
        let names = ["Noto Sans SC", "Microsoft YaHei UI"]
            .into_iter()
            .filter(|family| available.iter().any(|s| s == family))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        (!names.is_empty()).then(|| FontFallbacks::from_fonts(names))
    });
    Font {
        fallbacks: fonts.clone(),
        ..font("Segoe UI Variable Text")
    }
}
pub fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub fn column() -> Div {
    div().flex().flex_col()
}
pub fn label(s: impl crate::locale::DisplayText, size: f32, tint: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size + 5.))
        .text_color(rgb(tint))
        .child(s.display())
}
pub fn kind_name(k: &str) -> &'static str {
    match k {
        "prompt" => "Prompt",
        "skill" => "Skill",
        "mcp" => "MCP",
        "url" => "链接",
        "json" => "JSON",
        "code" => "代码",
        "command" => "命令",
        "image" => "图片",
        "file" => "文件",
        "path" => "路径",
        "email" => "邮箱",
        "sensitive" => "敏感内容",
        _ => "文本",
    }
}
pub fn kind_icon(k: &str) -> &'static str {
    match k {
        "prompt" => "prompt",
        "skill" => "skill",
        "mcp" => "mcp",
        "url" | "email" => "link",
        "json" | "code" => "code",
        "command" => "command",
        "image" => "image",
        "file" => "file",
        "path" => "path",
        "sensitive" => "sensitive",
        _ => "text",
    }
}

pub fn icon(key: &'static str, tint: u32, extent: f32) -> AnyElement {
    svg()
        .path(glyphs::path(key))
        .size(px(extent))
        .flex_shrink_0()
        .text_color(rgb(tint))
        .into_any_element()
}
pub fn notification_symbol(dark: bool) -> impl IntoElement {
    static LIGHT: std::sync::LazyLock<Arc<Image>> = std::sync::LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/symbols/notification.png").to_vec(),
        ))
    });
    static DARK: std::sync::LazyLock<Arc<Image>> = std::sync::LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/symbols/notification-dark.png").to_vec(),
        ))
    });
    img(if dark { DARK.clone() } else { LIGHT.clone() })
        .size(px(22.))
        .object_fit(ObjectFit::Contain)
}
pub fn mascot() -> impl IntoElement {
    static LOGO: std::sync::LazyLock<Arc<Image>> = std::sync::LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/dingdong.png").to_vec(),
        ))
    });
    img(LOGO.clone())
        .size(px(30.))
        .object_fit(ObjectFit::Contain)
}
/// Attach a tab stop and paint the focus halo outside the control. A border
/// would move the label or squeeze the hit target as focus changes.
pub(crate) fn focusable_control(element: Stateful<Div>, p: Palette) -> Stateful<Div> {
    element.tab_index(0).focus(move |style| {
        // GPUI's Windows shadow shader samples a Gaussian. A zero blur
        // makes the integration range empty and the focus ring invisible.
        style.shadow(vec![
            BoxShadow {
                color: rgb(p.accent).into(),
                offset: Point::default(),
                blur_radius: px(0.5),
                spread_radius: px(2.75),
            },
            BoxShadow {
                color: rgb(p.surface).into(),
                offset: Point::default(),
                blur_radius: px(0.5),
                spread_radius: px(0.9),
            },
        ])
    })
}

// Shared by all three workspace headers and their toolbars. Use the same
// inset on the right as above/below so the filter has a concentric outline.
pub(crate) const TOOL_SIZE: f32 = 30.;
const SEARCH_HEIGHT: f32 = 38.;
const SEARCH_INSET: f32 = (SEARCH_HEIGHT - TOOL_SIZE) / 2. - 1.;
pub(crate) const LIST_GLYPH: f32 = 19.;
pub(crate) const LIST_RADIUS: f32 = 12.;
pub(crate) fn search_capsule(p: Palette, focused: bool) -> Stateful<Div> {
    row()
        .id("workspace-search")
        .flex_1()
        .min_w_0()
        .h(px(SEARCH_HEIGHT))
        .pl(px(1.))
        .pr(px(SEARCH_INSET))
        .gap(px(5.))
        .rounded_full()
        .border_1()
        .border_color(rgb(if focused { p.accent } else { p.border }))
        .bg(rgb(p.surface))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

pub(crate) fn search_editor(
    input: &Entity<InputState>,
    p: Palette,
    drag: &HeaderDrag,
    cx: &App,
) -> Div {
    div()
        .w_full()
        .when(input.read(cx).text().len() > 0, |v| {
            let drag = drag.clone();
            v.capture_any_mouse_down(move |_, _, _| drag.over_text())
        })
        .child(
            search_input(input, p, cx)
                .appearance(false)
                .bordered(false)
                .focus_bordered(false),
        )
}

// A reserved transparent stroke keeps both the keyboard focus ring and the
// glyph within the hit region. This also works inside a 38px search field.
fn compact_focus<T: Styled + InteractiveElement>(element: T, p: Palette) -> T {
    element
        .border(px(1.5))
        .border_color(gpui::transparent_black())
        .focus(move |v| v.shadow_none().border_color(rgb(p.accent)).opacity(1.))
}

// Keep the toolkit button so its popover owns focus and keyboard navigation.
pub(crate) fn compact_menu(id: impl Into<ElementId>, p: Palette) -> gpui_component::button::Button {
    use gpui_component::{
        Sizable,
        button::{Button, ButtonVariants},
    };
    compact_focus(Button::new(id).small().ghost(), p)
        .h(px(TOOL_SIZE))
        .rounded(px(TOOL_SIZE / 2.))
}

pub(crate) fn compact_control(element: Stateful<Div>, p: Palette) -> Stateful<Div> {
    compact_focus(element.tab_index(0), p)
        .h(px(TOOL_SIZE))
        .rounded_full()
        .justify_center()
        .cursor_pointer()
}

// GPUI accepts one hover style per element. Resolve the variant before registering it.
fn icon_control_with_hover(id: impl Into<ElementId>, p: Palette, hover: u32) -> Stateful<Div> {
    compact_control(row().id(id), p)
        .w(px(TOOL_SIZE))
        .flex_shrink_0()
        .hover(move |v| v.bg(rgb(hover)).opacity(1.))
}

pub(crate) fn icon_control(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    icon_control_with_hover(id, p, p.field)
}

pub(crate) fn copy_control(
    id: impl Into<ElementId>,
    p: Palette,
    selected: bool,
    copied: bool,
) -> Stateful<Div> {
    let hover = if copied { p.success_bg } else { p.selection };
    icon_control_with_hover(id, p, hover)
        .rounded(px(8.))
        .when(copied, |b| b.bg(rgb(p.success_bg)))
        .when(!selected && !copied, |b| b.opacity(0.78))
}

pub fn tile(
    id: impl Into<ElementId>,
    glyph: &'static str,
    tip: &'static str,
    tint: u32,
    fill: u32,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = if tint == p.danger {
        p.danger_bg
    } else {
        p.selection
    };
    icon_control_with_hover(id, p, hover)
        .when(fill != p.surface, |v| v.bg(rgb(fill)))
        .tooltip(move |w, cx| Tooltip::element(move |_, _| crate::locale::ui(tip)).build(w, cx))
        .on_click(click)
        .child(icon(glyph, tint, 16.))
}
/// Keep the native name for accessibility and window switching. On Windows
/// GPUI uses this flag to extend the client area through the system caption.
// Only the workspace reserves space for native controls inside its header.
pub(crate) fn workspace_titlebar(preview: bool) -> TitlebarOptions {
    #[cfg(target_os = "macos")]
    {
        TitlebarOptions {
            title: Some(
                if preview {
                    "DingDong Preview"
                } else {
                    "DingDong"
                }
                .into(),
            ),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(13.))),
        }
    }
    #[cfg(not(target_os = "macos"))]
    popup_titlebar(if preview { "DEV" } else { "DingDong" })
}

pub(crate) fn popup_titlebar(title: &'static str) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: cfg!(windows),
        ..Default::default()
    }
}

mod drag;
pub(crate) use drag::{HeaderDrag, drag_surface, toggle_zoom, zoomable_title};

/// A preview has a single in-content heading. Only the inert part is draggable.
pub(crate) fn preview_header(content: impl IntoElement, p: Palette) -> Div {
    row()
        .relative()
        .w_full()
        .min_h(px(32.))
        .flex_shrink_0()
        .when(cfg!(windows), |v| v.pr(px(38.)))
        .child(
            row()
                .w_full()
                .min_w_0()
                .min_h(px(32.))
                .when(cfg!(windows), drag_surface)
                .child(content),
        )
        .when(cfg!(windows), |v| {
            v.child(div().absolute().right_0().top(px(1.)).child(tile(
                "close-preview",
                "close",
                "关闭",
                p.sub,
                p.field,
                p,
                |_, w, _| w.remove_window(),
            )))
        })
}

pub(crate) const CODE_FONT: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "Consolas"
};

/// GPUI Component updates soft wraps in paint after it learns the input's width.
/// Repaint once at that width so the first click uses the same lines the user
/// sees. Keep the actual editor mounted, including its caret and undo stack.
#[derive(IntoElement)]
pub(crate) struct WrappedField {
    id: EntityId,
    input: Input,
    fill_height: bool,
}
impl WrappedField {
    /// Use the parent's available height for a resizable editor or viewer.
    pub(crate) fn fill_height(mut self) -> Self {
        self.fill_height = true;
        self.input = self.input.h_full();
        self
    }
}
impl RenderOnce for WrappedField {
    fn render(self, w: &mut Window, c: &mut App) -> impl IntoElement {
        let width = w.use_keyed_state(("wrapped-field", self.id), c, |_, _| {
            std::cell::Cell::new(px(0.))
        });
        div()
            .w_full()
            .flex_shrink_0()
            .when(self.fill_height, |v| v.h_full())
            .child(self.input)
            .on_children_prepainted(move |children, w, c| {
                if let Some(bounds) = children.first()
                    && width.read(c).replace(bounds.size.width) != bounds.size.width
                {
                    w.on_next_frame(|w, _| w.refresh());
                }
            })
    }
}

pub(crate) fn wrapped_field(
    state: &Entity<InputState>,
    build: impl FnOnce(Input) -> Input,
) -> WrappedField {
    WrappedField {
        id: state.entity_id(),
        input: build(Input::new(state).w_full()),
        fill_height: false,
    }
}

pub fn search_input(input: &Entity<InputState>, p: Palette, cx: &App) -> Input {
    let mut field = Input::new(input)
        .prefix(icon("search", p.dim, 17.))
        .text_size(px(14.));
    if input.read(cx).text().len() > 0 {
        let state = input.clone();
        field = field.suffix(
            row()
                .id(("clear-search", input.entity_id()))
                .size(px(22.))
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(move |v| v.bg(rgb(p.field)))
                .tooltip(|w, c| Tooltip::element(|_, _| crate::locale::ui("清除搜索")).build(w, c))
                .on_click(move |_, w, c| {
                    c.stop_propagation();
                    state.update(c, |field, c| {
                        field.set_value("", w, c);
                        field.focus(w, c);
                    });
                })
                .child(icon("close", p.sub, 14.)),
        );
    }
    Styled::h(field, px(36.))
}

pub fn button(
    id: impl Into<ElementId>,
    text: impl crate::locale::DisplayText,
    filled: bool,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    focusable_control(row().id(id), p)
        .h(px(32.))
        .px(px(11.))
        .justify_center()
        .rounded(px(9.))
        .bg(rgb(if filled { p.accent } else { p.field }))
        .cursor_pointer()
        .hover(move |v| {
            if filled {
                v.bg(rgb(p.accent_hover))
            } else {
                v.bg(rgb(p.selection))
            }
        })
        .on_click(click)
        .child(
            label(text, 13., if filled { p.on_accent } else { p.ink })
                .whitespace_nowrap()
                .font_weight(FontWeight::NORMAL),
        )
}
/// Selection within a view is deliberately quieter than its primary action.
pub fn choice(
    id: impl Into<ElementId>,
    text: impl crate::locale::DisplayText,
    selected: bool,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    compact_control(row().id(id), p)
        .px(px(9.))
        .when(selected, |v| v.bg(rgb(p.selection)))
        .when(!selected, |v| v.hover(move |v| v.bg(rgb(p.field))))
        .on_click(click)
        .child(
            label(text, 13., if selected { p.accent } else { p.sub })
                .whitespace_nowrap()
                .font_weight(FontWeight::NORMAL),
        )
}

pub fn check_mark(selected: bool, p: Palette) -> Div {
    row()
        .size(px(17.))
        .flex_shrink_0()
        .rounded(px(4.))
        .border_1()
        .border_color(if selected {
            rgb(p.accent)
        } else {
            rgba((p.dim << 8) | 0xc8)
        })
        .justify_center()
        .when(selected, |v| {
            v.bg(rgb(p.accent)).child(icon("check", p.on_accent, 13.))
        })
}

pub fn switch_track(on: bool, p: Palette) -> Div {
    row()
        .w(px(36.))
        .h(px(22.))
        .flex_shrink_0()
        .p(px(2.))
        .rounded_full()
        .bg(rgb(if on {
            p.accent
        } else if p.dark {
            0x545f6b
        } else {
            0xb4bec9
        }))
        .when(on, |r| r.justify_end())
        .child(
            div()
                .size(px(18.))
                .rounded_full()
                .shadow_sm()
                .bg(rgb(if on { p.on_accent } else { 0xffffff })),
        )
}

pub fn form_card(p: Palette) -> Div {
    column()
        .w_full()
        .flex_none()
        .bg(rgb(p.surface))
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(p.divider))
        .overflow_hidden()
}

pub fn form_row(
    p: Palette,
    caption: impl crate::locale::DisplayText,
    separator: bool,
    control: impl IntoElement,
) -> Div {
    form_row_content(p, label(caption, 14., p.ink), separator, control)
}

pub fn described_form_row(
    p: Palette,
    caption: &'static str,
    detail: &'static str,
    separator: bool,
    control: impl IntoElement,
) -> Div {
    // These rows pair a multiline description with a single switch. Reserve its
    // slot before GPUI measures text, including when a translation wraps.
    column()
        .relative()
        .w_full()
        .gap(px(3.))
        .pl(px(16.))
        .pr(px(76.))
        .py(px(12.))
        .when(separator, |r| r.border_t_1().border_color(rgb(p.divider)))
        .child(label(caption, 14., p.ink))
        .child(label(detail, 12., p.sub))
        .child(
            row()
                .absolute()
                .right(px(16.))
                .top_0()
                .bottom_0()
                .child(control),
        )
}

fn form_row_content(p: Palette, caption: Div, separator: bool, control: impl IntoElement) -> Div {
    row()
        .w_full()
        .min_h(px(54.))
        .gap(px(12.))
        .px(px(16.))
        .py(px(8.))
        .when(separator, |r| r.border_t_1().border_color(rgb(p.divider)))
        .child(caption.w_full().min_w_0().flex_shrink())
        .child(div().flex_shrink_0().child(control))
}

pub fn switch_control(
    id: impl Into<ElementId>,
    on: bool,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    focusable_control(row().id(id), p)
        .h(px(32.))
        .px(px(3.))
        .rounded(px(10.))
        .flex_shrink_0()
        .cursor_pointer()
        .hover(move |v| v.bg(rgb(p.field)))
        .child(switch_track(on, p))
        .on_click(click)
}

pub fn form_section(p: Palette, caption: &'static str, content: impl IntoElement) -> Div {
    column()
        .w_full()
        .gap(px(6.))
        .child(
            label(caption, 13., p.ink)
                .pl(px(4.))
                .font_weight(FontWeight::NORMAL),
        )
        .child(content)
}

pub fn segment_strip(p: Palette) -> Div {
    row()
        .gap(px(2.))
        .p(px(3.))
        .rounded(px(10.))
        .bg(rgb(p.field))
}

pub fn segment(
    id: impl Into<ElementId>,
    name: impl crate::locale::DisplayText,
    selected: bool,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    focusable_control(row().id(id), p)
        .h(px(25.))
        .px(px(9.))
        .rounded(px(6.))
        .justify_center()
        .cursor_pointer()
        .when(selected, |v| {
            v.bg(rgb(if p.dark { p.selection } else { p.surface }))
                .shadow_sm()
        })
        .when(!selected, |v| {
            v.hover(move |v| v.bg(Hsla::from(rgb(p.ink)).opacity(0.045)))
        })
        .on_click(click)
        .child(
            label(
                name,
                12.,
                if selected && p.dark {
                    p.ink
                } else if selected {
                    p.accent
                } else {
                    p.sub
                },
            )
            .font_weight(FontWeight::NORMAL),
        )
}

pub fn tag(s: impl crate::locale::DisplayText, tint: u32, fill: u32) -> impl IntoElement {
    label(s, 11., tint)
        .line_clamp(1)
        .text_ellipsis()
        .px(px(7.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(rgb(fill))
        .font_weight(FontWeight::NORMAL)
}
pub(crate) const OPACITY_KEY: &str = "dingdong.panel.backgroundOpacity";
pub(crate) fn saved_opacity(store: &crate::store::Store) -> u8 {
    let fraction = store
        .setting(OPACITY_KEY)
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(1.0);
    (fraction.clamp(0.82, 1.0) * 100.).round() as u8
}

#[cfg(test)]
mod tests {
    use super::{clipboard_image, palette};
    #[test]
    fn clipboard_image_preserves_alpha_and_channels() {
        let image = clipboard_image(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([32, 19, 170, 81]),
        ));
        assert_eq!(image.as_bytes(0).unwrap(), &[170, 19, 32, 81]);
    }

    #[test]
    fn toolbar_and_copy_controls_register_hover_once() {
        // Building these elements runs GPUI's duplicate-style assertions in debug builds.
        for dark in [false, true] {
            let p = palette(dark);
            let _ = super::icon_control("plain", p);
            for tint in [p.sub, p.danger] {
                let _ = super::tile(
                    "activity-more",
                    "history",
                    "通知历史",
                    tint,
                    p.surface,
                    p,
                    |_, _, _| {},
                );
            }
            for selected in [false, true] {
                for copied in [false, true] {
                    let _ = super::copy_control("copy", p, selected, copied);
                }
            }
        }
    }

    #[test]
    fn light_shell_is_white_and_opaque_unless_opacity_was_configured() -> anyhow::Result<()> {
        let p = palette(false);
        assert_eq!((p.bg, p.surface), (0xffffff, 0xffffff));
        let tmp = tempfile::tempdir()?;
        let store = crate::store::Store::open(tmp.path(), false)?;
        assert_eq!(super::saved_opacity(&store), 100);
        store.set_setting(super::OPACITY_KEY, "0.87")?;
        assert_eq!(super::saved_opacity(&store), 87);
        store.set_setting(super::OPACITY_KEY, "1")?;
        assert_eq!(super::saved_opacity(&store), 100);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_workspace_keeps_accessible_name_without_painting_a_title_strip() {
        for (preview, title) in [(false, "DingDong"), (true, "DingDong Preview")] {
            let options = super::workspace_titlebar(preview);
            assert!(options.appears_transparent);
            assert_eq!(options.title, Some(title.into()));
            assert!(options.traffic_light_position.is_some());
        }
        assert!(!super::popup_titlebar("Settings").appears_transparent);
    }

    #[cfg(windows)]
    #[test]
    fn windows_popups_keep_native_names_without_a_second_header() {
        for name in ["DEV", "DingDong", "剪贴板详情", "二维码"] {
            let options = super::popup_titlebar(name);
            assert!(options.appears_transparent);
            assert_eq!(options.title, Some(name.into()));
        }
    }

    fn luminance(rgb: u32) -> f64 {
        let linear = |channel: u32| {
            let x = f64::from(channel & 0xff) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(rgb >> 16) + 0.7152 * linear(rgb >> 8) + 0.0722 * linear(rgb)
    }

    fn check_text(fg: u32, bg: u32) {
        let a = luminance(fg);
        let b = luminance(bg);
        let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(contrast >= 4.5, "#{fg:06x} on #{bg:06x}: {contrast:.2}");
    }

    #[test]
    fn small_text_and_button_labels_have_contrast_in_both_modes() {
        for p in [palette(false), palette(true)] {
            for bg in [p.bg, p.surface, p.field, p.selection] {
                for fg in [p.ink, p.sub, p.dim, p.accent, p.attention] {
                    check_text(fg, bg);
                }
            }
            for bg in [p.accent, p.accent_hover, p.danger] {
                check_text(p.on_accent, bg);
            }
            check_text(p.danger, p.danger_bg);
            check_text(p.success, p.success_bg);
            check_text(p.attention, p.attention_bg);
            check_text(p.accent_hover, p.match_bg);
        }
    }

    #[test]
    fn resource_hover_is_visible_on_selected_and_idle_rows() {
        for p in [palette(false), palette(true)] {
            for ink in [p.sub, p.dim, p.success] {
                let hover = p.resource_action(ink).selection;
                check_text(ink, hover);
                for fill in [p.surface, p.field, p.selection, p.success_bg] {
                    assert_ne!(hover, fill);
                }
            }
        }
    }

    #[test]
    fn resource_identity_is_legible_on_cards_badges_and_selected_rows() {
        for p in [palette(false), palette(true)] {
            for kind in ["prompt", "skill", "mcp"] {
                let colors = p.kind(kind);
                for bg in [colors.badge, p.surface, p.field, p.selection] {
                    check_text(colors.ink, bg);
                }
                check_text(p.ink, colors.card);
                check_text(p.sub, colors.card);
            }
        }
    }
}
