use super::*;
use crate::legacy::{
    Imported,
    upgrade::{CHOICE, Source},
};
use std::cell::RefCell;

/// Shared by the first-launch prompt and Settings. Closing the settings window
/// must not drop the import job or lose its outcome.
pub(crate) struct Upgrade {
    pub(crate) source: Option<Source>,
    pub(crate) visible: Cell<bool>,
    pub(crate) running: Cell<bool>,
    pub(crate) message: RefCell<String>,
    completed: Cell<bool>,
    preview: Rc<RefCell<Option<String>>>,
}

impl Upgrade {
    pub(super) fn new(source: Option<Source>, store: &Store) -> Self {
        Self {
            visible: Cell::new(source.is_some() && store.setting(CHOICE).is_none()),
            source,
            running: Cell::new(false),
            message: RefCell::default(),
            completed: Cell::new(false),
            preview: Rc::default(),
        }
    }
    pub(crate) fn preview<T: 'static>(&self, store: &Store, cx: &mut Context<T>) -> Option<String> {
        let source = self.source.clone()?;
        if let Some(preview) = self.preview.borrow().as_ref() {
            return Some(preview.clone());
        }
        let remember =
            crate::store::activity_policy::Policy::read(&store.db).is_ok_and(|p| p.remember);
        self.preview
            .replace(Some(crate::locale::ui("读取中…").to_owned()));
        // The status object outlives settings windows.
        let slot = self.preview.clone();
        cx.spawn(async move |_, c| {
            let preview = c
                .background_executor()
                .spawn(async move { source.preview(remember) })
                .await;
            slot.replace(Some(preview));
            let _ = c.update(|cx| cx.refresh_windows());
        })
        .detach();
        self.preview.borrow().clone()
    }
}

fn summary(r: &Imported) -> String {
    let settings = r.presentation_count
        + r.shortcut_count
        + r.reminder_count
        + r.reminder_audio_count
        + r.clip_group_count
        + r.clip_rule_count;
    let warnings = r.clip_warnings.len()
        + r.reminder_warnings.len()
        + r.presentation_warnings.len()
        + r.shortcut_warnings.len();
    let mut text = crate::locale::message(
        "历史 {history}，归档 {archives}，资源 {resources}（完整 Skill 包 {skills}），动态 {activity}，设置及分组 {settings}。已跳过 {skipped} 条已有记录。",
        &[
            ("history", &r.history.to_string()),
            ("archives", &r.archives.to_string()),
            ("resources", &r.resources.to_string()),
            ("skills", &r.skill_packages.to_string()),
            ("activity", &r.activities.to_string()),
            ("settings", &settings.to_string()),
            ("skipped", &r.skipped.to_string()),
        ],
    );
    if r.skill_versions > 0 {
        text.push_str(&crate::locale::message(
            " 已迁移 {count} 个 Skill 版本。",
            &[("count", &r.skill_versions.to_string())],
        ));
    }
    if r.deferred_skill_histories > 0 {
        text.push_str(&crate::locale::message(
            " {count} 份 Skill 历史待检查，修复后可补导。",
            &[("count", &r.deferred_skill_histories.to_string())],
        ));
    }
    if r.missing_images + r.unavailable_skills + r.excluded_resources + warnings > 0 {
        text.push_str(&crate::locale::message(
            " 未导入或需检查：图片 {images}，Skill 包 {packages}，受限资源 {restricted}，设置警告 {warnings}。修复后可在设置中补导。",
            &[("images",&r.missing_images.to_string()),("packages",&r.unavailable_skills.to_string()),("restricted",&r.excluded_resources.to_string()),("warnings",&warnings.to_string())]));
    }
    if r.repaired_images + r.expired_history + r.overflow_archived > 0 {
        text.push_str(&crate::locale::message(
            " 补图 {images}，超限转归档 {archived}，超龄暂缓 {expired}。",
            &[
                ("images", &r.repaired_images.to_string()),
                ("archived", &r.overflow_archived.to_string()),
                ("expired", &r.expired_history.to_string()),
            ],
        ));
    }
    if r.bundle_history > 0 {
        text.push_str(&crate::locale::message(
            " 另导入 {count} 条资源导入记录。",
            &[("count", &r.bundle_history.to_string())],
        ));
    }
    if let Some(note) = r.bundle_history_note {
        text.push(' ');
        text.push_str(crate::locale::ui(note));
    }
    if r.old_activity_disabled {
        text.push_str(crate::locale::ui(" 旧版已关闭动态留存，未读取旧动态。"));
    }
    if r.deferred_activity > 0 {
        text.push_str(crate::locale::ui(
            " 部分动态受当前保留设置限制，调整后可补导。",
        ));
    }
    text.push_str(crate::locale::ui(
        " 原数据库已备份到资料目录下的 Migration Backups。",
    ));
    text
}

