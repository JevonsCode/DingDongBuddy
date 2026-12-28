use super::*;
use crate::store::retention::Retention;
use anyhow::Context as _;
use std::path::PathBuf;

pub(super) struct RetentionForm {
    dir: PathBuf,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    base: Retention,
    items: Entity<InputState>,
    days: Entity<InputState>,
    pending: Option<Retention>,
    busy: bool,
    feedback: String,
    failed: bool,
}

impl RetentionForm {
    pub(super) fn new(
        store: &Store,
        owner: WeakEntity<Workspace>,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = Retention::read(&store.db);
        let feedback = initial
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_default();
        let base = initial.unwrap_or_default();
        Self {
            dir: store.dir.clone(),
            owner,
            appearance,
            base,
            items: cx.new(|c| InputState::new(window, c).default_value(base.items.to_string())),
            days: cx.new(|c| InputState::new(window, c).default_value(base.days.to_string())),
            pending: None,
            busy: false,
            failed: !feedback.is_empty(),
            feedback,
        }
    }

    pub(super) fn imported(&mut self, current: Retention, cx: &mut Context<Self>) {
        if current != self.base {
            self.pending = Some(current);
            cx.notify();
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let parsed = || -> anyhow::Result<Retention> {
            Retention {
                items: self
                    .items
                    .read(cx)
                    .value()
                    .trim()
                    .parse()
                    .context("请填写有效的保留条数")?,
                days: self
                    .days
                    .read(cx)
                    .value()
                    .trim()
                    .parse()
                    .context("请填写有效的保留天数")?,
            }
            .validate()
        };
        let next = match parsed() {
            Ok(v) => v,
            Err(err) => {
                self.feedback = err.to_string();
                self.failed = true;
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.failed = false;
        self.feedback.clear();
        let base = self.base;
        let dir = self.dir.clone();
        let owner = self.owner.clone();
        let task = cx
            .background_executor()
            .spawn(async move { Store::open(&dir, false)?.save_retention(base, next) });
        cx.spawn(async move |this, c| {
            let result = task.await;
            if result.is_ok() {
                let _ = owner.update(c, |s, c| s.reload(c));
            }
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(count) => {
                        s.base = next;
                        s.feedback = if count == 0 {
                            "已保存".into()
                        } else {
                            crate::locale::message(
                                "已保存，已清理 {count} 条普通历史",
                                &[("count", &count.to_string())],
                            )
                        };
                    }
                    Err(err) => {
                        s.failed = true;
                        s.feedback = err.to_string();
                    }
                }
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for RetentionForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(policy) = self.pending.take() {
            self.base = policy;
            self.items
                .update(cx, |s, c| s.set_value(policy.items.to_string(), window, c));
            self.days
                .update(cx, |s, c| s.set_value(policy.days.to_string(), window, c));
        }
        let p = self.appearance.colors(window);
        let fields = form_card(p)
            .child(form_row(
                p,
                "最大条数",
                false,
                div().w(px(84.)).child(Input::new(&self.items)),
            ))
            .child(form_row(
                p,
                "保留天数",
                true,
                div().w(px(84.)).child(Input::new(&self.days)),
            ));
        column()
            .gap(px(8.))
            .child(fields)
            .child(
                row()
                    .gap(px(10.))
                    .justify_between()
                    .child(label("置顶条目和分组存档会持续保留。", 11., p.sub).flex_1())
                    .child(button(
                        "save-retention",
                        if self.busy {
                            "正在保存…"
                        } else {
                            "保存保留设置"
                        },
                        false,
                        p,
                        cx.listener(|s, _, _, c| s.save(c)),
                    )),
            )
            .when(!self.feedback.is_empty(), |form| {
                form.child(label(
                    self.feedback.clone(),
                    12.,
                    if self.failed { p.danger } else { p.sub },
                ))
            })
    }
}
