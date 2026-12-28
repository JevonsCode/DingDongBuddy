mod config;
pub(crate) use config::{LEGACY_KEYS, import as import_legacy};
mod provider;
pub(crate) mod routing;
pub(crate) mod secret;
use crate::{design::*, locale::ui, resource_manager::widgets, store::Store};
use config::{Config, Protocol};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::path::PathBuf;

pub(crate) struct ManagerCompanion {
    pub(crate) scroll: ScrollHandle,
    dir: PathBuf,
    appearance: Appearance,
    config: Config,
    endpoint: Entity<InputState>,
    model: Entity<InputState>,
    key: Option<Entity<InputState>>,
    protocol: Protocol,
    has_key: bool,
    clear_key: bool,
    busy: bool,
    verified: bool,
    error: String,
}
pub(crate) struct CancelEdit;
impl EventEmitter<CancelEdit> for ManagerCompanion {}

impl ManagerCompanion {
    pub(crate) fn new(
        dir: PathBuf,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let result = Store::reader(&dir).and_then(|s| Ok((Config::load(&s)?, Config::has_key(&s))));
        let error = result
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_default();
        let (config, has_key) = result.unwrap_or_default();
        let protocol = config.protocol;
        Self {
            dir,
            appearance,
            scroll: Default::default(),
            config,
            protocol,
            has_key,
            busy: false,
            verified: false,
            clear_key: false,
            error,
            endpoint: cx.new(|c| InputState::new(w, c).placeholder("https://api.example.com/v1")),
            model: cx.new(|c| InputState::new(w, c).placeholder(ui("输入服务商提供的模型 ID"))),
            key: None,
        }
    }
    fn edit(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let hint = if self.has_key {
            ui("已保存到系统安全存储")
        } else {
            ""
        };
        self.key = Some(c.new(|cx| InputState::new(w, cx).masked(true).placeholder(hint)));
        self.scroll.set_offset(Default::default());
        self.clear_key = false;
        self.error.clear();
        self.protocol = self.config.protocol;
        self.endpoint.update(c, |s, c| {
            s.set_value(self.config.provider_endpoint.clone(), w, c);
            s.focus(w, c);
        });
        self.model
            .update(c, |s, c| s.set_value(self.config.model.clone(), w, c));
        c.notify();
    }
    pub(crate) fn changed(&self, c: &App) -> bool {
        self.key.as_ref().is_some_and(|key| {
            self.clear_key
                || self.protocol != self.config.protocol
                || self.endpoint.read(c).value().trim() != self.config.provider_endpoint
                || self.model.read(c).value().trim() != self.config.model
                || !key.read(c).value().trim().is_empty()
        })
    }

