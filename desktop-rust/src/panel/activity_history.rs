use super::*;
use crate::store::activity_policy::{self, Policy};
use gpui_component::input::InputEvent;

// Saving the item limit also trims stored history. Never turn an invalid
// draft (e.g. "-1") into an immediate request to retain just one record.
fn valid_limit(raw: &str, max: i64) -> Option<i64> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|value| (1..=max).contains(value))
}

pub(super) struct ActivityHistory {
    store: Rc<Store>,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    fields: [Entity<InputState>; 2],
    _events: Vec<Subscription>,
    feedback: String,
}

impl ActivityHistory {
    pub(super) fn new(
        store: Rc<Store>,
        owner: WeakEntity<Workspace>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let policy = Policy::read(&store.db);
        let feedback = policy
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_default();
        let values = policy.map(|p| [p.items, p.hours]).unwrap_or([500, 24]);
        let fields = values.map(|v| cx.new(|c| InputState::new(w, c).default_value(v.to_string())));
        let events = fields
            .iter()
            .zip([
                (activity_policy::ITEMS, 5000),
                (activity_policy::HOURS, activity_policy::MAX_HOURS),
            ])
            .map(|(field, (key, max))| {
                cx.subscribe_in(
                    field,
                    w,
                    move |s: &mut Self, field, event: &InputEvent, w, c| {
                        if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                            return;
                        }
                        let raw = field.read(c).value();
                        let Some(value) = valid_limit(&raw, max) else {
                            s.feedback = crate::locale::message(
                                "请输入 1 到 {max} 之间的整数。",
                                &[("max", &max.to_string())],
                            );
                            c.notify();
                            return;
                        };
                        let value = value.to_string();
                        let changed = s.store.setting(key).as_deref() != Some(value.as_str());
                        if changed && !s.save(key, &value, c) {
                            return;
                        }
                        if !changed && !s.feedback.is_empty() {
                            s.feedback.clear();
                            c.notify();
                        }
                        if raw.as_ref() != value {
                            field.update(c, |s, c| s.set_value(value, w, c));
                        }
                    },
                )
            })
            .collect();
        Self {
            store,
            owner,
            appearance,
            fields,
            _events: events,
            feedback,
        }
    }
    fn save(&mut self, key: &'static str, value: &str, cx: &mut Context<Self>) -> bool {
        let result = activity_policy::save(&self.store.db, key, value);
        let ok = result.is_ok();
        self.feedback = result.err().map(|e| e.to_string()).unwrap_or_default();
        if ok {
            let _ = self.owner.update(cx, |v, c| {
                v.refresh_activity(c);
                v.phone_activity(None, c);
                c.notify();
            });
        }
        cx.notify();
        ok
    }
}

impl Render for ActivityHistory {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let policy = match Policy::read(&self.store.db) {
            Ok(v) => v,
            Err(e) => return label(e.to_string(), 12., p.danger).into_any_element(),
        };
        let mut card = form_card(p);
        for (id, title, description, key, value, border) in [
            (
                "group-sessions",
                "合并同会话提醒",
                "同一会话只显示一张卡片，点开可翻阅历史。两分钟内未读的完成提醒只响一次，新请求仍会提醒。",
                activity_policy::GROUP,
                policy.group,
                false,
            ),
            (
                "remember-sessions",
                "重启后保留记录",
                "关闭后，下次启动将从空的 Agent 历史开始。",
                activity_policy::REMEMBER,
                policy.remember,
                true,
            ),
        ] {
            card = card.child(described_form_row(
                p,
                title,
                description,
                border,
                switch_control(
                    id,
                    value,
                    p,
                    cx.listener(move |s, _, _, c| {
                        s.save(key, if value { "false" } else { "true" }, c);
                    }),
                ),
            ));
        }
        let mut limits = form_card(p);
        for (index, (field, title)) in self
            .fields
            .iter()
            .zip(["详细记录上限", "计数时间范围（小时）"])
            .enumerate()
        {
            limits = limits.child(form_row(
                p,
                title,
                index > 0,
                div().w(px(96.)).child(Input::new(field)),
            ));
        }
        column()
            .gap(px(10.))
            .child(card)
            .child(
                label("记录与计数", 16., p.ink)
                    .mt(px(10.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(limits)
            .when(!self.feedback.is_empty(), |v| {
                v.child(label(self.feedback.clone(), 12., p.danger))
            })
            .child(label("降低上限会立即清理多出的详细记录。", 12., p.sub))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::valid_limit;
    #[test]
    fn history_limit_rejects_invalid_drafts_before_the_destructive_save() {
        for bad in ["", "0", "-1", "5001", "0.4", "x"] {
            assert_eq!(valid_limit(bad, 5000), None);
        }
        assert_eq!(valid_limit(" 1 ", 5000), Some(1));
        assert_eq!(valid_limit("5000", 5000), Some(5000));
    }
}
