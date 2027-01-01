//! Display the safe list preview only. The original Item remains the target of every action.
use crate::{
    design::{Matches, TOOL_SIZE, kind_name},
    locale::ui,
    store::Item,
};
use gpui::{Div, ObjectFit, RenderImage, img, prelude::*, px};
use std::sync::Arc;

pub(crate) const ICON_SIZE: f32 = TOOL_SIZE;
pub(super) const HEIGHT: f32 = 54.;
pub(super) const STRIDE: f32 = HEIGHT + 2.;

pub(crate) fn copy_count(copies: u32) -> String {
    if copies > 99 {
        "99+".into()
    } else {
        format!("×{copies}")
    }
}

// Keep a common trailing edge for all shortcut badges, including the
// taller plain-text badge. The normal right inset is already 6 px.
const PIN_SIZE: f32 = 17.;
const PIN_INSET: f32 = 2.;
pub(super) const SHORTCUT_GUTTER: f32 = PIN_SIZE + PIN_INSET + 1. - 6.;

/// Float above the trailing gutter, outside the text and timestamp layout.
/// The compact row has only 12 px above its 30 px copy control. Constrain the
/// tooltip hit area to that strip but let the tip of the pin paint beyond it.
pub(crate) fn pin_indicator(
    index: usize,
    p: crate::design::Palette,
    shortcut: bool,
) -> gpui::AnyElement {
    pin(index, p, shortcut, -1., PIN_INSET)
}

pub(crate) fn manager_pin(index: usize, p: crate::design::Palette) -> gpui::AnyElement {
    pin(index, p, false, 4., 6.)
}

fn pin(
    index: usize,
    p: crate::design::Palette,
    shortcut: bool,
    top: f32,
    right: f32,
) -> gpui::AnyElement {
    let pin = gpui::div()
        .absolute()
        .top(px(top))
        .right(px(right))
        .w(px(PIN_SIZE))
        .h(px(13.))
        .child(
            gpui::svg()
                .path(crate::design::symbol_path("pin"))
                .size(px(PIN_SIZE))
                .flex_shrink_0()
                .text_color(gpui::rgb(p.accent))
                .with_transformation(gpui::Transformation::rotate(gpui::radians(-0.34))),
        );
    // Unmount the tooltip owner when the user holds a keyboard modifier.
    // A stationary mouse must not leave an old tooltip covering Ctrl+1.
    if shortcut {
        pin.into_any_element()
    } else {
        pin.id(("clipboard-pin", index))
            .tooltip(|w, c| gpui_component::tooltip::Tooltip::new(ui("已置顶")).build(w, c))
            .into_any_element()
    }
}

// Use a fixed frame even while the asynchronous preview is being loaded. A
// panoramic image is cropped in the list only. Detail always uses the original.
pub(crate) fn picture(image: Arc<RenderImage>, p: crate::design::Palette) -> Div {
    gpui::div()
        .size(px(ICON_SIZE))
        .relative()
        .flex_shrink_0()
        .bg(gpui::rgb(p.field))
        .rounded(px(7.))
        .overflow_hidden()
        .child(
            img(image)
                .size(px(ICON_SIZE))
                .rounded(px(7.))
                .object_fit(ObjectFit::Cover),
        )
        .child(
            gpui::div()
                .absolute()
                .inset_0()
                .rounded(px(7.))
                .border_1()
                .border_color(gpui::rgba(if p.dark { 0xffffff26 } else { 0x18314d1c })),
        )
}

// Older phone transfers added a timestamp and a short transfer ID to the
// on-disk name. Strip them only inside the old app-managed directory.
fn transfer_name(file: &str) -> Option<&str> {
    let (stamp, rest) = file.split_once('-')?;
    let id_len = match stamp.len() {
        16 => 8, // resumable transport, microseconds
        13 => 7, // legacy upload, milliseconds
        _ => return None,
    };
    if !stamp.bytes().all(|b| b.is_ascii_digit())
        || !rest
            .get(..id_len)?
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    rest.get(id_len..)?
        .strip_prefix('-')
        .filter(|v| !v.is_empty())
}

fn byte_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

