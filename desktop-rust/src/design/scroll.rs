use super::*;
use gpui_component::scroll::{ScrollableElement, ScrollbarHandle};

/// Position the scrollbar against the viewport, not within the scrolling
/// content. Reuse the list's own handle so dragging, wheel and keys agree.
pub(crate) fn scroll_region(
    handle: &(impl ScrollbarHandle + Clone),
    content: impl IntoElement,
) -> Div {
    column()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(content)
        .vertical_scrollbar(handle)
}

/// Reserve a fixed extent along the parent's flex axis. GPUI's flex_none
/// preserves the zero basis from flex_1 even when a width or height is set.
pub(crate) fn fixed_scroll_region(
    handle: &(impl ScrollbarHandle + Clone),
    content: impl IntoElement,
    extent: Pixels,
) -> Div {
    scroll_region(handle, content)
        .min_w_0()
        .flex_basis(extent)
        .flex_none()
}

/// Edge scrolling shared by local reorder handles. Only scroll the list
/// that owns the drag and keep both the top and bottom offsets clamped.
pub(crate) fn scroll_drag_edge(scroll: &ScrollHandle, pos: Point<Pixels>) -> bool {
    let bounds = scroll.bounds();
    if !bounds.contains(&pos) {
        return false;
    }
    let dy = if pos.y < bounds.top() + px(32.) {
        px(10.)
    } else if pos.y > bounds.bottom() - px(32.) {
        px(-10.)
    } else {
        return false;
    };
    let offset = scroll.offset();
    let y = (offset.y + dy).clamp(-scroll.max_offset().height, px(0.));
    if y == offset.y {
        return false;
    }
    scroll.set_offset(point(offset.x, y));
    true
}

/// Call only after letting the active field / menu handle navigation.
pub(crate) fn scroll_page(handle: &ScrollHandle, event: &KeyDownEvent) -> bool {
    let old = handle.offset();
    let Some(y) = page_target(
        event,
        -old.y,
        handle.bounds().size.height,
        handle.max_offset().height,
    ) else {
        return false;
    };
    handle.set_offset(point(old.x, -y));
    true
}

pub(crate) fn page_target(
    event: &KeyDownEvent,
    y: Pixels,
    height: Pixels,
    max: Pixels,
) -> Option<Pixels> {
    if event.keystroke.modifiers.modified() || height <= px(0.) || max <= px(0.) {
        return None;
    }
    let step = (height - px(36.)).max(height * 0.8);
    let target = match event.keystroke.key.as_str() {
        "home" => px(0.),
        "end" => max,
        "pageup" => y - step,
        "pagedown" => y + step,
        _ => return None,
    };
    Some(target.clamp(px(0.), max))
}

#[cfg(test)]
mod tests {
    use super::page_target;
    use gpui::{KeyDownEvent, Keystroke, px};

    #[test]
    fn paging_has_overlap_clamps_and_leaves_modified_keys_alone() {
        let target = |key: &str, pos: f32| {
            let event = KeyDownEvent {
                keystroke: Keystroke::parse(key).unwrap(),
                is_held: false,
            };
            page_target(&event, px(pos), px(400.), px(1024.))
        };
        assert_eq!(target("pagedown", 0.), Some(px(364.)));
        assert_eq!(target("pagedown", 998.), Some(px(1024.)));
        assert_eq!(target("pageup", 4.), Some(px(0.)));
        assert_eq!(target("home", 750.), Some(px(0.)));
        assert_eq!(target("end", 600.), Some(px(1024.)));
        assert_eq!(target("ctrl-end", 200.), None);
        assert_eq!(target("shift-home", 200.), None);
        assert_eq!(target("enter", 200.), None);
    }
}