    pub(crate) fn cancel(&mut self, c: &mut Context<Self>) -> bool {
        if self.key.take().is_none() {
            return false;
        }
        self.clear_key = false;
        self.error.clear();
        c.notify();
        true
    }
    fn save(&mut self, edit: bool, w: &mut Window, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let mut next = self.config.clone();
        let mut replacement = None;
        if edit {
            next.provider_endpoint = self.endpoint.read(c).value().trim().to_owned();
            next.model = self.model.read(c).value().trim().to_owned();
            next.protocol = self.protocol;
            let Some(key) = &self.key else { return };
            let value = key.read(c).value();
            if !self.clear_key && !value.trim().is_empty() {
                replacement = Some(value.trim().to_owned());
            }
        } else {
            next.auto_resource_selection = !next.auto_resource_selection;
        }
        let clear = edit && self.clear_key;
        let changed = edit
            && (clear
                || replacement.is_some()
                || next.provider_endpoint != self.config.provider_endpoint
                || next.model != self.config.model
                || next.protocol != self.config.protocol);
        let base = self.config.clone();
        let dir = self.dir.clone();
        self.busy = true;
        self.error.clear();
        c.notify();
        let job = c.background_executor().spawn(async move {
            let store = Store::open(&dir, false)?;
            next.save(&store, &base, replacement.as_deref(), clear)?;
            Ok::<_, anyhow::Error>((next, Config::has_key(&store)))
        });
        c.spawn_in(w, async move |weak, w| {
            let result = job.await;
            let _ = weak.update_in(w, |s, _, c| {
                s.busy = false;
                match result {
                    Ok((next, has_key)) => {
                        s.config = next;
                        s.has_key = has_key;
                        s.key = None;
                        s.clear_key = false;
                        if changed {
                            s.verified = false;
                        }
                    }
                    Err(e) => s.error = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }
    fn test(&mut self, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.verified = false;
        self.error.clear();
        c.notify();
        let dir = self.dir.clone();
        c.spawn(async move |weak, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    let s = Store::reader(&dir)?;
                    let cfg = Config::load(&s)?;
                    let key = Config::key(&s)?;
                    let reply = provider::test(&cfg, key.as_deref())?;
                    record(&dir, "connectionTest", &reply);
                    Ok::<_, anyhow::Error>(())
                })
                .await;
            let _ = weak.update(c, |s, c| {
                s.busy = false;
                s.verified = result.is_ok();
                s.error = result.err().map(|e| e.to_string()).unwrap_or_default();
                c.notify();
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests;
fn record(dir: &std::path::Path, purpose: &str, reply: &provider::Reply) {
    if reply.usage.is_object() {
        let _ = crate::manager_tokens::record_internal(dir, purpose, reply.anthropic, &reply.usage);
    }
}
impl ManagerCompanion {
    fn overview(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let endpoint = provider::validate(&self.config).ok();
        let ready = endpoint
            .as_ref()
            .is_some_and(|url| provider::local(url) || self.has_key);
        let configured = endpoint.is_some();
        let title = if configured {
            self.config.model.clone()
        } else {
            ui("连接模型").to_owned()
        };
        let state = if !configured {
            "尚未配置模型。配置后可为 Agent 按任务选择资源。"
        } else if !ready {
            "请先保存模型密钥"
        } else if self.verified {
            "模型已成功响应"
        } else {
            "已配置模型 · 尚未验证连接"
        };
        let mut actions = row().gap(px(8.)).flex_shrink_0();
        if ready {
            actions = actions.child(widgets::action(
                "ai-test",
                "circle-play",
                if self.busy {
                    "正在连接…"
                } else {
                    "测试连接"
                },
                false,
                p,
                c.listener(|s, _, _, c| s.test(c)),
            ));
        }
        actions = actions.child(widgets::action(
            "ai-configure",
            if configured { "pencil" } else { "plus" },
            if configured { "编辑" } else { "配置模型" },
            !configured,
            p,
            c.listener(|s, _, w, c| s.edit(w, c)),
        ));
        let model = row()
            .w_full()
            .gap(px(15.))
            .child(
                row()
                    .size(px(46.))
                    .justify_center()
                    .rounded(px(14.))
                    .bg(rgb(p.selection))
                    .flex_shrink_0()
                    .child(icon("plug", p.accent, 23.)),
            )
            .child(
                column()
                    .gap(px(5.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        label(title, 16., p.ink)
                            .line_clamp(1)
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when_some(
                        endpoint.as_ref().and_then(|url| url.host_str()),
                        |v, host| {
                            v.child(
                                label(host.to_owned(), 13., p.sub)
                                    .line_clamp(1)
                                    .text_ellipsis(),
                            )
                        },
                    )
                    .child(
                        label(state, 13., if self.verified { p.accent } else { p.sub })
                            .line_height(px(20.)),
                    ),
            )
            .child(actions);
        let routing = row().items_start().w_full().gap(px(15.))
            .child(row().size(px(46.)).justify_center().rounded(px(14.)).bg(rgb(p.selection)).flex_shrink_0().child(icon("wand-sparkles",p.accent,23.)))
            .child(column().min_w_0().flex_1().gap(px(6.))
               .child(label("AI 自动筛选资源",16.,p.ink).font_weight(FontWeight::SEMIBOLD))
               .child(label("Agent 请求资源时，根据当前任务筛选按需提示词、Skill 和 MCP。只发送任务与候选摘要，连接失败时使用本地规则。",13.,p.sub).line_height(px(21.)).max_w(px(560.)))
               .when(self.config.auto_resource_selection && !ready,|v|v.child(label("请先配置可用模型。",13.,p.danger))))
            .child(switch_control("ai-auto",self.config.auto_resource_selection,p,c.listener(|s,_,w,c|s.save(false,w,c))));
        column()
            .w_full()
            .gap(px(23.))
            .flex_shrink_0()
            .child(model)
            .child(div().w_full().h(px(1.)).bg(rgb(p.divider)))
            .child(routing)
    }

    fn connection(&self, key: &Entity<InputState>, p: Palette, c: &mut Context<Self>) -> Div {
        let mut choices = segment_strip(p);
        for (id, title, mode) in [
            ("auto", "自动", Protocol::Auto),
            ("openai", "OpenAI", Protocol::OpenAi),
            ("anthropic", "Anthropic", Protocol::Anthropic),
        ] {
            choices = choices.child(segment(
                id,
                title,
                self.protocol == mode,
                p,
                c.listener(move |s, _, _, c| {
                    if !s.busy {
                        s.protocol = mode;
                        c.notify();
                    }
                }),
            ));
        }
        let field = |caption: &'static str, value: AnyElement| {
            column()
                .min_w_0()
                .w_full()
                .gap(px(7.))
                .flex_shrink_0()
                .child(label(caption, 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(value)
        };
        let tip = if self.clear_key {
            "保存时移除已存密钥。"
        } else if self.has_key {
            "更换地址会移除原密钥。新服务需要密钥时请重新输入。"
        } else {
            "本机服务可留空，其他服务需要密钥。"
        };
        column()
            .w_full()
            .max_w(px(700.))
            .flex_shrink_0()
            .gap(px(18.))
            .child(
                row()
                    .gap(px(18.))
                    .child(label("协议", 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(choices),
            )
            .child(field(
                "服务地址",
                Input::new(&self.endpoint)
                    .disabled(self.busy)
                    .into_any_element(),
            ))
            .child(field(
                "模型名称",
                Input::new(&self.model)
                    .disabled(self.busy)
                    .into_any_element(),
            ))
            .child(
                column()
                    .w_full()
                    .gap(px(9.))
                    .child(field(
                        "API Token",
                        Input::new(key)
                            .mask_toggle()
                            .disabled(self.clear_key || self.busy)
                            .into_any_element(),
                    ))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon("lock-keyhole", p.sub, 15.))
                            .child(label(tip, 13., p.sub).flex_1().min_w_0()),
                    ),
            )
            .when(self.has_key, |v| {
                v.child(
                    row()
                        .gap(px(15.))
                        .child(label("移除已保存的密钥", 13., p.ink))
                        .child(switch_control(
                            "ai-clear-key",
                            self.clear_key,
                            p,
                            c.listener(|s, _, _, c| {
                                if !s.busy {
                                    s.clear_key = !s.clear_key;
                                    c.notify();
                                }
                            }),
                        )),
                )
            })
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(14.))
                    .border_t_1()
                    .border_color(rgb(p.divider))
                    .child(button(
                        "ai-provider-cancel",
                        "取消",
                        false,
                        p,
                        c.listener(|s, _, _, c| {
                            if !s.busy {
                                c.emit(CancelEdit)
                            }
                        }),
                    ))
                    .child(
                        button(
                            "ai-provider-save",
                            if self.busy { "保存中…" } else { "保存" },
                            true,
                            p,
                            c.listener(|s, _, w, c| s.save(true, w, c)),
                        )
                        .min_w(px(80.)),
                    ),
            )
    }
}
impl Render for ManagerCompanion {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let title = if self.key.is_some() {
            "模型连接"
        } else {
            "AI+"
        };
        let body = match &self.key {
            Some(key) => self.connection(key, p, c),
            None => self.overview(p, c),
        };
        let content = column()
            .id("ai-companion")
            .track_scroll(&self.scroll)
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(p.surface))
            .pt(px(24.))
            .px(px(widgets::GUTTER))
            .pb(px(20.))
            .gap(px(25.))
            .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                let key = &e.keystroke;
                if s.key.is_some()
                    && key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.shift
                    && key.key == "s"
                {
                    c.stop_propagation();
                    s.save(true, w, c);
                }
            }))
            .child(widgets::heading(title, p))
            .child(body)
            .when(!self.error.is_empty(), |v| {
                v.child(label(
                    crate::locale::search_term(&self.error)
                        .unwrap_or(&self.error)
                        .to_owned(),
                    13.,
                    p.danger,
                ))
            });
        scroll_region(&self.scroll, content).id("ai-companion-viewport")
    }
}