pub(super) fn image_lines(
    item: &Item,
    png_bytes: Option<u64>,
    search: &Matches,
    preview: Option<&crate::paged_list::ImagePreview>,
) -> (String, Option<String>) {
    let title = item.title.trim();
    let first = item.body.trim().lines().next().unwrap_or("").trim();
    let mut parts = first.rsplit(['/', '\\']);
    let raw = parts.next().unwrap_or("");
    let folder = parts.next().unwrap_or("");
    let path = first != raw;
    let transfer = folder.eq_ignore_ascii_case("Device Transfers");
    let name = if transfer {
        transfer_name(raw).unwrap_or(raw)
    } else {
        raw
    };
    let count = title
        .split_once(" items · ")
        .filter(|&(_, file)| file == raw)
        .and_then(|(n, _)| n.parse::<usize>().ok());
    let automatic = title.is_empty()
        || title == first
        || title == raw
        || title == name
        || count.is_some()
        || title
            .strip_suffix('…')
            .is_some_and(|s| first.starts_with(s));
    let managed = (folder.eq_ignore_ascii_case("Clipboard Images") || transfer)
        && (name.starts_with("clipboard-") || name.eq_ignore_ascii_case("clipboard.png"));
    let dimensions = preview
        .and_then(|v| v.size)
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| format!("{w} × {h}"));
    let anonymous = automatic && (managed || name == "剪贴板图片" || name.is_empty());
    let primary = if !automatic {
        title.to_owned()
    } else if anonymous && let Some(size) = &dimensions {
        size.clone()
    } else if managed || name == "剪贴板图片" {
        ui("剪贴板图片").to_owned()
    } else if name.is_empty() || (path && !crate::clipboard::shell_image(name)) {
        ui("图片").to_owned()
    } else {
        name.to_owned()
    };
    // Expose a matching component when explicitly searching a folder or raw
    // name, but never turn the whole local path into a permanent subtitle.
    if path
        && !search.contains(&primary)
        && let Some(hit) = item
            .body
            .split(['/', '\\', '\n', '\r'])
            .find(|s| search.contains(s))
    {
        return (primary, Some(hit.to_owned()));
    }
    let detail = if let Some(count) = count {
        Some(crate::locale::message(
            "{count} 个文件",
            &[("count", &count.to_string())],
        ))
    } else if preview.is_some() || png_bytes.is_some() {
        let mut fields = Vec::with_capacity(3);
        if let Some(fmt) = preview.map(|v| v.format).filter(|v| !v.is_empty()) {
            fields.push(fmt.to_owned());
        } else if png_bytes.is_some() {
            fields.push("PNG".to_owned());
        }
        if !anonymous && let Some(size) = dimensions {
            fields.push(size);
        }
        if let Some(bytes) = preview.and_then(|v| v.bytes).or(png_bytes) {
            fields.push(byte_size(bytes));
        }
        (!fields.is_empty()).then(|| fields.join(" · "))
    } else if !automatic && !name.is_empty() && name != "剪贴板图片" && !managed {
        Some(name.to_owned())
    } else {
        None
    };
    (primary, detail)
}

