use super::*;
use crate::resource_transfer::{TransferAction, TransferEvent, TransferView};
impl ResourceManager {
    pub(crate) fn create_first_resource(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_only {
            return;
        }
        if self.dirty(cx) {
            self.pending_create = true;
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
            panel
        });
        cx.observe(&panel, |_, _, c| c.notify()).detach();
        cx.subscribe(
            &panel,
            |s, editor, _: &crate::panel::EditorHistoryRestored, c| {
                if let Some(baseline) = s.baseline.as_mut() {
                    editor.read(c).rebase_restored(baseline, c);
                }
                c.notify();
            },
        )
        .detach();
        cx.subscribe(&panel, |s, _, ev: &crate::panel::EditorSourceSynced, c| {
            if let Some(base) = s.baseline.as_mut() {
                ev.apply(base)
            }
            c.notify();
        })
        .detach();
        cx.subscribe(&panel, |s, _, ev: &crate::panel::EditorGroupRemoved, c| {
            if let Some(base) = &mut s.baseline {
                base.remove_group(&ev.0);
            }
            c.notify();
        })
        .detach();
        cx.subscribe(&panel, |s, ed, _: &crate::panel::EditorReset, c| {
            s.baseline = ed.read(c).editor_signature(c);
            c.notify();
        })
        .detach();
        cx.subscribe(&panel, |s, _, ev: &EditorExit, c| {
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
        self.select(Some(item));
        cx.notify();
    }
    pub(super) fn start_transfer(&mut self, action: TransferAction, cx: &mut Context<Self>) {
        let action = match action {
            TransferAction::Export(None) if self.marked.len() > 0 => {
                TransferAction::Export(Some(self.marked.ordered()))
            }
            TransferAction::Export(None) => {
                match catalog::visible_ids(&self.store.db, &self.filters()) {
                    Ok(ids) => TransferAction::Export(Some(ids)),
                    Err(e) => {
                        self.notice = e.to_string();
                        cx.notify();
                        return;
                    }
                }
            }
            other => other,
        };
        let view =
            cx.new(|_| TransferView::new(self.store.dir.clone(), self.appearance.clone(), action));
        cx.subscribe(&view, |s, _, event: &TransferEvent, c| {
            let TransferEvent::Done { changed } = event;
            s.transfer = None;
            s.inbox_count = crate::resource_transfer::inbox::count(&s.store).unwrap_or_default();
            if *changed {
                s.facts.clear();
                s.refresh(c);
                let _ = s.owner.update(c, |o, c| o.reload(c));
            }
            c.notify();
        })
        .detach();
        self.transfer = Some(view);
        cx.notify();
    }
    pub(crate) fn navigate(&mut self, d: Destination, w: &mut Window, cx: &mut Context<Self>) {
        if d == self.destination || (self.clipboard_only && d != Destination::Clipboard) {
            return;
        }
        if self.dirty(cx) {
            self.pending_create = false;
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
        if !self.clipboard_only {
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
                        s.facts.clear();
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
                self.clip = Some(cx.new(|c| {
                    ClipboardWorkspace::new(
                        self.store.clone(),
                        self.owner.clone(),
                        self.appearance.clone(),
                        w,
                        c,
                    )
                }));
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
            Destination::Resources => {
                if let Some(t) = &self.transfer {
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
                        .when(self.dirty(cx), |v| {
                            v.child(
                                row()
                                    .gap(px(5.))
                                    .flex_shrink_0()
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                                    .child(label("未保存", 12., p.sub)),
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
