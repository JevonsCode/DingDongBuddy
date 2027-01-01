use super::*;
use gpui_component::WindowExt as _;

impl EventEmitter<DismissEvent> for ClipOrganizer {}

impl ClipOrganizer {
    pub(crate) fn categories(
        store: Rc<Store>,
        owner: WeakEntity<Workspace>,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::new(store, owner, appearance, w, cx);
        view.tab = Tab::Rules;
        let focus = cx.focus_handle();
        w.focus(&focus);
        view.modal = Some(focus);
        view
    }

    pub(crate) fn close_categories(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if !self.key(false, w, c) {
            c.emit(DismissEvent);
        }
    }

    pub(super) fn category_frame(
        &self,
        page: Div,
        p: Palette,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> AnyElement {
        let Some(focus) = &self.modal else {
            return page.into_any_element();
        };
        // Restore modal routing when a save or a back action unmounts its text field.
        // A button can unmount while it owns focus (e.g. Continue editing).
        // A newly focused input is not in the previous frame's focus tree yet.
        let field_focused = self.editor.as_ref().is_some_and(|r| {
            [&r.name, &r.content, &r.source, &r.min, &r.max]
                .iter()
                .any(|f| f.focus_handle(c).is_focused(w))
        });
        if !field_focused && !focus.contains_focused(w, c) && !w.has_active_dialog(c) {
            w.focus(focus)
        }
        let editing = self.editor.is_some();
        let height = if editing {
            558.
        } else {
            (self.rules.len().clamp(3, 6) as f32) * 55. + 147.
        };
        let head = row()
            .w_full()
            .flex_none()
            .gap(px(8.))
            .when(editing, |v| {
                v.child(tile(
                    "categories-back",
                    "chevron-left",
                    "返回",
                    p.sub,
                    p.surface,
                    p,
                    c.listener(|s, _, w, c| s.close_categories(w, c)),
                ))
            })
            .child(
                label(
                    if editing {
                        "分类规则"
                    } else {
                        "剪贴板分类"
                    },
                    17.,
                    p.ink,
                )
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
                .min_w_0(),
            )
            .child(tile(
                "categories-close",
                "close",
                "关闭",
                p.sub,
                p.surface,
                p,
                c.listener(|s, _, w, c| {
                    if s.saving() {
                        return;
                    }
                    if s.confirm.is_some() || s.changed(c) {
                        s.close_categories(w, c)
                    } else {
                        c.emit(DismissEvent)
                    }
                }),
            ));
        div()
            .id("category-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(if p.dark { 0x070814a8 } else { 0x17233054 }))
            .flex()
            .justify_center()
            .items_center()
            .on_any_mouse_down(|_, _, c| c.stop_propagation())
            .on_scroll_wheel(|_, _, c| c.stop_propagation())
            .child(
                column()
                    .id("category-frame")
                    .track_focus(focus)
                    .tab_group()
                    .w((w.viewport_size().width - px(32.)).min(px(620.)))
                    .h((w.viewport_size().height - px(48.)).min(px(height)))
                    .min_h_0()
                    .rounded(px(18.))
                    .shadow_lg()
                    .bg(rgb(p.surface))
                    .border_1()
                    .border_color(rgb(p.border))
                    .overflow_hidden()
                    .on_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                        let m = e.keystroke.modifiers;
                        let save = e.keystroke.key == "s"
                            && (if cfg!(target_os = "macos") {
                                m.platform
                            } else {
                                m.control
                            })
                            && !m.alt
                            && !m.shift;
                        if e.keystroke.key == "escape" && !e.is_held {
                            s.close_categories(w, c)
                        } else if save && !e.is_held {
                            s.key(true, w, c);
                        } else if !m.modified()
                            && !w
                                .focused_input(c)
                                .is_some_and(|f| f.focus_handle(c).is_focused(w))
                            && s.paging(e)
                        {
                            c.notify();
                        }
                        c.stop_propagation();
                    }))
                    .child(head.px(px(18.)).pt(px(13.)).pb(px(9.)))
                    .child(page),
            )
            .into_any_element()
    }
}