pub(crate) fn lines(
    item: &Item,
    png_bytes: Option<u64>,
    context: Option<&str>,
    search: &Matches,
) -> (String, Option<String>) {
    if item.kind == "sensitive" {
        return (ui("敏感内容已隐藏").to_owned(), None);
    }
    if item.kind == "image" {
        return image_lines(item, png_bytes, search, None);
    }
    let summary = item.summary();
    let title = item.title.trim();
    // Captured titles are the first line, possibly shortened. The summary also folds
    // whitespace, so compare against the original preview before discarding a line.
    let prefix = title
        .strip_suffix('…')
        .or_else(|| title.strip_suffix("..."))
        .unwrap_or(title)
        .trim_end();
    let repeated = title.is_empty()
        || title == summary
        || (!prefix.is_empty()
            && (summary.starts_with(prefix) || item.body.trim_start().starts_with(prefix)));
    let (primary, mut secondary) = if title.is_empty() && summary.is_empty() {
        (ui(kind_name(&item.kind)).to_owned(), None)
    } else if repeated {
        // A literal match may depend on spaces that the summary folded away.
        if search.contains(title) && !search.contains(&summary) {
            (title.to_owned(), None)
        } else {
            (summary, None)
        }
    } else {
        (title.to_owned(), (!summary.is_empty()).then_some(summary))
    };
    if let Some(hit) = context
        && !hit.trim().is_empty()
        && hit != primary
        && !search.contains(&primary)
    {
        secondary = Some(hit.to_owned());
    }
    (primary, secondary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_count_watermark_preserves_two_digits_then_caps() {
        assert_eq!(copy_count(2), "×2");
        assert_eq!(copy_count(99), "×99");
        assert_eq!(copy_count(100), "99+");
        assert_eq!(copy_count(u32::MAX), "99+");
    }
    use crate::{classify, store::Section};

    fn clip(body: &str) -> Item {
        Item {
            section: Section::Clipboard,
            id: "fixture".into(),
            kind: classify::classify(body).into(),
            title: classify::title(body),
            body: body.into(),
            groups: vec![],
            source: "Terminal".into(),
            updated: 0,
            pinned: true,
            enabled: true,
            copies: 7,
        }
    }

    #[test]
    fn automatic_titles_show_the_preview_once_without_source_or_type_filler() {
        let search = Matches::new("");
        for text in [
            "日程",
            "  cargo   test\r\n  --release  ",
            &"开发👩🏽‍💻".repeat(29),
        ] {
            let mut item = clip(text);
            assert_eq!(lines(&item, None, None, &search), (item.summary(), None));
            item.title.clear();
            item.source.clear();
            assert_eq!(lines(&item, None, None, &search), (item.summary(), None));
            assert_eq!(item.body, text);
        }
    }

    #[test]
    fn truncated_titles_keep_a_hit_beyond_the_title_and_literal_whitespace() {
        let mut item = clip(&format!("{}命中", "测试".repeat(40)));
        assert!(item.title.ends_with('…'));
        for title in [item.title.clone(), "测试测试...".into()] {
            item.title = title;
            assert_eq!(
                lines(&item, None, None, &Matches::new("命中")),
                (item.summary(), None)
            );
        }
        let spaced = clip("cargo   test");
        assert_eq!(
            lines(&spaced, None, None, &Matches::new("cargo   test")),
            (spaced.title.clone(), None)
        );
    }

    #[test]
    fn independent_notes_and_deep_matches_keep_a_second_line() {
        let mut item = clip("cargo test");
        item.title = "回归检查".into();
        assert_eq!(
            lines(&item, None, None, &Matches::new("")),
            (item.title.clone(), Some(item.summary()))
        );
        let hit = "…深处的结果";
        assert_eq!(
            lines(&item, None, Some(hit), &Matches::new("结果")),
            (item.title.clone(), Some(hit.into()))
        );
        item.title = item.body.clone();
        assert_eq!(
            lines(&item, None, Some("Terminal"), &Matches::new("term")),
            (item.title.clone(), Some("Terminal".into()))
        );
    }

    #[test]
    fn image_metadata_is_distinct_and_an_empty_projection_still_has_a_label() {
        let mut item = clip("");
        item.kind = "image".into();
        let search = Matches::new("");
        assert_eq!(lines(&item, None, None, &search), (ui("图片").into(), None));
        item.title = "设计稿".into();
        item.body = item.title.clone();
        assert_eq!(
            lines(&item, Some(2048), None, &search),
            (item.title.clone(), Some("PNG · 2 KB".to_owned()))
        );
    }

    #[test]
    fn partial_image_headers_never_display_zero_dimensions_or_the_thumbnail_size() {
        let mut item = clip("剪贴板图片");
        item.kind = "image".into();
        let blank = Matches::new("");
        for size in [None, Some((0, 22)), Some((48, 0))] {
            let info = crate::paged_list::ImagePreview {
                size,
                format: "JPEG",
                bytes: Some(1_572_864),
                ..Default::default()
            };
            assert_eq!(
                image_lines(&item, None, &blank, Some(&info)),
                (
                    ui("剪贴板图片").to_owned(),
                    Some("JPEG · 1.5 MB".to_owned())
                )
            );
        }
    }

    #[test]
    fn image_paths_only_show_the_filename_or_the_users_custom_title() {
        let path = r"C:\Desktop\Cover\画册封面.png";
        let mut item = clip(path);
        item.kind = "image".into();
        let search = Matches::new("");
        for title in [path, "画册封面.png", ""] {
            item.title = title.into();
            assert_eq!(
                lines(&item, None, None, &search),
                ("画册封面.png".into(), None)
            );
        }
        item.title = "书店提案".into();
        assert_eq!(
            lines(&item, None, None, &search),
            ("书店提案".into(), Some("画册封面.png".into()))
        );
        assert_eq!(
            lines(&item, None, None, &Matches::new("cover")),
            ("书店提案".into(), Some("Cover".into()))
        );
        assert_eq!(item.body, path);
    }

    #[test]
    fn generated_image_names_and_truncated_paths_stay_out_of_the_list() {
        let search = Matches::new("");
        for path in [
            r"C:\Users\Demo\AppData\Roaming\DingDong\Device Transfers\1798352195389572-1f6d1501-clipboard.png",
            "/Library/Application Support/DingDong/Clipboard Images/clipboard-1798352195389572.png",
        ] {
            let mut item = clip(path);
            item.kind = "image".into();
            let label = ui("剪贴板图片").to_owned();
            assert_eq!(lines(&item, None, None, &search), (label.clone(), None));
            item.title = path.rsplit(['/', '\\']).next().unwrap().into();
            assert_eq!(
                lines(&item, Some(350), None, &search),
                (label, Some("PNG · 350 B".into()))
            );
            item.title = "初稿".to_owned();
            assert_eq!(lines(&item, None, None, &search), ("初稿".into(), None));
            assert_eq!(item.body, path);
        }
    }

    #[test]
    fn only_app_managed_transfer_paths_strip_transport_ids() {
        for name in [
            "1798352195389572-1f6d1501-外景.jpg",
            "1798352195389-ab-c_D2-外景.jpg",
        ] {
            for (folder, expected) in [("Device Transfers", "外景.jpg"), ("Photos", name)] {
                let mut item = clip(&format!("/App/{folder}/{name}"));
                item.kind = "image".into();
                item.title = name.into();
                assert_eq!(
                    lines(&item, None, None, &Matches::new("")),
                    (expected.into(), None)
                );
            }
        }
        assert_eq!(transfer_name("1798352195389572-室内-外景.jpg"), None);
    }

    #[test]
    fn multiple_image_files_keep_the_count_and_filename_without_parent_paths() {
        let mut item = clip("/Design/one.png\n/Folder/two.jpg");
        item.kind = "image".into();
        item.title = "2 items · one.png".into();
        assert_eq!(
            lines(&item, None, None, &Matches::new("")),
            (
                "one.png".into(),
                Some(crate::locale::message("{count} 个文件", &[("count", "2")]))
            )
        );
        assert_eq!(
            lines(&item, None, None, &Matches::new("two")),
            ("one.png".into(), Some("two.jpg".into()))
        );
    }

    #[test]
    fn captured_and_transferred_images_use_actual_dimensions_not_generated_names() {
        let plain = Matches::new("");
        let info = crate::paged_list::ImagePreview {
            size: Some((1280, 720)),
            format: "PNG",
            bytes: Some(65536),
            ..Default::default()
        };
        for source in [
            "剪贴板图片",
            r"C:\App\Device Transfers\1798352195389572-1f6d1501-clipboard.png",
        ] {
            let mut item = clip(source);
            item.kind = "image".into();
            item.title = source.rsplit('\\').next().unwrap().to_owned();
            assert_eq!(
                image_lines(&item, None, &plain, Some(&info)),
                ("1280 × 720".into(), Some("PNG · 64 KB".into()))
            );
            item.title = "封面".into();
            assert_eq!(
                image_lines(&item, None, &plain, Some(&info)),
                ("封面".into(), Some("PNG · 1280 × 720 · 64 KB".into()))
            );
        }
        let mut item = clip("/Photos/Old/cover.jpg");
        item.kind = "image".into();
        assert_eq!(
            image_lines(&item, None, &Matches::new("Old"), Some(&info)).1,
            Some("Old".into())
        );
    }

    #[test]
    fn sensitive_rows_cannot_reveal_a_stale_title_preview_or_match() {
        let mut item = clip("fixture text");
        item.kind = "sensitive".into();
        assert_eq!(
            lines(&item, None, Some("fixture match"), &Matches::new("fixture")),
            (ui("敏感内容已隐藏").into(), None)
        );
    }
}
