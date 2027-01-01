//! Clipboard archive actions shared by the strip and the manager.
use crate::{
    design::*,
    locale::{message, ui},
    store::{Store, clip_groups::GroupReview},
    workspace::Workspace,
};
use gpui::{prelude::*, *};
use gpui_component::{
    Root, WindowExt as _,
    input::{Input, InputEvent, InputState},
    menu::{PopupMenu, PopupMenuItem},
};
use std::{path::PathBuf, sync::Arc};

/// Keep the dialog outside the underlying page's key and modifier handlers.
pub(crate) fn with_dialog(page: impl IntoElement, w: &mut Window, c: &mut App) -> AnyElement {
    let Some(layer) = Root::render_dialog_layer(w, c) else {
        return page.into_any_element();
    };
    div()
        .size_full()
        .relative()
        .child(page)
        .child(layer)
        .into_any_element()
}

pub(crate) fn menu(
    mut menu: PopupMenu,
    name: &str,
    owner: &WeakEntity<Workspace>,
    p: Palette,
) -> PopupMenu {
    for (title, glyph, rename) in [("重命名分组", "edit", true), ("删除分组", "delete", false)]
    {
        let owner = owner.clone();
        let name = name.to_owned();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| {
                let tint = if rename { p.ink } else { p.danger };
                row()
                    .gap(px(8.))
                    .child(icon(glyph, tint, 15.))
                    .child(label(title, 13., tint).whitespace_nowrap())
            })
            .on_click(move |_, w, c| {
                let owner = owner.clone();
                let name = name.clone();
                // PopupMenu restores focus on dismissal. Open the input afterwards.
                w.defer(c, move |w, c| Editor::open(owner, name, rename, w, c));
            }),
        );
    }
    menu
}

enum Operation {
    Rename(String),
    Review,
    Delete(Arc<GroupReview>),
}

struct Editor {
    owner: WeakEntity<Workspace>,
    dir: PathBuf,
    appearance: Appearance,
    name: String,
    focus: FocusHandle,
    input: Option<Entity<InputState>>,
    review: Option<Arc<GroupReview>>,
    busy: bool,
    error: String,
}

impl Editor {
    fn open(owner: WeakEntity<Workspace>, name: String, rename: bool, w: &mut Window, c: &mut App) {
        let Some(workspace) = owner.upgrade() else {
            return;
        };
        if w.has_active_dialog(c) || !workspace.read(c).status.clipboard_mode.modules().clipboard {
            return;
        }
        let dir = workspace.read(c).store.dir.clone();
        let appearance = workspace.read(c).theme.clone();
        let editor = c.new(|c: &mut Context<Self>| {
            let input = rename.then(|| {
                let field = c.new(|c| {
                    let mut field = InputState::new(w, c).placeholder(ui("分组名称"));
                    field.set_value(name.clone(), w, c);
                    field
                });
                c.subscribe_in(&field, w, |s, _, event: &InputEvent, w, c| match event {
                    InputEvent::PressEnter { .. } => s.submit(w, c),
                    InputEvent::Change => {
                        s.error.clear();
                        c.notify();
                    }
                    _ => {}
                })
                .detach();
                field
            });
            Self {
                owner,
                dir,
                appearance,
                name,
                focus: c.focus_handle(),
                input,
                review: None,
                busy: false,
                error: String::new(),
            }
        });
        let child = editor.clone();
        w.open_dialog(c, move |dialog, w, c| {
            let p = child.read(c).appearance.colors(w);
            let size = w.viewport_size();
            dialog
                .width((size.width - px(28.)).min(px(396.)))
                .margin_top(((size.height - px(260.)) / 2.).max(px(0.)))
                .rounded(px(18.))
                .p(px(18.))
                .bg(rgb(p.surface))
                .border_color(rgb(p.border))
                .keyboard(false)
                .overlay_closable(false)
                .close_button(false)
                .child(child.clone())
        });
        editor.update(c, |s, c| {
            if let Some(field) = &s.input {
                field.update(c, |f, c| f.focus(w, c));
            } else {
                w.focus(&s.focus);
                s.run(Operation::Review, w, c);
            }
        });
        w.refresh();
    }

