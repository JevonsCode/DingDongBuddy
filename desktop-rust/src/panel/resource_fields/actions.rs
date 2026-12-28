use super::super::{EditorReset, Page, Panel};
use crate::{
    bridge::library_api,
    design::{Palette, button, column, label, row},
};
use anyhow::{Context as _, Result, ensure};
use gpui::{prelude::*, *};
impl Panel {
    pub(in crate::panel) fn reset_resource(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let mut target = self.page.clone();
        let refreshed: Result<()> = (|| {
            if let Page::Edit(i) = &mut target {
                let doc =
                    library_api::document::get(&self.store.db, &i.id)?.context("资源已被移除")?;
                ensure!(doc["type"] == i.kind, "资源类型已改变，请重新打开");
                i.body = doc["content"].as_str().context("缺少资源正文")?.into();
                i.title = doc["title"].as_str().context("缺少资源标题")?.into();
                i.pinned = doc["pinned"].as_bool().unwrap_or(false);
                i.enabled = doc["enabled"].as_bool().unwrap_or(true);
                if let Some(source) = doc["source"].as_str() {
                    i.source = source.into();
                }
            }
            Ok(())
        })();
        if let Err(e) = refreshed {
            self.error = e.to_string();
            c.notify();
            return;
        }
        if self.embedded_editor {
            self.replace(target, w, c);
            c.emit(EditorReset);
        } else {
            self.request_replace(target, w, c);
        }
        c.notify();
    }
    pub(in crate::panel) fn review_removal(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let (Page::Edit(item), Some(form)) = (&self.page, &mut self.form) else {
            return;
        };
        w.focus(&self.focus);
        match crate::resource_manager::Removal::review(&self.store, vec![item.id.clone()]) {
            Ok(review) => {
                form.confirm_remove = Some(review);
                self.error.clear();
            }
            Err(e) => self.error = e.to_string(),
        }
        c.notify();
    }

    pub(in crate::panel) fn remove_resource(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let (Page::Edit(item), Some(form)) = (&self.page, &mut self.form) else {
            return;
        };
        let Some(review) = form.confirm_remove.take() else {
            return;
        };
        w.focus(&self.focus);
        match review
            .verify(&self.store)
            .and_then(|_| library_api::remove_editor_resource(&self.store, &item.id))
        {
            Ok(()) => {
                self.changed(c);
                self.exit_editor(true, w, c);
            }
            Err(e) => {
                self.error = e.to_string();
                c.notify();
            }
        }
    }
    pub(in crate::panel) fn delete_prompt(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let Some(review) = self.form.as_ref().and_then(|f| f.confirm_remove.as_ref()) else {
            return div().into_any_element();
        };
        let dirty = self
            .dialog
            .baseline
            .as_deref()
            .is_some_and(|before| self.editor_signature(c).as_ref() != Some(before));
        column()
            .size_full()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                column()
                    .w(px(390.))
                    .max_w_full()
                    .flex_shrink_0()
                    .p(px(18.))
                    .rounded(px(14.))
                    .gap(px(10.))
                    .bg(rgb(p.surface))
                    .border_1()
                    .border_color(rgb(p.border))
                    .child(label("删除这条资源？", 17., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        label(review.title().unwrap_or_default().to_owned(), 14., p.ink)
                            .w_full()
                            .flex_shrink_0()
                            .line_clamp(2)
                            .text_ellipsis(),
                    )
                    .when_some(review.effects(), |v, effects| {
                        v.child(
                            label(effects, 13., p.sub)
                                .w_full()
                                .flex_shrink_0()
                                .line_height(px(19.)),
                        )
                    })
                    .when(dirty, |v| {
                        v.child(
                            label("未保存的更改也会丢失。", 13., p.danger)
                                .w_full()
                                .flex_shrink_0(),
                        )
                    })
                    .child(
                        row()
                            .justify_end()
                            .gap(px(7.))
                            .child(button(
                                "cancel-resource-removal",
                                "取消",
                                false,
                                p,
                                c.listener(|s, _, w, c| {
                                    w.focus(&s.focus);
                                    if let Some(f) = &mut s.form {
                                        f.confirm_remove = None;
                                    }
                                    c.notify();
                                }),
                            ))
                            .child(button(
                                "confirm-resource-removal",
                                "删除",
                                true,
                                p.destructive(),
                                c.listener(|s, _, w, c| s.remove_resource(w, c)),
                            )),
                    ),
            )
            .into_any_element()
    }
}
