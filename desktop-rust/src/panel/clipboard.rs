use super::*;
use crate::locale::ui;
use gpui_component::input::InputEvent;

mod preview;
mod record;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct State {
    pub(super) record: Option<crate::resource_manager::ClipRecord>,
    pub(super) scroll: ScrollHandle,
    library_review: Option<crate::resource_manager::Removal>,
    preview: Option<Entity<InputState>>,
    copied: Option<std::time::Instant>,
    code: Option<Arc<qrcode::QrCode>>,
    show_qr: bool,
}

impl Page {
    fn previews_item(&self, item: &Item) -> bool {
        matches!(self, Self::Detail(preview) | Self::ClipRecord(preview) if preview.id == item.id && preview.section == item.section)
    }

    fn preview_text(&self) -> Option<&str> {
        match self {
            Self::Detail(i) if !matches!(i.kind.as_str(), "image" | "sensitive" | "mcp") => {
                Some(&i.body)
            }
            _ => None,
        }
    }

    pub(crate) fn requires_hidden_body(&self) -> bool {
        matches!(
            self,
            Self::ClipboardEdit(i, EditField::Text) | Self::SavePrompt(i) | Self::OrganizeClip(i)
                if i.kind == "sensitive"
        )
    }
}

fn preview_code(store: &Store, item: &Item) -> Option<Arc<qrcode::QrCode>> {
    // Upper bound even for an all-numeric symbol. Let the encoder check
    // actual capacity at correction level M, preserving every original byte.
    const MAX: usize = 7089;
    let hidden;
    let text = match item.kind.as_str() {
        "file" | "file-url" | "image" | "mcp" => return None,
        "sensitive" => {
            hidden = store.protected_qr_text(item, MAX).ok()??;
            &hidden
        }
        _ => &item.body,
    };
    if text.len() > MAX || text.trim().is_empty() {
        return None;
    }
    qrcode::QrCode::new(text.as_bytes()).ok().map(Arc::new)
}

impl Panel {
    pub(crate) fn previews_item(&self, item: &Item) -> bool {
        self.page.previews_item(item)
    }

