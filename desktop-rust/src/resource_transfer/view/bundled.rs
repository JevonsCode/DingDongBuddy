use super::*;
use crate::design::{icon, kind_icon, tag};

impl TransferView {
    fn restore_bundled(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.bundled.is_some() {
            return;
        }
        self.busy = true;
        self.notice.clear();
        cx.notify();
        let dir = self.dir.clone();
        let keep_alive = cx.entity();
        let job = cx.background_executor().spawn(async move {
            crate::bridge::library_api::bundled::restore(&Store::open(&dir, false)?)
        });
        cx.spawn(async move |this, c| {
            let result = job.await;
            let _ = this.update(c, |s, c| {
                s.busy = false;
                match result {
                    Ok(added) => {
                        if added.skill || added.prompt {
                            c.emit(TransferEvent::Imported);
                        }
                        s.bundled = Some(added);
                    }
                    Err(cause) => {
                        // Never expose filesystem paths, SQL or underlying response text.
                        let error = if cause.is::<std::io::Error>() {
                            "无法写入内置资源，请检查数据目录权限和剩余空间后重试。"
                        } else if cause.is::<rusqlite::Error>() {
                            "无法保存内置资源，请稍后重试。"
                        } else {
                            "未能补回内置资源，未更改资源库。请重试。"
                        };
                        s.notice = ui(error).to_owned();
                        c.emit(TransferEvent::ImportNotice(error));
                    }
                }
                c.notify();
            });
            drop(keep_alive);
        })
        .detach();
    }

    pub(super) fn bundled_card(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let result = self.bundled.as_ref();
        let item = |kind, name: String, detail, added: Option<bool>| {
            row()
                .w_full()
                .gap(px(12.))
                .py(px(14.))
                .child(
                    row()
                        .size(px(36.))
                        .flex_none()
                        .rounded(px(10.))
                        .justify_center()
                        .bg(rgb(p.selection))
                        .child(icon(kind_icon(kind), p.accent, 20.)),
                )
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(label(name, 14., p.ink).font_weight(FontWeight::SEMIBOLD))
                        .child(label(detail, 13., p.sub)),
                )
                .when_some(added, |r, added| {
                    r.child(div().flex_none().child(if added {
                        tag("已补回", p.success, p.success_bg)
                    } else {
                        tag("已跳过", p.sub, p.field)
                    }))
                })
        };
        column()
            .id("bundled-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .items_center()
            .child(
                column()
                    .w_full()
                    .max_w(px(550.))
                    .flex_shrink_0()
                    .p(px(16.))
                    .gap(px(16.))
                    .child(label(
                        "只补回缺少的资源。已有项目、同类型的同名项目和相同来源的 Skill 会跳过。",
                        13.,
                        p.sub,
                    ))
                    .child(
                        column()
                            .w_full()
                            .px(px(16.))
                            .rounded(px(14.))
                            .border_1()
                            .border_color(rgb(p.divider))
                            .child(item(
                                "skill",
                                "DingDong Configure".to_owned(),
                                "允许 Agent 按需加载配置指南，不在会话摘要中显示。",
                                result.map(|a| a.skill),
                            ))
                            .child(div().w_full().h(px(1.)).bg(rgb(p.divider)))
                            .child(item(
                                "prompt",
                                "回复末尾添加 🌟".to_owned(),
                                "用于验证提示词是否生效，默认手动启用。",
                                result.map(|a| a.prompt),
                            )),
                    )
                    .when(!self.notice.is_empty(), |v| {
                        v.child(
                            row()
                                .w_full()
                                .gap(px(8.))
                                .child(icon("circle-alert", p.danger, 16.))
                                .child(label(self.notice.clone(), 13., p.danger).flex_1()),
                        )
                    })
                    .when(result.is_none(), |v| {
                        v.child(row().justify_end().child(button(
                            "restore-bundled",
                            "确认补回",
                            true,
                            p,
                            cx.listener(|s, _, _, c| s.restore_bundled(c)),
                        )))
                    }),
            )
            .into_any_element()
    }
}
