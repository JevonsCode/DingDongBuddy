use super::*;

impl Destination {
    pub(crate) fn available(self, modules: Modules) -> bool {
        match self {
            Self::Clipboard => modules.clipboard,
            Self::Tokens | Self::Activity => modules.notifications,
            Self::Agents => modules.library || modules.notifications,
            Self::Resources | Self::Folder | Self::Companion | Self::Issues | Self::Plugins => {
                modules.library
            }
        }
    }

    fn fallback(modules: Modules) -> Option<Self> {
        [Self::Resources, Self::Activity, Self::Clipboard]
            .into_iter()
            .find(|page| page.available(modules))
    }
}

impl ResourceManager {
    pub(super) fn clipboard_only(&self) -> bool {
        self.modules == Modules::legacy(true)
    }

    pub(super) fn screen_available(&self, next: Modules) -> bool {
        self.destination.available(next)
            && (self.destination != Destination::Plugins || self.plugin.is_none() || next.clipboard)
    }

    pub(crate) fn would_suspend_draft(&self, next: Modules, cx: &App) -> bool {
        !self.screen_available(next) && self.dirty(cx)
    }

    // Refresh can be requested by a different window. Wait for this window's
    // render before navigating, and do not enqueue work for the old selection.
    pub(super) fn resync_required(&mut self, cx: &mut Context<Self>) -> bool {
        if self.modules == Modules::load(&self.store) {
            return false;
        }
        self.resync_mode = true;
        cx.notify();
        true
    }

    pub(super) fn sync_mode(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.resync_mode = false;
        let next = Modules::load(&self.store);
        if self.modules == next {
            return;
        }
        let keep = self.would_suspend_draft(next, c);
        let old = std::mem::replace(&mut self.modules, next);
        self.trail = Default::default();
        self.pending_leave = None;
        self.pending_source = None;
        self.after_leave = AfterLeave::Navigate;
        self.pending_close = false;
        self.confirm_delete = None;
        self.confirmation_focus = None;
        self.notice.clear();
        if !next.notifications {
            self.tokens = None;
            self.activity = None;
        }
        if !next.notifications && !next.library {
            self.agents = None;
        }
        if !next.clipboard {
            self.clip = None;
            if !keep {
                self.categories = None;
            }
        } else if old.library != next.library
            && let Some(clip) = &self.clip
        {
            // An existing clipboard page can become the fallback without
            // reloading its list. Refresh its menu permissions immediately.
            clip.update(c, |v, cx| {
                v.allow_save_prompt = next.library;
                cx.notify();
            });
        }
        if (!next.library || (!next.clipboard && self.plugin.is_some()))
            && !(keep && self.destination == Destination::Plugins)
        {
            self.clear_plugin();
        }
        if !next.library {
            self.count_epoch = self.count_epoch.wrapping_add(1);
            self.count_task = None;
            self.issue_check_again = false;
            self.folder = None;
            self.transfer = None;
            self.inventory = None;
            self.issues.clear();
            if !keep {
                self.clear_detail();
                self.companion = None;
            }
        }
        let Some(page) = Destination::fallback(next) else {
            if keep {
                crate::platform::hide(w);
            } else {
                w.remove_window();
            }
            return;
        };
        if !keep {
            if self.destination == Destination::Clipboard && self.clip.is_none() && next.clipboard {
                self.ensure_clipboard(w, c);
                self.refresh(c);
            } else if self.destination.available(next) {
                self.refresh(c);
            } else {
                self.navigate(page, w, c);
            }
        }
        if !old.library && next.library {
            self.refresh_issues(c);
        }
        w.set_window_title(crate::locale::ui(if self.clipboard_only() {
            "剪贴板"
        } else {
            "DingDong · 资源管理"
        }));
        c.notify();
    }

    // Settings checks for drafts before changing the flags. A change made by
    // a second window or process must never discard edits or expose the editor.
    pub(super) fn paused_editor(&self, p: Palette) -> AnyElement {
        column()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(icon("edit", p.sub, 24.))
            .child(label("未保存", 16., p.ink))
            .child(label("重新开启后可以继续编辑", 13., p.sub))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Destination, Modules};
    #[test]
    fn all_manager_routes_and_fallback_follow_all_eight_combinations() {
        for bits in 0..8 {
            let modules = Modules {
                notifications: bits & 1 != 0,
                library: bits & 2 != 0,
                clipboard: bits & 4 != 0,
            };
            let available = Destination::ALL
                .into_iter()
                .filter(|d| d.available(modules))
                .collect::<Vec<_>>();
            assert_eq!(available.is_empty(), bits == 0);
            assert_eq!(
                available.contains(&Destination::Activity),
                modules.notifications
            );
            assert_eq!(
                available.contains(&Destination::Tokens),
                modules.notifications
            );
            assert_eq!(
                available.contains(&Destination::Clipboard),
                modules.clipboard
            );
            assert_eq!(
                available.contains(&Destination::Agents),
                modules.library || modules.notifications
            );
            for d in [
                Destination::Resources,
                Destination::Folder,
                Destination::Issues,
                Destination::Companion,
                Destination::Plugins,
            ] {
                assert_eq!(available.contains(&d), modules.library);
            }
            let fallback = Destination::fallback(modules);
            assert_eq!(fallback.is_none(), bits == 0);
            if let Some(page) = fallback {
                assert!(available.contains(&page));
            }
            if modules == Modules::legacy(true) {
                assert_eq!(available, [Destination::Clipboard]);
            }
        }
    }
}