    pub(super) fn bind_clipboard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Page::Delete(Section::Library, item) = &self.page {
            match crate::resource_manager::Removal::for_card(&self.store, item) {
                Ok(review) => self.clip_state.library_review = Some(review),
                Err(e) => {
                    self.error = crate::locale::search_term(&e.to_string())
                        .unwrap_or(&e.to_string())
                        .to_owned()
                }
            }
        }
        if let Page::Detail(item) = &self.page {
            self.clip_state.code = preview_code(&self.store, item);
        }
        let text = if let Page::ClipRecord(item) = &self.page {
            match crate::resource_manager::ClipRecord::load(&self.store, item) {
                Ok((record, text)) => {
                    self.clip_state.record = Some(record);
                    text
                }
                Err(_) => {
                    self.error = ui("条目已变化，请重新选择").into();
                    None
                }
            }
        } else {
            self.page.preview_text().map(str::to_owned)
        };
        if let Some(text) = text {
            self.clip_state.preview =
                Some(cx.new(|c| InputState::new(w, c).multi_line(true).default_value(text)));
        }
        if matches!(self.page, Page::Share(_))
            && let Some(devices) = &self.device_screen
        {
            cx.subscribe_in(
                devices,
                w,
                |s, _, _: &crate::device_panel::ManageDevices, w, c| {
                    s.present(Page::Devices, w, c);
                },
            )
            .detach();
        }
        if let Some(edit) = &self.clip_edit {
            cx.subscribe_in(edit, w, |s, _, event, w, c| {
                use crate::clip_edit_panel::Action;
                match event {
                    Action::Cancel => s.request_close(w, c),
                    Action::Save => s.save_clip(false, w, c),
                }
            })
            .detach();
        }
        if let Some(input) = self.clip_input.as_ref().or(self.group_input.as_ref()) {
            cx.subscribe_in(input, w, |s, _, e: &InputEvent, w, c| match e {
                InputEvent::PressEnter { .. }
                    if !s.dialog.confirming()
                        && matches!(
                            s.page,
                            Page::ClipboardEdit(_, EditField::Title) | Page::Group(_)
                        ) =>
                {
                    s.save_clip(false, w, c);
                }
                InputEvent::Change if !s.error.is_empty() => {
                    s.error.clear();
                    c.notify();
                }
                _ => {}
            })
            .detach();
        }
    }

    pub(super) fn save_clip(&mut self, confirmed: bool, w: &mut Window, cx: &mut Context<Self>) {
        let result = match &self.page {
            Page::ClipboardEdit(item, field) => {
                let Some(input) = &self.clip_input else {
                    return;
                };
                let original = match field {
                    EditField::Title => &item.title,
                    EditField::Text => &item.body,
                };
                let value = input.read(cx).value();
                if value.as_ref() == original.as_str() {
                    w.remove_window();
                    return;
                }
                self.store.edit_clipboard(item, *field, original, &value)
            }
            Page::Group(item) => {
                let Some(field) = &self.group_input else {
                    return;
                };
                let groups = store::tags(&field.read(cx).value());
                if !confirmed && !item.groups.is_empty() && groups.is_empty() {
                    self.confirm_archive_removal(w, cx);
                    return;
                }
                self.store.assign_groups(item, &groups)
            }
            Page::OrganizeClip(_) => {
                let Some(edit) = &self.clip_edit else { return };
                if !confirmed && edit.read(cx).removes_archive(cx) {
                    self.confirm_archive_removal(w, cx);
                    return;
                }
                edit.read(cx).save(cx)
            }
            _ => return,
        };
        self.finish_clip(result, w, cx)
    }

    pub(super) fn finish_clip(
        &mut self,
        result: anyhow::Result<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                if let Page::ClipboardEdit(item, _)
                | Page::OrganizeClip(item)
                | Page::Group(item)
                | Page::Delete(_, item) = &self.page
                {
                    let _ = self
                        .owner
                        .update(cx, |owner, c| owner.close_item_detail(item, c));
                }
                self.changed(cx);
                w.remove_window();
            }
            Err(e) => {
                let message = e.to_string();
                self.error = crate::locale::search_term(&message)
                    .unwrap_or(&message)
                    .to_owned();
                cx.notify();
            }
        }
    }

    fn clip_buttons(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        row()
            .w_full()
            .flex_none()
            .justify_end()
            .gap(px(8.))
            .child(button(
                "cancel-clip-edit",
                "取消",
                false,
                p,
                cx.listener(|s, _, w, c| s.request_close(w, c)),
            ))
            .child(button(
                "save-clip-edit",
                "保存",
                true,
                p,
                cx.listener(|s, _, w, c| s.save_clip(false, w, c)),
            ))
    }

    pub(super) fn clipboard_editor(
        &self,
        field: EditField,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self
            .clip_input
            .as_ref()
            .expect("clipboard input initialized");
        let multi = field == EditField::Text;
        column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(12.))
            .child(
                div().flex_1().min_h_0().child(
                    Input::new(input)
                        .text_size(px(14.))
                        .when(multi, |v| v.h_full()),
                ),
            )
            .child(self.clip_buttons(p, cx))
            .into_any_element()
    }

    pub(super) fn group_dialog(
        &self,
        item: &Item,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let field = self.group_input.as_ref().expect("group input initialized");
        column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(9.))
                    .child(kind_tile(&item.kind, p, 32.))
                    .child(
                        label(visible_title(item), 14., p.ink)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    ),
            )
            .child(div().w_full().child(Input::new(field)))
            .child(label(
                if item.groups.is_empty() {
                    "多个分组用逗号分隔"
                } else {
                    "多个分组用逗号分隔。清空分组会删除存档。"
                },
                12.,
                p.sub,
            ))
            .child(div().flex_1())
            .child(self.clip_buttons(p, cx))
            .into_any_element()
    }

    pub(super) fn delete_dialog(
        &self,
        item: &Item,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(10.))
            .child(
                row()
                    .w_full()
                    .gap(px(10.))
                    .child(kind_tile(&item.kind, p, 34.))
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .gap(px(3.))
                            .child(
                                label(visible_title(item), 14., p.ink)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate(),
                            )
                            .child(label("已删除的记录无法恢复。", 12., p.sub))
                            .when_some(
                                self.clip_state
                                    .library_review
                                    .as_ref()
                                    .and_then(|r| r.effects()),
                                |v, text| v.child(label(text, 12., p.sub).line_height(px(18.))),
                            ),
                    ),
            )
            .child(div().flex_1())
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("cancel", "取消", false, p, |_, w, _| {
                        w.remove_window()
                    }))
                    .when(
                        item.section != Section::Library
                            || self.clip_state.library_review.is_some(),
                        |v| {
                            v.child(button(
                                "confirm",
                                "删除",
                                true,
                                p.destructive(),
                                cx.listener(|s, _, w, c| {
                                    let Page::Delete(section, item) = &s.page else {
                                        return;
                                    };
                                    if *section == Section::Library {
                                        if let Some(review) = s.clip_state.library_review.clone() {
                                            s.run_removal(review, w, c);
                                        }
                                        return;
                                    }
                                    let result = s.store.change_clipboard_card(
                                        item,
                                        store::clipboard_edit::CardChange::Delete,
                                    );
                                    s.finish_clip(result, w, c)
                                }),
                            ))
                        },
                    ),
            )
            .into_any_element()
    }
}

fn visible_title(item: &Item) -> String {
    if item.kind == "sensitive" {
        ui("敏感内容已隐藏").into()
    } else if item.title.trim().is_empty() {
        ui(kind_name(&item.kind)).into()
    } else {
        item.title.clone()
    }
}
