use super::*;
use crate::locale::ui;
use gpui_component::tooltip::Tooltip;

pub(super) fn badge(value: i64, active: bool, p: Palette) -> Div {
    label(
        value.to_string(),
        11.,
        if active { p.accent } else { p.sub },
    )
    .whitespace_nowrap()
    .flex_shrink_0()
    .px(px(5.))
    .rounded_full()
    .bg(rgb(if active { p.surface } else { p.field }))
}

impl Workspace {
    // Render only the groups that fit. The menu is populated lazily, so
    // scrolling the list doesn't rebuild a control for every group.
    pub(super) fn library_filters(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> Div {
        let overview = &self.content.read(cx).library;
        let width = f32::from(w.viewport_size().width) - 32.;
        let compact = width < 345.;
        let slots = (((width - 200.) / 99.).floor() as usize).max(1);
        let overflow = overview.groups.len() > slots;
        let visible = if overflow {
            slots - 1
        } else {
            overview.groups.len()
        };
        // Keep the count legible even for long, unbroken custom names.
        let cells = (visible + usize::from(overflow)).max(1);
        let cell_width = ((width - 200.) / cells as f32 - 5.).clamp(50., 154.);
        let selected = self.filter.strip_prefix(":group:");
        let mut bar = row().w_full().min_w_0().gap(px(5.));
        for (key, name, n) in [
            (":configurable-enabled", "已启用", overview.enabled),
            (":configurable-pinned", "已固定", overview.pinned),
        ] {
            let active = self.filter == key;
            bar = bar.child(
                choice(
                    key,
                    name,
                    active,
                    p,
                    cx.listener(move |s, _, _, c| {
                        s.set_filter(if active { String::new() } else { key.into() }, c)
                    }),
                )
                .gap(px(4.))
                .px(px(if compact { 4. } else { 7. }))
                .flex_shrink_0()
                .child(badge(n, active, p)),
            );
        }
        for (index, (group, n)) in overview.groups.iter().take(visible).enumerate() {
            let key = format!(":group:{group}");
            let active = self.filter == key;
            let count_width = 10. + 7. * n.to_string().len() as f32;
            let caption = crate::panel::fitted_line(
                group,
                px((cell_width - 16. - count_width).max(18.)),
                13.,
                FontWeight::NORMAL,
                w,
            );
            let tip = (caption != *group).then(|| group.clone());
            bar = bar.child(
                compact_control(row().id(("library-group", index)), p)
                    .flex_1()
                    .min_w_0()
                    .max_w(px(160.))
                    .gap(px(4.))
                    .px(px(6.))
                    .when(active, |b| b.bg(rgb(p.selection)))
                    .when(!active, |b| b.hover(move |b| b.bg(rgb(p.field))))
                    .child(
                        label(caption, 13., if active { p.accent } else { p.sub })
                            .min_w_0()
                            .truncate(),
                    )
                    .child(badge(*n, active, p))
                    .when_some(tip, |b, tip| {
                        b.tooltip(move |w, c| {
                            let name = tip.clone();
                            Tooltip::element(move |_, _| div().max_w(px(272.)).child(name.clone()))
                                .build(w, c)
                        })
                    })
                    .on_click(cx.listener(move |s, _, _, c| {
                        s.set_filter(if active { String::new() } else { key.clone() }, c)
                    })),
            );
        }
        if !overflow {
            return bar;
        }
        let active =
            selected.filter(|name| !overview.groups[..visible].iter().any(|(k, _)| k == name));
        let caption = active.unwrap_or(ui("分组"));
        let owner = cx.weak_entity();
        let ink = if active.is_some() { p.accent } else { p.sub };
        let text = crate::panel::fitted_line(
            caption,
            px((cell_width - 30.).max(18.)),
            13.,
            FontWeight::NORMAL,
            w,
        );
        bar.child(
            div().flex_1().max_w(px(154.)).min_w_0().child(
                compact_menu("library-groups", p)
                    .w_full()
                    .px(px(5.))
                    .when(active.is_some(), |b| b.bg(rgb(p.selection)))
                    .child(
                        row()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(4.))
                            .justify_center()
                            .child(
                                label(text, 13., ink)
                                    .font_weight(FontWeight::NORMAL)
                                    .truncate()
                                    .min_w_0(),
                            )
                            .child(icon("chevron-down", ink, 13.)),
                    )
                    .dropdown_menu(move |menu, w, c| {
                        let Some(ws) = owner.upgrade() else {
                            return menu;
                        };
                        let ws = ws.read(c);
                        let mut menu = menu
                            .min_w(px(176.))
                            .max_w(px(296.))
                            .max_h(px(250.))
                            .scrollable(true);
                        let overview = &ws.content.read(c).library;
                        for (key, title, n) in
                            std::iter::once((String::new(), ui("全部"), overview.total)).chain(
                                overview
                                    .groups
                                    .iter()
                                    .map(|(name, n)| (format!(":group:{name}"), name.as_str(), *n)),
                            )
                        {
                            let title = crate::panel::fitted_line(
                                title,
                                px(174.),
                                14.,
                                FontWeight::NORMAL,
                                w,
                            );
                            let target = owner.clone();
                            menu = menu.item(
                                PopupMenuItem::new(format!("{title}  ·  {n}"))
                                    .checked(ws.filter == key)
                                    .on_click(move |_, _, c| {
                                        let _ = target.update(c, |s, c| {
                                            if s.tab == 1 {
                                                s.set_filter(key.clone(), c)
                                            }
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            ),
        )
    }
}
