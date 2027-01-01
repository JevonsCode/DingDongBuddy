use super::*;
use crate::locale::ui;
use columns::{DATE, GAP, INSET, SCOPE, SOURCE, STATUS, TILE, TYPE, cell};
use gpui_component::tooltip::Tooltip;

impl ResourceManager {
    pub(super) fn record(
        &mut self,
        index: usize,
        item: std::sync::Arc<Item>,
        cols: Columns,
        search: &Matches,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = self.list.read(cx);
        let details = list.card_details(index, &item.id);
        let stats = details.and_then(|info| info.stats.as_deref());
        let scoped = item.kind == "skill" && details.is_some_and(|d| d.scoped);
        let scope = stats.map_or_else(
            || if scoped { ui("限定范围") } else { "—" },
            |s| ui(s.scope),
        );
        let summary = details
            .filter(|info| !info.summary.is_empty())
            .map(|info| info.summary.clone())
            .unwrap_or_else(|| item.summary());
        let summary = search.resource_summary(&item.title, summary, list.context(index));
        let marked = self.marked.is_marked(&item.id);
        let active = self.active_row == Some(index);
        let id = item.id.clone();
        let opening = item.clone();
        let enabled = item.enabled;
        let hover = p.kind(&item.kind).card;
        let for_toggle = item.clone();
        let owner = cx.weak_entity();
        let list_focus = self.list_focus.clone();
        let checkbox = widgets::selection_button(("manager-mark", index), marked, p).on_click(
            cx.listener(move |s, event: &ClickEvent, w, c| {
                c.stop_propagation();
                if matches!(event, ClickEvent::Mouse(_)) {
                    w.focus(&s.list_focus);
                }
                s.active_row = Some(index);
                s.marked.flip(&id);
                s.refresh_counts(c);
                c.notify();
            }),
        );
        let central = column()
            .flex_1()
            .min_w_0()
            .pr(px(18.))
            .justify_center()
            .gap(px(4.))
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        search
                            .line(item.title.clone(), 14., p.ink, p)
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .when(!cols.scope && scoped, |r| {
                        r.child(
                            label("限定范围", 11., p.accent)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .px(px(6.))
                                .rounded_full()
                                .bg(rgb(p.selection)),
                        )
                    })
                    .when(item.pinned, |r| r.child(icon("pin", p.accent, 14.))),
            )
            .when(!summary.is_empty(), |v| {
                v.child(
                    search
                        .line(summary, 12., p.sub, p)
                        .line_clamp(1)
                        .text_ellipsis(),
                )
            });
        let status_switch = row()
            .id((
                if enabled {
                    "manager-switch-off"
                } else {
                    "manager-switch-on"
                },
                index,
            ))
            .w(px(STATUS))
            .h(px(38.))
            .flex_shrink_0()
            .justify_center()
            .cursor_pointer()
            .tooltip(move |w, c| {
                Tooltip::new(ui(if enabled { "停用" } else { "启用" })).build(w, c)
            })
            .on_click(cx.listener(move |s, _, _, c| {
                c.stop_propagation();
                s.flip_enabled(&for_toggle, c);
            }))
            .child(switch_track(enabled, p));

        widgets::list_row(
            self.row_hints.row_id("manager-row", index),
            active,
            marked,
            hover,
            p,
        )
        .px(px(INSET - 1.))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, _, w, c| {
                s.row_hints.dismiss(index);
                s.active_row = Some(index);
                w.focus(&s.list_focus);
                c.notify();
            }),
        )
        .on_click(cx.listener(move |s, _, w, c| {
            s.active_row = Some(index);
            s.show_resource((*opening).clone(), w, c);
        }))
        .child(checkbox)
        .child(
            row()
                .id(("manager-kind-tile", index))
                .mx(px(GAP))
                .flex_shrink_0()
                .child(kind_tile(&item.kind, p, TILE))
                .tooltip({
                    let title = kind_name(&item.kind);
                    move |w, c| Tooltip::new(ui(title)).build(w, c)
                }),
        )
        .child(central)
        .when(cols.kind, |v| {
            v.child(
                label(kind_name(&item.kind), 12., p.sub)
                    .w(px(TYPE))
                    .flex_shrink_0()
                    .line_clamp(1)
                    .text_ellipsis(),
            )
        })
        .when(cols.scope, |v| {
            v.child(cell(("manager-scope", index), scope.into(), SCOPE, p))
        })
        .when(cols.usage, |v| {
            v.child(usage::compact(
                index,
                &item.kind,
                stats.map(|s| s.usage),
                cols.usage_width,
                p,
            ))
        })
        .when(cols.source, |v| {
            let source = match item.source.as_str() {
                "本地" => ui("本地").to_owned(),
                "本地编写" => ui("本地编写").to_owned(),
                "资源文件夹" => ui("资源文件夹").to_owned(),
                _ => item.source.clone(),
            };
            v.child(cell(("manager-source", index), source, SOURCE, p))
        })
        .when(cols.updated, |v| {
            let date = chrono::DateTime::from_timestamp_millis(item.updated)
                .map(|v| {
                    v.with_timezone(&chrono::Local)
                        .format("%Y/%m/%d")
                        .to_string()
                })
                .unwrap_or_default();
            v.child(cell(("manager-date", index), date, DATE, p))
        })
        .child(status_switch)
        .context_menu(move |menu, _, _| {
            let edit_owner = owner.clone();
            let edit = item.clone();
            let remove_owner = owner.clone();
            let remove = item.clone();
            menu.action_context(list_focus.clone())
                .item(
                    widgets::menu_action("编辑", "edit", p).on_click(move |_, w, c| {
                        let _ = edit_owner
                            .update(c, |s, c| s.edit_resource(Some((*edit).clone()), w, c));
                    }),
                )
                .separator()
                .item(
                    widgets::menu_action("删除", "delete", p).on_click(move |_, w, c| {
                        let _ = remove_owner.update(c, |s, c| {
                            s.open(Page::Delete(Section::Library, (*remove).clone()), w, c)
                        });
                    }),
                )
        })
        .into_any_element()
    }
}
