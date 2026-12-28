//! A local explanation of the current rules, not an outbound test event.
use crate::{
    design::*,
    locale::ui,
    store::{Store, reminders::decision::Decision},
};
use chrono::Timelike;
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use std::rc::Rc;

const EXAMPLES: [(&str, &str); 3] = [
    ("等待授权", "请批准发布到测试环境。"),
    ("进度更新", "正在运行测试，暂时不需要你操作。"),
    ("任务完成", "已生成预览，所有测试通过。"),
];

pub(crate) struct ReminderCheck {
    store: Rc<Store>,
    appearance: Appearance,
    field: Entity<InputState>,
    expanded: bool,
}

impl ReminderCheck {
    pub(crate) fn new(
        store: Rc<Store>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|c| {
            InputState::new(w, c)
                .multi_line(true)
                .rows(2)
                .placeholder(ui("输入一条 Agent 消息"))
                .default_value(ui(EXAMPLES[0].1))
        });
        cx.subscribe(&field, |_, _, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                c.notify();
            }
        })
        .detach();
        Self {
            store,
            appearance,
            field,
            expanded: false,
        }
    }

    fn prediction(&self, text: &str, p: Palette) -> Div {
        let now = chrono::Local::now();
        let minute = (now.hour() * 60 + now.minute()) as u16;
        let (glyph, title, reason, tint, fill) = if text.trim().is_empty() {
            (
                "message-circle-question",
                "等待输入",
                "选择例句或输入消息",
                p.sub,
                p.field,
            )
        } else if text.chars().take(4097).count() > 4096 {
            (
                "circle-alert",
                "消息太长",
                "请缩短到 4096 个字符以内",
                p.attention,
                p.attention_bg,
            )
        } else {
            match self.store.preview_turn(text, minute) {
                Ok((true, Decision::Notify)) => (
                    "bell-ring",
                    "会提醒",
                    "检测到等待人工操作的请求",
                    p.attention,
                    p.attention_bg,
                ),
                Ok((false, Decision::Notify)) => (
                    "bell",
                    "会提醒",
                    "当前也允许完成提醒",
                    p.accent,
                    p.selection,
                ),
                Ok((_, Decision::Focus)) => (
                    "bell-off",
                    "保持安静",
                    "未检测到需要你操作的请求",
                    p.success,
                    p.success_bg,
                ),
                Ok((_, Decision::QuietHours)) => {
                    ("moon", "保持安静", "当前处于免打扰时段", p.sub, p.field)
                }
                Ok((_, Decision::Disabled)) => {
                    ("bell-off", "不提醒", "当前提醒已关闭", p.sub, p.field)
                }
                Ok((_, Decision::Late | Decision::ShortTask)) => (
                    "clock-3",
                    "保持安静",
                    "此消息未达到提醒条件",
                    p.sub,
                    p.field,
                ),
                Err(_) => (
                    "circle-alert",
                    "暂时无法判断",
                    "无法读取提醒设置",
                    p.danger,
                    p.danger_bg,
                ),
            }
        };
        row()
            .w_full()
            .p(px(10.))
            .rounded(px(10.))
            .gap(px(9.))
            .bg(rgb(fill))
            .child(icon(glyph, tint, 18.))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(label(title, 14., tint).font_weight(FontWeight::SEMIBOLD))
                    .child(label(reason, 13., p.ink)),
            )
    }
}

impl Render for ReminderCheck {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let open = self.expanded;
        let value = self.field.read(cx).value();
        let toggle = focusable_control(row().id("reminder-check-toggle"), p)
            .gap(px(9.))
            .rounded(px(12.))
            .px(px(14.))
            .min_h(px(44.))
            .w_full()
            .cursor_pointer()
            .hover(move |r| r.bg(rgb(p.field)))
            .on_click(cx.listener(|s, _, w, c| {
                s.expanded = !s.expanded;
                if !s.expanded {
                    s.field
                        .update(c, |f, c| f.set_value(ui(EXAMPLES[0].1), w, c));
                }
                c.notify();
            }))
            .child(icon("message-circle-question", p.accent, 17.))
            .child(
                label("这条消息会提醒我吗？", 13., p.ink)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1()
                    .min_w_0(),
            )
            .child(
                label(if open { "收起" } else { "试一下" }, 13., p.accent)
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(icon(
                if open { "chevron-up" } else { "chevron-right" },
                p.accent,
                15.,
            ));
        column().flex_none().w_full().rounded(px(14.)).bg(rgb(p.surface)).child(toggle)
            .when(open,|v|v.child(
                column().gap(px(10.)).px(px(14.)).pt(px(3.)).pb(px(14.))
                    .child(row().flex_wrap().gap(px(5.)).children(EXAMPLES.into_iter().enumerate().map(|(i,(name,sample))|{
                        choice(("check-example",i),name,value.as_ref()==ui(sample),p,cx.listener(move |s,_,w,c| {
                            s.field.update(c, |f,c|f.set_value(ui(sample),w,c));
                        }))
                    })))
                    .child(Input::new(&self.field).text_size(px(14.)).h(px(64.)))
                    .child(self.prediction(value.as_ref(),p))
                    .child(label("按本次对话结束时的文字预判。仅在本机试算，不保存、不发送、不播放声音。",12.,p.sub))
            ))
    }
}
