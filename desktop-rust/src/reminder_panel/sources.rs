use super::*;
use crate::store::reminders::sources::{SUBAGENTS, VOICE};

impl ReminderPanel {
    pub(super) fn source_options(&self, p: Palette, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut card = form_card(p);
        let options = [
            (
                VOICE,
                "Codex 语音任务提醒",
                "关闭后，语音任务不留动态，也不弹窗或响铃。",
                self.sources.voice,
            ),
            (
                SUBAGENTS,
                "子智能体提醒",
                "关闭后，Codex 子智能体不留动态，也不弹窗或响铃。",
                self.sources.subagents,
            ),
        ];
        for (index, (key, title, detail, enabled)) in options.into_iter().enumerate() {
            let control = switch_control(
                key,
                enabled,
                p,
                cx.listener(move |s, _, _, c| {
                    match s
                        .store
                        .set_setting(key, if enabled { "false" } else { "true" })
                    {
                        Ok(()) => {
                            s.notice.clear();
                            s.refresh();
                            c.emit(ProfilesChanged);
                        }
                        Err(error) => s.notice = local_error(error),
                    }
                    c.notify();
                }),
            );
            card = card.child(crate::panel::focus_group(
                described_form_row(p, title, detail, index > 0, control),
                ("reminder-source", index),
                &self.list_scroll,
                w,
                cx,
            ));
        }
        column()
            .flex_none()
            .gap(px(10.))
            .child(label("提醒来源", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
            .child(card)
    }
}
