use super::*;
use crate::shortcuts::{Target, model::Chord};
use gpui_component::WindowExt as _;

fn shortcut_visible(target: Target, modules: crate::clipboard_mode::Modules) -> bool {
    match target {
        Target::Global => modules.clipboard,
        Target::Workspace(index) => modules.allows(index),
    }
}

impl Panel {
    pub(super) fn shortcut_group(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let runtime = self.status.shortcuts.borrow();
        let modules = self.status.clipboard_mode.modules();
        let mut global = form_card(p);
        let mut has_workspace = false;
        let mut workspaces = form_card(p);
        for (i, target) in Target::ALL.into_iter().enumerate() {
            if !shortcut_visible(target, modules) {
                continue;
            }
            let recording = self.shortcut_recording == Some(target);
            let disabled = runtime.chord(target).disabled();
            let retry = cfg!(target_os = "macos")
                && target == Target::Global
                && !disabled
                && runtime.active_global().is_none();
            let caption = if recording {
                crate::locale::ui("请按组合键…").to_string()
            } else if disabled {
                crate::locale::ui("已停用").to_string()
            } else {
                runtime.chord(target).label()
            };
            let changed = *runtime.chord(target) != target.default_chord();
            let actions = row()
                .gap(px(6.))
                .child(button(
                    ("record-shortcut", i),
                    caption,
                    recording,
                    p,
                    cx.listener(move |s, _, w, c| {
                        s.shortcut_recording = if recording { None } else { Some(target) };
                        s.error.clear();
                        w.focus(&s.focus);
                        c.notify();
                    }),
                ))
                .when((changed || retry) && !recording, |r| {
                    r.child(choice(
                        ("reset-shortcut", i),
                        if retry && !changed {
                            "重试"
                        } else {
                            "恢复"
                        },
                        false,
                        p,
                        cx.listener(move |s, _, _, c| {
                            s.shortcut_recording = None;
                            s.save_shortcut(target, target.default_chord(), c);
                        }),
                    ))
                });
            #[cfg(target_os = "macos")]
            let actions = actions.when(target == Target::Global && !recording && !disabled, |r| {
                r.child(choice(
                    ("disable-shortcut", i),
                    "停用",
                    false,
                    p,
                    cx.listener(move |s, _, _, c| {
                        s.save_shortcut(target, Chord::default(), c);
                    }),
                ))
            });
            if i == 0 {
                let title = if modules.count() == 1 {
                    "打开剪贴板"
                } else {
                    "打开主面板"
                };
                global = global.child(form_row(p, title, false, actions));
            } else {
                workspaces = workspaces.child(form_row(p, target.name(), has_workspace, actions));
                has_workspace = true;
            }
        }
        let mut system = form_section(p, "系统范围", global);
        let mut panel = form_section(p, "主面板", workspaces);
        if let Some(recording) = self.shortcut_recording {
            let hint = label("按 Esc 取消录入", 12., p.sub).pl(px(4.));
            if recording == Target::Global {
                system = system.child(hint);
            } else {
                panel = panel.child(hint);
            }
        } else if modules.clipboard && self.error.is_empty() {
            let note = runtime.note();
            if !note.is_empty() {
                system = system.child(label(note, 12., p.danger).pl(px(4.)));
            } else if !runtime.config.global.disabled() && runtime.active_global().is_none() {
                system = system.child(label(runtime.global_status(), 12., p.sub).pl(px(4.)));
            }
        }
        column()
            .w_full()
            .gap(px(18.))
            .when(modules.clipboard, |v| v.child(system))
            .child(panel)
            .into_any_element()
    }

    fn save_shortcut(&mut self, target: Target, chord: Chord, cx: &mut Context<Self>) {
        if !shortcut_visible(target, self.status.clipboard_mode.modules()) {
            return;
        }
        let result = self
            .status
            .shortcuts
            .borrow_mut()
            .change(&self.store, target, chord);
        // On Windows the runtime already supplies an actionable, localized
        // conflict message next to the global shortcut.
        self.error = result
            .err()
            .filter(|error| {
                target != Target::Global
                    || error
                        .downcast_ref::<std::io::Error>()
                        .and_then(|e| e.raw_os_error())
                        != Some(1409)
            })
            .map_or_else(String::new, |e| format!("{e:#}"));
        cx.notify();
        cx.refresh_windows();
    }

    pub(super) fn shortcut_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.shortcut_recording else {
            let Some(nav) = &self.settings_nav else {
                return false;
            };
            let key = &e.keystroke;
            let plain = !key.modifiers.modified();
            if plain && key.key == "enter" && nav.search.focus_handle(cx).is_focused(w) {
                w.focus(&self.focus);
                return true;
            }
            let cycle = key.modifiers.control
                && !key.modifiers.alt
                && !key.modifiers.shift
                && !key.modifiers.platform
                && !w.has_active_dialog(cx)
                && !w
                    .focused_input(cx)
                    .is_some_and(|input| input.focus_handle(cx).is_focused(w));
            if (plain && self.focus.is_focused(w) && matches!(key.key.as_str(), "up" | "down"))
                || (cycle && matches!(key.key.as_str(), "pageup" | "pagedown"))
            {
                return self.move_settings_pane(
                    matches!(key.key.as_str(), "down" | "pagedown"),
                    w,
                    cx,
                );
            }
            if key.key == "escape" && !nav.search.read(cx).value().is_empty() {
                self.clear_filter(w, cx);
                return true;
            }
            if key.key == "f" && key.modifiers.control && !key.modifiers.alt && !key.modifiers.shift
            {
                nav.search.update(cx, |field, c| field.focus(w, c));
                return true;
            }
            return false;
        };
        let k = e.keystroke.key.as_str();

        if e.is_held {
            return true;
        }
        if k == "escape" {
            self.shortcut_recording = None;
            self.error.clear();
            cx.notify();
            return true;
        }
        if matches!(
            k,
            "control"
                | "ctrl"
                | "win"
                | "meta"
                | "cmd"
                | "shift"
                | "alt"
                | "left control"
                | "right control"
                | "left shift"
                | "right shift"
                | "left alt"
                | "right alt"
        ) {
            return true;
        }
        let m = e.keystroke.modifiers;
        match Chord::from_physical(k, m.control, m.platform, m.alt, m.shift) {
            Ok(chord) => {
                self.shortcut_recording = None;
                self.save_shortcut(target, chord, cx);
            }
            Err(err) => {
                self.error = err.to_string();
                cx.notify();
            }
        }

        true
    }

    pub(crate) fn captured_global(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.shortcut_recording.take() else {
            return false;
        };
        let chord = self.status.shortcuts.borrow().config.global.clone();
        self.save_shortcut(target, chord, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, shortcut_visible};
    use crate::clipboard_mode::Modules;

    #[test]
    fn every_shortcut_belongs_to_an_enabled_module() {
        for bits in 0..8 {
            let modules = Modules {
                notifications: bits & 1 != 0,
                library: bits & 2 != 0,
                clipboard: bits & 4 != 0,
            };
            let visible = Target::ALL.map(|t| shortcut_visible(t, modules));
            assert_eq!(
                visible,
                [
                    modules.clipboard,
                    modules.notifications,
                    modules.library,
                    modules.clipboard
                ]
            );
        }
    }
}
