use super::*;
use crate::agent_setup;

#[derive(Clone, Copy)]
pub(super) enum FirstUseChoice {
    Skip,
    Connect,
    ClipboardOnly,
}
pub(super) struct Welcome {
    seen: bool,
    was_shown: bool,
    previewing: bool,
    skip_normal_for_session: bool,
    pub(super) detected_update: Option<bool>,
    revision_behind: bool,
    pub(super) scan: Option<Task<()>>,
}
impl Welcome {
    pub(super) fn load(store: &Store) -> Self {
        Self {
            was_shown: false,
            previewing: false,
            skip_normal_for_session: false,
            seen: store.setting(agent_setup::ACCESS_SEEN).as_deref() == Some("true"),
            detected_update: None,
            revision_behind: agent_setup::needs_update(store),
            scan: None,
        }
    }
    pub(super) fn request_preview(&mut self) {
        self.previewing = true;
        self.was_shown = false;
    }
    pub(super) fn shown(&self, clipboard_only: bool) -> bool {
        !clipboard_only && (self.previewing || (!self.seen && !self.skip_normal_for_session))
    }
    pub(super) fn focus_when_shown(&mut self, only: bool, handle: &FocusHandle, w: &mut Window) {
        let shown = self.shown(only);
        if shown && !self.was_shown {
            w.focus(handle);
        }
        self.was_shown = shown;
    }
    pub(super) fn badge(&self) -> Option<&'static str> {
        match (
            self.detected_update.unwrap_or(self.revision_behind),
            self.seen,
        ) {
            (true, _) => Some("需要更新"),
            (false, false) => Some("MCP"),
            (false, true) => None,
        }
    }
    pub(super) fn mark_seen(&mut self, store: &Store) -> anyhow::Result<()> {
        if !self.seen {
            store.set_setting(agent_setup::ACCESS_SEEN, "true")?;
            self.seen = true;
        }
        Ok(())
    }
}
impl Workspace {
    pub(crate) fn preview_onboarding(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.clipboard_mode.get() {
            return;
        }
        self.navigate(0, w, cx);
        self.welcome.request_preview();
        platform::show(w);
        cx.notify();
    }
    pub(super) fn refresh_first_use(&mut self, cx: &mut Context<Self>) {
        self.welcome.seen = self.store.setting(agent_setup::ACCESS_SEEN).as_deref() == Some("true");
        self.welcome.revision_behind = agent_setup::needs_update(&self.store);
        if self.status.clipboard_mode.get() || self.tab != 0 || self.welcome.scan.is_some() {
            return;
        }
        let dir = self.store.dir.clone();
        self.welcome.scan = Some(cx.spawn(async move |view, c| {
            let found = c
                .background_executor()
                .spawn(async move { crate::agent_install::detected_update(&dir) })
                .await
                .ok();
            let _ = view.update(c, |s, c| {
                s.welcome.scan = None;
                if !s.status.clipboard_mode.get() {
                    s.welcome.detected_update = found;
                    c.notify();
                }
            });
        }));
    }
    pub(super) fn finish_first_use(
        &mut self,
        choice: FirstUseChoice,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preview = std::mem::take(&mut self.welcome.previewing);
        match choice {
            FirstUseChoice::Skip if preview => self.welcome.skip_normal_for_session = true,
            FirstUseChoice::ClipboardOnly => {
                let modules = crate::clipboard_mode::Modules::legacy(true);
                if !self.can_change_modules(modules, cx) {
                    return;
                }
                match modules.save(&self.store) {
                    Ok(()) => {
                        self.status.clipboard_mode.set_modules(modules);
                        self.welcome.scan = None;
                        self.welcome.detected_update = None;
                        let _ = self
                            .status
                            .events
                            .try_send(platform::Event::ClipboardModeChanged);
                        self.navigate(2, w, cx);
                    }
                    Err(error) => self.notice = error.to_string(),
                }
            }
            FirstUseChoice::Connect => self.present(Page::AgentApi, w, cx),
            FirstUseChoice::Skip => {
                if let Err(error) = self.welcome.mark_seen(&self.store) {
                    self.notice = error.to_string();
                }
            }
        }
        cx.notify();
    }
    pub(super) fn welcome_dialog(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        use FirstUseChoice::*;
        let action = |id: &'static str, name: &'static str, choice: FirstUseChoice| {
            button(
                id,
                name,
                matches!(choice, Connect),
                p,
                cx.listener(move |s, _, w, c| {
                    c.stop_propagation();
                    s.finish_first_use(choice, w, c);
                }),
            )
            .w_full()
            .h(px(39.))
            .rounded(px(11.))
        };
        div().id("first-use-backdrop").absolute().inset_0().occlude()
            .bg(rgba(if p.dark{0x080918bf}else{0x14233454}))
            .flex().items_center().justify_center().p(px(16.))
            .on_click(cx.listener(|s,_,w,c|s.finish_first_use(Skip,w,c)))
            .child(
                column().id("first-use-dialog")
                    .on_click(|_,_,c|c.stop_propagation())
                    .w_full().max_w(px(400.)).gap(px(12.)).p(px(20.))
                    .rounded(px(21.)).shadow_lg()
                    .bg(rgb(p.surface))
                    .child(
                        row().w_full().justify_between()
                            .child(mascot::portrait(p.dark))
                            .child(tile("welcome-close","close","暂时跳过",p.sub,p.surface,p,cx.listener(|s,_,w,c|{
                                c.stop_propagation();s.finish_first_use(Skip,w,c);
                            })))
                    )
                    .child(column().w_full().gap(px(6.))
                        .child(label("连接本机 Agent",21.,p.ink).font_weight(FontWeight::MEDIUM))
                        .child(label("把提示词和 Skill 交给常用的 AI 工具。需要你确认时，叮咚会来提醒。",14.,p.sub).line_height(px(22.))))
                    .child(column().w_full().gap(px(8.))
                        .child(action("welcome-connect","选择要连接的客户端",Connect))
                        .child(action("welcome-clipboard","仅剪贴板模式",ClipboardOnly))
                        .child(action("welcome-skip","暂时跳过",Skip).bg(rgb(p.surface)).h(px(31.))))
            ).into_any_element()
    }

