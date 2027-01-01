//! Compact history filters. Scope, content type, source and classification
//! are independent. Hiding this panel never hides an active restriction.
use super::*;
use crate::locale::ui;
use crate::store::clip_rules::CategoryRule;
use gpui_component::tooltip::Tooltip;

const TYPES: [&str; 10] = [
    "text",
    "url",
    "json",
    "code",
    "command",
    "file",
    "image",
    "path",
    "email",
    "sensitive",
];
#[derive(Clone, Copy)]
enum Axis {
    Kind,
    Source,
    Rule,
    Group,
}

// Leave room for all four controls, including three gaps and both page margins.
// A wide viewport should not turn a two-character filter into a full-width bar.
fn picker_width(viewport: f32, axis: Axis, picked: bool, long_category: bool) -> f32 {
    let available = ((viewport - 32. - 3. * 6.) / 4.).floor();
    let cap = if picked {
        124.
    } else if long_category {
        88.
    } else {
        74.
    };
    let width = available.clamp(54., cap);
    // Distribute the same space on every render, even when some choices
    // expand to show their new labels.
    if long_category && available < 94. {
        width
            + match axis {
                Axis::Rule => 12.,
                Axis::Kind | Axis::Group => -6.,
                Axis::Source => 0.,
            }
    } else {
        width
    }
}

impl Workspace {
    fn manage_categories(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.status.clipboard_mode.modules().clipboard {
            return;
        }
        self.present(Page::Manager, w, cx);
        if let Some((handle, panel)) = self.pages.get("manager").cloned() {
            // Let the popup menu dismiss and the workspace borrow end before
            // creating inputs and resolving focus in the manager's window.
            cx.defer_in(w, move |_, popup, c| {
                // The dialog guard reads Root. Borrow only the window here.
                if let Ok(true) = c.update_window(handle.into(), |_, mgr, c| {
                    panel.update(c, |s, c| s.request_categories(mgr, c)).is_ok()
                }) {
                    platform::hide(popup);
                }
            });
        }
    }

    pub(super) fn refresh_history_options(&mut self, groups: anyhow::Result<Vec<String>>) {
        self.rule_options = self
            .store
            .clip_rules()
            .unwrap_or_default()
            .into_iter()
            .filter(|rule| rule.enabled)
            .map(|rule| (rule.id, rule.name))
            .collect();
        if !self.rule_options.iter().any(|(id, _)| id == &self.rule_id) {
            self.rule_id.clear();
        }
        match groups {
            Ok(groups) => {
                // Follow a selection that moved, but preserve the user's viewport
                // when sorting on another page or while browsing all groups.
                let follow = self
                    .group_strip
                    .showing_selection(&self.groups, &self.filter);
                GroupView::Popup.reconcile(&self.store, &mut self.filter, &groups);
                self.group_strip.sync(&groups, &self.filter, follow);
                self.groups = groups;
            }
            Err(error) => self.notice = error.to_string(),
        }
        if let Err(error) = self.computer.refresh(&self.store, &self.filter) {
            self.notice = error.to_string();
        }
        self.sources = self.store.history_sources(&self.filter).unwrap_or_default();
    }

    pub(super) fn has_history_filter(&self) -> bool {
        self.tab == 2
            && (!self.filter.is_empty()
                || !self.source.is_empty()
                || !self.computer.selected.is_empty()
                || !self.rule_id.is_empty()
                || !self.clip_kind.is_empty()
                || self.sort_copies)
    }

    /// Ctrl+R follows the original three-step cycle. Clicking the filter
    /// icon just collapses the panel, leaving its summary available.
    pub(super) fn cycle_history_filter(&mut self, cx: &mut Context<Self>) {
        if self.filters_open && self.has_history_filter() {
            self.reset_history_filter(cx);
        } else {
            self.toggle_filter(cx);
        }
    }

    fn reset_history_filter(&mut self, cx: &mut Context<Self>) {
        self.source.clear();
        self.computer.selected.clear();
        self.rule_id.clear();
        self.clip_kind.clear();
        self.sort_copies = false;
        self.set_filter(String::new(), cx);
    }

    fn rule_label(&self) -> &str {
        self.rule_options
            .iter()
            .find(|(id, _)| id == &self.rule_id)
            .map_or("", |(id, name)| CategoryRule::label(id, name))
    }

