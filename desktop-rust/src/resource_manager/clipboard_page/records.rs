use super::*;
use crate::workspace::clipboard_row;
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
        let page = match act {
            RowAction::Details => Page::Detail(item.clone()),
            RowAction::Title => Page::ClipboardEdit(item.clone(), EditField::Title),
            RowAction::Text if item.kind != "sensitive" => {
                Page::ClipboardEdit(item.clone(), EditField::Text)
            }
            RowAction::Archive => Page::OrganizeClip(item.clone()),
            RowAction::Prompt if self.allow_save_prompt && item.kind != "sensitive" => {
                Page::SavePrompt(item.clone())
            }
            RowAction::Delete => Page::Delete(item.section, item.clone()),
            RowAction::Pin if !self.category.is_empty() => {
                match self.store.flip(item.section, &item.id) {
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
        item: Item,
        p: Palette,
        c: &mut Context<Self>,
    ) -> AnyElement {
        let key = ClipboardKey::from_item(&item);
        let opened = item.clone();
        let active = self.active == Some(index);
        let selected = self.marked.contains(&key);
        let archive_view = !self.category.is_empty();
        let may_drag = archive_view && ordering::allowed(&self.filters());
        let dest = key.clone();
        let check_key = key.clone();
        let drag = ClipDrag {
            key,
            group: self.category.clone(),
            view: c.entity_id(),
        };
        let search = Matches::new(&self.search);
        let list = self.list.read(c);
        let (title, detail) = if item.kind == "sensitive" {
            (
                crate::classify::private_card_label(&item.title).to_owned(),
                None,
            )
        } else {
            clipboard_row::lines(
                &item,
                list.card_details(index, &item.id).and_then(|v| v.png_bytes),
                list.context(index),
                &search,
            )
        };
        let thumbnail = list.image_preview(&item).and_then(|v| v.image.clone());
        let category = self.row_data(&item);
        let timestamp = chrono::DateTime::from_timestamp_millis(item.updated)
            .map(|s| {
                s.with_timezone(&chrono::Local)
                    .format("%m/%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let mark = row()
            .id(("manager-clip-mark", index))
            .w(px(32.))
            .h_full()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .on_click(c.listener(move |s, _, w, c| {
                c.stop_propagation();
                s.active = Some(index);
                w.focus(&s.focus);
                s.toggle(&check_key, c);
            }))
            .child(check_mark(selected, p));
        let may_edit = item.kind != "sensitive";
        let may_save = self.allow_save_prompt && may_edit;
        let owner = c.weak_entity();
        row()
            .id(("manager-clip-row", index))
            .w_full()
            .h(px(widgets::ROW_HEIGHT))
            .px(px(6.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(if active { p.accent } else { p.divider }))
            .bg(rgb(if selected { p.selection } else { p.surface }))
            .cursor_pointer()
            .hover(move |v| v.bg(rgb(if selected { p.selection } else { p.field })))
            .on_click(c.listener(move |s, _, w, c| {
                s.active = Some(index);
                w.focus(&s.focus);
                s.open(Page::Detail(opened.clone()), w, c);
            }))
            .when(may_drag, |v| {
                v.drag_over::<ClipDrag>(move |d, _, _, _| {
                    d.border_t_2().border_color(rgb(p.accent))
                })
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
            .when(!item.groups.is_empty(), |v| {
                v.child(div().max_w(px(116.)).overflow_hidden().child(tag(
                    item.groups.join(" · "),
                    p.sub,
                    p.field,
                )))
            })
            .child(
                label(category, 12., p.sub)
                    .w(px(90.))
                    .line_clamp(1)
                    .text_ellipsis(),
            )
            .child(
                row()
                    .w(px(48.))
                    .justify_center()
                    .when(item.copies > 1, |v| {
                        v.child(label(format!("×{}", item.copies), 12., p.sub))
                    }),
            )
            .child(
                label(timestamp, 12., p.sub)
                    .w(px(86.))
                    .text_right()
                    .line_clamp(1)
                    .text_ellipsis(),
            )
            .when(archive_view && item.pinned, |v| {
                v.child(icon("pin", p.accent, 15.))
            })
            .context_menu(move |mut menu, _, _| {
                for (name, action, visible) in [
                    ("详情", RowAction::Details, true),
                    ("复制", RowAction::Copy, true),
                    (
                        if item.pinned {
                            "取消置顶"
                        } else {
                            "置顶"
                        },
                        RowAction::Pin,
                        archive_view,
                    ),
                    (
                        if item.title.is_empty() {
                            "添加标题"
                        } else {
                            "编辑标题"
                        },
                        RowAction::Title,
                        true,
                    ),
                    ("编辑文本", RowAction::Text, may_edit),
                    ("归档", RowAction::Archive, true),
                    ("存为 Prompt", RowAction::Prompt, may_save),
                    ("删除", RowAction::Delete, true),
                ] {
                    if visible {
                        let owner = owner.clone();
                        let item = item.clone();
                        menu = menu.item(PopupMenuItem::new(crate::locale::ui(name)).on_click(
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
