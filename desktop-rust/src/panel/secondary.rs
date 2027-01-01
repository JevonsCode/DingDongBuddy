use super::*;
use gpui_component::WindowExt as _;

/// Plain scrolling divs can put keyboard focus below the fold. Track each
/// direct child so Tab reveals that row without resetting the entire list.
pub(crate) fn list_focus(
    region: &'static str,
    index: usize,
    scroll: &ScrollHandle,
    w: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    let state = w.use_keyed_state((region, index), cx, |w, c| {
        let focus = c.focus_handle().tab_stop(false);
        let scroll = scroll.clone();
        let watch = w.on_focus_in(&focus, c, move |w, _| {
            scroll.scroll_to_item(index);
            // GPUI delivers focus events during painting. A refresh requested
            // immediately would be ignored until the next user interaction.
            w.on_next_frame(|w, _| w.refresh());
        });
        (focus, watch)
    });
    state.read(cx).0.clone()
}

/// Grouped controls are not direct children of the scrollable element.
/// Reveal their measured span, leaving space for the keyboard focus ring.
pub(crate) fn focus_group(
    row: Div,
    id: (&'static str, usize),
    scroll: &ScrollHandle,
    w: &mut Window,
    cx: &mut App,
) -> Div {
    use std::cell::Cell;
    let state = w.use_keyed_state(id, cx, |w, c| {
        let focus = c.focus_handle().tab_stop(false);
        let scroll = scroll.clone();
        let span = Rc::new(Cell::new(None::<(Pixels, Pixels)>));
        let visible = span.clone();
        let watch = w.on_focus_in(&focus, c, move |w, _| {
            let Some((start, end)) = visible.get() else {
                return;
            };
            let bounds = scroll.bounds();
            let top = bounds.top() + px(9.);
            let bottom = bounds.bottom() - px(9.);
            let delta = if start < top {
                top - start
            } else if end > bottom {
                bottom - end
            } else {
                return;
            };
            let old = scroll.offset();
            let y = (old.y + delta).clamp(-scroll.max_offset().height, px(0.));
            if old.y != y {
                scroll.set_offset(point(old.x, y));
                w.on_next_frame(|w, _| w.refresh());
            }
        });
        (focus, span, watch)
    });
    let (focus, span, _) = state.read(cx);
    let span = span.clone();
    row.track_focus(focus)
        .on_children_prepainted(move |children, _, _| {
            span.set(
                children
                    .iter()
                    .map(|b| (b.top(), b.bottom()))
                    .reduce(|(a, b), (x, y)| (a.min(x), b.max(y))),
            );
        })
}

/// Only the title and empty space can start a drag. Keep actions outside
/// this region so a click on a control cannot accidentally move the window.
pub(crate) fn secondary_header(
    title: &'static str,
    actions: impl IntoElement,
    p: Palette,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    row()
        .w_full()
        .min_w_0()
        .gap(px(6.))
        .flex_none()
        .child(
            row()
                .flex_1()
                .min_w_0()
                .h(px(58.))
                .when(cfg!(windows), drag_surface)
                .child(label(title, 17., p.ink).truncate()),
        )
        .child(actions)
        .when(cfg!(windows), |v| v.child(close_control(p, close)))
}

pub(crate) fn close_control(
    p: Palette,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    tile("close-dialog", "close", "关闭", p.sub, p.bg, p, close)
}

#[derive(Default)]
pub(super) struct State {
    pub(super) baseline: Option<Box<EditorSignature>>,
    pending: Option<Pending>,
}

impl State {
    pub(super) fn confirming(&self) -> bool {
        self.pending.is_some()
    }
}

struct Pending {
    action: Action,
    return_to: FocusHandle,
}

#[derive(Clone, Copy)]
pub(crate) enum DialogRequest {
    Close,
    Cancel,
}

enum Action {
    Close,
    Cancel,
    Replace(Box<Page>),
    RemoveArchive,
}

impl Page {
    pub(crate) fn guards_close(&self) -> bool {
        self.editor_dialog()
            || matches!(
                self,
                Self::Reminders | Self::Voice(_) | Self::Settings | Self::Devices
            )
    }

    pub(crate) fn editor_dialog(&self) -> bool {
        matches!(
            self,
            Self::New
                | Self::Edit(_)
                | Self::Scope(_)
                | Self::ClipboardEdit(..)
                | Self::OrganizeClip(_)
                | Self::ClipOrganizer
                | Self::Group(_)
                | Self::SavePrompt(_)
                | Self::Share(_)
                | Self::Delete(..)
        )
    }

    pub(crate) fn editor_min_size(&self) -> Size<Pixels> {
        let (width, height) = match self {
            Self::New | Self::Edit(_) => (492., 440.),
            Self::Delete(Section::Library, _) => (385., 268.),
            Self::Scope(_) => (372., 380.),
            Self::OrganizeClip(_) => (374., 462.),
            Self::ClipOrganizer | Self::SavePrompt(_) => (398., 420.),
            Self::Group(_) => (340., 250.),
            Self::Share(_) | Self::ClipboardEdit(_, EditField::Text) => (336., 292.),
            Self::ClipboardEdit(_, EditField::Title) => (332., 174.),
            _ => (340., 204.),
        };
        size(px(width), px(height))
    }
}

impl Panel {
    pub(super) fn bind_dialog(&mut self, cx: &App) {
        if matches!(self.page, Page::SavePrompt(_) | Page::Edit(_) | Page::New) {
            self.dialog.baseline = self.editor_signature(cx).map(Box::new);
        }
    }

    pub(super) fn confirm_archive_removal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.confirm_edit(Action::RemoveArchive, w, cx);
    }

    pub(super) fn editor_changed(&self, cx: &App) -> bool {
        if self.embedded_editor {
            return false;
        }
        match &self.page {
            Page::ClipboardEdit(i, field) => self.clip_input.as_ref().is_some_and(|input| {
                let before = match field {
                    EditField::Title => &i.title,
                    EditField::Text => &i.body,
                };
                input.read(cx).value().as_ref() != before.as_str()
            }),
            Page::Group(i) => self
                .group_input
                .as_ref()
                .is_some_and(|input| store::tags(&input.read(cx).value()) != i.groups),
            Page::OrganizeClip(_) => self
                .clip_edit
                .as_ref()
                .is_some_and(|e| e.read(cx).changed(cx)),
            Page::ClipOrganizer => self
                .clip_organizer
                .as_ref()
                .is_some_and(|e| e.read(cx).changed(cx)),
            Page::Devices => self
                .device_screen
                .as_ref()
                .is_some_and(|v| v.read(cx).dirty(cx)),
            Page::Settings | Page::Reminders | Page::Voice(_) => self
                .reminder_panel
                .as_ref()
                .is_some_and(|v| v.read(cx).dirty(cx)),
            Page::Scope(_) => self
                .scope_editor
                .as_ref()
                .is_some_and(|editor| editor.read(cx).changed()),
            Page::SavePrompt(_) | Page::New | Page::Edit(_) => {
                self.dialog.baseline.as_deref() != self.editor_signature(cx).as_ref()
            }
            _ => false,
        }
    }

    fn confirm_edit(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let return_to = self
            .clip_input
            .as_ref()
            .or(self.group_input.as_ref())
            .map(|field| field.focus_handle(cx))
            .or_else(|| self.device_screen.as_ref()?.read(cx).draft_focus(cx))
            .or_else(|| {
                self.reminder_panel
                    .as_ref()
                    .filter(|_| {
                        self.settings_nav
                            .as_ref()
                            .is_none_or(|nav| nav.showing_reminders())
                    })
                    .and_then(|view| view.read(cx).draft_focus(w, cx))
            })
            // A clicked button can own focus when the prompt appears. Its
            // handle is invalid once the replaced subtree is unmounted.
            .or_else(|| {
                w.focused_input(cx)
                    .filter(|field| field.focus_handle(cx).is_focused(w))
                    .map(|field| field.focus_handle(cx))
            })
            .unwrap_or_else(|| self.focus.clone());
        self.dialog.pending = Some(Pending { action, return_to });
        w.focus(&self.focus);
        cx.notify();
    }

    fn continue_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.dialog.pending.take() {
            w.focus(&previous.return_to);
        }
        cx.notify();
    }

    fn confirm_action(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(pending) = self.dialog.pending.take() {
            match pending.action {
                Action::Close => w.remove_window(),
                Action::Cancel => self.cancel_inline(w, cx),
                Action::Replace(next) => {
                    self.replace(*next, w, cx);
                }
                Action::RemoveArchive => self.save_clip(true, w, cx),
            }
        }
    }

    fn cancel_inline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.reminder_panel {
            view.update(cx, |v, c| v.cancel(c));
        }
        if let Some(view) = &self.device_screen {
            view.update(cx, |v, c| v.cancel(c));
        }
        w.focus(&self.focus);
        cx.notify();
    }

    pub(super) fn dialog_request(
        &mut self,
        request: DialogRequest,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            DialogRequest::Close => self.request_close(w, cx),
            DialogRequest::Cancel if self.editor_changed(cx) => {
                self.confirm_edit(Action::Cancel, w, cx)
            }
            DialogRequest::Cancel => self.cancel_inline(w, cx),
        }
    }

    pub(crate) fn request_replace(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if self.removing {
            return;
        }
        // These single-instance pages own their navigation and drafts. A
        // second visit should only bring the existing view to the front.
        if self.dialog.confirming()
            || matches!(
                self.page,
                Page::ClipOrganizer | Page::AgentAdapters | Page::Devices
            )
        {
            return;
        }
        // These pages have one inline form. Reopening their entry point
        // preserves an in-progress draft, including its undo stack.
        if self
            .reminder_panel
            .as_ref()
            .is_some_and(|v| v.read(cx).editing())
        {
            if let (Some(view), Page::Voice(issue)) = (&self.reminder_panel, page) {
                view.update(cx, |v, c| v.open_voices(Some(issue), w, c));
            }
            return;
        }
        if self.editor_changed(cx) {
            self.confirm_edit(Action::Replace(Box::new(page)), w, cx);
        } else {
            self.replace(page, w, cx);
        }
    }

    pub(crate) fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.removing
            || self
                .clip_organizer
                .as_ref()
                .is_some_and(|editor| editor.read(cx).saving())
        {
            return;
        }
        if self.dialog.confirming() {
            self.continue_edit(w, cx);
        } else if self.editor_changed(cx) {
            self.confirm_edit(Action::Close, w, cx);
        } else {
            w.remove_window();
        }
    }

    fn page_key(&self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if e.keystroke.modifiers.modified()
            || !matches!(
                e.keystroke.key.as_str(),
                "up" | "down" | "pageup" | "pagedown" | "home" | "end"
            )
            || w.has_active_dialog(cx)
            || w.focused_input(cx)
                .is_some_and(|f| f.focus_handle(cx).is_focused(w))
        {
            return false;
        }
        match self.page {
            Page::Settings => self
                .settings_nav
                .as_ref()
                .is_some_and(|n| scroll_page(&n.scroll, e)),
            Page::Reminders | Page::Voice(_) => self
                .reminder_panel
                .as_ref()
                .is_some_and(|v| v.read(cx).paging(e, cx)),
            Page::AgentApi | Page::Agents => self.agent_paging(e, cx),
            Page::New | Page::Edit(_) | Page::SavePrompt(_) | Page::Scope(_) => {
                self.resource_paging(e, cx)
            }
            Page::ClipRecord(_) => self.record_key(e, w, cx),
            Page::Detail(_) => self
                .mcp_view
                .as_ref()
                .is_some_and(|v| scroll_page(&v.read(cx).scroll, e)),
            Page::AgentAdapters => self
                .adapters
                .as_ref()
                .is_some_and(|v| v.update(cx, |v, c| v.navigate(e, w, c))),
            Page::Devices | Page::Share(_) => self
                .device_screen
                .as_ref()
                .is_some_and(|v| scroll_page(&v.read(cx).scroll, e)),
            Page::ClipOrganizer => self
                .clip_organizer
                .as_ref()
                .is_some_and(|v| v.read(cx).paging(e)),
            _ => false,
        }
    }

    pub(super) fn dialog_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        let modifiers = e.keystroke.modifiers;
        let save = key == "s" && modifiers.control && !modifiers.alt && !modifiers.shift;
        if self.dialog.confirming() {
            if key == "escape" {
                self.continue_edit(w, cx);
                return true;
            }
            return modifiers.control && matches!(key, "s" | "f");
        }
        if matches!(self.page, Page::Settings)
            && (self.shortcut_recording.is_some()
                || key == "escape"
                    && self.settings_nav.as_ref().is_some_and(|nav| {
                        nav.search.focus_handle(cx).is_focused(w)
                            && !nav.search.read(cx).value().is_empty()
                    }))
        {
            return false;
        }
        if self.page_key(e, w, cx) {
            cx.notify();
            return true;
        }
        let inline = (!self.embedded_editor || matches!(self.page, Page::New | Page::Edit(_)))
            && (self.page.guards_close()
                || matches!(
                    self.page,
                    Page::AgentAdapters | Page::Detail(_) | Page::ClipRecord(_)
                ));
        // This version of gpui-component binds document navigation to the
        // macOS keyboard shortcuts only. Reuse its actions on Windows so
        // selection, scrolling and UTF-16 offsets stay under input control.
        #[cfg(windows)]
        if modifiers.control
            && !modifiers.alt
            && matches!(key, "home" | "end")
            && inline
            && w.focused_input(cx)
                .is_some_and(|input| input.focus_handle(cx).is_focused(w))
        {
            use gpui_component::input::{MoveToEnd, MoveToStart, SelectToEnd, SelectToStart};
            let action: Box<dyn gpui::Action> = match (key, modifiers.shift) {
                ("home", true) => Box::new(SelectToStart),
                ("home", false) => Box::new(MoveToStart),
                (_, true) => Box::new(SelectToEnd),
                (_, false) => Box::new(MoveToEnd),
            };
            w.dispatch_action(action, cx);
            return true;
        }
        // First Escape clears an active selection, including read-only text.
        // Never propagate it into closing an editor or dismissing a preview.
        if key == "escape"
            && inline
            && let Some(input) = w.focused_input(cx)
            && input.focus_handle(cx).is_focused(w)
            && input.update(cx, |s, c| {
                if s.selected_text_range(false, w, c)
                    .is_some_and(|r| !r.range.is_empty())
                {
                    s.unselect(w, c);
                    return true;
                }
                false
            })
        {
            return true;
        }
        if (save || key == "escape")
            && let Some(view) = &self.adapters
        {
            return view.update(cx, |v, c| v.key(save, w, c));
        }
        if save || key == "escape" {
            let reminder = self.reminder_panel.as_ref().filter(|view| {
                view.read(cx).editing()
                    && self
                        .settings_nav
                        .as_ref()
                        .is_none_or(|nav| nav.showing_reminders())
            });
            let device = self
                .device_screen
                .as_ref()
                .filter(|view| view.read(cx).editing());
            if let Some(view) = reminder {
                if save {
                    view.update(cx, |v, c| v.save(c));
                } else {
                    self.dialog_request(DialogRequest::Cancel, w, cx);
                }
                return true;
            }
            if let Some(view) = device {
                if save {
                    view.update(cx, |v, c| v.save(c));
                } else {
                    self.dialog_request(DialogRequest::Cancel, w, cx);
                }
                return true;
            }
        }
        if save
            && matches!(
                self.page,
                Page::ClipboardEdit(..) | Page::OrganizeClip(_) | Page::Group(_)
            )
        {
            self.save_clip(false, w, cx);
            return true;
        }
        if let Some(organizer) = &self.clip_organizer
            && (save || key == "escape")
        {
            return organizer.update(cx, |s, c| s.key(save, w, c));
        }
        false
    }

    pub(super) fn frame_editor(
        &self,
        page: AnyElement,
        p: Palette,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.embedded_editor || (!self.page.editor_dialog() && !self.dialog.confirming()) {
            return page;
        }
        // Avoid min-content fallback when a translated label wraps after resizing.
        let width = w.viewport_size().width;
        let header = secondary_header(
            self.page.caption(),
            div(),
            p,
            cx.listener(|s, _, w, c| s.request_close(w, c)),
        )
        .w(width)
        .px(px(18.));
        let content = if let Some(pending) = &self.dialog.pending {
            let remove = matches!(pending.action, Action::RemoveArchive);
            let prompt = column()
                .w_full()
                .max_w(px(378.))
                .when(
                    !matches!(self.page, Page::ClipboardEdit(_, EditField::Title)),
                    |v| v.p(px(18.)).bg(rgb(p.surface)).rounded(px(14.)),
                )
                .gap(px(14.))
                .child(
                    label(
                        if remove {
                            "移除最后一个分组会删除这份存档。"
                        } else {
                            "放弃未保存的更改？"
                        },
                        14.,
                        p.ink,
                    )
                    .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    row()
                        .justify_end()
                        .gap(px(8.))
                        .child(button(
                            "confirm-discard",
                            if remove {
                                "确认删除"
                            } else {
                                "放弃更改"
                            },
                            false,
                            p.destructive(),
                            cx.listener(|s, _, w, c| s.confirm_action(w, c)),
                        ))
                        .child(button(
                            "keep-editing",
                            "继续编辑",
                            true,
                            p,
                            cx.listener(|s, _, w, c| s.continue_edit(w, c)),
                        )),
                );
            column()
                .size_full()
                .items_center()
                .justify_center()
                .px(px(16.))
                .pb(px(14.))
                .child(prompt)
                .into_any_element()
        } else {
            page
        };
        column()
            .w(width)
            .h_full()
            .child(header)
            .child(div().flex_1().min_h_0().w(width).child(content))
            .into_any_element()
    }
}

/// The default character-width estimate can clip CJK fallback glyphs and
/// emoji. Measure the actual text and reserve the ellipsis before clipping.
pub(crate) fn fitted_line(
    title: &str,
    max: Pixels,
    size: f32,
    weight: FontWeight,
    w: &Window,
) -> String {
    let line = title.lines().next().unwrap_or_default();
    let line = &line[..line
        .char_indices()
        .nth(512)
        .map_or(line.len(), |(index, _)| index)];
    let mut run = w.text_style().to_run(line.len());
    run.font = crate::design::panel_font(w.text_system());
    run.font.weight = weight;
    let shaped = w
        .text_system()
        .shape_line(line.to_owned().into(), px(size), &[run], None);
    if shaped.width <= max && line.len() == title.len() {
        return line.to_owned();
    }
    let end = shaped
        .index_for_x(max - px(size + 3.))
        .unwrap_or(line.len());
    format!("{}…", line.get(..end).unwrap_or(line).trim_end())
}
