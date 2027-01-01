use super::*;
use std::time::Instant;

pub(super) const HEADING: &str = "功能开关";
pub(super) const HINT: &str = "关闭后保留资料和偏好，随时可以重新开启。";
pub(super) const SHORTCUT_HINT: &str = "快速切换到仅剪贴板。关闭此模式会开启全部三项功能。";
pub(super) const QUIP: &str = "都关了，干脆把我也卸载了？";
pub(super) const OPTIONS: [(&str, &str, &str); 3] = [
    ("通知", "会话动态、任务提醒和声音", "bell"),
    ("内容管理", "提示词、Skill 和 MCP 资源库", "library"),
    ("剪贴板", "本机历史、快捷粘贴和设备分享", "clipboard"),
];

fn toggle(mut current: Modules, index: usize) -> Modules {
    match index {
        0 => current.notifications = !current.notifications,
        1 => current.library = !current.library,
        2 => current.clipboard = !current.clipboard,
        _ => unreachable!("three module options"),
    }
    current
}

impl Panel {
    pub(super) fn save_modules(&mut self, modules: Modules, cx: &mut Context<Self>) {
        if self
            .owner
            .upgrade()
            .is_some_and(|v| !v.read(cx).can_change_modules(modules, cx))
        {
            self.error = crate::locale::ui("先保存或取消当前编辑。").to_owned();
            cx.notify();
            return;
        }
        if let Err(e) = modules.save(&self.store) {
            self.error = e.to_string();
            cx.notify();
            return;
        }
        // Never overwrite monitoring. A previously paused clipboard stays paused
        // when it is switched back on, including after a restart.
        self.status.clipboard_mode.set_modules(modules);
        self.status.monitoring.set(modules.monitoring(&self.store));
        self.error.clear();
        self.shortcut_recording = None;
        if let Some(nav) = &self.settings_nav {
            nav.usage_mode_changed(modules, cx);
            nav.break_time.update(cx, |banner, c| {
                banner.started =
                    (modules.count() == 0 && crate::platform::motion_enabled()).then(Instant::now);
                c.notify();
            });
        }
        let _ = self
            .status
            .events
            .try_send(crate::platform::Event::ClipboardModeChanged);
        cx.refresh_windows();
    }

    pub(super) fn module_controls(
        &self,
        nav: &Navigation,
        modules: Modules,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut card = form_card(p).when(modules.count() == 0, |v| v.child(nav.break_time.clone()));
        for (index, (title, detail, glyph)) in OPTIONS.into_iter().enumerate() {
            let enabled = modules.allows(index);
            card = card.child(
                row()
                    .w_full()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(10.))
                    .when(index > 0, |r| r.border_t_1().border_color(rgb(p.divider)))
                    .child(
                        row()
                            .flex_none()
                            .size(px(30.))
                            .justify_center()
                            .bg(rgb(if enabled { p.selection } else { p.field }))
                            .rounded(px(8.))
                            .child(icon(glyph, if enabled { p.accent } else { p.dim }, 17.)),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(label(title, 14., p.ink))
                            .child(label(detail, 12., p.sub)),
                    )
                    .child(switch_control(
                        ("module-toggle", index),
                        enabled,
                        p,
                        cx.listener(move |s, _, _, c| {
                            let next = toggle(s.status.clipboard_mode.modules(), index);
                            s.save_modules(next, c);
                        }),
                    )),
            );
        }
        form_section(p, HEADING, card).child(label(HINT, 12., p.sub).pl(px(4.)))
    }
}

// Draw a single short farewell. Keep the banner purely decorative and leave
// the frame loop idle when reopening Settings or when motion is disabled.
pub(super) struct BreakTime {
    appearance: Appearance,
    started: Option<Instant>,
}

impl BreakTime {
    pub(super) fn new(appearance: Appearance) -> Self {
        Self {
            appearance,
            started: None,
        }
    }
}

const DURATION_MS: f32 = 850.;

fn pose(ms: f32) -> (f32, f32, f32) {
    let step = (ms / 460.).clamp(0., 1.);
    let lift = ((ms - 440.) / 410.).clamp(0., 1.);
    let hop = (step * std::f32::consts::PI).sin().max(0.);
    let reveal = 1. - (1. - lift).powi(3);
    (14. * hop, 7. * hop, reveal)
}

impl Render for BreakTime {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let ms = self
            .started
            .map_or(DURATION_MS, |at| at.elapsed().as_secs_f32() * 1000.);
        let ms = if ms < DURATION_MS && crate::platform::motion_enabled() {
            w.request_animation_frame();
            ms
        } else {
            self.started = None;
            DURATION_MS
        };
        let (step, jump, reveal) = pose(ms);
        row()
            .w_full()
            .bg(rgb(p.field))
            .px(px(14.))
            .py(px(9.))
            .gap(px(8.))
            .child(
                div()
                    .relative()
                    .w(px(84.))
                    .h(px(68.))
                    .flex_none()
                    .child(
                        div()
                            .absolute()
                            .left(px(3. + step))
                            .bottom(px(3. + jump))
                            .child(crate::workspace::mascot::portrait(p.dark)),
                    )
                    .child(
                        row()
                            .absolute()
                            .bottom(px(2. + jump))
                            .left(px(39. + step))
                            .bg(rgb(p.surface))
                            .rounded(px(8.))
                            .size(px(25.))
                            .justify_center()
                            .child(icon("package", p.attention, 18.)),
                    ),
            )
            .child(
                label(QUIP, 14., p.ink)
                    .min_w_0()
                    .flex_1()
                    .opacity(reveal)
                    .relative()
                    .top(px(8. * (1. - reveal)))
                    .px(px(12.))
                    .py(px(9.))
                    .bg(rgb(p.surface))
                    .rounded(px(12.)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{DURATION_MS, Modules, pose, toggle};

    #[test]
    fn toggles_keep_the_other_modules_and_are_reversible() {
        for bits in 0..8 {
            let m = Modules {
                notifications: bits & 1 != 0,
                library: bits & 2 != 0,
                clipboard: bits & 4 != 0,
            };
            for i in 0..3 {
                let changed = toggle(m, i);
                for j in 0..3 {
                    assert_eq!(changed.allows(j), m.allows(j) ^ (i == j));
                }
                assert_eq!(toggle(changed, i), m);
            }
        }
    }

    #[test]
    fn farewell_settles_on_a_readable_still_in_under_one_second() {
        assert_eq!(pose(0.), (0., 0., 0.));
        let (_, height, reveal) = pose(230.);
        assert!(height > 6. && reveal == 0.);
        assert_eq!(pose(DURATION_MS), (0., 0., 1.));
        assert_eq!(pose(1000.), pose(DURATION_MS));
    }
}
