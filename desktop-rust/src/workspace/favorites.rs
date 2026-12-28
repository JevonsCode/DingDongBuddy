//! A copy shortcut, separate from the virtual list and its numbered rows.
use super::*;
use crate::locale::ui;
use std::cmp::Reverse;

fn recent_pins<'a>(rows: impl Iterator<Item = &'a Item>) -> Vec<&'a Item> {
    // The unfiltered history orders pins first, with optional manual ordering.
    // Compare timestamps within the cached prefix, never fetch or reshape a page.
    let mut pins = rows
        .take_while(|item| item.pinned)
        .filter(|item| {
            item.section == Section::Clipboard
                && matches!(
                    item.kind.as_str(),
                    "text"
                        | "url"
                        | "email"
                        | "code"
                        | "json"
                        | "command"
                        | "file"
                        | "path"
                        | "image"
                )
                && crate::classify::private_title(&item.title).is_none()
                && crate::classify::private_title(&item.body).is_none()
        })
        .collect::<Vec<_>>();
    pins.sort_by_key(|item| Reverse(item.updated));
    pins.truncate(2);
    pins
}

fn caption(item: &Item) -> String {
    let text = match item.kind.as_str() {
        "image" => clipboard_row::lines(item, None, None, &Matches::new("")).0,
        "file" | "path" => item
            .body
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned(),
        // Show the useful destination, keeping query values and credentials
        // out of a shortcut that remains visible while the list scrolls.
        "url" => url::Url::parse(item.body.trim())
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default(),
        _ => item.summary(),
    };
    if text.is_empty() {
        ui(kind_name(&item.kind)).to_owned()
    } else {
        text
    }
}

impl Workspace {
    pub(super) fn favorite_strip(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.tab != 2
            || self.current_composer().is_some()
            || self.filters_open
            || self.has_history_filter()
            || !self.query.is_empty()
        {
            return None;
        }
        let data = self.content.read(cx);
        if data.loading || data.error.is_some() || data.len == 0 {
            return None;
        }
        // Keep shortcuts in the same toolbar slot as the count. Only pins
        // already outside the viewport can occupy it. No list offset changes.
        let offset = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let first = ((offset / self.list_stride()).floor() as usize).min(data.len);
        let pins = recent_pins((0..first).map_while(|ix| data.get(ix)));
        if pins.is_empty() {
            return None;
        }
        let mut strip =
            row()
                .flex_1()
                .min_w_0()
                .h(px(30.))
                .when(!self.status.monitoring.get(), |v| {
                    v.child(
                        label("已暂停", 12., p.dim)
                            .px(px(5.))
                            .flex_shrink_0()
                            .whitespace_nowrap(),
                    )
                });
        for (index, item) in pins.into_iter().enumerate() {
            if index > 0 {
                strip = strip.child(
                    div()
                        .w(px(1.))
                        .h(px(18.))
                        .flex_shrink_0()
                        .bg(rgb(p.divider)),
                );
            }
            let target = item.clone();
            let menu = item.clone();
            let owner = cx.weak_entity();
            let copied = self.just_copied(item);
            let tip = format!("{} · {} · {}", ui("已固定"), item.clock(), ui("复制"));
            strip = strip.child(
                row()
                    .id(SharedString::from(format!("favorite-{}", item.id)))
                    .flex_1()
                    .min_w_0()
                    .h(px(30.))
                    .px(px(5.))
                    .gap(px(4.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.field)))
                    .tooltip(move |w, c| {
                        let tip = tip.clone();
                        gpui_component::tooltip::Tooltip::element(move |_, _| tip.clone())
                            .build(w, c)
                    })
                    .child(
                        label(caption(item), 13., p.ink)
                            .font_weight(FontWeight::NORMAL)
                            .min_w_0()
                            .flex_1()
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .child(if copied {
                        icon("circle-check", p.success, 15.)
                    } else {
                        icon("pin", p.marker(), 13.)
                    })
                    .on_click(cx.listener(move |s, _, w, c| {
                        c.stop_propagation();
                        // Ordinary copy selects the row. A shortcut can point well
                        // above the viewport, so keep the history keyboard target.
                        let previous = (s.selected.clone(), s.keyboard_selection);
                        s.write_item(&target, w, Transfer::Copy, c);
                        (s.selected, s.keyboard_selection) = previous;
                    }))
                    .context_menu(move |popup, _, c| commands::menu_for(popup, &menu, &owner, c)),
            );
        }
        Some(strip)
    }
}

#[cfg(test)]
mod tests {
    use super::{Item, Section, caption, recent_pins};

    fn pin(id: &str, updated: i64) -> Item {
        Item {
            section: Section::Clipboard,
            id: id.into(),
            kind: "text".into(),
            title: "自定义标题".into(),
            body: "第一行\n  第二行".into(),
            groups: vec![],
            source: String::new(),
            updated,
            pinned: true,
            enabled: true,
            copies: 1,
        }
    }

    #[test]
    fn shortcuts_show_two_latest_safe_pins_without_reordering_history() {
        let mut data = [
            pin("old", 1),
            pin("second", 3),
            pin("first", 5),
            pin("plain", 6),
        ];
        data[3].pinned = false;
        let pins = recent_pins(data.iter());
        assert_eq!(
            pins.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert_eq!(data[0].id, "old");
        assert_eq!(caption(pins[0]), "第一行 第二行");
    }

    #[test]
    fn private_and_non_clipboard_items_never_become_shortcuts() {
        let mut data = [pin("private", 1), pin("secret", 2), pin("resource", 3)];
        data[0].kind = "sensitive".into();
        data[1].body = "API_KEY=synthetic_secret_value".into();
        data[2].section = Section::Library;
        assert!(recent_pins(data.iter()).is_empty());
    }

    #[test]
    fn shortcut_omits_file_directories_and_url_credentials() {
        let mut entry = pin("one", 1);
        entry.kind = "file".into();
        entry.body = r"C:\Users\Demo\Budget.xlsx".into();
        assert_eq!(caption(&entry), "Budget.xlsx");
        entry.kind = "url".into();
        entry.body = "https://demo@docs.example/path?session=value".into();
        assert_eq!(caption(&entry), "docs.example");
    }
}
