use super::*;
use crate::store::tray;

#[derive(Clone)]
pub(super) struct ProfileDrag {
    panel: EntityId,
    ids: Rc<[String]>,
    from: usize,
    name: String,
    hue: u32,
    once: bool,
    palette: Palette,
}

impl ProfileDrag {
    pub(super) fn new(
        panel: EntityId,
        ids: Rc<[String]>,
        from: usize,
        item: &Value,
        palette: Palette,
    ) -> Self {
        let id = &ids[from];
        let name = display_name(id, item["name"].as_str().unwrap_or(id)).to_owned();
        let hue = tray::color(
            item["color"]
                .as_str()
                .unwrap_or(tray::default_appearance(id).0),
        );
        Self {
            panel,
            from,
            ids,
            name,
            hue,
            once: item["temporary"] == true,
            palette,
        }
    }

    fn marker(&self) -> Div {
        row()
            .size(px(14.))
            .flex_none()
            .rounded_full()
            .justify_center()
            .bg(rgb(self.hue))
            .when(self.once, |v| v.child(icon("clock-3", 0xffffff, 12.)))
    }

    pub(super) fn heading(&self, title: Div) -> Div {
        let p = self.palette;
        row()
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .child(
                row()
                    .id(("profile-grip", self.from))
                    .w(px(22.))
                    .h(px(34.))
                    .flex_none()
                    .rounded(px(6.))
                    .justify_center()
                    .cursor_grab()
                    .hover(move |v| v.bg(rgb(p.field)))
                    .tooltip(|w, c| {
                        gpui_component::tooltip::Tooltip::new(crate::locale::ui("调整顺序"))
                            .build(w, c)
                    })
                    .on_drag(self.clone(), |drag, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| drag.clone())
                    })
                    .child(icon("grip-vertical", p.dim, 16.)),
            )
            .child(self.marker())
            .child(title)
    }

    pub(super) fn target(&self, row: Div, cx: &mut Context<ReminderPanel>) -> Stateful<Div> {
        let to = self.from;
        let panel = self.panel;
        let last = to + 1 == self.ids.len();
        let p = self.palette;
        row.id(("profile-target", to))
            .when(to == 0, |v| v.rounded_t(px(11.)))
            .when(last, |v| v.rounded_b(px(11.)))
            .drag_over::<Self>(move |v, drag, _, _| {
                if drag.panel != panel || drag.from == to {
                    return v;
                }
                let v = v.bg(rgb(p.selection)).border_color(rgb(p.accent));
                if drag.from < to {
                    v.border_b_2()
                } else {
                    v.border_t_2()
                }
            })
            .on_drop(cx.listener(move |s, drag: &Self, _, cx| {
                if drag.panel != panel || drag.from == to || s.edit.is_some() {
                    return;
                }
                let result = s.store.move_reminder(&drag.ids, drag.from, to);
                s.refresh();
                match result {
                    Ok(()) => {
                        s.notice.clear();
                        cx.emit(ProfilesChanged);
                    }
                    Err(error) => {
                        s.order_issue = Some((
                            to.min(s.entries.len().saturating_sub(1)),
                            local_error(error),
                        ))
                    }
                }
                cx.notify();
            }))
    }
}

// This local GPUI drag never puts a user-defined reminder on the clipboard.
impl Render for ProfileDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        row()
            .gap(px(8.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(9.))
            .bg(rgb(p.surface))
            .shadow_md()
            .child(self.marker())
            .child(
                label(short_caption(&self.name, 20), 13., p.ink)
                    .truncate()
                    .max_w(px(220.)),
            )
    }
}

impl ReminderPanel {
    pub(super) fn scroll_drag(
        &mut self,
        e: &DragMoveEvent<ProfileDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if e.drag(cx).panel != cx.entity_id() {
            return;
        }
        if crate::design::scroll_drag_edge(&self.list_scroll, e.event.position) {
            cx.notify();
        }
    }
}
