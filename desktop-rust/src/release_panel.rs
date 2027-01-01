use crate::{
    design::*,
    releases::{self, Feed},
    store::Store,
};
use gpui::{prelude::*, *};
use std::{rc::Rc, time::Duration};
#[cfg(all(windows, target_arch = "x86_64"))]
mod installer;

pub(crate) struct ReleasePanel {
    store: Rc<Store>,
    appearance: Appearance,
    busy: bool,
    include_beta: bool,
    consent: bool,
    feed: Option<Feed>,
    error: String,
    checked: Option<String>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    installed: bool,
    #[cfg(all(windows, target_arch = "x86_64"))]
    job: Option<installer::Job>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    finished: bool,
}
impl ReleasePanel {
    pub(crate) fn new(store: Rc<Store>, appearance: Appearance, cx: &mut Context<Self>) -> Self {
        let feed = store
            .setting("release-feed-cache")
            .and_then(|s| releases::cached(&s));
        let checked = store.setting("release-last-check");
        let include_beta = store.setting(releases::BETA).as_deref() == Some("true");
        let consent = crate::lifecycle::consent(&store.db).unwrap_or(false);
        let mut panel = Self {
            store,
            appearance,
            busy: false,
            include_beta,
            consent,
            feed,
            checked,
            #[cfg(all(windows, target_arch = "x86_64"))]
            installed: releases::windows_update::installed(),
            #[cfg(all(windows, target_arch = "x86_64"))]
            job: None,
            #[cfg(all(windows, target_arch = "x86_64"))]
            finished: false,
            error: String::new(),
        };
        panel.sync_lifecycle(cx);
        // Explicit test profiles perform network checks only on demand.
        if !std::env::args_os().any(|arg| arg == "--profile") {
            panel.check(cx);
            cx.spawn(async move |view, c| {
                loop {
                    c.background_executor()
                        .timer(Duration::from_secs(7 * 3600))
                        .await;
                    if view.update(c, |s, c| s.check(c)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        panel
    }
    fn sync_lifecycle(&self, cx: &mut Context<Self>) {
        if !self.consent || crate::lifecycle::isolated() {
            return;
        }
        let dir = self.store.dir.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = crate::lifecycle::sync(&dir);
            })
            .detach();
    }
    fn installing(&self) -> bool {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            self.job.is_some() || self.finished
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            false
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    fn handed_off(&self) -> bool {
        false
    }
    fn check(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.installing() {
            return;
        }
        self.busy = true;
        self.error.clear();
        let language = crate::locale::language_code();
        let beta = self.include_beta;
        cx.spawn(async move |weak, c| {
            let result = c
                .background_executor()
                .spawn(async move { releases::fetch(language, beta) })
                .await;
            let _ = weak.update(c, |s, c| {
                s.busy = false;
                if s.include_beta != beta {
                    s.check(c);
                    return;
                }
                let checked = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
                if let Err(err) = s.store.set_setting("release-last-check", &checked) {
                    s.error = err.to_string();
                }
                s.checked = Some(checked);
                match result {
                    Ok(feed) => {
                        if let Err(e) = serde_json::to_string(&feed)
                            .map_err(anyhow::Error::from)
                            .and_then(|v| s.store.set_setting("release-feed-cache", &v))
                        {
                            s.error = e.to_string();
                        }
                        s.feed = Some(feed);
                    }
                    Err(e) => s.error = e.to_string(),
                }
                c.notify();
                c.refresh_windows();
            });
        })
        .detach();
        cx.notify();
    }
    pub(crate) fn reload_preferences(&mut self, cx: &mut Context<Self>) {
        #[cfg(all(windows, target_arch = "x86_64"))]
        self.cancel_download();
        if !self.handed_off() {
            self.include_beta = self.store.setting(releases::BETA).as_deref() == Some("true");
        }
        self.consent = crate::lifecycle::consent(&self.store.db).unwrap_or(false);
        cx.notify();
    }
    pub(crate) fn available(&self) -> bool {
        self.feed.as_ref().is_some_and(|f| {
            releases::compare(releases::VERSION, &f.target(self.include_beta).version).is_lt()
        })
    }
}
impl Render for ReleasePanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let beta = self.include_beta;
        let consent = self.consent;
        let target = self.feed.as_ref().map(|v| v.target(beta));
        let available = self.available();
        let page = target.map_or_else(|| releases::PAGE.to_owned(), |v| v.page.clone());
        let site = self
            .feed
            .as_ref()
            .map_or_else(|| releases::WEBSITE.to_owned(), |v| v.website.clone());
        let check = button(
            "release-check",
            if self.busy {
                "检查中…"
            } else {
                "检查新版本"
            },
            true,
            p,
            cx.listener(|s, _, _, c| s.check(c)),
        );
        let mut actions = row().flex_wrap().gap(px(8.));
        for (id, title, url) in [
            ("release-web", "官方网站", site),
            ("release-page", "版本发布", page),
            ("release-bug", "上报问题", releases::BUG.to_owned()),
            ("release-feature", "提出需求", releases::FEATURE.to_owned()),
        ] {
            actions = actions.child(
                row()
                    .id(id)
                    .gap(px(5.))
                    .h(px(32.))
                    .px(px(7.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |r| r.bg(rgb(p.selection)))
                    .on_click(move |_, _, c| c.open_url(&url))
                    .child(label(title, 13., p.accent))
                    .child(icon("external-link", p.accent, 14.)),
            );
        }
        let desc = target.map_or_else(
            || crate::locale::ui("尚未检查更新").to_string(),
            |v| {
                crate::locale::message(
                    if available {
                        "发现可用版本 {version}"
                    } else {
                        "当前通道的最新版本为 {version}"
                    },
                    &[("version", &v.version)],
                )
            },
        );
        let status = row()
            .w_full()
            .flex_none()
            .gap(px(14.))
            .p(px(18.))
            .bg(rgb(p.surface))
            .rounded(px(14.))
            .child(
                row()
                    .size(px(42.))
                    .flex_none()
                    .justify_center()
                    .rounded(px(12.))
                    .bg(rgb(p.selection))
                    .child(icon("refresh", p.accent, 21.)),
            )
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(4.))
                    .child(
                        label(format!("DingDong  {}", releases::VERSION), 17., p.ink)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(label(desc, 13., if available { p.accent } else { p.sub }))
                    .when_some(self.checked.clone(), |v, t| {
                        v.child(label(
                            crate::locale::message("上次检查 {time}", &[("time", &t)]),
                            12.,
                            p.dim,
                        ))
                    }),
            )
            .when(!self.installing(), |v| v.child(check.flex_none()));
        let preview = crate::lifecycle::isolated();
        let controls = form_card(p)
            .child(described_form_row(
                p,
                "匿名安装与更新统计",
                if preview {
                    "预览版不发送安装或更新统计。"
                } else {
                    "仅在安装或升级时发送随机安装标识、版本及系统信息。"
                },
                false,
                switch_control(
                    "anonymous-lifecycle",
                    consent,
                    p,
                    cx.listener(move |s, _, _, c| {
                        if let Err(err) = crate::lifecycle::set_consent(&s.store.db, !consent) {
                            s.error = err.to_string();
                        } else {
                            s.consent = !consent;
                            s.sync_lifecycle(c);
                        }
                        c.notify();
                    }),
                ),
            ))
            .child(described_form_row(
                p,
                "允许安装测试版（Beta）",
                "同时检查测试版。测试版可能不够稳定。",
                true,
                if self.handed_off() {
                    row()
                        .h(px(32.))
                        .px(px(3.))
                        .opacity(0.5)
                        .child(switch_track(beta, p))
                        .into_any_element()
                } else {
                    switch_control(
                        "release-beta",
                        beta,
                        p,
                        cx.listener(move |s, _, _, c| {
                            if s.handed_off() {
                                return;
                            }
                            if let Err(err) = s
                                .store
                                .set_setting(releases::BETA, if beta { "false" } else { "true" })
                            {
                                s.error = err.to_string();
                            } else {
                                s.include_beta = !beta;
                                #[cfg(all(windows, target_arch = "x86_64"))]
                                s.cancel_download();
                                s.error.clear();
                                if s.include_beta
                                    && !std::env::args_os().any(|arg| arg == "--profile")
                                {
                                    s.check(c);
                                }
                            }
                            c.notify();
                            c.refresh_windows();
                        }),
                    )
                    .into_any_element()
                },
            ));
        let mut view = column().gap(px(16.)).child(status);
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(progress) = self.update_actions(p, cx) {
            view = view.child(form_card(p).p(px(14.)).child(progress));
        }
        view = view.when(!self.error.is_empty(), |v| {
            v.child(label(self.error.clone(), 12., p.danger))
        });
        if available
            && let Some(target) = target
            && !target.notes.is_empty()
        {
            let mut notes = form_card(p).p(px(16.)).gap(px(7.));
            for note in target.notes.iter().take(50) {
                notes = notes.child(label(note.clone(), 13., p.sub));
            }
            view = view.child(notes);
        }
        view.child(controls).child(actions)
    }
}
