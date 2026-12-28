use super::{Voice, acquire, find, install, issue_number, page};
use crate::{design::*, store::Store};
use gpui::{prelude::*, *};
use gpui_component::input::{InputEvent, InputState};
use std::{
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};

pub(crate) struct VoiceCatalog {
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    owner: WeakEntity<crate::reminder_panel::ReminderPanel>,
    store: Rc<Store>,
    appearance: Appearance,
    search: Entity<InputState>,
    pages: BTreeMap<u8, (Instant, Vec<Voice>, bool)>,
    number: u8,
    filter: u8,
    focus: FocusHandle,
    pending_remove: Option<u32>,
    pending_issue: Option<u32>,
    detail: Option<Voice>,
    installed: BTreeMap<u32, String>,
    busy: bool,
    notice: String,
}
impl VoiceCatalog {
    pub(crate) fn new(
        owner: WeakEntity<crate::reminder_panel::ReminderPanel>,
        store: Rc<Store>,
        appearance: Appearance,
        issue: Option<u32>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Self {
        let search =
            c.new(|c| InputState::new(w, c).placeholder(crate::locale::ui("搜索或粘贴声音链接")));
        c.subscribe(&search, |s, state, event, c| {
            if matches!(event, InputEvent::Change) {
                s.list_scroll.set_offset(Point::default());
            }
            if matches!(event, InputEvent::PressEnter { .. }) {
                let input = state.read(c).value().trim().to_owned();
                if let Some(n) = issue_number(&input, cfg!(feature = "preview")) {
                    s.lookup(n, c);
                }
            }
            c.notify();
        })
        .detach();
        let mut s = Self {
            list_scroll: Default::default(),
            detail_scroll: Default::default(),
            owner,
            store,
            appearance,
            focus: c.focus_handle(),
            pending_remove: None,
            pending_issue: None,
            search,
            pages: Default::default(),
            number: 1,
            filter: 0,
            detail: None,
            installed: Default::default(),
            busy: false,
            notice: String::new(),
        };
        s.read_saved();
        w.focus(&s.focus);
        if let Some(n) = issue {
            s.lookup(n, c)
        } else {
            s.load(1, false, c)
        }
        s
    }
    fn active_scroll(&self) -> &ScrollHandle {
        if self.detail.is_some() {
            &self.detail_scroll
        } else {
            &self.list_scroll
        }
    }
    fn back(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.pending_remove.take().is_some() {
            c.notify();
            return;
        }
        if self.detail.take().is_some() {
            self.detail_scroll.set_offset(Point::default());
            self.notice.clear();
            if self.pages.is_empty() {
                self.load(1, false, c);
            }
            w.focus(&self.focus);
        } else if !self.search.read(c).value().is_empty() {
            self.search.update(c, |f, c| f.set_value("", w, c));
        } else {
            w.remove_window();
        }
        c.notify();
    }
    fn deferred_lookup(&mut self, c: &mut Context<Self>) {
        if let Some(n) = self.pending_issue.take() {
            self.lookup(n, c);
        }
    }
    fn read_saved(&mut self) {
        match self.store.sound_catalog() {
            Ok(sounds) => {
                self.installed = sounds
                    .iter()
                    .filter_map(|x| {
                        Some((
                            issue_number(x["sourceIssue"].as_str()?, false)?,
                            format!(
                                "{} · {}",
                                x["name"].as_str()?,
                                x["sourceAuthor"].as_str().unwrap_or("")
                            ),
                        ))
                    })
                    .collect()
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
    fn load(&mut self, n: u8, refresh: bool, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.number = n;
        if !refresh
            && self
                .pages
                .get(&n)
                .is_some_and(|(at, _, _)| at.elapsed() < Duration::from_secs(300))
        {
            c.notify();
            return;
        }
        self.busy = true;
        self.notice.clear();
        c.notify();
        c.spawn(async move |view, c| {
            let result = c.background_executor().spawn(async move { page(n) }).await;
            let _ = view.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok((rows, more)) => {
                        if n == 1 && refresh {
                            s.pages.clear();
                        }
                        s.pages.insert(n, (Instant::now(), rows, more));
                    }
                    Err(e) => s.notice = e.to_string(),
                };
                s.deferred_lookup(c);
                c.notify();
            });
        })
        .detach();
    }
    pub(crate) fn lookup(&mut self, n: u32, c: &mut Context<Self>) {
        if self.busy {
            self.pending_issue = Some(n);
            return;
        }
        self.pending_remove = None;
        self.busy = true;
        self.notice.clear();
        c.notify();
        c.spawn(async move |view, c| {
            let result = c.background_executor().spawn(async move { find(n) }).await;
            let _ = view.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(v) => s.detail = Some(v),
                    Err(e) => s.notice = e.to_string(),
                };
                s.deferred_lookup(c);
                c.notify();
            });
        })
        .detach();
    }
    fn use_sound(&mut self, preview: bool, c: &mut Context<Self>) {
        let Some(v) = self.detail.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice.clear();
        let dir = self.store.dir.clone();
        c.notify();
        c.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    let bytes = acquire(&v)?;
                    if preview {
                        #[cfg(any(windows, target_os = "macos"))]
                        crate::sounds::preview_wav(bytes);
                    } else {
                        install(&dir, &v, &bytes)?;
                    }
                    Ok::<_, anyhow::Error>(())
                })
                .await;
            let _ = view.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(()) if !preview => {
                        s.notice = crate::locale::ui("已安装").into();
                        s.read_saved();
                        let _ = s.owner.update(c, |parent, c| parent.refresh_audio(c));
                    }
                    Ok(()) => {}
                    Err(e) => s.notice = e.to_string(),
                };
                s.deferred_lookup(c);
                c.notify();
            });
        })
        .detach();
    }
    fn remove(&mut self, n: u32, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.pending_remove != Some(n) {
            self.pending_remove = Some(n);
            c.notify();
            return;
        }
        self.pending_remove = None;
        match self.store.db.execute(
            "UPDATE voice_subscriptions SET subscribed=0 WHERE issue=?",
            [n],
        ) {
            Ok(_) => {
                self.read_saved();
                self.notice = crate::locale::ui("已取消订阅").into();
                let _ = self.owner.update(c, |parent, c| parent.refresh_audio(c));
            }
            Err(e) => self.notice = e.to_string(),
        }
        c.notify();
    }
}
impl Render for VoiceCatalog {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let mut frame = column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .bg(rgb(p.bg))
            .font(crate::design::panel_font(w.text_system()))
            .track_focus(&self.focus)
            .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                if s.pending_remove.is_none()
                    && !s.search.focus_handle(c).is_focused(w)
                    && scroll_page(s.active_scroll(), e)
                {
                    c.stop_propagation();
                    c.notify();
                } else if e.keystroke.key == "escape" {
                    c.stop_propagation();
                    s.back(w, c);
                } else if e.keystroke.key == "f"
                    && e.keystroke.modifiers.control
                    && s.detail.is_none()
                {
                    c.stop_propagation();
                    s.search.update(c, |input, c| input.focus(w, c));
                }
            }))
            .child(
                crate::panel::secondary_header(
                    "社区声音",
                    row()
                        .gap(px(6.))
                        .when(self.detail.is_some(), |r| {
                            r.child(choice(
                                "voice-back",
                                "返回",
                                false,
                                p,
                                c.listener(|s, _, w, c| s.back(w, c)),
                            ))
                        })
                        .when(self.detail.is_none(), |r| {
                            r.child(tile(
                                "voice-refresh",
                                "refresh",
                                "刷新",
                                p.sub,
                                p.bg,
                                p,
                                c.listener(|s, _, _, c| s.load(1, true, c)),
                            ))
                        }),
                    p,
                    |_, w, _| w.remove_window(),
                )
                .w(w.viewport_size().width - px(36.)),
            );
        let mut root = column()
            .id(if self.detail.is_some() {
                "voice-detail"
            } else {
                "voice-catalog"
            })
            .flex_1()
            .min_h_0()
            .track_scroll(self.active_scroll())
            .overflow_y_scroll()
            .rounded(px(14.))
            .bg(rgb(p.surface));
        if let Some(n) = self.pending_remove {
            return frame.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(16.))
                    .child(label("移除这款声音？", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .when_some(self.installed.get(&n), |v, title| {
                        v.child(label(title.clone(), 13., p.sub))
                    })
                    .child(
                        row()
                            .gap(px(8.))
                            .child(button(
                                "voice-cancel-remove",
                                "取消",
                                false,
                                p,
                                c.listener(|s, _, _, c| {
                                    s.pending_remove = None;
                                    c.notify();
                                }),
                            ))
                            .child(button(
                                "voice-confirm-remove",
                                "确认移除",
                                true,
                                p.destructive(),
                                c.listener(move |s, _, _, c| s.remove(n, c)),
                            )),
                    ),
            );
        }
        if let Some(v) = self.detail.clone() {
            let n = v.number;
            let issue = v.issue.clone();
            root = root
                .gap(px(12.))
                .p(px(18.))
                .child(label(v.title, 18., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(label(v.description, 13., p.ink))
                .child(label(
                    format!(
                        "@{}  ·  {}  ·  👍 {}   👎 {}",
                        v.author,
                        chrono::DateTime::from_timestamp(v.created, 0)
                            .map(|d| d.format("%Y-%m-%d").to_string())
                            .unwrap_or_default(),
                        v.likes,
                        v.dislikes
                    ),
                    12.,
                    p.sub,
                ))
                .child(label(v.license, 12., p.sub))
                .child(label(v.source, 12., p.sub));
            frame = frame
                .child(scroll_region(self.active_scroll(), root))
                .child(
                    row()
                        .flex_wrap()
                        .gap(px(5.))
                        .mt(px(12.))
                        .justify_end()
                        .flex_none()
                        .child(button(
                            "voice-issue",
                            "来源与授权",
                            false,
                            p,
                            move |_, _, c| c.open_url(&issue),
                        ))
                        .child(button(
                            "voice-preview",
                            "试听",
                            false,
                            p,
                            c.listener(|s, _, _, c| s.use_sound(true, c)),
                        ))
                        .when(self.installed.contains_key(&n), |r| {
                            r.child(button(
                                "voice-reinstall",
                                "重新安装",
                                true,
                                p,
                                c.listener(|s, _, _, c| s.use_sound(false, c)),
                            ))
                        })
                        .child(if self.installed.contains_key(&n) {
                            button(
                                "voice-unsub",
                                "移除",
                                false,
                                p,
                                c.listener(move |s, _, _, c| s.remove(n, c)),
                            )
                            .into_any_element()
                        } else {
                            button(
                                "voice-sub",
                                "安装",
                                true,
                                p,
                                c.listener(|s, _, _, c| s.use_sound(false, c)),
                            )
                            .into_any_element()
                        }),
                );
        } else {
            let mut filters = segment_strip(p);
            for (i, title) in ["全部", "已安装", "未安装"].into_iter().enumerate() {
                filters = filters.child(segment(
                    ("voice-filter", i),
                    title,
                    self.filter == i as u8,
                    p,
                    c.listener(move |s, _, _, c| {
                        s.list_scroll.set_offset(Point::default());
                        s.filter = i as u8;
                        c.notify();
                    }),
                ));
            }
            frame = frame.child(search_input(&self.search, p, c)).child(
                row()
                    .flex_none()
                    .my(px(12.))
                    .gap(px(8.))
                    .justify_between()
                    .flex_wrap()
                    .child(filters)
                    .child(tile(
                        "voice-web",
                        "external-link",
                        "网站与投稿",
                        p.sub,
                        p.bg,
                        p,
                        |_, _, c| {
                            c.open_url(if cfg!(feature = "preview") {
                                "https://xn--8ovp9s.xn--m8txu.com/dingdong-voices/?app=dev"
                            } else {
                                "https://xn--8ovp9s.xn--m8txu.com/dingdong-voices/"
                            })
                        },
                    )),
            );
            let mut visible = 0;
            let term = self.search.read(c).value().trim().to_lowercase();
            let mut shown = std::collections::BTreeSet::new();
            for (_, rows, _) in self.pages.values() {
                for v in rows {
                    if !shown.insert(v.number) {
                        continue;
                    }
                    let installed = self.installed.contains_key(&v.number);
                    if (self.filter == 1 && !installed)
                        || (self.filter == 2 && installed)
                        || !format!("{} {} {} {}", v.title, v.author, v.description, v.issue)
                            .to_lowercase()
                            .contains(&term)
                    {
                        continue;
                    }
                    let choice = v.clone();
                    let n = v.number;
                    let max = w.viewport_size().width - px(if installed { 222. } else { 156. });
                    let caption = crate::panel::fitted_line(
                        &format!("@{} · {}", v.author, v.description),
                        max,
                        12.,
                        FontWeight::NORMAL,
                        w,
                    );
                    let title =
                        crate::panel::fitted_line(&v.title, max, 14., FontWeight::SEMIBOLD, w);
                    root = root.child(
                        focusable_control(
                            row()
                                .id(SharedString::from(format!("voice-row-{n}")))
                                .track_focus(
                                    &crate::panel::list_focus(
                                        "voice-focus",
                                        visible,
                                        &self.list_scroll,
                                        w,
                                        c,
                                    )
                                    .tab_stop(true),
                                ),
                            p,
                        )
                        .flex_none()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(12.))
                        .when(visible > 0, |r| r.border_t_1().border_color(rgb(p.divider)))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.field)))
                        .child(
                            row()
                                .size(px(34.))
                                .flex_none()
                                .justify_center()
                                .rounded(px(10.))
                                .bg(rgb(p.selection))
                                .child(icon("volume-2", p.accent, 17.)),
                        )
                        .child(
                            column()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.))
                                .child(
                                    label(title, 14., p.ink)
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(label(caption, 12., p.sub).truncate()),
                        )
                        .when(installed, |r| r.child(label("已安装", 12., p.success)))
                        .child(icon("chevron-right", p.dim, 16.))
                        .on_click(c.listener(move |s, _, w, c| {
                            if s.busy {
                                return;
                            }
                            s.detail = Some(choice.clone());
                            s.notice.clear();
                            w.focus(&s.focus);
                            c.notify();
                        })),
                    );
                    visible += 1;
                }
            }
            if self.filter != 2 {
                for (&n, title) in &self.installed {
                    if !shown.contains(&n) && title.to_lowercase().contains(&term) {
                        root = root.child(
                            row()
                                .track_focus(&crate::panel::list_focus(
                                    "local-voice-focus",
                                    visible,
                                    &self.list_scroll,
                                    w,
                                    c,
                                ))
                                .flex_none()
                                .gap(px(10.))
                                .px(px(16.))
                                .py(px(10.))
                                .justify_between()
                                .when(visible > 0, |r| r.border_t_1().border_color(rgb(p.divider)))
                                .child(
                                    label(title.clone(), 13., p.ink)
                                        .min_w_0()
                                        .flex_1()
                                        .truncate(),
                                )
                                .child(button(
                                    SharedString::from(format!("voice-saved-{n}")),
                                    "移除",
                                    false,
                                    p,
                                    c.listener(move |s, _, _, c| s.remove(n, c)),
                                )),
                        );
                        visible += 1;
                    }
                }
            }
            if visible == 0 {
                root = root.child(
                    column()
                        .size_full()
                        .min_h(px(92.))
                        .gap(px(10.))
                        .items_center()
                        .justify_center()
                        .child(icon(
                            if self.busy { "refresh" } else { "search-x" },
                            p.dim,
                            21.,
                        ))
                        .child(label(
                            if self.busy {
                                "加载中…"
                            } else if self.filter == 1 && term.is_empty() {
                                "暂无已安装的声音"
                            } else {
                                "没有匹配的声音"
                            },
                            13.,
                            p.sub,
                        )),
                );
            }
            if self
                .pages
                .get(&self.number)
                .is_some_and(|(_, _, more)| *more)
                && self.filter != 1
            {
                root = root.child(button(
                    "voice-more",
                    "加载更多",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.load(s.number + 1, false, c)),
                ));
            }
            frame = frame.child(scroll_region(self.active_scroll(), root));
            if self.busy && visible > 0 {
                frame = frame.child(label("加载中…", 12., p.sub).mt(px(8.)));
            }
        }
        if !self.notice.is_empty() {
            let message = crate::locale::search_term(&self.notice)
                .unwrap_or(&self.notice)
                .to_owned();
            frame = frame.child(label(message, 12., p.sub).mt(px(8.)));
        }
        frame
    }
}