    fn submit(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(field) = &self.input {
            let value = field.read(c).value().trim().to_owned();
            self.run(Operation::Rename(value), w, c);
        } else if let Some(review) = &self.review {
            self.run(Operation::Delete(review.clone()), w, c);
        }
    }

    fn close(&self, w: &mut Window, c: &mut Context<Self>) {
        if !self.busy {
            w.close_dialog(c);
            w.refresh();
        }
    }

    fn run(&mut self, op: Operation, w: &mut Window, c: &mut Context<Self>) {
        self.busy = true;
        self.error.clear();
        let name = self.name.clone();
        let dir = self.dir.clone();
        let owner = self.owner.clone();
        c.notify();
        c.spawn_in(w, async move |weak, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    match op {
                        Operation::Rename(next) => {
                            Store::open(&dir, false)?.rename_clip_group(&name, &next)?
                        }
                        Operation::Review => {
                            let review = Store::reader(&dir)?.review_clip_group(&name)?;
                            if review.count() != 0 {
                                return Ok(Some(Arc::new(review)));
                            }
                            Store::open(&dir, false)?.delete_reviewed_group(&review)?;
                        }
                        Operation::Delete(review) => {
                            Store::open(&dir, false)?.delete_reviewed_group(&review)?
                        }
                    }
                    anyhow::Ok(None)
                })
                .await;
            if matches!(result, Ok(None)) {
                let _ = owner.update(c, |s, c| s.groups_changed(c));
            }
            let _ = weak.update_in(c, |s, w, c| {
                s.busy = false;
                match result {
                    Ok(Some(review)) => s.review = Some(review),
                    Ok(None) => s.close(w, c),
                    Err(e) => {
                        s.review = None;
                        let error = e.to_string();
                        s.error = crate::locale::search_term(&error)
                            .map(str::to_owned)
                            .unwrap_or(error);
                        if let Some(field) = &s.input {
                            field.update(c, |f, c| f.focus(w, c));
                        }
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
}

impl Render for Editor {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let rename = self.input.is_some();
        let title = if rename {
            "重命名分组"
        } else {
            "删除分组"
        };
        let mut card = column()
            .id("clip-group-dialog")
            .w_full()
            .gap(px(12.))
            .track_focus(&self.focus)
            .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                if e.keystroke.key == "escape" && !e.is_held {
                    s.close(w, c)
                }
                c.stop_propagation();
            }))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(
                        if rename { "folder" } else { "delete" },
                        if rename { p.accent } else { p.danger },
                        18.,
                    ))
                    .child(label(title, 16., p.ink).font_weight(FontWeight::SEMIBOLD)),
            );
        if let Some(input) = &self.input {
            card = card.child(Input::new(input).disabled(self.busy));
        } else {
            card = card.child(
                label(self.name.clone(), 14., p.ink)
                    .line_clamp(2)
                    .text_ellipsis(),
            );
            if let Some(review) = &self.review {
                card = card
                    .child(label(group_warning(review.count()), 13., p.sub).line_height(px(20.)));
            }
        }
        if !self.error.is_empty() {
            card = card.child(label(self.error.clone(), 13., p.danger).line_height(px(19.)))
        }
        card.child(if self.busy {
            row()
                .justify_end()
                .h(px(32.))
                .child(label("正在处理…", 13., p.sub))
        } else {
            row()
                .justify_end()
                .gap(px(8.))
                .child(button(
                    "group-cancel",
                    "取消",
                    false,
                    p,
                    c.listener(|s, _, w, c| s.close(w, c)),
                ))
                .when(rename || self.review.is_some(), |v| {
                    v.child(button(
                        "group-apply",
                        if rename { "保存" } else { "删除分组" },
                        true,
                        if rename { p } else { p.destructive() },
                        c.listener(|s, _, w, c| s.submit(w, c)),
                    ))
                })
        })
    }
}

pub(crate) fn group_warning(count: usize) -> String {
    if count == 0 {
        return ui("删除这个空分组？").to_owned();
    }
    message(
        "分组内有 {count} 份存档。仅属于此分组的存档也会删除，剪贴板历史不受影响。",
        &[("count", &count.to_string())],
    )
}
