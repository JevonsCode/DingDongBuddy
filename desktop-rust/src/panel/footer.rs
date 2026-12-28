use super::*;
use crate::bridge::{footer_symbols, valid_symbol};
use gpui_component::input::InputEvent;

const KEY: &str = "dingdong.agentApi.conversationFooterSymbols";
const USAGE: &str = "dingdong.agentApi.showConversationTokenUsage";
const FIELDS: [(&str, &str, &str); 3] = [
    ("prompt", "Prompt 符号", "♥"),
    ("skill", "Skill 符号", "♦"),
    ("mcp", "MCP 符号", "♠"),
];

pub(super) struct FooterSettings {
    store: Rc<Store>,
    appearance: Appearance,
    fields: [Entity<InputState>; 3],
    _watches: Vec<Subscription>,
    feedback: String,
}

impl FooterSettings {
    pub(super) fn new(
        store: Rc<Store>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let symbols = footer_symbols(&store);
        let fields = FIELDS.map(|(key, _, fallback)| {
            cx.new(|c| {
                InputState::new(w, c)
                    .default_value(symbols[key].as_str().unwrap_or(fallback).to_owned())
            })
        });
        let watches = fields
            .iter()
            .zip(FIELDS)
            .map(|(field, (key, _, default))| {
                cx.subscribe_in(
                    field,
                    w,
                    move |s: &mut Self, field, event: &InputEvent, w, c| {
                        let value = field.read(c).value();
                        let mut saved = footer_symbols(&s.store);
                        let current = saved[key].as_str().unwrap_or(default);
                        match event {
                            InputEvent::Change if value.as_ref() == current => {
                                s.feedback.clear();
                            }
                            InputEvent::Change => {
                                if valid_symbol(value.as_ref()) {
                                    saved[key] = value.to_string().into();
                                    s.feedback = s
                                        .store
                                        .set_setting(KEY, &saved.to_string())
                                        .err()
                                        .map(|e| e.to_string())
                                        .unwrap_or_default();
                                } else {
                                    s.feedback = crate::locale::ui(
                                        "请输入一个可见符号，* 和 | 为保留字符。",
                                    )
                                    .into();
                                }
                            }
                            InputEvent::Blur | InputEvent::PressEnter { .. }
                                if !valid_symbol(value.as_ref()) =>
                            {
                                field.update(c, |v, c| v.set_value(current.to_owned(), w, c));
                                s.feedback.clear();
                            }
                            _ => return,
                        }
                        c.notify();
                    },
                )
            })
            .collect();
        Self {
            store,
            appearance,
            fields,
            _watches: watches,
            feedback: String::new(),
        }
    }

    fn reset(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let defaults: serde_json::Map<_, _> = FIELDS
            .map(|(key, _, value)| (key.to_owned(), value.into()))
            .into_iter()
            .collect();
        match self
            .store
            .set_setting(KEY, &serde_json::Value::Object(defaults).to_string())
        {
            Ok(()) => {
                for (field, (_, _, value)) in self.fields.iter().zip(FIELDS) {
                    field.update(cx, |s, c| s.set_value(value, w, c));
                }
                self.feedback.clear();
            }
            Err(err) => self.feedback = err.to_string(),
        }
        cx.notify();
    }
}

impl Render for FooterSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(window);
        let show_usage = self.store.setting(USAGE).is_none_or(|v| v == "true");
        let symbols = footer_symbols(&self.store);
        let card = form_card(p).child(form_row(
            p,
            "显示会话 Token 用量",
            false,
            switch_control(
                "footer-token-usage",
                show_usage,
                p,
                cx.listener(move |s, _, _, c| {
                    s.feedback = s
                        .store
                        .set_setting(USAGE, &(!show_usage).to_string())
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_default();
                    c.notify();
                }),
            ),
        ));
        let mut inputs = row()
            .px(px(16.))
            .py(px(16.))
            .gap(px(16.))
            .w_full()
            .border_t_1()
            .border_color(rgb(p.divider));
        for (field, (_, title, _)) in self.fields.iter().zip(FIELDS) {
            inputs = inputs.child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(6.))
                    .child(label(title, 13., p.ink))
                    .child(Input::new(field)),
            );
        }
        let [prompt, skill, mcp] =
            FIELDS.map(|(key, _, default)| symbols[key].as_str().unwrap_or(default));
        let customized = FIELDS
            .iter()
            .any(|(key, _, default)| symbols[*key].as_str() != Some(*default));
        let help = "Skill 后的 * 表示本轮已加载完整说明；MCP 后的 * 表示本轮实际调用过工具，不表示调用成功；Prompt 不加 *。";
        let preview = form_card(p)
            .p(px(16.))
            .gap(px(8.))
            .child(
                label(
                    format!("DingDong · {prompt} Prompt | {skill} Skill* | {mcp} MCP"),
                    14.,
                    p.ink,
                )
                .font_weight(FontWeight::MEDIUM),
            )
            .when(show_usage, |r| {
                r.child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(label("示例用量", 12., p.sub))
                        .child(label(
                            "输入 12K · 输出 400 · 命中缓存 8K · 非缓存 4.4K",
                            13.,
                            p.ink,
                        )),
                )
            })
            .child(label(help, 12., p.sub));
        column()
            .gap(px(10.))
            .child(card.child(inputs))
            .when(!self.feedback.is_empty(), |d| {
                d.child(label(self.feedback.clone(), 12., p.danger))
            })
            .child(
                row()
                    .justify_between()
                    .h(px(32.))
                    .mt(px(8.))
                    .child(label("预览", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .when(customized, |r| {
                        r.child(choice(
                            "reset-footer-symbols",
                            "恢复默认",
                            false,
                            p,
                            cx.listener(|s, _, w, c| s.reset(w, c)),
                        ))
                    }),
            )
            .child(preview)
    }
}
