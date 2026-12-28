//! Lucide 1.96.0. Bundle the glyphs in the executable so the app and its
//! context menus use the same device-scale renderer. See assets/licenses/lucide.txt.
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub struct Glyphs;
macro_rules! include_icons {
    ($($name:literal,)*) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../../assets/lucide/", $name, ".svg"))),)*
        ];
    }
}
include_icons! {
    "archive",
    "arrow-down",
    "arrow-down-to-line",
    "arrow-down-up",
    "arrow-left",
    "arrow-right",
    "arrow-up",
    "arrow-up-from-line",
    "arrow-up-right",
    "bell",
    "bell-dot",
    "bell-off",
    "bell-ring",
    "blocks",
    "bookmark",
    "chart-no-axes-column",
    "check",
    "check-check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "chevron-up",
    "circle-alert",
    "circle-check",
    "circle-dashed",
    "circle-dot",
    "circle-help",
    "circle-pause",
    "circle-play",
    "circle-plus",
    "circle-x",
    "clipboard-copy",
    "clipboard-list",
    "clipboard-paste",
    "clock-3",
    "clock-alert",
    "cloud-check",
    "code-xml",
    "command",
    "copy",
    "copy-check",
    "corner-down-left",
    "database",
    "dot",
    "ellipsis",
    "ellipsis-vertical",
    "external-link",
    "eye",
    "eye-off",
    "file",
    "file-code",
    "file-diff",
    "file-text",
    "folder",
    "folder-open",
    "folder-sync",
    "grip-vertical",
    "highlighter",
    "history",
    "image",
    "inbox",
    "keyboard",
    "keyboard-music",
    "layers",
    "link-2",
    "list-checks",
    "list-collapse",
    "list-filter",
    "list-filter-plus",
    "list-plus",
    "list-restart",
    "lock-keyhole",
    "mail",
    "menu",
    "message-circle-question",
    "messages-square",
    "monitor",
    "monitor-check",
    "monitor-smartphone",
    "moon",
    "mouse-pointer-click",
    "package",
    "panel-left-close",
    "panel-left-open",
    "panels-top-left",
    "pause",
    "pencil",
    "pin",
    "plug",
    "plus",
    "refresh-ccw",
    "refresh-cw",
    "rocket",
    "scan-line",
    "search",
    "search-code",
    "search-x",
    "send",
    "settings",
    "settings-2",
    "shield-check",
    "smartphone",
    "square-arrow-out-up-right",
    "square-pen",
    "star",
    "sun",
    "tags",
    "terminal",
    "text-cursor-input",
    "text-quote",
    "text-search",
    "text-select",
    "timer-reset",
    "trash-2",
    "triangle-alert",
    "unlink",
    "volume-2",
    "wand-sparkles",
    "x",
}

impl AssetSource for Glyphs {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(path
            .strip_prefix("icons/")
            .and_then(|stem| stem.strip_suffix(".svg"))
            .and_then(locate)
            .map(|i| Cow::Borrowed(ICONS[i].1)))
    }
    fn list(&self, prefix: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(path, _)| path.starts_with(prefix))
            .map(|(path, _)| SharedString::from(*path))
            .collect())
    }
}

// Sort and look up by the stem. Appending ".svg" would reorder
// prefix pairs such as "bell" and "bell-ring".
fn locate(name: &str) -> Option<usize> {
    ICONS
        .binary_search_by(|(path, _)| path[6..path.len() - 4].cmp(name))
        .ok()
}

pub fn path(key: &str) -> &'static str {
    let name = match key {
        "add_title" => "text-cursor-input",
        "chart" => "chart-no-axes-column",
        "clipboard" => "clipboard-list",
        "close" => "x",
        "code" => "code-xml",
        "collapse" => "chevron-up",
        "command" => "terminal",
        "compose" => "list-plus",
        "connections" => "monitor-smartphone",
        "delete" => "trash-2",
        "details" => "ellipsis",
        "edit" => "pencil",
        "filter" => "list-filter",
        "focus-mode" => "bell-dot",
        "library" => "layers",
        "link" => "link-2",
        "manage" => "panels-top-left",
        "mcp" => "blocks",
        "path" => "folder",
        "phone" => "smartphone",
        "prompt" => "text-quote",
        "refresh" => "refresh-cw",
        "sensitive" => "lock-keyhole",
        "share" => "send",
        "skill" => "wand-sparkles",
        "text" => "file-text",
        "today" => "inbox",
        "warning" => "triangle-alert",
        other => other,
    };
    // The key set is small and the returned static paths are interned.
    locate(name).map_or("icons/file-text.svg", |i| ICONS[i].0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_embedded_symbol_resolves_to_an_svg() {
        for (file, _) in ICONS {
            let bytes = Glyphs.load(file).unwrap().unwrap();
            assert!(std::str::from_utf8(&bytes).unwrap().contains("<svg"));
        }
        assert_eq!(path("mcp"), "icons/blocks.svg");
        assert_eq!(path("today"), "icons/inbox.svg");
        assert_eq!(path("clipboard"), "icons/clipboard-list.svg");
    }
}
