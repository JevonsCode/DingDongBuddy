use super::*;
use crate::store::retention::{Retention, Update};
use gpui_component::input::InputEvent;
use std::time::Duration;

pub(super) const LABELS: [&str; 2] = ["最大条数", "保留天数"];

pub(super) trait Limits: Copy + Eq + Default + Send + 'static {
    const LABELS: [&'static str; 2];
    const NOTE: &'static str;
    const REVIEW: &'static str;
    const SAVED: &'static str;
    fn values(self) -> [i64; 2];
    fn parse(items: Option<i64>, duration: Option<i64>) -> Result<Self, &'static str>;
    fn load(store: &Store) -> anyhow::Result<Self>;
    fn persist(
        self,
        store: &Store,
        expected: Self,
        confirmed: Option<usize>,
    ) -> anyhow::Result<Update>;
    fn refresh(owner: &mut Workspace, removed: usize, cx: &mut Context<Workspace>);
}

impl Limits for Retention {
    const LABELS: [&'static str; 2] = LABELS;
    const NOTE: &'static str = "置顶条目和分组存档会持续保留。";
    const REVIEW: &'static str = "保存将清理 {count} 条普通历史。";
    const SAVED: &'static str = "已保存，已清理 {count} 条普通历史";
    fn values(self) -> [i64; 2] {
        [self.items, self.days]
    }
    fn parse(items: Option<i64>, days: Option<i64>) -> Result<Self, &'static str> {
        Self::checked(items, days)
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
        store.save_retention(expected, self, confirmed)
    }
    fn refresh(owner: &mut Workspace, removed: usize, cx: &mut Context<Workspace>) {
        if removed > 0 {
            owner.reload(cx);
            owner.refresh_manager(cx);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feedback<T> {
    Idle,
    Waiting,
    Saved(usize),
    Review(T, usize),
    Invalid(&'static str),
    Failed,
    Stale,
}

pub(super) struct RetentionForm<T: Limits = Retention> {
    store: Rc<Store>,
    owner: WeakEntity<Workspace>,
    appearance: Appearance,
    base: T,
    fields: [Entity<InputState>; 2],
    pending: Option<T>,
    busy: bool,
    revision: u64,
    feedback: Feedback<T>,
}

impl<T: Limits> RetentionForm<T> {
    pub(super) fn new(
        store: Rc<Store>,
        owner: WeakEntity<Workspace>,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = T::load(&store);
        let feedback = if initial.is_ok() {
            Feedback::Idle
        } else {
            Feedback::Stale
        };
        let base = initial.unwrap_or_default();
        let fields = base.values().map(|value| {
            let field = cx.new(|c| InputState::new(window, c).default_value(value.to_string()));
            cx.subscribe(&field, |s, _, event: &InputEvent, c| match event {
                InputEvent::Change => s.edited(c),
                InputEvent::Blur | InputEvent::PressEnter { .. }
                    if s.feedback == Feedback::Waiting =>
                {
                    s.submit(None, c)
                }
                _ => {}
            })
            .detach();
            field
        });
        Self {
            store,
            owner,
            appearance,
            base,
            fields,
            pending: None,
            busy: false,
            revision: 0,
            feedback,
        }
    }

    fn draft(&self, cx: &App) -> Result<T, &'static str> {
        let number = |index: usize| {
            self.fields[index]
                .read(cx)
                .value()
                .trim()
                .parse::<i64>()
                .ok()
        };
        T::parse(number(0), number(1))
    }

    pub(super) fn imported(&mut self, current: T, cx: &mut Context<Self>) {
        if current == self.base {
            return;
        }
        if self.busy || self.draft(cx) != Ok(self.base) {
            self.feedback = Feedback::Stale;
        } else {
            self.pending = Some(current);
        }
        self.revision += 1;
        cx.notify();
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        if self.feedback == Feedback::Stale {
            return;
        }
        self.revision += 1;
        if !self.busy && self.draft(cx) == Ok(self.base) {
            self.feedback = Feedback::Idle;
        } else {
            self.feedback = Feedback::Waiting;
            let revision = self.revision;
            let form = cx.entity();
            let delay = cx.background_executor().timer(Duration::from_millis(550));
            cx.spawn(async move |_, c| {
                delay.await;
                let _ = form.update(c, |s, c| {
                    if s.revision == revision && s.feedback == Feedback::Waiting {
                        s.submit(None, c);
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn submit(&mut self, review: Option<(T, usize)>, cx: &mut Context<Self>) {
        if self.busy || self.feedback == Feedback::Stale {
            return;
        }
        let next = match self.draft(cx) {
            Ok(policy) if policy == self.base => {
                self.feedback = Feedback::Idle;
                cx.notify();
                return;
            }
            Ok(policy) => policy,
            Err(error) => {
                self.feedback = Feedback::Invalid(error);
                cx.notify();
                return;
            }
        };
        let confirmed = review
            .filter(|&(policy, count)| {
                next == policy && self.feedback == Feedback::Review(policy, count)
            })
            .map(|(_, count)| count);
        self.busy = true;
        self.feedback = Feedback::Idle;
        let base = self.base;
        let revision = self.revision;
        let dir = self.store.dir.clone();
        let owner = self.owner.clone();
        let form = cx.entity();
        let task = cx
            .background_executor()
            .spawn(async move { next.persist(&Store::open(&dir, false)?, base, confirmed) });
        cx.spawn(async move |_, c| {
            let result = task.await;
            if let Ok(Update::Saved(n)) = result {
                let _ = owner.update(c, |s, c| T::refresh(s, n, c));
            }
            let _ = form.update(c, |s, c| {
                s.busy = false;
                if let Ok(Update::Saved(_)) = result {
                    s.base = next;
                }
                // The external write invalidates the baseline for every draft,
                // even if the user retyped the old value while SQLite was busy.
                if result.is_err() && T::load(&s.store).is_ok_and(|p| p != base) {
                    s.feedback = Feedback::Stale;
                } else if revision != s.revision {
                    // A newer draft can return to the value that just committed.
                    // Keep its success feedback, but never reuse a deletion review.
                    if s.feedback == Feedback::Waiting {
                        if let Ok(Update::Saved(count)) = result
                            && s.draft(c) == Ok(next)
                        {
                            s.feedback = Feedback::Saved(count);
                        } else {
                            s.edited(c);
                        }
                    }
                } else {
                    s.feedback = match result {
                        Ok(Update::Review(count)) => Feedback::Review(next, count),
                        Ok(Update::Saved(count)) => Feedback::Saved(count),
                        Err(_) => Feedback::Failed,
                    };
                }
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn reset(&mut self, cx: &mut Context<Self>) {
        match T::load(&self.store) {
            Ok(policy) => self.pending = Some(policy),
            Err(_) => self.feedback = Feedback::Stale,
        }
        cx.notify();
    }
}

impl<T: Limits> Render for RetentionForm<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(policy) = self.pending.take() {
            self.base = policy;
            self.feedback = Feedback::Idle;
            self.revision += 1;
            for (field, value) in self.fields.iter().zip(policy.values()) {
                field.update(cx, |s, c| s.set_value(value.to_string(), window, c));
            }
        }
        let p = self.appearance.colors(window);
        let mut fields = form_card(p);
        for (index, field) in self.fields.iter().enumerate() {
            fields = fields.child(form_row(
                p,
                T::LABELS[index],
                index == 1,
                div().w(px(84.)).child(Input::new(field)),
            ));
        }
        let status = if self.busy {
            Feedback::Waiting
        } else {
            self.feedback
        };
        let mut footer = row().w_full().gap(px(10.));
        let note = T::NOTE;
        match status {
            Feedback::Review(policy, count) => {
                footer = footer
                    .child(
                        label(
                            crate::locale::message(T::REVIEW, &[("count", &count.to_string())]),
                            12.,
                            p.danger,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(button(
                        "reset-retention",
                        "取消",
                        false,
                        p,
                        cx.listener(|s, _, _, c| s.reset(c)),
                    ))
                    .child(button(
                        "confirm-retention",
                        "确认清理",
                        false,
                        p.destructive(),
                        cx.listener(move |s, _, _, c| s.submit(Some((policy, count)), c)),
                    ));
            }
            Feedback::Invalid(message) => {
                footer = footer
                    .child(label(message, 12., p.danger).flex_1().min_w_0())
                    .child(button(
                        "reset-retention",
                        "重置",
                        false,
                        p,
                        cx.listener(|s, _, _, c| s.reset(c)),
                    ));
            }
            Feedback::Failed | Feedback::Stale => {
                let stale = status == Feedback::Stale;
                footer = footer
                    .child(
                        label(
                            if stale {
                                "保留设置已更改，请重新读取。"
                            } else {
                                "保留设置保存失败，请重试。"
                            },
                            12.,
                            p.danger,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(button(
                        "retry-retention",
                        if stale {
                            "放弃草稿并重新读取"
                        } else {
                            "重试"
                        },
                        false,
                        p,
                        cx.listener(
                            move |s, _, _, c| if stale { s.reset(c) } else { s.submit(None, c) },
                        ),
                    ));
            }
            _ => {
                footer = footer.child(label(note, 11., p.sub).flex_1().min_w_0());
                if let Feedback::Saved(count) = status {
                    let text = if count == 0 {
                        crate::locale::ui("已保存").to_owned()
                    } else {
                        crate::locale::message(T::SAVED, &[("count", &count.to_string())])
                    };
                    footer = footer.child(
                        row()
                            .gap(px(4.))
                            .child(icon("check", p.success, 14.))
                            .child(label(text, 12., p.sub)),
                    );
                } else if self.busy {
                    footer = footer.child(label("正在保存…", 12., p.sub));
                } else if status == Feedback::Waiting {
                    footer = footer.child(label("未保存", 12., p.sub));
                }
            }
        }
        column().gap(px(8.)).child(fields).child(footer)
    }
}
