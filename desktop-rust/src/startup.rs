use crate::{design::*, store::IndexProgress, workspace::Workspace};
use gpui::{prelude::*, *};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

pub struct Startup {
    progress: Arc<IndexProgress>,
    pub workspace: Option<Entity<Workspace>>,
    pub error: Option<String>,
}
impl Startup {
    pub fn new(progress: Arc<IndexProgress>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, c| {
            loop {
                c.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let waiting = this.update(c, |s, c| {
                    if s.workspace.is_some() || s.error.is_some() {
                        return false;
                    }
                    c.notify();
                    true
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        Self {
            progress,
            workspace: None,
            error: None,
        }
    }
}
impl Render for Startup {
    fn render(&mut self, w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(workspace) = &self.workspace {
            return workspace.clone().into_any_element();
        }
        let p = palette(matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let total = self.progress.total.load(Ordering::Relaxed);
        let indexed = self.progress.indexed.load(Ordering::Relaxed).min(total);
        let mut body = column()
            .size_full()
            .font(crate::design::panel_font(w.text_system()))
            .when(self.error.is_none(), drag_surface)
            .bg(rgb(p.bg))
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(mascot());
        if let Some(error) = &self.error {
            body = body
                .child(label("无法打开本地数据", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(label(error.clone(), 12., p.sub).px(px(20.)));
        } else if total > 0 {
            body = body
                .child(label("正在建立搜索索引", 15., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(
                    div()
                        .w(px(170.))
                        .h(px(4.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(p.field))
                        .child(
                            div()
                                .h_full()
                                .w(relative(indexed as f32 / total as f32))
                                .bg(rgb(p.accent)),
                        ),
                )
                .child(label(
                    crate::locale::message(
                        "{indexed} / {total} 条",
                        &[
                            ("indexed", &indexed.to_string()),
                            ("total", &total.to_string()),
                        ],
                    ),
                    11.,
                    p.sub,
                ));
        } else {
            body =
                body.child(label("正在打开内容库", 15., p.ink).font_weight(FontWeight::SEMIBOLD));
        }
        if self.error.is_some() && cfg!(windows) {
            body = body.child(button("startup-close", "关闭", false, p, |_, _, cx| {
                cx.quit()
            }));
        }
        body.into_any_element()
    }
}
