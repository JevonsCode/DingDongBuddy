use super::*;
use crate::resource_transfer::{TransferAction, TransferEvent, TransferView};
impl ResourceManager {
    pub(crate) fn create_first_resource(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.categories.is_some() || self.removing(cx) || self.confirm_delete.is_some() {
            return;
        }
        self.sync_mode(w, cx);
        if !self.modules.library {
            return;
        }
        if self.dirty(cx) {
            self.after_leave = AfterLeave::Create;
            self.pending_leave = Some(Destination::Resources);
            cx.notify();
            return;
        }
        self.navigate(Destination::Resources, w, cx);
        self.transfer = None;
        self.edit_resource(None, w, cx);
    }
    pub(super) fn edit_resource(
        &mut self,
        item: Option<Item>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = match &item {
            Some(i) => match self.store.body(Section::Library, &i.id) {
                Ok(body) => Page::Edit(Item { body, ..i.clone() }),
                Err(e) => {
                    self.notice = e.to_string();
                    cx.notify();
                    return;
                }
            },
            None => Page::New,
        };
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let status = owner.read(cx).status.clone();
        let panel = cx.new(|c| {
            let mut panel = Panel::new(
                page,
                self.owner.clone(),
                self.store.clone(),
                self.appearance.clone(),
                status,
                w,
                c,
            );
            panel.embed_editor();
            if item.is_none() {
                panel.edit_kind(self.kind, w, c);
            }
            panel
        });
        cx.observe(&panel, |_, _, c| c.notify()).detach();
        cx.subscribe_in(&panel, w, |s, ed, ev: &crate::panel::EditorSaved, w, c| {
            if s.editor.as_ref() != Some(ed) {
                return;
            }
            if let Ok((card, body)) = Self::local_resource(&s.store, &ev.0, true)
                && ed.update(c, |p, c| {
                    p.reopen_saved(
                        Item {
                            body,
                            ..card.clone()
                        },
                        w,
                        c,
                    )
                })
            {
                s.select(Some(card));
                s.baseline = ed.read(c).editor_signature(c);
                s.editor_saved = true;
                s.notice.clear();
            } else {
                // The transaction committed. Never leave a New form that would
                // allocate a second id on retry.
                s.clear_detail();
                s.focus_list_on_render = true;
                s.notice = crate::locale::ui("已保存，无法刷新编辑器，请重新打开资源。").to_owned();
            }
            c.notify();
        })
        .detach();
        cx.subscribe(
            &panel,
            |s, editor, _: &crate::panel::EditorHistoryRestored, c| {
                if s.editor.as_ref() != Some(&editor) {
                    return;
                }
                s.editor_saved = false;
                if let Some(baseline) = s.baseline.as_mut() {
                    editor.read(c).rebase_restored(baseline, c);
                }
                c.notify();
            },
        )
        .detach();
        cx.subscribe(&panel, |s, ed, ev: &crate::panel::EditorSourceSynced, c| {
            if s.editor.as_ref() != Some(&ed) {
                return;
            }
            s.editor_saved = false;
            if let Some(base) = s.baseline.as_mut() {
                ev.apply(base)
            }
            c.notify();
        })
        .detach();
        cx.subscribe(&panel, |s, ed, ev: &crate::panel::EditorGroupRemoved, c| {
            if s.editor.as_ref() != Some(&ed) {
                return;
            }
            s.editor_saved = false;
            if let Some(base) = &mut s.baseline {
                base.remove_group(&ev.0);
            }
            c.notify();
        })
        .detach();
        cx.subscribe(&panel, |s, ed, _: &crate::panel::EditorReset, c| {
            if s.editor.as_ref() != Some(&ed) {
                return;
            }
            // A partial Skill delivery can still commit a renamed resource.
            if let Some(current) = s.selected.as_ref()
                && let Ok(card) = s.local_card(&current.id)
                && card.kind == current.kind
            {
                s.select(Some(card));
            }
            s.baseline = ed.read(c).editor_signature(c);
            s.editor_saved = false;
            c.notify();
        })
        .detach();
        cx.subscribe(&panel, |s, ed, ev: &EditorExit, c| {
            if s.editor.as_ref() != Some(&ed) {
                return;
            }
            if ev.saved {
                s.clear_detail();
                s.refresh(c);
            } else {
                s.back(c);
            }
            c.notify();
        })
        .detach();
        self.new_skill = false;
        self.skill_package = false;
        self.select(item);
        self.editor_saved = false;
        self.baseline = panel.read(cx).editor_signature(cx);
        self.editor = Some(panel);
        self.notice.clear();
        cx.notify();
    }
    pub(super) fn show_resource(&mut self, item: Item, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(item.kind.as_str(), "prompt" | "skill") {
            self.edit_resource(Some(item), w, cx);
            return;
        }
        self.clear_detail();
        // Opening a read-only detail unmounts the focused list. Keep Escape
        // and page navigation on the manager until an input takes focus.
        w.focus(&self.manager_focus);
        self.select(Some(item));
        cx.notify();
    }
    pub(super) fn start_export(&mut self, cx: &mut Context<Self>) {
        if !self.on_library_list() || self.confirm_delete.is_some() || self.removing(cx) {
            return;
        }
        if self.marked.len() > 0 {
            self.start_transfer(TransferAction::Export(self.marked.ordered()), cx);
            return;
        }
        // Resolve the exact filtered set off the UI thread. A missing or stale
        // selection must never become an unrestricted export.
        let filter = self.filters();
        let dir = self.store.dir.clone();
        self.start_transfer(TransferAction::PreparingExport, cx);
        let Some(pending) = self.transfer.as_ref().map(|v| v.downgrade()) else {
            return;
        };
        cx.spawn(async move |this, c| {
            let result = c
                .background_executor()
                .spawn(async move { catalog::visible_ids(&Store::reader(&dir)?.db, &filter) })
                .await;
            let _ = this.update(c, |s, c| {
                let Some(view) = pending.upgrade() else {
                    return;
                };
                if s.transfer.as_ref() != Some(&view) {
                    return;
                }
                if !s.modules.library || (s.resync_mode && !Modules::load(&s.store).library) {
                    s.transfer = None;
                    c.notify();
                    return;
                }
                match result {
                    Ok(ids) => view.update(c, |v, c| v.export_selection(ids, c)),
                    Err(err) => {
                        s.transfer = None;
                        s.notice = err.to_string();
                        s.focus_list_on_render = true;
                    }
                }
                c.notify();
            });
        })
        .detach();
    }
    pub(super) fn start_transfer(&mut self, action: TransferAction, cx: &mut Context<Self>) {
        if !self.on_library_list() || self.confirm_delete.is_some() || self.removing(cx) {
            return;
        }
        let view = cx.new(|_| {
            TransferView::new(
                self.store.dir.clone(),
                self.appearance.clone(),
                action,
                self.manager_focus.clone(),
            )
        });
        self.notice.clear();
        self.export_feedback = None;
        cx.subscribe(&view, |s, sender, event: &TransferEvent, c| {
            if let TransferEvent::ImportNotice(message) = event {
                // Escape or sidebar navigation can detach the view while
                // its confirmed transaction is still in flight.
                if s.transfer.as_ref() != Some(&sender) {
                    s.notice = crate::locale::ui(message).to_owned();
                    c.notify();
                }
                return;
            }
            if matches!(event, TransferEvent::Done | TransferEvent::Exported(_)) {
                if s.transfer.as_ref() != Some(&sender) {
                    return;
                }
                if let TransferEvent::Exported(n) = event {
                    let clear = c.spawn(async move |this, c| {
                        c.background_executor()
                            .timer(std::time::Duration::from_millis(2200))
                            .await;
                        let _ = this.update(c, |s, c| {
                            s.export_feedback = None;
                            c.notify();
                        });
                    });
                    s.export_feedback = Some((*n, clear));
                }
                s.transfer = None;
                s.focus_list_on_render = true;
            }
            s.inbox_count = crate::resource_transfer::inbox::count(&s.store).unwrap_or_default();
            if matches!(event, TransferEvent::Imported) {
                s.refresh(c);
                let _ = s.owner.update(c, |o, c| o.reload(c));
            }
            c.notify();
        })
        .detach();
        self.focus_list_on_render = true;
        self.transfer = Some(view.clone());
        view.update(cx, |v, c| v.open_picker(c));
        cx.notify();
    }
    pub(super) fn ensure_clipboard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.clip.is_some() {
            return;
        }
        let clip = cx.new(|c| {
            ClipboardWorkspace::new(
                self.store.clone(),
                self.owner.clone(),
                self.appearance.clone(),
                w,
                c,
            )
        });
        cx.subscribe_in(&clip, w, |s, _, _: &ManageCategories, w, c| {
            s.request_categories(w, c)
        })
        .detach();
        self.clip = Some(clip);
    }
    pub(crate) fn navigate(&mut self, d: Destination, w: &mut Window, cx: &mut Context<Self>) {
        if self.categories.is_some() || self.removing(cx) || self.confirm_delete.is_some() {
            return;
        }
        if self.resync_mode {
            self.sync_mode(w, cx);
        }
        if d == self.destination || !d.available(self.modules) {
            return;
        }
        if self.dirty(cx) {
            self.after_leave = AfterLeave::Navigate;
            self.pending_leave = Some(d);
            cx.notify();
            return;
        }
        self.clear_detail();
        self.transfer = None;
        self.notice.clear();
        if self.destination == Destination::Issues && !self.cleaning {
            self.issue_cleanup = None;
            self.cleanup_receipt = None;
        }
        if !self.clipboard_only() && self.destination.available(self.modules) {
            self.trail.visit(self.destination, d);
        }
        self.destination = d;
        match d {
            Destination::Folder => {
                if let Some(view) = &self.folder {
                    view.update(cx, |s, c| s.refresh(c));
                } else {
                    let view = cx.new(|c| {
                        crate::library_folder::FolderView::new(
                            self.store.dir.clone(),
                            self.appearance.clone(),
                            w,
                            c,
                        )
                    });
                    cx.subscribe(&view, |s, _, _: &crate::library_folder::Changed, c| {
                        s.load(false, c);
                        let _ = s.owner.update(c, |owner, c| owner.reload(c));
                    })
                    .detach();
                    cx.subscribe_in(
                        &view,
                        w,
                        |s, folder, request: &crate::library_folder::OpenLocal, w, c| {
                            use crate::library_folder::OpenLocal;
                            let page = match request {
                                OpenLocal::Scope(id) => s.local_card(id).map(Page::Scope),
                                OpenLocal::Edit(id) => s.local_card(id).map(Page::Edit),
                            };
                            match page {
                                Ok(page) => s.open(page, w, c),
                                Err(_) => folder.update(c, |s, c| s.resume_editor(c)),
                            }
                        },
                    )
                    .detach();
                    self.folder = Some(view);
                }
                if let Some(source) = self.pending_source.take()
                    && let Some(folder) = &self.folder
                {
                    folder.update(cx, |v, c| v.reveal(source, c));
                }
            }
            Destination::Activity => {
                let view = self.activity.get_or_insert_with(|| {
                    cx.new(|_| {
                        ActivityFeed::new(
                            self.store.dir.clone(),
                            self.owner.clone(),
                            self.appearance.clone(),
                        )
                    })
                });
                view.update(cx, |v, c| v.refresh(c));
            }
            Destination::Companion if self.companion.is_none() => {
                let companion = cx.new(|c| {
                    crate::manager_companion::ManagerCompanion::new(
                        self.store.dir.clone(),
                        self.appearance.clone(),
                        w,
                        c,
                    )
                });
                cx.subscribe(
                    &companion,
                    |s, _, _: &crate::manager_companion::CancelEdit, c| {
                        s.handle_escape(c);
                    },
                )
                .detach();
                self.companion = Some(companion);
            }
            Destination::Tokens if self.tokens.is_none() => {
                self.tokens = Some(cx.new(|c| {
                    crate::manager_tokens::ManagerTokens::new(
                        self.store.dir.clone(),
                        self.appearance.clone(),
                        w,
                        c,
                    )
                }));
            }
            Destination::Agents if self.agents.is_none() => {
                if let Some(owner) = self.owner.upgrade() {
                    let status = owner.read(cx).status.clone();
                    self.agents = Some(cx.new(|c| {
                        let mut panel = Panel::new(
                            Page::Agents,
                            self.owner.clone(),
                            self.store.clone(),
                            self.appearance.clone(),
                            status,
                            w,
                            c,
                        );
                        panel.embed_editor();
                        panel
                    }));
                }
            }
            Destination::Clipboard if self.clip.is_none() => {
                self.ensure_clipboard(w, cx);
            }
            Destination::Issues => self.refresh_issues(cx),
            Destination::Resources => {
                self.focus_list_on_render = true;
                self.refresh(cx);
            }
            _ => {}
        }
        cx.notify();
    }
    pub(super) fn screen(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.appearance.colors(w);
        match self.destination {
            Destination::Resources if self.show_inventory => self.plugins_screen(p, cx),
            Destination::Resources => {
                if let Some(t) = &self.transfer {
                    // The library list is unmounted here. Keep keyboard
                    // events on the manager until a transfer input takes focus.
                    if std::mem::take(&mut self.focus_list_on_render) {
                        w.focus(&self.manager_focus);
                    }
                    return t.clone().into_any_element();
                }
                if self.selected.is_some() || self.editor.is_some() || self.new_skill {
                    let title = if self.new_skill {
                        crate::locale::ui("导入 Skill").to_owned()
                    } else {
                        self.selected
                            .as_ref()
                            .map(|i| i.title.clone())
                            .unwrap_or_else(|| crate::locale::ui("新建资源").to_owned())
                    };
                    let dirty = self.dirty(cx);
                    // A second save can conflict even without a local edit.
                    if self.editor_saved
                        && (dirty
                            || self
                                .editor
                                .as_ref()
                                .is_some_and(|ed| ed.read(cx).editor_has_error()))
                    {
                        self.editor_saved = false;
                    }
                    let mut breadcrumb = row()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap(px(10.))
                        .child(widgets::action(
                            "manager-back",
                            "arrow-left",
                            if self.skill_package {
                                "返回编辑"
                            } else {
                                "返回资源列表"
                            },
                            false,
                            p,
                            cx.listener(|s, _, _, c| s.back(c)),
                        ))
                        .child(icon("chevron-right", p.dim, 14.))
                        .child(
                            label(title, 18., p.ink)
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1()
                                .min_w_0()
                                .line_clamp(1)
                                .text_ellipsis(),
                        )
                        .when(dirty, |v| {
                            v.child(
                                row()
                                    .gap(px(5.))
                                    .flex_shrink_0()
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                                    .child(label("未保存", 12., p.sub)),
                            )
                        })
                        .when(!self.skill_package && self.editor_saved, |v| {
                            v.child(
                                row()
                                    .flex_shrink_0()
                                    .gap(px(4.))
                                    .child(icon("check", p.success, 14.))
                                    .child(label("已保存", 12., p.sub)),
                            )
                        });
                    if let Some(item) = &self.selected {
                        if let Some(source) = self.info.source.clone() {
                            let title = format!(
                                "{} · {}",
                                crate::locale::ui("源文件"),
                                source.description()
                            );
                            let show_caption = w.viewport_size().width
                                >= px(if crate::locale::language_code() == "zh" {
                                    900.
                                } else {
                                    1120.
                                });
                            breadcrumb = breadcrumb.child(
                                focusable_control(row().id("manager-linked-source"), p)
                                    .h(px(34.))
                                    .px(px(10.))
                                    .gap(px(7.))
                                    .flex_shrink_0()
                                    .rounded(px(9.))
                                    .cursor_pointer()
                                    .hover(move |v| v.bg(rgb(p.field)))
                                    .focus(move |v| v.bg(rgb(p.selection)))
                                    .child(icon("folder-open", p.sub, 16.))
                                    .when(show_caption, |v| {
                                        v.child(
                                            label("源文件", 13., p.ink)
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                    })
                                    .tooltip(move |w, c| {
                                        gpui_component::tooltip::Tooltip::new(title.clone())
                                            .build(w, c)
                                    })
                                    .on_click(cx.listener(move |s, _, w, c| {
                                        s.pending_source = Some(source.clone());
                                        s.navigate(Destination::Folder, w, c);
                                    })),
                            );
                        }
                        if !self.skill_package && self.editor.is_some() && item.kind == "skill" {
                            breadcrumb = breadcrumb.child(widgets::action(
                                "skill-package-history",
                                "package",
                                "文件及版本",
                                false,
                                p,
                                cx.listener(|s, _, _, c| {
                                    s.skill_package = true;
                                    c.notify();
                                }),
                            ));
                        }
                        if matches!(item.kind.as_str(), "prompt" | "skill" | "mcp") {
                            let selected = item.clone();
                            let mut targets = self
                                .info
                                .projects
                                .iter()
                                .map(|path| {
                                    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
                                })
                                .collect::<Vec<_>>();
                            targets.extend(self.info.agents.iter().cloned());
                            let summary = if targets.is_empty() {
                                format!(
                                    "{} · {}",
                                    crate::locale::ui("全部项目"),
                                    crate::locale::ui("全部 Agent")
                                )
                            } else {
                                targets.join(" · ")
                            };
                            breadcrumb = breadcrumb.child(
                                widgets::action(
                                    "manager-prompt-scope",
                                    "connections",
                                    "适用范围",
                                    false,
                                    p,
                                    cx.listener(move |s, _, w, c| {
                                        s.open(Page::Scope(selected.clone()), w, c)
                                    }),
                                )
                                .tooltip(move |w, c| {
                                    gpui_component::tooltip::Tooltip::new(summary.clone())
                                        .build(w, c)
                                }),
                            );
                        }
                        if item.kind == "mcp" && self.editor.is_none() {
                            let edit = item.clone();
                            breadcrumb = breadcrumb.child(widgets::action(
                                "manager-edit-mcp",
                                "edit",
                                "编辑",
                                true,
                                p,
                                cx.listener(move |s, _, w, c| {
                                    s.edit_resource(Some(edit.clone()), w, c)
                                }),
                            ));
                        }
                    }
                    let detail = self.resource_detail(w, cx);
                    return column()
                        .size_full()
                        .min_h_0()
                        .px(px(widgets::GUTTER))
                        .py(px(20.))
                        .gap(px(12.))
                        .child(breadcrumb)
                        .when(!self.skill_package, |v| {
                            if let Some(item) = &self.selected
                                && let Some(stats) = self.info.usage
                            {
                                v.child(usage::detail(&item.kind, stats, p))
                            } else {
                                v
                            }
                        })
                        .child(div().flex_1().min_h_0().child(detail))
                        .into_any_element();
                }
                self.library(w, p, cx)
            }
            Destination::Folder => self
                .folder
                .as_ref()
                .map(|v| v.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            Destination::Clipboard => self
                .clip
                .as_ref()
                .map(|v| v.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            Destination::Activity => self
                .activity
                .as_ref()
                .map(|v| v.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            Destination::Agents => self
                .agents
                .as_ref()
                .map(|v| v.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            Destination::Issues => self.issue_screen(p, cx),
            Destination::Plugins => self.plugins_screen(p, cx),
            Destination::Tokens => self
                .tokens
                .as_ref()
                .map(|v| v.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            Destination::Companion => self
                .companion
                .as_ref()
                .map(|v| v.clone().into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
        }
    }
}
