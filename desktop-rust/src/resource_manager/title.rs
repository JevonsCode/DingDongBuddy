//! The manager and OS close paths share the same leave guard. The history
//! records destinations only. No query, item, or editor data is retained.
use super::*;
use gpui_component::tooltip::Tooltip;

const LIMIT: usize = 32;

#[derive(Default)]
pub(super) struct Trail {
    pages: Vec<Destination>,
    at: usize,
    pending: Option<usize>,
}

impl Trail {
    fn step(&self, forward: bool) -> Option<(usize, Destination)> {
        let index = if forward {
            self.at.checked_add(1)?
        } else {
            self.at.checked_sub(1)?
        };
        Some((index, *self.pages.get(index)?))
    }

    pub(super) fn visit(&mut self, from: Destination, to: Destination) {
        if self.pages.get(self.at) != Some(&from) {
            self.pages = vec![from];
            self.at = 0;
            self.pending = None;
        }
        if let Some(index) = self.pending.take()
            && self.pages.get(index) == Some(&to)
        {
            self.at = index;
            return;
        }
        self.pages.truncate(self.at + 1);
        self.pages.push(to);
        if self.pages.len() > LIMIT {
            self.pages.remove(0);
        }
        self.at = self.pages.len() - 1;
    }

    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
}

impl ResourceManager {
    pub(super) fn travel(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_only()
            || self.pending_leave.is_some()
            || self.pending_close
            || self.confirm_delete.is_some()
            || self.removing(cx)
            || w.has_active_dialog(cx)
        {
            return;
        }
        if let Some((index, dest)) = self.trail.step(forward) {
            self.trail.pending = Some(index);
            self.navigate(dest, w, cx);
        }
    }

    pub(super) fn request_exit(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.removing(c) {
            return;
        }
        if self.modules.clipboard
            && let Some(view) = &self.categories
        {
            view.update(c, |s, c| s.close_categories(w, c));
            return;
        }
        if self.dirty(c) {
            self.trail.cancel();
            self.pending_close = true;
            self.pending_leave = None;
            self.pending_source = None;
            self.after_leave = AfterLeave::Navigate;
            self.confirm_delete = None;
            c.notify();
        } else {
            w.remove_window();
        }
    }

    pub(super) fn title_row(
        &self,
        p: Palette,
        w: &Window,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let nav = |forward: bool| {
            let (id, glyph, key) = if forward {
                ("manager-forward", "chevron-right", "Alt+→")
            } else {
                ("manager-backward", "chevron-left", "Alt+←")
            };
            let step = self.trail.step(forward).filter(|_| !blocked);
            let el = row()
                .id(id)
                .size(px(28.))
                .justify_center()
                .rounded(px(8.))
                .child(icon(glyph, p.sub, 17.));
            if let Some((_, page)) = step {
                focusable_control(el, p)
                    .cursor_pointer()
                    .hover(move |v| v.bg(rgb(p.field)))
                    .tooltip(move |w, c| {
                        Tooltip::element(move |_, _| {
                            format!("{} · {key}", crate::locale::ui(page.label()))
                        })
                        .build(w, c)
                    })
                    .on_click(cx.listener(move |s, _, w, c| s.travel(forward, w, c)))
            } else {
                el.opacity(0.36)
            }
        };
        let compact = !self.clipboard_only() && self.sidebar_width(w) < 160.;
        let width = if self.clipboard_only() {
            190.
        } else {
            self.sidebar_width(w)
        };
        let brand = row()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .gap(px(9.))
            .when(compact, |v| v.justify_center())
            .when(!compact, |v| v.pl(px(21.)))
            .child(mascot())
            .when(!compact, |v| {
                v.child(label(
                    if self.clipboard_only() {
                        "剪贴板历史"
                    } else {
                        "资源管理"
                    },
                    14.,
                    p.sub,
                ))
            });
        let max = w.is_maximized();
        row()
            // The title spans the viewport even when the mounted page
            // has no intrinsic width (for example an unread inventory).
            .w(w.viewport_size().width)
            .flex_shrink_0()
            .h(px(44.))
            .pr(px(7.))
            .relative()
            .bg(rgb(p.bg))
            .child(zoomable_title(brand))
            .when(!self.clipboard_only(), |v| {
                v.child(
                    row()
                        .pl(px(14.))
                        .gap(px(2.))
                        .child(nav(false))
                        .child(nav(true)),
                )
            })
            .child(zoomable_title(row().flex_1().min_w_0().h_full()))
            .child(window_action(
                "manager-min",
                "最小化",
                0,
                p,
                |_, w, _| w.minimize_window(),
            ))
            .child(window_action(
                "manager-zoom",
                if max { "还原窗口" } else { "最大化" },
                if max { 2 } else { 1 },
                p,
                |_, w, _| toggle_zoom(w),
            ))
            .child(window_action(
                "manager-close",
                "关闭",
                3,
                p,
                cx.listener(|s, _, w, c| s.request_exit(w, c)),
            ))
    }
}

fn window_action(
    id: &'static str,
    caption: &'static str,
    symbol: usize,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let frame = || {
        div()
            .size(px(10.))
            .rounded(px(2.))
            .border_1()
            .border_color(rgb(p.sub))
    };
    let glyph = match symbol {
        0 => div().w(px(11.)).h(px(1.)).bg(rgb(p.sub)).into_any_element(),
        1 => frame().into_any_element(),
        2 => div()
            .relative()
            .size(px(12.))
            .child(frame().absolute().top_0().right_0())
            .child(frame().absolute().bottom_0().left_0().bg(rgb(p.bg)))
            .into_any_element(),
        _ => icon("close", p.sub, 17.),
    };
    focusable_control(row().id(id), p)
        .w(px(38.))
        .h(px(30.))
        .rounded(px(8.))
        .justify_center()
        .cursor_pointer()
        .hover(move |v| v.bg(rgb(if symbol == 3 { p.danger_bg } else { p.field })))
        .tooltip(move |w, c| Tooltip::element(move |_, _| crate::locale::ui(caption)).build(w, c))
        .on_click(click)
        .child(glyph)
}

#[cfg(test)]
mod tests {
    use super::{Destination::*, LIMIT, Trail};
    #[test]
    fn guarded_navigation_only_advances_after_leaving() {
        let mut t = Trail::default();
        t.visit(Resources, Folder);
        t.visit(Folder, Clipboard);
        t.pending = Some(t.step(false).unwrap().0);
        t.cancel();
        assert_eq!(t.step(false), Some((1, Folder)));
        assert_eq!(t.step(true), None);
        t.pending = Some(1);
        t.visit(Clipboard, Folder);
        assert_eq!(t.step(true), Some((2, Clipboard)));
        t.pending = Some(2);
        t.visit(Folder, Clipboard);
        assert_eq!(t.step(true), None);
        t.pending = Some(1);
        t.visit(Clipboard, Folder);
        t.visit(Folder, Agents);
        assert_eq!(t.step(true), None);
        assert_eq!(t.step(false), Some((1, Folder)));
    }
    #[test]
    fn history_is_bounded_and_resets_on_an_external_tab_change() {
        let mut t = Trail::default();
        for _ in 0..64 {
            t.visit(Resources, Folder);
            t.visit(Folder, Resources);
        }
        assert_eq!(t.pages.len(), LIMIT);
        t.visit(Clipboard, Activity);
        assert_eq!(t.pages, [Clipboard, Activity]);
        assert_eq!(t.step(false), Some((0, Clipboard)));
    }
}
