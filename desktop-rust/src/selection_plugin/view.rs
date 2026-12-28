use super::{
    SelectionPlugin,
    config::{Config, PRESETS, Preset},
};
use crate::design::*;
use gpui::{prelude::*, *};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
const UPSTREAM: &str = "https://github.com/0xfullex/selection-hook";
const VERSION: &str = "d8ac605db1b0a87f816f6fdfd880e054033737e5";
pub(crate) struct SelectionSettings {
    scroll: ScrollHandle,
    service: Entity<SelectionPlugin>,
    appearance: Appearance,
    endpoint: Entity<InputState>,
    model: Entity<InputState>,
    language: Entity<InputState>,
    token: Entity<InputState>,
    issue: String,
    sources: bool,
    pending_provider: Option<Preset>,
    focus: FocusHandle,
    pub(super) licenses: Option<super::licenses::Notices>,
    checking: bool,
    upstream: Option<&'static str>,
}
impl SelectionSettings {
    pub(crate) fn paging(&self, e: &KeyDownEvent) -> bool {
        self.pending_provider.is_none() && self.licenses.is_none() && scroll_page(&self.scroll, e)
    }

    pub(crate) fn new(
        service: Entity<SelectionPlugin>,
        appearance: Appearance,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Self {
        let cfg = service.read(c).settings.clone();
        let endpoint = c.new(|c| InputState::new(w, c).default_value(cfg.endpoint));
        let model = c.new(|c| InputState::new(w, c).default_value(cfg.model));
        let language = c.new(|c| InputState::new(w, c).default_value(cfg.target_language));
        let token = c.new(|c| {
            InputState::new(w, c)
                .masked(true)
                .placeholder(crate::locale::ui("粘贴你自己的 Token"))
        });
        c.observe(&service, |_, _, c| c.notify()).detach();
        Self {
            service,
            appearance,
            scroll: Default::default(),
            endpoint,
            model,
            language,
            token,
            issue: String::new(),
            sources: false,
            pending_provider: None,
            focus: c.focus_handle(),
            licenses: None,
            checking: false,
            upstream: None,
        }
    }
    fn apply(&mut self, cfg: Config, c: &mut Context<Self>) -> bool {
        let result = self
            .service
            .update(c, |service, c| service.configure(cfg, c));
        self.issue = result
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_default();
        c.notify();
        result.is_ok()
    }
    pub(crate) fn changed(&self, c: &App) -> bool {
        let config = &self.service.read(c).settings;
        self.endpoint.read(c).value().as_ref() != config.endpoint
            || self.model.read(c).value().as_ref() != config.model
            || self.language.read(c).value().as_ref() != config.target_language
            || !self.token.read(c).value().is_empty()
    }
    fn fields(&self, c: &App) -> Config {
        let mut next = self.service.read(c).settings.clone();
        next.endpoint = self.endpoint.read(c).value().to_string();
        next.model = self.model.read(c).value().to_string();
        next.target_language = self.language.read(c).value().to_string();
        next
    }
    fn provider(&mut self, preset: Preset, w: &mut Window, c: &mut Context<Self>) {
        if self.changed(c) {
            self.pending_provider = Some(preset);
            w.focus(&self.focus);
            c.notify();
            return;
        }
        self.switch(preset, w, c);
    }
    pub(crate) fn cancel_overlay(&mut self, c: &mut Context<Self>) -> bool {
        if self.pending_provider.take().is_some() || self.licenses.take().is_some() {
            c.notify();
            return true;
        }
        false
    }
    fn switch(&mut self, preset: Preset, w: &mut Window, c: &mut Context<Self>) {
        let mut next = self.service.read(c).settings.clone();
        next.switch_provider(preset);
        if self.apply(next.clone(), c) {
            self.endpoint
                .update(c, |v, c| v.set_value(next.endpoint, w, c));
            self.model.update(c, |v, c| v.set_value(next.model, w, c));
            self.language
                .update(c, |v, c| v.set_value(next.target_language, w, c));
            self.token.update(c, |v, c| v.set_value("", w, c));
        }
    }
    fn token(&mut self, remove: bool, w: &mut Window, c: &mut Context<Self>) {
        let input = self.token.read(c).value();
        let result = self.service.update(c, |s, c| {
            let res = s
                .settings
                .set_token(&s.store, if remove { None } else { Some(input.as_ref()) });
            if res.is_ok() {
                s.hide(false, c);
                c.notify();
            }
            res
        });
        self.issue = result
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_default();
        if result.is_ok() {
            self.token.update(c, |i, c| i.set_value("", w, c));
        }
        c.notify();
    }
    fn check_upstream(&mut self, c: &mut Context<Self>) {
        if self.checking {
            return;
        }
        self.checking = true;
        self.upstream = None;
        c.notify();
        c.spawn(async move |v, c| {
            let checked = c
                .background_executor()
                .spawn(async {
                    let a: ureq::Agent = ureq::Agent::config_builder()
                        .max_redirects(0)
                        .timeout_global(Some(std::time::Duration::from_secs(12)))
                        .build()
                        .into();
                    let mut r = a
                        .get("https://api.github.com/repos/0xfullex/selection-hook/commits/main")
                        .header("User-Agent", "DingDong-component-check")
                        .header("Accept", "application/json")
                        .call()
                        .ok()?;
                    let doc: serde_json::Value = r
                        .body_mut()
                        .with_config()
                        .limit(2 * 1024 * 1024)
                        .read_json()
                        .ok()?;
                    let sha = doc["sha"].as_str()?;
                    (sha.len() == 40
                        && sha
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                    .then_some(sha == VERSION)
                })
                .await;
            let _ = v.update(c, |s, c| {
                s.checking = false;
                s.upstream = Some(match checked {
                    Some(true) => "目前已是最新版本。",
                    Some(false) => "上游有更新。",
                    None => "暂时无法检查上游版本。",
                });
                c.notify();
            });
        })
        .detach();
    }
}
impl Render for SelectionSettings {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        if let Some(target) = self.pending_provider {
            return column()
                .id("sel-switch-confirm")
                .size_full()
                .track_focus(&self.focus)
                .gap(px(15.))
                .justify_center()
                .items_center()
                .child(icon("circle-alert", p.danger, 25.))
                .child(label("放弃未保存的更改？", 17., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(label(
                    format!("{} · {}", crate::locale::ui("模型服务"), target.title),
                    13.,
                    p.sub,
                ))
                .child(
                    row()
                        .gap(px(8.))
                        .child(button(
                            "sel-switch-cancel",
                            "继续编辑",
                            false,
                            p,
                            c.listener(|s, _, w, c| {
                                s.cancel_overlay(c);
                                s.model.update(c, |e, c| e.focus(w, c));
                            }),
                        ))
                        .child(button(
                            "sel-switch-confirmed",
                            "放弃更改",
                            true,
                            p.destructive(),
                            c.listener(|s, _, w, c| {
                                if let Some(preset) = s.pending_provider.take() {
                                    s.switch(preset, w, c);
                                }
                            }),
                        )),
                );
        }
        if let Some(notices) = &self.licenses {
            return notices.render(p, c);
        }
        let (conf, running, problem, has_token) = {
            let s = self.service.read(c);
            (
                s.settings.clone(),
                s.monitor.is_some(),
                s.error.clone(),
                s.settings.has_token(&s.store),
            )
        };
        let weak = c.weak_entity();
        let provider = Button::new("select-model-provider")
            .small()
            .ghost()
            .dropdown_caret(true)
            .label(conf.preset().title)
            .dropdown_menu(move |mut menu, _, _| {
                for preset in PRESETS {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(preset.title).on_click(move |_, w, c| {
                        let _ = weak.update(c, |s, c| s.provider(preset, w, c));
                    }));
                }
                menu
            });
        let mut form = form_card(p)
            .child(form_row(p, "模型服务", false, provider))
            .child(form_row(
                p,
                "服务地址",
                true,
                div().w(px(360.)).child(Input::new(&self.endpoint)),
            ))
            .child(form_row(
                p,
                "模型",
                true,
                div().w(px(360.)).child(Input::new(&self.model)),
            ))
            .child(form_row(
                p,
                "翻译为",
                true,
                div().w(px(360.)).child(Input::new(&self.language)),
            ));
        if conf.provider == "ollama" {
            form = form
                .child(form_row(
                    p,
                    "每次回答后卸载本地模型",
                    true,
                    switch_control(
                        "sel-unload",
                        conf.unload_local_model_after_response,
                        p,
                        c.listener(|s, _, _, c| {
                            let mut next = s.fields(c);
                            next.unload_local_model_after_response =
                                !next.unload_local_model_after_response;
                            s.apply(next, c);
                        }),
                    ),
                ))
                .child(
                    label("降低空闲内存占用，但下一次回答会稍慢。", 12., p.sub)
                        .px(px(12.))
                        .pb(px(8.)),
                );
        }
        let status = if running {
            "运行中"
        } else if conf.enabled {
            "已打开 · 需要辅助功能权限"
        } else {
            "已停止"
        };
        let color = if running { p.success } else { p.sub };
        let mut view = column()
            .id("selection-settings-scroll")
            .track_scroll(&self.scroll)
            .pr(px(14.))
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(12.))
            .child(
                row()
                    .w_full()
                    .gap(px(14.))
                    .py(px(10.))
                    .flex_shrink_0()
                    .child(
                        row()
                            .size(px(42.))
                            .rounded(px(12.))
                            .bg(rgb(p.selection))
                            .justify_center()
                            .flex_shrink_0()
                            .child(icon("text-select", p.accent, 21.)),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .child(
                                label("打开系统级划词工具", 16., p.ink)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                label(
                                    "默认关闭。关闭后 DingDong 不安装划词监听，也不会请求模型。",
                                    13.,
                                    p.sub,
                                )
                                .line_height(px(20.)),
                            ),
                    )
                    .child(switch_control(
                        "sel-enabled",
                        conf.enabled,
                        p,
                        c.listener(|s, _, _, c| {
                            let mut next = s.service.read(c).settings.clone();
                            next.enabled = !next.enabled;
                            s.apply(next, c);
                        }),
                    )),
            )
            .child(
                row()
                    .w_full()
                    .gap(px(10.))
                    .flex_shrink_0()
                    .pb(px(13.))
                    .border_b_1()
                    .border_color(rgb(p.divider))
                    .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                    .child(label(status, 13., color).flex_1().min_w_0())
                    .child(crate::resource_manager::widgets::action(
                        "sel-refresh",
                        "refresh",
                        "刷新状态",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            s.issue.clear();
                            c.notify();
                        }),
                    )),
            )
            .child(form)
            .child(
                row()
                    .w_full()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap(px(10.))
                    .justify_end()
                    .child(button(
                        "sel-apply",
                        "应用模型设置",
                        true,
                        p,
                        c.listener(|s, _, _, c| {
                            let next = s.fields(c);
                            s.apply(next, c);
                        }),
                    )),
            );
        if !conf.local() {
            view = view.child(
                form_card(p)
                    .child(form_row(
                        p,
                        "API Token",
                        false,
                        div()
                            .w(px(360.))
                            .child(Input::new(&self.token).mask_toggle()),
                    ))
                    .child(
                        row()
                            .justify_end()
                            .gap(px(7.))
                            .p(px(8.))
                            .child(label(
                                if has_token {
                                    "已保存到系统安全存储"
                                } else {
                                    "未配置"
                                },
                                12.,
                                p.sub,
                            ))
                            .child(button(
                                "sel-save-token",
                                "保存 Token",
                                false,
                                p,
                                c.listener(|s, _, w, c| s.token(false, w, c)),
                            ))
                            .child(button(
                                "sel-clear-token",
                                "移除 Token",
                                false,
                                p,
                                c.listener(|s, _, w, c| s.token(true, w, c)),
                            )),
                    ),
            );
        }
        let problem = if self.issue.is_empty() {
            problem
        } else {
            self.issue.clone()
        };
        if !problem.is_empty() {
            view = view.child(label(
                crate::locale::search_term(&problem)
                    .unwrap_or(&problem)
                    .to_owned(),
                13.,
                p.danger,
            ));
        }
        view = view.child(
            row()
                .pt(px(10.))
                .border_t_1()
                .border_color(rgb(p.divider))
                .child(crate::resource_manager::widgets::action(
                    "sel-show-src",
                    if self.sources {
                        "chevron-up"
                    } else {
                        "chevron-down"
                    },
                    "开源组件",
                    false,
                    p,
                    c.listener(|s, _, _, c| {
                        s.sources = !s.sources;
                        c.notify();
                    }),
                )),
        );
        if self.sources {
            view = view
                .child(label("selection-hook · d8ac605db1b0 · MIT", 12., p.sub))
                .child(label(
                    "选择性复用此项目的 Windows 取词代码；浮条、配置和模型调用由 DingDong 实现。",
                    12.,
                    p.sub,
                ))
                .child(
                    row()
                        .gap(px(8.))
                        .child(button("sel-source", "查看源码", false, p, |_, _, c| {
                            c.open_url(UPSTREAM)
                        }))
                        .child(button(
                            "sel-check",
                            "检查上游更新",
                            false,
                            p,
                            c.listener(|s, _, _, c| s.check_upstream(c)),
                        ))
                        .child(button(
                            "sel-license",
                            "开源许可",
                            false,
                            p,
                            c.listener(|s, _, _, c| {
                                match super::licenses::Notices::load() {
                                    Ok(notices) => s.licenses = Some(notices),
                                    Err(e) => s.issue = e.to_string(),
                                }
                                c.notify();
                            }),
                        )),
                );
            if let Some(result) = self.upstream {
                view = view.child(label(result, 12., p.sub));
            }
        }
        scroll_region(&self.scroll, view).id("selection-settings-viewport")
    }
}