    fn filter_summary(&self) -> String {
        let scope = match self.filter.as_str() {
            ":pinned" => ui("已固定"),
            ":archive" => ui("归档"),
            s => s.strip_prefix(":group:").unwrap_or(""),
        };
        let kind = if self.clip_kind.is_empty() {
            ""
        } else {
            ui(kind_name(&self.clip_kind))
        };
        let sort = if self.sort_copies {
            ui("按复制次数")
        } else {
            ""
        };
        [
            scope,
            kind,
            self.source.as_str(),
            self.computer.label(),
            self.rule_label(),
            sort,
        ]
        .into_iter()
        .filter(|label| !label.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    }

    fn picker(&self, axis: Axis, p: Palette, w: &Window, cx: &mut Context<Self>) -> Div {
        let (id, title, all, current) = match axis {
            Axis::Kind => ("type-filter", "类型", "全部类型", self.clip_kind.as_str()),
            Axis::Source => ("source-filter", "来源", "全部来源", self.source.as_str()),
            Axis::Rule => (
                "clip-category-filter",
                "分类",
                "全部分类",
                self.rule_id.as_str(),
            ),
            Axis::Group => (
                "history-group-filter",
                "分组",
                "全部",
                self.filter.strip_prefix(":group:").unwrap_or(""),
            ),
        };
        let name = if current.is_empty() {
            ui(title)
        } else {
            match axis {
                Axis::Kind => ui(kind_name(current)),
                Axis::Rule => self.rule_label(),
                _ => current,
            }
        };
        let picked = !current.is_empty();
        // A Button's popover measures its trigger at max-content width. Fit
        // custom source names before handing it the label so a long unbroken
        // string cannot be painted over adjacent pickers in narrow windows.
        let width = picker_width(
            f32::from(w.viewport_size().width),
            axis,
            picked,
            ui("分类").chars().count() > 5,
        );
        let compact = width < 86.;
        let inset = if compact { 3. } else { 6. };
        let size = if compact { 12. } else { 13. };
        let full = crate::panel::fitted_line(
            name,
            px(width - inset * 2. - 18.),
            size,
            FontWeight::NORMAL,
            w,
        );
        let detail = name.to_owned();
        let active = current.to_owned();
        let ink = if picked { p.accent } else { p.sub };
        let fill = if picked { p.selection } else { p.field };
        let owner = cx.weak_entity();
        div().w(px(width)).flex_shrink_0().min_w_0().child(
            compact_menu(id, p)
                .w_full()
                .min_w_0()
                .px(px(inset))
                .bg(rgb(fill))
                .when(detail != full, |b| {
                    b.tooltip(detail.chars().take(120).collect::<String>())
                })
                .child(
                    row()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .gap(px(3.))
                        .justify_center()
                        .child(
                            label(full, size, ink)
                                .font_weight(FontWeight::NORMAL)
                                .min_w_0()
                                .truncate(),
                        )
                        .child(icon("chevron-down", ink, 12.)),
                )
                .dropdown_menu(move |menu, w, c| {
                    let mut values = vec![(String::new(), ui(all).to_owned())];
                    if let Some(ws) = owner.upgrade() {
                        let ws = ws.read(c);
                        match axis {
                            Axis::Kind => values.extend(
                                TYPES
                                    .into_iter()
                                    .map(|k| (k.to_owned(), ui(kind_name(k)).to_owned())),
                            ),
                            Axis::Source => values.extend(
                                ws.sources
                                    .iter()
                                    .filter(|s| !s.is_empty())
                                    .map(|s| (s.clone(), s.clone())),
                            ),
                            Axis::Rule => {
                                values.extend(ws.rule_options.iter().map(|(id, name)| {
                                    (id.clone(), CategoryRule::label(id, name).to_owned())
                                }))
                            }
                            Axis::Group => {
                                values.extend(ws.groups.iter().map(|s| (s.clone(), s.clone())))
                            }
                        }
                    }
                    let mut menu = menu
                        .min_w(px(152.))
                        .max_w(px(296.))
                        .max_h(px(250.))
                        .scrollable(true);
                    for (key, label) in values {
                        let label =
                            crate::panel::fitted_line(&label, px(223.), 14., FontWeight::NORMAL, w);
                        let target = owner.clone();
                        menu =
                            menu.item(PopupMenuItem::new(label).checked(key == active).on_click(
                                move |_, _, c| {
                                    let _ = target.update(c, |s, c| {
                                        if s.tab != 2 {
                                            return;
                                        }
                                        match axis {
                                            Axis::Kind => s.clip_kind.clone_from(&key),
                                            Axis::Source => s.source.clone_from(&key),
                                            Axis::Rule => s.rule_id.clone_from(&key),
                                            Axis::Group => {
                                                let scope = if key.is_empty() {
                                                    String::new()
                                                } else {
                                                    format!(":group:{key}")
                                                };
                                                return s.set_filter(scope, c);
                                            }
                                        }
                                        s.reset_selection();
                                        s.reload(c);
                                    });
                                },
                            ));
                    }
                    if matches!(axis, Axis::Group | Axis::Rule) {
                        let target = owner.clone();
                        menu = menu.separator().item(
                            PopupMenuItem::new(ui(if matches!(axis, Axis::Rule) {
                                "管理分类"
                            } else {
                                "管理分组和分类"
                            }))
                            .on_click(move |_, w, c| {
                                let _ = target.update(c, |s, c| {
                                    if matches!(axis, Axis::Rule) {
                                        s.manage_categories(w, c)
                                    } else {
                                        s.present(Page::ClipOrganizer, w, c)
                                    }
                                });
                            }),
                        );
                    }
                    menu
                }),
        )
    }

    pub(super) fn history_filters(&self, p: Palette, w: &Window, cx: &mut Context<Self>) -> Div {
        let active = self.has_history_filter();
        // On compact rows an OS-style tooltip covers the pickers below.
        // Put the hint in the free space before the actions when it fits.
        let inline = self.filters_open && w.viewport_size().width >= px(348.);
        let hint = |id: &'static str, text: &'static str, extra: f32| {
            icon_control(id, p)
                .relative()
                .group(id)
                .when(inline, |v| {
                    v.child(
                        label(text, 12., p.dim)
                            .absolute()
                            .right(px(35. + extra))
                            .whitespace_nowrap()
                            .opacity(0.)
                            .group_hover(id, |v| v.opacity(1.)),
                    )
                })
                .when(!inline, |v| {
                    v.tooltip(move |w, c| Tooltip::element(move |_, _| ui(text)).build(w, c))
                })
        };
        let clear = hint("reset-history-filter", "清除筛选", 0.)
            .child(icon("close", p.sub, 16.))
            .on_click(cx.listener(|s, _, _, c| s.reset_history_filter(c)));
        if !self.filters_open {
            let summary = self.filter_summary();
            let caption = crate::panel::fitted_line(
                &summary,
                w.viewport_size().width - px(119.),
                13.,
                FontWeight::NORMAL,
                w,
            );
            return row()
                .w_full()
                .gap(px(7.))
                .child(
                    compact_control(row().id("active-history-filter"), p)
                        .flex_1()
                        .min_w_0()
                        .h(px(30.))
                        .px(px(9.))
                        .gap(px(6.))
                        .cursor_pointer()
                        .rounded_full()
                        .bg(rgb(p.selection))
                        .on_click(cx.listener(|s, _, _, c| s.toggle_filter(c)))
                        .child(icon("filter", p.accent, 15.))
                        .child(label(caption, 13., p.accent).flex_1().min_w_0().truncate())
                        .tooltip(move |w, c| {
                            let text = summary.clone();
                            Tooltip::element(move |_, _| text.clone()).build(w, c)
                        }),
                )
                .child(clear);
        }
        column()
            .w_full()
            .gap(px(6.))
            .child(
                row()
                    .w_full()
                    .gap(px(4.))
                    .children(
                        [("", "全部"), (":pinned", "已固定"), (":archive", "归档")]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (id, title))| {
                                choice(
                                    ("scope", i),
                                    title,
                                    self.filter == id,
                                    p,
                                    cx.listener(move |s, _, _, c| s.set_filter(id.into(), c)),
                                )
                                .px(px(5.))
                                .rounded_full()
                                .flex_shrink_0()
                            }),
                    )
                    .child(div().flex_1())
                    // Never place a newly-appeared clear button under the
                    // pointer that just switched sort order.
                    .when(active, |v| v.child(clear))
                    .child(
                        hint(
                            "history-sort",
                            if self.sort_copies {
                                if inline {
                                    "按时间"
                                } else {
                                    "改为按时间排序"
                                }
                            } else if inline {
                                "按次数"
                            } else {
                                "改为按复制次数排序"
                            },
                            if active { TOOL_SIZE + 4. } else { 0. },
                        )
                        .when(self.sort_copies, |v| v.bg(rgb(p.selection)))
                        .child(icon(
                            if self.sort_copies { "chart" } else { "clock-3" },
                            if self.sort_copies { p.accent } else { p.sub },
                            16.,
                        ))
                        .on_click(cx.listener(|s, _, _, c| {
                            s.sort_copies = !s.sort_copies;
                            s.reset_selection();
                            s.reload(c)
                        })),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(px(6.))
                    .child(self.picker(Axis::Group, p, w, cx))
                    .child(self.picker(Axis::Kind, p, w, cx))
                    .child(self.picker(Axis::Source, p, w, cx))
                    .child(self.picker(Axis::Rule, p, w, cx)),
            )
            .when(!self.groups.is_empty(), |view| {
                view.child(self.group_bar(p, w, cx))
            })
            .when(self.computer.visible(), |view| {
                view.child(self.computer.picker(p, w, cx, |s, id, c| {
                    if s.tab == 2 {
                        s.computer.selected = id;
                        s.reset_selection();
                        s.reload(c);
                    }
                }))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Axis, picker_width};

    #[test]
    fn all_mixed_filter_states_fit_even_when_the_category_label_is_long() {
        for viewport in [318., 334., 350., 390., 410., 420., 628., 1536.] {
            for localized in [false, true] {
                for mask in 0..16 {
                    let mut used = 50.;
                    for (i, axis) in [Axis::Group, Axis::Kind, Axis::Source, Axis::Rule]
                        .into_iter()
                        .enumerate()
                    {
                        let picked = mask & (1 << i) != 0;
                        let width = picker_width(viewport, axis, picked, localized);
                        assert!(width >= 60.);
                        if !picked && i == 0 {
                            assert!(width <= 88.);
                        }
                        used += width;
                    }
                    assert!(used <= viewport);
                }
            }
        }
    }
}