impl Workspace {
    pub(super) fn dismiss_upgrade(&self, cx: &mut Context<Self>) {
        let state = &self.status.upgrade;
        if state.running.get() {
            return;
        }
        if !state.completed.get() && self.store.set_setting(CHOICE, "later").is_err() {
            state
                .message
                .replace(crate::locale::ui("无法保存选择，请重试。").to_owned());
        } else {
            state.visible.set(false);
        }
        cx.refresh_windows();
    }

    pub(crate) fn start_upgrade(&mut self, source: Source, cx: &mut Context<Self>) {
        let state = &self.status.upgrade;
        if state.running.replace(true) {
            return;
        }
        state.completed.set(false);
        state
            .message
            .replace(crate::locale::ui("正在备份并导入，请稍候…").to_owned());
        let dir = self.store.dir.clone();
        let first_launch = self.store.created_here;
        cx.refresh_windows();
        cx.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move { source.run_for_profile(&dir, first_launch) })
                .await;
            let _ = view.update(c, |s, c| {
                let state = &s.status.upgrade;
                state.running.set(false);
                state.preview.replace(None);
                match result {
                    Ok(report) => {
                        state.completed.set(true);
                        if report.device_identity || report.device_links > 0 {
                            s.status.devices.update(c, |model, c| model.imported(c));
                        }
                        if let Some((_, panel)) = s.pages.get("settings") {
                            let panel = panel.clone();
                            c.defer(move |cx| {
                                let _ = panel.update(cx, |s, c| s.refresh_imported_settings(c));
                            });
                        }
                        if report.presentation_count > 0 {
                            let _ = s
                                .status
                                .events
                                .try_send(crate::platform::Event::ClipboardModeChanged);
                            crate::locale::load(&s.store);
                            s.status.release.update(c, |v, c| v.reload_preferences(c));
                            if let Some(theme) = s.store.setting("theme") {
                                s.theme.set(&theme);
                                apply_appearance(&theme, None, c);
                            }
                            s.status.opacity.set(saved_opacity(&s.store));
                            if let Some(tab) =
                                s.store.setting("default_tab").and_then(|t| t.parse().ok())
                            {
                                s.status.default_tab.set(tab);
                            }
                        }
                        let mut message = summary(&report);
                        if (report.shortcut_global_written || report.shortcut_workspaces_written)
                            && s.status
                                .shortcuts
                                .borrow_mut()
                                .apply_imported(
                                    &s.store,
                                    report.shortcut_global_written,
                                    report.shortcut_workspaces_written,
                                )
                                .is_err()
                        {
                            message.push_str(crate::locale::ui(" 请在设置中检查快捷键冲突。"));
                        }
                        state.message.replace(message);
                        s.reminders_changed(c);
                        s.refresh_manager(c);
                        s.reload(c);
                    }
                    Err(_) => {
                        state.message.replace(
                            crate::locale::ui(
                                "导入失败，未提交本次更改。请退出旧版、检查资料和备份空间后重试。",
                            )
                            .to_owned(),
                        );
                    }
                }
                c.refresh_windows();
            });
        })
        .detach();
    }

    pub(super) fn upgrade_dialog(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.status.upgrade;
        let done = state.completed.get();
        let mut card = column()
            .id("legacy-upgrade")
            .w_full()
            .max_w(px(410.))
            .max_h_full()
            .overflow_y_scroll()
            .gap(px(13.))
            .p(px(20.))
            .rounded(px(20.))
            .bg(rgb(p.surface))
            .shadow_lg()
            .child(
                label(
                    if done {
                        "导入完成"
                    } else {
                        "发现旧版叮咚资料"
                    },
                    18.,
                    p.ink,
                )
                .font_weight(FontWeight::SEMIBOLD),
            );
        if !done && !state.running.get() {
            if let Some(preview) = state.preview(&self.store, cx) {
                card = card.child(label(preview, 12., p.sub).line_height(px(18.)));
            }
            card=card.child(label("先备份，再补齐缺少的资料和常用设置。超出条数的历史转入归档，超出保留天数的暂缓导入。",13.,p.ink).line_height(px(20.)))
              .child(label("请先退出旧版。导入的资源默认停用。配对、授权、凭据、适配器和用量不会导入。",12.,p.sub).line_height(px(18.)))
              .child(label("也可以稍后从「设置 → 通用」补导。",12.,p.sub));
        }
        if !state.message.borrow().is_empty() {
            card =
                card.child(label(state.message.borrow().clone(), 13., p.ink).line_height(px(19.)));
        }
        if !state.running.get() {
            let mut actions = row().w_full().gap(px(8.)).justify_end().child(button(
                "upgrade-close",
                if done { "完成" } else { "稍后" },
                done,
                p,
                cx.listener(|s, _, _, c| s.dismiss_upgrade(c)),
            ));
            if !done && let Some(source) = state.source.clone() {
                actions = actions.child(button(
                    "upgrade-confirm",
                    "备份并导入",
                    true,
                    p,
                    cx.listener(move |s, _, _, c| s.start_upgrade(source.clone(), c)),
                ));
            }
            card = card.child(actions);
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(if p.dark { 0x080918bf } else { 0x14233454 }))
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .child(card)
            .into_any_element()
    }
}
