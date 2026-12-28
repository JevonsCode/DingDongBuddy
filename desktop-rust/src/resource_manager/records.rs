use super::*;
use crate::locale::ui;
use columns::{DATE, GAP, INSET, SCOPE, SOURCE, STATUS, TILE, TYPE, cell};
use gpui_component::tooltip::Tooltip;

impl ResourceManager {
    pub(super) fn record(
        &mut self,
        index: usize,
        item: Item,
        cols: Columns,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (scope, usage) = if cols.scope || cols.usage {
            self.row_facts(&item)
        } else {
            Default::default()
        };
        let marked = self.marked.is_marked(&item.id);
        let active = self.active_row == Some(index);
        let id = item.id.clone();
        let opening = item.clone();
        let enabled = item.enabled;
        let hover = p.kind(&item.kind).card;
        let for_toggle = item.clone();
        let owner = cx.weak_entity();
        let checkbox = row()
            .id(("manager-mark", index))
            .w(px(32.))
            .h_full()
            .flex_shrink_0()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |s, _, w, c| {
                c.stop_propagation();
                w.focus(&s.list_focus);
                s.active_row = None;
                s.marked.flip(&id);
                s.refresh_counts(c);
                c.notify();
            }))
            .child(check_mark(marked, p));
        let summary = self
            .list
            .read(cx)
            .card_details(index, &item.id)
            .filter(|info| !info.summary.is_empty())
            .map(|info| info.summary.clone())
            .unwrap_or_else(|| item.summary());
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
                        label(item.title.clone(), 14., p.ink)
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_clamp(1)
                            .text_ellipsis(),
                    )
                    .when(item.pinned, |r| r.child(icon("pin", p.accent, 14.))),
            )
            .when(!summary.is_empty(), |v| {
                v.child(label(summary, 12., p.sub).line_clamp(1).text_ellipsis())
            });
        let status_switch = row()
            .id(("manager-status-switch", index))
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

        row()
            .id(("manager-row", index))
            .w_full()
            .h(px(widgets::ROW_HEIGHT))
            .px(px(INSET))
            .border_b_1()
            .border_color(rgb(if active { p.accent } else { p.divider }))
            .cursor_pointer()
            .bg(rgb(if marked {
                p.selection
            } else if active {
                p.bg
            } else {
                p.surface
            }))
            .hover(move |v| v.bg(rgb(if marked { p.selection } else { hover })))
            .on_click(cx.listener(move |s, _, w, c| {
                s.show_resource(opening.clone(), w, c);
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
                v.child(cell(("manager-scope", index), scope, SCOPE, p))
            })
            .when(cols.usage, |v| {
                v.child(cell(("manager-usage", index), usage, cols.usage_width, p))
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
                menu.item(PopupMenuItem::new(ui("编辑")).on_click(move |_, w, c| {
                    let _ = edit_owner.update(c, |s, c| s.edit_resource(Some(edit.clone()), w, c));
                }))
                .separator()
                .item(PopupMenuItem::new(ui("删除")).on_click(move |_, w, c| {
                    let _ = remove_owner.update(c, |s, c| {
                        s.open(Page::Delete(Section::Library, remove.clone()), w, c)
                    });
                }))
            })
            .into_any_element()
    }
}
