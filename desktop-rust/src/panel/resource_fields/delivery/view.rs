use super::{Agent, Panel};
use crate::{
    design::{
        Palette, button, column, focusable_control, icon, label, row, segment, segment_strip,
        switch_control,
    },
    locale::message,
    panel::{Form, Page},
};
use gpui::{prelude::*, *};

impl Panel {
    pub(in crate::panel::resource_fields) fn delivery_view(
        &self,
        form: &Form,
        p: Palette,
        c: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !matches!(&self.page,Page::Edit(item) if item.kind=="skill") {
            return None;
        }
        let skill = form.skill.as_ref()?;
        let current = &form.extra.delivery;
        let opts = &form.extra.agents;
        let can_install = skill.managed;
        let mut view = column()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(8.))
            .pb(px(8.))
            .child(
                focusable_control(row().id("delivery-toggle"), p)
                    .w_full()
                    .h(px(34.))
                    .cursor_pointer()
                    .gap(px(8.))
                    .child(icon("package", p.sub, 15.))
                    .child(
                        label("按 Agent 投递", 14., p.ink)
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .child(icon(
                        if opts.expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        p.sub,
                        15.,
                    ))
                    .on_click(c.listener(|s, _, _, c| {
                        if let Some(f) = &mut s.form {
                            f.extra.agents.expanded = !f.extra.agents.expanded;
                        }
                        c.notify()
                    })),
            );
        if !opts.expanded {
            return Some(view.into_any_element());
        }
        view=view.child(label(if can_install {"动态消息按需加载。用户级安装适用于所有项目，项目级安装仅适用于所选目录。"}else{"动态消息按需加载。如需本地安装，请先在「文件及版本」中导入完整的 Skill 文件夹。"},12.,p.sub).line_height(px(18.)));
        if opts.pending {
            view = view.child(label(
                "上次投递未完成，请检查目标目录后再次保存。",
                12.,
                p.danger,
            ));
        }
        if opts.unavailable || current.invalid {
            view = view.child(label(
                "未能读取完整的投递设置，请检查 Agent 接入。",
                12.,
                p.danger,
            ));
        }
        let (primary, others): (Vec<_>, Vec<_>) = opts.agents.iter().partition(|agent| {
            agent.available
                || current.mode(&agent.id) != "dynamic"
                || current.hooks.get(&agent.id) == Some(&true)
        });
        for agent in primary {
            view = view.child(self.delivery_agent(form, agent, can_install, p, c));
        }
        if current.project() {
            let names = form
                .extra
                .choices
                .iter()
                .filter(|(id, _)| form.extra.selected.contains(id))
                .map(|(_, name)| name.as_str())
                .collect::<Vec<_>>()
                .join("、");
            view = view.child(
                row()
                    .w_full()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(label("项目安装范围", 13., p.ink))
                    .child(
                        label(
                            if names.is_empty() {
                                crate::locale::ui("尚未选择项目").to_owned()
                            } else {
                                names
                            },
                            12.,
                            p.sub,
                        )
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis(),
                    )
                    .child(button(
                        "delivery-projects",
                        "选择项目",
                        false,
                        p,
                        c.listener(|s, _, w, c| s.show_trigger_picker(w, c)),
                    )),
            );
        }
        if !others.is_empty() {
            view = view.child(
                focusable_control(row().id("delivery-others"), p)
                    .w_full()
                    .h(px(34.))
                    .cursor_pointer()
                    .gap(px(8.))
                    .child(icon(
                        if opts.others {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        p.sub,
                        14.,
                    ))
                    .child(label(
                        message(
                            "未安装或不可用的 Agent（{count}）",
                            &[("count", &others.len().to_string())],
                        ),
                        12.,
                        p.sub,
                    ))
                    .on_click(c.listener(|s, _, _, c| {
                        if let Some(f) = &mut s.form {
                            f.extra.agents.others = !f.extra.agents.others;
                        }
                        c.notify()
                    })),
            );
            if opts.others {
                for agent in others {
                    view = view.child(self.delivery_agent(form, agent, can_install, p, c));
                }
            }
        }
        Some(view.into_any_element())
    }

    fn delivery_agent(
        &self,
        form: &Form,
        agent: &Agent,
        can_install: bool,
        p: Palette,
        c: &mut Context<Self>,
    ) -> Div {
        let current = &form.extra.delivery;
        let mut modes = segment_strip(p);
        for (mode, title) in [
            ("dynamic", "动态消息"),
            ("nativeUser", "用户级"),
            ("nativeProject", "项目级"),
        ] {
            let selected = current.mode(&agent.id) == mode;
            let id = agent.id.clone();
            if (mode != "dynamic" && (!agent.available || !can_install)) || current.invalid {
                modes = modes.child(
                    row()
                        .h(px(25.))
                        .px(px(9.))
                        .rounded(px(6.))
                        .when(selected, |r| r.bg(rgb(p.selection)))
                        .child(label(title, 12., if selected { p.accent } else { p.sub }))
                        .opacity(if selected { 1. } else { 0.5 }),
                );
            } else {
                modes = modes.child(segment(
                    SharedString::from(format!("delivery-{mode}-{id}")),
                    title,
                    selected,
                    p,
                    c.listener(move |s, _, _, c| {
                        if let Some(f) = &mut s.form {
                            f.extra.delivery.select(&id, mode);
                            s.error.clear();
                            c.notify();
                        }
                    }),
                ));
            }
        }
        let mut body = column()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(5.))
            .border_b_1()
            .border_color(rgb(p.divider))
            .pb(px(8.))
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.))
                    .flex_wrap()
                    .justify_between()
                    .child(
                        label(agent.name.clone(), 13., p.ink)
                            .flex_basis(px(142.))
                            .flex_grow()
                            .min_w_0()
                            .text_ellipsis(),
                    )
                    .child(modes.flex_shrink_0()),
            );
        if agent.id == "codex"
            && form.extra.agents.impeccable
            && current.mode("codex") == "nativeProject"
        {
            let on = current.hooks.get("codex") == Some(&true);
            if (can_install && agent.available) || on {
                body = body.child(
                    row()
                        .w_full()
                        .gap(px(8.))
                        .child(
                            label(
                                "Impeccable 项目 Hooks 仍需在 Codex /hooks 中批准",
                                12.,
                                p.sub,
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                        .child(switch_control(
                            "delivery-impeccable",
                            on,
                            p,
                            c.listener(move |s, _, _, c| {
                                if let Some(f) = &mut s.form {
                                    if on {
                                        f.extra.delivery.hooks.remove("codex");
                                    } else {
                                        f.extra.delivery.hooks.insert("codex".into(), true);
                                    }
                                    c.notify();
                                }
                            }),
                        )),
                );
            }
        }
        body
    }
}
