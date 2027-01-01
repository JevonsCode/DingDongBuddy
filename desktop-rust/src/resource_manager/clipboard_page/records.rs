use super::*;
use crate::locale::ui;
use crate::workspace::clipboard_row;
use gpui_component::tooltip::Tooltip;
use ordering::ClipDrag;
#[derive(Clone, Copy)]
enum RowAction {
    Details,
    Copy,
    Pin,
    Title,
    Text,
    Archive,
    Prompt,
    Delete,
}
impl ClipboardWorkspace {
    fn run_action(&mut self, act: RowAction, item: &Item, w: &mut Window, c: &mut Context<Self>) {
        let modules = Modules::load(&self.store);
        if !modules.clipboard {
            return;
        }
        let page = match act {
            RowAction::Details => Page::ClipRecord(item.clone()),
            RowAction::Title => Page::ClipboardEdit(item.clone(), EditField::Title),
            RowAction::Text if item.kind != "sensitive" => {
                Page::ClipboardEdit(item.clone(), EditField::Text)
            }
            RowAction::Archive => Page::OrganizeClip(item.clone()),
            RowAction::Prompt if modules.library && item.kind != "sensitive" => {
                Page::SavePrompt(item.clone())
            }
            RowAction::Delete => Page::Delete(item.section, item.clone()),
            RowAction::Pin if !self.category.is_empty() => {
                match self.store.change_clipboard_card(
                    item,
                    crate::store::clipboard_edit::CardChange::TogglePin,
                ) {
                    Ok(()) => {
                        self.reload(false, c);
                        let _ = self.owner.update(c, |o, c| o.reload(c));
                    }
                    Err(e) => self.notice = e.to_string(),
                }
                c.notify();
                return;
            }
            RowAction::Copy => {
                match crate::clipboard::restore(&self.store, item, w, c, false) {
                    Ok(()) => self.notice = crate::locale::ui("已复制").into(),
                    Err(e) => self.notice = e.to_string(),
                }
                c.notify();
                return;
            }
            _ => return,
        };
        self.open(page, w, c);
    }
    pub(super) fn clip_row(
        &mut self,
        index: usize,
        item: std::sync::Arc<Item>,
        p: Palette,
        c: &mut Context<Self>,
    ) -> AnyElement {
        let key = ClipboardKey::from_item(&item);
        let opened = item.clone();
        let active = self
            .active
            .as_ref()
            .is_some_and(|(_, selected)| selected == &key);
        let selected = self.marked.contains_key(&key);
        let archive_view = !self.category.is_empty();
        let may_drag = archive_view && ordering::allowed(&self.filters());
        let dest = key.clone();
        let check_key = key.clone();
        let menu_key = key.clone();
        let drag = ClipDrag {
            key,
            group: self.category.clone(),
            view: c.entity_id(),
        };
        let search = Matches::new(&self.search);
        let list = self.list.read(c);
        let card = list.clipboard_details(index, &item);
        let (title, detail) = if item.kind == "sensitive" {
            (
                crate::classify::private_card_label(&item.title).to_owned(),
                None,
            )
        } else {
            clipboard_row::lines(
                &item,
                card.and_then(|v| v.png_bytes),
                list.context(index),
                &search,
            )
        };
        let thumbnail = list.image_preview(&item).and_then(|v| v.image.clone());
        let category = data::rule_for(
            &item.kind,
            &self.rules,
            self.custom_rules,
            card.and_then(|v| v.rule_id.as_deref()),
        );
        let groups = card
            .and_then(|card| card.archive_groups.as_deref())
            .map(str::to_owned)
            .unwrap_or_else(|| item.groups.join(" · "));
        let kind = ui(kind_name(&item.kind));
        let copies = item.copies;
        let (tint, fill) = if category == ui("未分类") {
            (p.sub, p.divider)
        } else {
            (p.accent, p.selection)
        };
        let mark = widgets::selection_button(("manager-clip-mark", index), selected, p).on_click(
            c.listener(move |s, event: &ClickEvent, w, c| {
                c.stop_propagation();
                s.active = Some((index, check_key.clone()));
                if matches!(event, ClickEvent::Mouse(_)) {
                    w.focus(&s.focus);
                }
                s.toggle(&check_key, c);
            }),
        );
        let may_edit = item.kind != "sensitive";
        let may_save = self.allow_save_prompt && may_edit;
        let owner = c.weak_entity();
        let list_focus = self.focus.clone();
        widgets::list_row(
            self.row_hints.row_id("manager-clip-row", index),
            active,
            selected,
            p.field,
            p,
        )
        .px(px(5.))
        .gap(px(9.))
        .on_mouse_down(
            MouseButton::Right,
            c.listener(move |s, _, w, c| {
                s.row_hints.dismiss(index);
                s.active = Some((index, menu_key.clone()));
                w.focus(&s.focus);
                c.notify();
            }),
        )
        .on_click(c.listener(move |s, _, w, c| {
            s.active = Some((index, ClipboardKey::from_item(&opened)));
            w.focus(&s.focus);
            s.open(Page::ClipRecord((*opened).clone()), w, c);
        }))
        .when(may_drag, |v| {
            v.drag_over::<ClipDrag>(move |d, _, _, _| d.border_t_2().border_color(rgb(p.accent)))
                .on_drop(
                    c.listener(move |s, drag: &ClipDrag, _, c| s.move_item(drag, dest.clone(), c)),
                )
        })
        .child(mark)
        .when(may_drag, |v| {
            v.child(
                row()
                    .id(("manager-clip-grip", index))
                    .w(px(19.))
                    .h_full()
                    .justify_center()
                    .flex_shrink_0()
                    .cursor_grab()
                    .tooltip(|w, c| {
                        gpui_component::tooltip::Tooltip::new(crate::locale::ui("调整顺序"))
                            .build(w, c)
                    })
                    .on_drag(drag, |d, _, _, c| {
                        c.stop_propagation();
                        c.new(|_| d.clone())
                    })
                    .child(label("⠿", 16., p.sub)),
            )
        })
        .when(thumbnail.is_none(), |v| {
            v.child(
                row()
                    .size(px(clipboard_row::ICON_SIZE))
                    .rounded(px(9.))
                    .justify_center()
                    .flex_shrink_0()
                    .bg(rgb(p.field))
                    .child(icon(kind_icon(&item.kind), p.sub, 18.)),
            )
        })
        .when_some(thumbnail, |v, image| {
            v.child(clipboard_row::picture(image, p))
        })
        .child(
            column()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(
                    search
                        .line(title, 14., p.ink, p)
                        .line_clamp(1)
                        .text_ellipsis(),
                )
                .when_some(detail, |v, text| {
                    v.child(
                        search
                            .line(text, 12., p.sub, p)
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                }),
        )
        .when(!groups.is_empty(), |v| {
            v.child(
                div()
                    .id(("manager-clip-groups", index))
                    .max_w(px(102.))
                    .overflow_hidden()
                    .child(tag(groups.clone(), p.sub, p.divider))
                    .tooltip(move |w, c| Tooltip::new(groups.clone()).build(w, c)),
            )
        })
        .child(
            column()
                .id(("manager-clip-category", index))
                .w(px(if crate::locale::language_code() == "es" {
                    118.
                } else {
                    96.
                }))
                .flex_shrink_0()
                .items_start()
                .gap(px(3.))
                .overflow_hidden()
                .when(category != kind, |v| {
                    v.child(tag(category.clone(), tint, fill))
                })
                .child(
                    label(kind, 12., p.sub)
                        .pl(px(7.))
                        .line_clamp(1)
                        .text_ellipsis(),
                )
                .tooltip(move |w, c| {
                    let text = if category == kind {
                        category.clone()
                    } else {
                        format!("{category} · {kind}")
                    };
                    Tooltip::new(text).build(w, c)
                }),
        )
        .child(
            row()
                .w(px(48.))
                .flex_shrink_0()
                .justify_center()
                .when(copies > 1, |v| {
                    v.child(
                        label(clipboard_row::copy_count(copies), 20., p.accent)
                            .font_weight(FontWeight::BOLD)
                            .opacity(if p.dark { 0.8 } else { 0.62 })
                            .whitespace_nowrap()
                            .id(("manager-clip-count", index))
                            .tooltip(move |w, c| {
                                Tooltip::new(format!("{} · {copies}", ui("复制次数"))).build(w, c)
                            }),
                    )
                }),
        )
        .child(
            label(item.clock(), 12., p.sub)
                .w(px(88.))
                .flex_shrink_0()
                .text_right()
                .line_clamp(1)
                .text_ellipsis(),
        )
        .when(archive_view && item.pinned, |v| {
            v.child(clipboard_row::manager_pin(index, p))
        })
        .context_menu(move |mut menu, _, _| {
            menu = menu
                .action_context(list_focus.clone())
                .min_w(px(174.))
                .max_h(px(360.))
                .scrollable(true);
            for (name, glyph, action, visible) in [
                ("详情", "eye", RowAction::Details, true),
                ("复制", "copy", RowAction::Copy, true),
                (
                    if item.pinned {
                        "取消置顶"
                    } else {
                        "置顶"
                    },
                    "pin",
                    RowAction::Pin,
                    archive_view,
                ),
                (
                    if item.title.is_empty() {
                        "添加标题"
                    } else {
                        "编辑标题"
                    },
                    "add_title",
                    RowAction::Title,
                    true,
                ),
                ("编辑文本", "edit", RowAction::Text, may_edit),
                ("归档", "archive", RowAction::Archive, true),
                ("存为 Prompt", "prompt", RowAction::Prompt, may_save),
                ("删除", "delete", RowAction::Delete, true),
            ] {
                if visible {
                    let owner = owner.clone();
                    let item = item.clone();
                    if matches!(action, RowAction::Title | RowAction::Delete) {
                        menu = menu.separator();
                    }
                    menu = menu.item(widgets::menu_action(name, glyph, p).on_click(
                        move |_, w, c| {
                            let _ = owner.update(c, |s, c| s.run_action(action, &item, w, c));
                        },
                    ));
                }
            }
            menu
        })
        .into_any_element()
    }
}
