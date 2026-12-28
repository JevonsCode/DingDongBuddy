use crate::{
    design::*,
    session_launch::{Options, ReturnTarget},
};
use gpui::{prelude::*, *};

pub(crate) struct Source {
    body: String,
    fields: Vec<(&'static str, String)>,
    copy_id: Option<String>,
}
impl Source {
    pub(crate) fn new(detail: &str, target: &ReturnTarget) -> Self {
        let safe = |s: &str, max: usize| {
            let mut chars = s.chars().filter(|c| {
                !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            });
            let mut value: String = chars.by_ref().take(max).collect();
            if chars.next().is_some() {
                value.push('…');
            }
            value
        };
        let session = if target.conversation.is_empty() {
            &target.host_session
        } else {
            &target.conversation
        };
        let fields = [
            ("客户端", &target.client),
            ("会话", session),
            ("项目", &target.workspace),
        ]
        .into_iter()
        .filter_map(|(title, value)| {
            let shown = safe(value, 256);
            (!shown.is_empty()).then_some((title, shown))
        })
        .collect();
        Self {
            body: safe(
                &detail
                    .split_whitespace()
                    .take(383)
                    .collect::<Vec<_>>()
                    .join(" "),
                380,
            ),
            fields,
            copy_id: crate::session_launch::safe_id(session).then(|| session.clone()),
        }
    }
}

pub struct SessionReturn {
    summary: Source,
    choice: Options,
    note: String,
    busy: bool,
    copied: bool,
    appearance: Appearance,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl SessionReturn {
    pub(crate) fn new(
        summary: Source,
        choice: Options,
        appearance: Appearance,
        note: String,
        focus: FocusHandle,
    ) -> Self {
        Self {
            summary,
            choice,
            appearance,
            note,
            busy: false,
            copied: false,
            focus,
            scroll: ScrollHandle::new(),
        }
    }
    fn open(&mut self, project: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }

        let folder = self.choice.project.clone();
        let exact = self.choice.target.clone();

        if (project && folder.is_none()) || (!project && exact.is_none()) {
            return;
        }

        self.busy = true;
        cx.notify();

        cx.spawn(async move |this, c| {
            let r = c
                .background_executor()
                .spawn(async move {
                    if project {
                        crate::session_launch::open_project(
                            folder.as_deref().expect("selected project"),
                        )
                    } else {
                        crate::session_launch::run(exact.as_ref().expect("selected session"))
                    }
                })
                .await;

            let _ = this.update(c, |s, c| {
                s.busy = false;
                s.note = match r {
                    Ok(()) if project => crate::locale::ui("已打开项目目录").into(),
                    Ok(()) => crate::locale::ui("已向客户端发送打开请求").into(),
                    Err(e) => e.to_string(),
                };
                c.notify();
            });
        })
        .detach();
    }
}
impl Render for SessionReturn {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let title = row()
            .gap(px(8.))
            .child(icon("messages-square", p.accent, 19.))
            .child(label("提醒来源", 17., p.ink).font_weight(FontWeight::BOLD));
        let mut info = column()
            .w_full()
            .flex_shrink_0()
            .gap(px(10.))
            .bg(rgb(p.surface))
            .rounded(px(13.))
            .p(px(13.));
        for &(title, ref value) in &self.summary.fields {
            info = info.child(
                row()
                    .w_full()
                    .items_start()
                    .gap(px(9.))
                    .child(label(title, 12., p.sub).w(px(69.)).flex_shrink_0())
                    .child(
                        label(value.clone(), 13., p.ink)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden(),
                    ),
            );
        }
        let details = column()
            .id("session-return-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .gap(px(12.))
            .pr(px(7.))
            .child(
                label(self.summary.body.clone(), 14., p.ink)
                    .line_height(px(22.))
                    .flex_shrink_0()
                    .w_full(),
            )
            .when(!self.summary.fields.is_empty(), |v| v.child(info))
            .child(
                label(self.choice.reason, 13., p.sub)
                    .line_height(px(19.))
                    .flex_shrink_0()
                    .w_full(),
            );
        let open = self.choice.target.is_some();
        column()
            .size_full()
            .font(panel_font(w.text_system()))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, c| {
                if e.keystroke.key == "escape" {
                    c.stop_propagation();
                    w.remove_window();
                } else if scroll_page(&s.scroll, e) {
                    c.notify();
                    c.stop_propagation();
                }
            }))
            .px(px(18.))
            .py(px(14.))
            .gap(px(13.))
            .bg(rgb(p.bg))
            .child(preview_header(title, p))
            .child(scroll_region(&self.scroll, details))
            .when(!self.note.is_empty(), |v| {
                v.child(
                    label(self.note.clone(), 12., p.sub)
                        .line_clamp(2)
                        .flex_shrink_0(),
                )
            })
            .when(
                open || self.choice.project.is_some() || self.summary.copy_id.is_some(),
                |v| {
                    v.child(
                        row()
                            .w_full()
                            .justify_end()
                            .flex_wrap()
                            .flex_shrink_0()
                            .gap(px(7.))
                            .when_some(self.summary.copy_id.clone(), |v, id| {
                                v.child(button(
                                    "source-id",
                                    if self.copied {
                                        "已复制"
                                    } else {
                                        "复制会话 ID"
                                    },
                                    false,
                                    p,
                                    cx.listener(move |s, _, _, c| {
                                        c.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                                        s.copied = true;
                                        c.notify();
                                    }),
                                ))
                            })
                            .when(self.choice.project.is_some() && !self.busy, |v| {
                                v.child(button(
                                    "session-folder",
                                    "打开项目目录",
                                    !open,
                                    p,
                                    cx.listener(|s, _, _, c| s.open(true, c)),
                                ))
                            })
                            .when(open && !self.busy, |v| {
                                v.child(button(
                                    "session-retry",
                                    if self.note.is_empty() {
                                        "打开会话"
                                    } else {
                                        "重试打开会话"
                                    },
                                    true,
                                    p,
                                    cx.listener(|s, _, _, c| s.open(false, c)),
                                ))
                            })
                            .when(self.busy, |v| v.child(label("正在打开…", 13., p.sub))),
                    )
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ReturnTarget, Source};

    #[test]
    fn source_never_copies_a_shortened_or_disguised_identifier() {
        let mut target = ReturnTarget {
            client: "codex-cli".into(),
            conversation: "thread-01".into(),
            ..ReturnTarget::default()
        };
        let message = "Example\n\ntext";
        let shown = Source::new(message, &target);
        assert_eq!(shown.copy_id.as_deref(), Some("thread-01"));
        assert_eq!(shown.body, "Example text");
        target.conversation = "evil\u{202e}id".into();
        let shown = Source::new(message, &target);
        assert!(shown.copy_id.is_none());
        assert_eq!(&shown.fields[1].1, "evilid");
        target.conversation = "Z".repeat(400);
        let shown = Source::new(message, &target);
        assert!(shown.copy_id.is_none());
        assert!(shown.fields[1].1.ends_with('…'));
        target.conversation.clear();
        target.host_session = "local_0123".into();
        assert_eq!(
            Source::new(message, &target).copy_id.as_deref(),
            Some("local_0123")
        );
    }
}
