mod data;

use crate::{
    design::{Appearance, Palette, button, choice, column, form_card, label, row},
    workspace::Workspace,
};
use data::{Category, Snapshot};
use gpui::{prelude::*, *};
use std::path::PathBuf;

pub(super) struct StorageUsage {
    dir: PathBuf,
    appearance: Appearance,
    owner: WeakEntity<Workspace>,
    snapshot: Option<Snapshot>,
    clipboard_mode_override: Option<bool>,
    pending: Option<Category>,
    busy: bool,
    message: String,
    failed: bool,
}

fn bytes(value: u64) -> String {
    let (unit, divisor) = match value {
        n if n >= 1 << 30 => ("GiB", 1 << 30),
        n if n >= 1 << 20 => ("MiB", 1 << 20),
        n if n >= 1024 => ("KiB", 1024),
        _ => return format!("{value} B"),
    };
    format!("{:.1} {unit}", value as f64 / divisor as f64)
}

impl StorageUsage {
    pub(super) fn clipboard_mode_changed(&mut self, on: bool, cx: &mut Context<Self>) {
        self.clipboard_mode_override = Some(on);
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.clipboard_only = on;
        }
        if on
            && matches!(
                self.pending,
                Some(Category::Activity | Category::AdapterHistory)
            )
        {
            self.pending = None;
        }
        cx.notify();
    }
    pub(super) fn new(
        dir: PathBuf,
        appearance: Appearance,
        owner: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            dir,
            appearance,
            owner,
            snapshot: None,
            clipboard_mode_override: None,
            pending: None,
            busy: false,
            message: String::new(),
            failed: false,
        };
        view.refresh(cx);
        view
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let dir = self.dir.clone();
        let job = cx
            .background_executor()
            .spawn(async move { data::measure(&dir) });
        cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |view, c| {
                view.busy = false;
                match result {
                    Ok(mut snapshot) => {
                        if let Some(mode) = view.clipboard_mode_override {
                            snapshot.clipboard_only = mode;
                        }
                        view.snapshot = Some(snapshot);
                    }
                    Err(err) => {
                        view.message = crate::locale::message(
                            "无法读取系统占用：{error}",
                            &[("error", &err.to_string())],
                        );
                        view.failed = true;
                    }
                }
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm(&mut self, category: Category, cx: &mut Context<Self>) {
        if self.busy || self.pending != Some(category) || !category.clearable() {
            return;
        }
        self.pending = None;
        self.busy = true;
        self.failed = false;
        self.message = crate::locale::message(
            "正在清理{category}",
            &[("category", crate::locale::ui(category.title()))],
        );
        let dir = self.dir.clone();
        let owner = self.owner.clone();
        let job = cx
            .background_executor()
            .spawn(async move { data::clear(&dir, category) });
        cx.spawn(async move |this, c| {
            let result = job.await;
            if result.is_ok() {
                let _ = owner.update(c, |workspace, c| {
                    workspace.reload(c);
                    workspace.refresh_manager(c);
                    if category == Category::Activity {
                        workspace.phone_activity(None, c);
                    }
                    c.notify();
                });
            }
            let _ = this.update(c, |view, c| {
                view.busy = false;
                match result {
                    Ok(()) => {
                        view.message = crate::locale::message(
                            "已清理{category}",
                            &[("category", crate::locale::ui(category.title()))],
                        );
                        view.refresh(c);
                    }
                    Err(err) => {
                        view.message = crate::locale::message(
                            "清理失败：{error}",
                            &[("error", &err.to_string())],
                        );
                        view.failed = true;
                        view.refresh(c);
                    }
                }
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn category(&self, category: Category, p: Palette, cx: &mut Context<Self>) -> Div {
        let amount = self
            .snapshot
            .as_ref()
            .filter(|s| s.available(category))
            .map(|s| s.get(category));
        let size = amount.map_or_else(
            || "…".into(),
            |n| {
                if category == Category::Configuration {
                    bytes(n.bytes)
                } else {
                    crate::locale::message(
                        "{size} · {count} 项",
                        &[("size", &bytes(n.bytes)), ("count", &n.count.to_string())],
                    )
                }
            },
        );
        let clearable = category.clearable() && amount.is_some_and(|a| a.count > 0 || a.bytes > 0);
        let action = if clearable && !self.busy && self.pending.is_none() {
            Some(choice(
                ("storage-clear", category as usize),
                "清理",
                false,
                p,
                cx.listener(move |view, _, _, c| {
                    view.pending = Some(category);
                    view.message.clear();
                    c.notify();
                }),
            ))
        } else {
            None
        };
        let mut box_ = column()
            .w_full()
            .gap(px(6.))
            .px(px(16.))
            .py(px(7.))
            .when(
                !matches!(
                    category,
                    Category::Images | Category::Archive | Category::Activity
                ),
                |v| v.border_t_1().border_color(rgb(p.divider)),
            )
            .child(
                row()
                    .w_full()
                    .min_h(px(32.))
                    .gap(px(12.))
                    .child(label(category.title(), 14., p.ink).min_w_0().flex_1())
                    .child(label(size, 13., p.sub))
                    .when_some(action, |r, a| r.child(a)),
            );
        if self.pending == Some(category) {
            box_ = box_.child(
                column()
                    .w_full()
                    .gap(px(6.))
                    .p(px(9.))
                    .bg(rgb(p.field))
                    .rounded(px(6.))
                    .child(
                        label(
                            crate::locale::message(
                                "清理{category}？",
                                &[("category", crate::locale::ui(category.title()))],
                            ),
                            13.,
                            p.ink,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(label(category.boundary(), 12., p.ink))
                    .child(label("已删除的记录无法恢复。", 12., p.danger))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(button(
                                "storage-cancel",
                                "取消",
                                false,
                                p,
                                cx.listener(|view, _, _, c| {
                                    view.pending = None;
                                    c.notify();
                                }),
                            ))
                            .child(button(
                                "storage-confirm",
                                "确认清理",
                                true,
                                p.destructive(),
                                cx.listener(move |view, _, _, c| view.confirm(category, c)),
                            )),
                    ),
            );
        }
        box_
    }
}

impl Render for StorageUsage {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let mut stats = row()
            .w_full()
            .items_center()
            .gap(px(12.))
            .child(
                column()
                    .flex_1()
                    .child(label("本地数据", 12., p.sub))
                    .child(label(
                        self.snapshot
                            .as_ref()
                            .map(|s| bytes(s.disk))
                            .unwrap_or_else(|| "…".into()),
                        17.,
                        p.ink,
                    )),
            )
            .child(
                column()
                    .flex_1()
                    .child(label("当前内存", 12., p.sub))
                    .child(label(
                        self.snapshot
                            .as_ref()
                            .and_then(|s| s.rss)
                            .map(bytes)
                            .unwrap_or_else(|| "—".into()),
                        17.,
                        p.ink,
                    )),
            );
        // Every category used to link to this same directory.
        stats = stats.child(choice(
            "storage-folder",
            "打开目录",
            false,
            p,
            cx.listener(|view, _, _, c| match data::location(&view.dir) {
                Ok(path) => c.open_with_system(&path),
                Err(err) => {
                    view.message = err.to_string();
                    view.failed = true;
                    c.notify();
                }
            }),
        ));
        if self.busy {
            stats = stats.child(label("读取中…", 12., p.sub));
        } else if self.pending.is_none() {
            stats = stats.child(button(
                "storage-refresh",
                "刷新",
                false,
                p,
                cx.listener(|view, _, _, c| {
                    view.message.clear();
                    view.failed = false;
                    view.refresh(c);
                }),
            ));
        }
        let mut overview = form_card(p)
            .p(px(16.))
            .gap(px(6.))
            .child(stats)
            .child(label(
                "分类显示内容和附件大小，本地数据总量包含数据库索引和空闲页。",
                12.,
                p.sub,
            ));
        if !self.message.is_empty() {
            overview = overview.child(label(
                self.message.clone(),
                12.,
                if self.failed { p.danger } else { p.sub },
            ));
        }
        if let Some(error) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.database_error.as_ref())
        {
            overview = overview.child(label(error.clone(), 12., p.danger));
        }
        let mut body = column().gap(px(16.)).child(overview);
        let only = self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.clipboard_only);
        for heading in ["剪贴板历史", "受保护的数据", "维护"] {
            let mut content = form_card(p);
            let mut has_content = false;
            for category in Category::ALL {
                let group = if category.clipboard() {
                    "剪贴板历史"
                } else if category.clearable() {
                    "维护"
                } else {
                    "受保护的数据"
                };
                if group != heading {
                    continue;
                }
                if only
                    && matches!(
                        category,
                        Category::Library | Category::Activity | Category::AdapterHistory
                    )
                {
                    continue;
                }
                if category == Category::Other
                    && self
                        .snapshot
                        .as_ref()
                        .is_none_or(|s| s.get(category).bytes == 0)
                {
                    continue;
                }
                content = content.child(self.category(category, p, cx));
                has_content = true;
            }
            if has_content {
                body = body.child(
                    column()
                        .gap(px(8.))
                        .child(label(heading, 15., p.ink).font_weight(FontWeight::SEMIBOLD))
                        .child(content),
                );
            }
        }
        body
    }
}

#[cfg(test)]
mod tests;
