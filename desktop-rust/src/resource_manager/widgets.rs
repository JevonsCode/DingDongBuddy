//! Shared controls for the manager and its linked-folder view.
use super::*;
use crate::locale::ui;
use gpui_component::tooltip::Tooltip;

pub(crate) const GUTTER: f32 = 28.;
pub(crate) const ROW_HEIGHT: f32 = 70.;

/// Read-only display text for an already protected MCP template. This must
/// never be used as the editor's model or copied back to an input.
pub(crate) fn masked_preview(template: &str) -> Option<String> {
    static PLACEHOLDER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$\{DINGDONG_REPLACE_[a-f0-9]{16}\}|__DINGDONG_FIELD_[0-9]+__")
            .expect("fixed MCP template placeholder pattern")
    });
    match PLACEHOLDER.replace_all(template, "••••") {
        std::borrow::Cow::Owned(preview) => Some(preview),
        std::borrow::Cow::Borrowed(_) => None,
    }
}

/// Keep one overlapping row so successive pages retain a visual reference.
pub(crate) fn list_target(
    handle: &UniformListScrollHandle,
    key: &str,
    active: Option<usize>,
    count: usize,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let list = handle.0.borrow();
    let top = (-f32::from(list.base_handle.offset().y) / ROW_HEIGHT)
        .floor()
        .max(0.) as usize;
    let height = f32::from(list.base_handle.bounds().size.height);
    let stride = ((height / ROW_HEIGHT).floor() as usize)
        .saturating_sub(1)
        .max(1);
    let current = active.unwrap_or(top).min(count - 1);
    Some(match key {
        "up" => current.saturating_sub(1),
        "down" if active.is_none() => current,
        "down" => (current + 1).min(count - 1),
        "home" => 0,
        "end" => count - 1,
        "pageup" => current.saturating_sub(stride),
        "pagedown" => current.saturating_add(stride).min(count - 1),
        _ => return None,
    })
}

pub(crate) fn error(message: &str, p: Palette) -> Div {
    let translated = crate::locale::search_term(message).unwrap_or(message);
    label(translated.to_owned(), 12., p.danger)
}

pub(crate) fn heading(title: &'static str, p: Palette) -> Div {
    label(title, 24., p.ink)
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .flex_shrink_0()
}

pub(crate) fn action(
    id: impl Into<ElementId>,
    glyph: &'static str,
    caption: &'static str,
    primary: bool,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let tint = if primary { p.on_accent } else { p.ink };
    focusable_control(row().id(id), p)
        .flex_shrink_0()
        .h(px(34.))
        .px(px(if primary { 14. } else { 10. }))
        .gap(px(7.))
        .rounded(px(9.))
        .justify_center()
        .cursor_pointer()
        .when(primary, |v| v.bg(rgb(p.accent)))
        .hover(move |v| v.bg(rgb(if primary { p.accent_hover } else { p.field })))
        .focus(move |v| v.bg(rgb(if primary { p.accent_hover } else { p.selection })))
        .on_click(click)
        .child(icon(glyph, if primary { tint } else { p.sub }, 16.))
        .child(
            label(caption, 13., tint)
                .whitespace_nowrap()
                .font_weight(FontWeight::SEMIBOLD),
        )
}

pub(crate) fn select_all(
    id: impl Into<ElementId>,
    count: usize,
    marked: usize,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let all = count > 0 && marked == count;
    let title = if all { "取消全选" } else { "全选" };
    let mark = if marked > 0 && marked < count {
        check_mark(false, p)
            .border_color(rgb(p.accent))
            .bg(rgb(p.accent))
            .child(
                div()
                    .w(px(9.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(rgb(p.on_accent)),
            )
    } else {
        check_mark(all, p)
    };
    row()
        .id(id)
        .size(px(32.))
        .flex_shrink_0()
        .rounded(px(8.))
        .justify_center()
        .when(count > 0, |v| {
            focusable_control(v, p)
                .cursor_pointer()
                .hover(move |v| v.bg(rgb(p.selection)))
                .focus(move |v| v.bg(rgb(p.selection)))
                .tooltip(move |w, c| Tooltip::new(ui(title)).build(w, c))
                .on_click(click)
                .child(mark)
        })
}

pub(crate) fn empty_state(
    glyph: &'static str,
    title: &'static str,
    tint: u32,
    fill: u32,
    p: Palette,
) -> Div {
    column()
        .w_full()
        .min_h_0()
        .flex_1()
        .gap(px(12.))
        .px(px(16.))
        .items_center()
        .justify_center()
        .child(
            row()
                .size(px(64.))
                .rounded(px(20.))
                .justify_center()
                .bg(rgb(fill))
                .child(icon(glyph, tint, 31.)),
        )
        .child(
            label(title, 18., p.ink)
                .font_weight(FontWeight::SEMIBOLD)
                .text_center(),
        )
}