    pub(super) fn empty_list(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let data = self.content.read(cx);
        let library = self.tab == 1;
        let frame = column()
            .w_full()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .px(px(18.))
            .when(!library, |v| v.bg(rgb(p.surface)))
            .gap(px(11.));
        if let Some(error) = &data.error {
            return frame
                .child(
                    label(error.clone(), 13., p.danger)
                        .max_w(px(282.))
                        .line_clamp(3)
                        .text_ellipsis(),
                )
                .child(button(
                    "retry-list",
                    "重新读取",
                    false,
                    p,
                    cx.listener(|s, _, _, c| s.reload(c)),
                ))
                .into_any_element();
        }
        if data.loading {
            return frame.into_any_element();
        }
        let filtered = !self.query.trim().is_empty()
            || !self.filter.is_empty()
            || !self.clip_kind.is_empty()
            || !self.source.is_empty()
            || !self.computer.selected.is_empty()
            || !self.rule_id.is_empty();
        let monitoring = self.status.monitoring.get();
        let (title, explanation) = if filtered {
            (
                if library {
                    "没有匹配的资源"
                } else {
                    "没有匹配的条目"
                },
                "",
            )
        } else if library {
            (
                "尚未添加资源",
                "可以从文件夹导入提示词、Skill 和 MCP，也可以在这里创建。",
            )
        } else if monitoring {
            ("复制后会显示在这里", "")
        } else {
            ("剪贴板记录已关闭", "只记录开启后新复制的内容。")
        };
        frame
            .child(if filtered {
                row()
                    .size(px(42.))
                    .rounded(px(14.))
                    .justify_center()
                    .bg(rgb(p.selection))
                    .child(icon("search-x", p.accent, 20.))
            } else if library {
                Spot::Resources.view(p)
            } else {
                Spot::Clipboard.view(p)
            })
            .child(
                label(title, 16., p.ink)
                    .text_center()
                    .font_weight(FontWeight::NORMAL),
            )
            .when(!explanation.is_empty(), |v| {
                v.child(
                    label(explanation, 13., p.sub)
                        .max_w(px(285.))
                        .line_height(px(20.))
                        .text_center(),
                )
            })
            .when(filtered, |v| {
                v.child(button(
                    "reset-empty-list",
                    "清除搜索与筛选",
                    false,
                    p,
                    cx.listener(|s, _, w, c| {
                        s.clear_filters(w, c);
                        s.search.update(c, |q, c| q.focus(w, c));
                    }),
                ))
            })
            .when(!filtered && library, |v| {
                v.child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(8.))
                        .child(button(
                            "new-resource",
                            "创建资源",
                            false,
                            p,
                            cx.listener(|s, _, w, c| s.create_first_resource(w, c)),
                        ))
                        .child(button(
                            "connect-folder",
                            "选择文件夹",
                            true,
                            p,
                            cx.listener(|s, _, w, c| {
                                s.present(
                                    Page::ManagerAt(crate::resource_manager::Destination::Folder),
                                    w,
                                    c,
                                )
                            }),
                        )),
                )
            })
            .when(!filtered && !library && !monitoring, |v| {
                v.child(button(
                    "enable-monitor",
                    "开启剪贴板记录",
                    true,
                    p,
                    cx.listener(|s, _, _, c| {
                        let _ = s.set_monitoring(true, c);
                    }),
                ))
            })
            .into_any_element()
    }
    fn create_first_resource(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.present(Page::Manager, w, cx);
        if let Some((handle, panel)) = self.pages.get("manager").cloned() {
            // The embedded editor obtains the owner after this Workspace update has finished.
            cx.defer(move |c| {
                let _ = handle.update(c, |_, mgr_w, c| {
                    let _ = panel.update(c, |p, c| p.create_first_resource(mgr_w, c));
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Welcome, agent_setup};
    use crate::store::Store;
    #[::core::prelude::v1::test]
    fn first_use_and_badges_follow_settings_and_real_detection() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path(), false)?;
        let mut state = Welcome::load(&store);
        assert!(state.shown(false));
        assert!(!state.shown(true));
        assert_eq!(state.badge(), Some("MCP"));
        store.set_setting(crate::clipboard_mode::KEY, "true")?;
        assert!(store.setting(agent_setup::ACCESS_SEEN).is_none());
        store.set_setting(crate::clipboard_mode::KEY, "false")?;
        assert!(state.shown(false));
        state.mark_seen(&store)?;
        assert!(!Welcome::load(&store).shown(false));
        state.detected_update = Some(true);
        assert_eq!(state.badge(), Some("需要更新"));
        state.detected_update = Some(false);
        assert_eq!(state.badge(), None);
        Ok(())
    }
}
