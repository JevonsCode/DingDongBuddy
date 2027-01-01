use super::*;
use crate::clip_organizer::ClipOrganizer;

pub(super) struct ManageCategories;

impl EventEmitter<ManageCategories> for ClipboardWorkspace {}

// Remember the purpose of a navigation only while its discard sheet is open.
// Cancel, a module change, and ordinary navigation all clear the request.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AfterLeave {
    #[default]
    Navigate,
    Create,
    Categories,
}

impl ResourceManager {
    pub(crate) fn request_categories(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.categories.is_some()
            || self.pending_leave.is_some()
            || self.pending_close
            || self.removing(c)
            || self.confirm_delete.is_some()
            || w.has_active_dialog(c)
        {
            return;
        }
        self.sync_mode(w, c);
        if !self.modules.clipboard {
            return;
        }
        self.navigate(Destination::Clipboard, w, c);
        if self.pending_leave == Some(Destination::Clipboard) {
            self.after_leave = AfterLeave::Categories;
            return;
        }
        // Don't replace a pending bulk archive/delete confirmation.
        let Some(page) = &self.clip else { return };
        if self.destination != Destination::Clipboard || !page.read(c).can_open_categories() {
            return;
        }
        let view = c.new(|cx| {
            ClipOrganizer::categories(
                self.store.clone(),
                self.owner.clone(),
                self.appearance.clone(),
                w,
                cx,
            )
        });
        c.subscribe_in(&view, w, |s, from, _: &DismissEvent, w, c| {
            if s.categories.as_ref() == Some(from) {
                s.categories = None;
                w.focus(&s.manager_focus);
                c.notify();
            }
        })
        .detach();
        self.categories = Some(view);
        c.notify();
    }

    pub(super) fn category_draft(&self, c: &App) -> bool {
        self.categories
            .as_ref()
            .is_some_and(|s| s.read(c).saving() || s.read(c).changed(c))
    }
}
