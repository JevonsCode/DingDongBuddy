use super::*;
use crate::store::activity_policy::{self, Policy};
use crate::store::retention::Update;
use activity_policy::Limits;
impl retention::Limits for Limits {
    const LABELS: [&'static str; 2] = ["详细记录上限", "计数时间范围（小时）"];
    const NOTE: &'static str = "降低上限时，如需清理详细记录，会先请你确认。";
    const REVIEW: &'static str = "保存将清理 {count} 条动态详情。";
    const SAVED: &'static str = "已保存，已清理 {count} 条动态详情";
    fn values(self) -> [i64; 2] {
        [self.items, self.hours]
    }
    fn parse(items: Option<i64>, hours: Option<i64>) -> Result<Self, &'static str> {
        Self::checked(items, hours)
    }
    fn load(store: &Store) -> anyhow::Result<Self> {
        Self::read(&store.db)
    }
    fn persist(
        self,
        store: &Store,
        expected: Self,
        confirmed: Option<usize>,
    ) -> anyhow::Result<Update> {
        self.save(&store.db, expected, confirmed)
    }
    fn refresh(owner: &mut Workspace, _removed: usize, cx: &mut Context<Workspace>) {
        owner.refresh_activity(cx);
        owner.phone_activity(None, cx);
        cx.notify();
    }
}

pub(super) struct ActivityHistory {
    store: Rc<Store>,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    limits: Entity<retention::RetentionForm<Limits>>,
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
        let limits = cx.new(|c| {
            retention::RetentionForm::new(store.clone(), owner.clone(), appearance.clone(), w, c)
        });
        Self {
            store,
            owner,
            appearance,
            limits,
            feedback: String::new(),
        }
    }
    pub(super) fn imported(&self, cx: &mut Context<Self>) {
        if let Ok(policy) = Limits::read(&self.store.db) {
            self.limits.update(cx, |s, c| s.imported(policy, c));
        }
        cx.notify();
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
        column()
            .gap(px(10.))
            .child(card)
            .child(
                label("记录与计数", 16., p.ink)
                    .mt(px(10.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(self.limits.clone())
            .when(!self.feedback.is_empty(), |v| {
                v.child(label(self.feedback.clone(), 12., p.danger))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Limits;
    #[test]
    fn history_limit_rejects_invalid_drafts_before_the_destructive_save() {
        let parse = |s: &str| s.trim().parse::<i64>().ok();
        for bad in ["", "0", "-1", "5001", "0.4", "x"] {
            assert!(Limits::checked(parse(bad), Some(24)).is_err());
        }
        assert!(Limits::checked(parse(" 1 "), Some(1)).is_ok());
        assert!(Limits::checked(parse("5000"), Some(8760)).is_ok());
        assert!(Limits::checked(Some(1), Some(8761)).is_err());
    }
}
