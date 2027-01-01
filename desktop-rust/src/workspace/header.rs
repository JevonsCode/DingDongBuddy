use super::*;
use anyhow::Result;
use gpui_component::tooltip::Tooltip;
use std::{path::PathBuf, time::Duration};

pub(super) fn badge_text(count: usize, issue: bool) -> Option<String> {
    if count == 0 {
        return None;
    }
    if issue && count == 1 {
        return None;
    }
    if count > 99 {
        return Some("99+".to_string());
    }
    Some(count.to_string())
}

pub(super) struct HeaderIssues {
    dir: PathBuf,
    other: usize,
    failures: usize,
    publication: u64,
    receipt: u64,
    pending: Option<Task<()>>,
}
impl HeaderIssues {
    pub(super) fn new(dir: PathBuf, enabled: bool, cx: &mut Context<Self>) -> Self {
        let mut data = Self {
            dir,
            other: 0,
            failures: 0,
            publication: 0,
            receipt: 0,
            pending: None,
        };
        if enabled {
            data.load(cx);
        }
        data
    }
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let dir = self.dir.clone();
        let published = self.publication;
        let receipt = self.receipt;
        cx.spawn(async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move {
                    crate::resource_manager::initial_header_counts(&Store::reader(&dir)?)
                })
                .await;
            if let Ok((other, failures)) = result {
                let _ = view.update(c, |s, c| {
                    if s.publication == published {
                        s.other = other;
                    }
                    if s.receipt == receipt {
                        s.failures = failures;
                    }
                    c.notify();
                });
            }
        })
        .detach();
    }
    pub(super) fn fresh_failures(&mut self, cx: &mut Context<Self>) {
        self.receipt = self.receipt.wrapping_add(1);
        let epoch = self.receipt;
        let dir = self.dir.clone();
        self.pending = Some(cx.spawn(async move |view, c| {
            c.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let count = c
                .background_executor()
                .spawn(async move {
                    crate::resource_manager::current_failure_count(&Store::reader(&dir)?)
                })
                .await;
            if let Ok(count) = count {
                let _ = view.update(c, |s, c| {
                    if epoch == s.receipt && s.failures != count {
                        s.failures = count;
                        c.notify();
                    }
                });
            }
        }));
    }
    pub(super) fn publish(&mut self, other: usize, failures: usize, cx: &mut Context<Self>) {
        self.publication = self.publication.wrapping_add(1);
        self.receipt = self.receipt.wrapping_add(1);
        self.pending.take();
        self.other = other;
        self.failures = failures;
        cx.notify();
    }
    pub(super) fn count(&self) -> usize {
        self.other.saturating_add(self.failures)
    }
}
impl Workspace {
    pub(crate) fn reset_header_issues(
        &self,
        other: usize,
        failures: usize,
        cx: &mut Context<Self>,
    ) {
        self.header_issues
            .update(cx, |s, c| s.publish(other, failures, c));
    }
    pub(super) fn header(&self, p: Palette, w: &Window, c: &mut Context<Self>) -> impl IntoElement {
        let modules = self.status.clipboard_mode.modules();
        let issues = self.header_issues.read(c).count();
        let connected = self.status.devices.read(c).connected_count();
        let update = self.status.release.read(c).available();
        let searching = self.tab > 0
            && self.current_prompt().is_none()
            && !self
                .current_composer()
                .is_some_and(|draft| draft.reviewing());
        let owner = c.weak_entity();
        let mascot = div()
            .id("popup-mascot")
            .size(px(36.))
            .flex_shrink_0()
            .relative()
            .cursor_pointer()
            .on_click(c.listener(|s, _, _, c| {
                if !s.header_drag.moved() {
                    s.mascot.update(c, |v, c| v.tap(c));
                }
            }))
            .child(self.mascot.clone())
            .when(update, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(1.))
                        .right(px(0.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(rgb(p.marker())),
                )
            })
            .context_menu(move |menu, _, _| {
                let keys = owner.clone();
                let sound = owner.clone();
                let release = owner.clone();
                menu.min_w(px(186.))
                    .item(PopupMenuItem::new(crate::locale::ui("快捷键")).on_click(
                        move |_, w, c| {
                            let _ = keys.update(c, |s, c| s.show_shortcuts(w, c));
                        },
                    ))
                    .when(modules.notifications, |m| {
                        m.item(PopupMenuItem::new(crate::locale::ui("试听")).on_click(
                            move |_, _, c| {
                                let _ = sound.update(c, |s, c| s.preview_brand(c));
                            },
                        ))
                    })
                    .separator()
                    .item(
                        PopupMenuItem::new(format!(
                            "{}  ·  v{}",
                            crate::locale::ui("更新"),
                            crate::releases::VERSION
                        ))
                        .on_click(move |_, w, c| {
                            let _ = release.update(c, |s, c| s.show_update_settings(w, c));
                        }),
                    )
            });

        let leading = row()
            .flex_1()
            .min_w_0()
            .pl(px(13.))
            .pr(px(5.))
            .h_full()
            .gap(px(11.))
            .child(mascot)
            .when(self.tab == 0, |r| {
                r.child(self.activity_view.update(c, |feed, cx| {
                    feed.header_search(p, w, &self.header_drag, cx)
                }))
            })
            .when(searching, |r| {
                let active = self.filters_open || self.has_history_filter();
                let focused = self.search.read(c).focus_handle(c).is_focused(w);
                let field = search_editor(&self.search, p, &self.header_drag, c);
                r.child(
                    search_capsule(p, focused)
                        .child(div().flex_1().min_w_0().child(field))
                        .when(self.tab == 2, |v| {
                            v.child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(rgb(p.border)))
                                .child(tile(
                                    "clip-filter",
                                    "filter",
                                    if self.filters_open {
                                        "收起筛选"
                                    } else if active {
                                        "展开筛选"
                                    } else {
                                        keyboard::key_hint("筛选 · ⌘R", "筛选 · Ctrl+R")
                                    },
                                    if active { p.accent } else { p.sub },
                                    if active { p.selection } else { p.surface },
                                    p,
                                    c.listener(|s, _, w, c| {
                                        s.toggle_filter(c);
                                        w.focus(&s.focus);
                                    }),
                                ))
                        }),
                )
            })
            .when(!searching && self.tab != 0, |r| {
                r.child(
                    label(["动态", "资源库", "拼接预览"][self.tab], 16., p.ink)
                        .min_w_0()
                        .truncate(),
                )
            });
        let bar = row()
            .w_full()
            .flex_shrink_0()
            .pr(px(12.))
            .gap(px(4.))
            .bg(rgb(p.surface));
        // The titlebar and toolbar share the window background on macOS.
        // Reserve the left edge for AppKit and keep search usable at 350 pt.
        #[cfg(target_os = "macos")]
        let bar = bar.h(px(40.)).pl(px(88.)).justify_end();
        #[cfg(not(target_os = "macos"))]
        let bar = bar.h(px(64.)).child(leading);
        let bar = bar
            .when(
                !searching && self.tab != 0 && self.current_prompt().is_none(),
                |r| r.child(self.actions_button(p, c)),
            )
            .when(
                modules == crate::clipboard_mode::Modules::legacy(true),
                |r| {
                    r.child(tile(
                        "clipboard-history",
                        "manage",
                        "剪贴板历史",
                        p.sub,
                        p.field,
                        p,
                        c.listener(|s, _, w, c| s.present(Page::Manager, w, c)),
                    ))
                },
            )
            .when(modules.library && issues > 0, |r| {
                r.child(header_button(
                    "popup-issues",
                    "warning",
                    "问题",
                    issues,
                    true,
                    p,
                    c.listener(|s, _, w, c| {
                        s.present(
                            Page::ManagerAt(crate::resource_manager::Destination::Issues),
                            w,
                            c,
                        )
                    }),
                ))
            })
            .child(header_button(
                "popup-open-connections",
                "connections",
                "设备",
                connected,
                false,
                p,
                c.listener(|s, _, w, c| s.open_header_panel(Page::Devices, w, c)),
            ))
            .child(header_button(
                "settings",
                "settings",
                "设置",
                0,
                false,
                p,
                c.listener(|s, _, w, c| s.open_header_panel(Page::Settings, w, c)),
            ));
        #[cfg(not(target_os = "macos"))]
        let bar = bar.child(header_button(
            "hide",
            "collapse",
            "收起",
            0,
            false,
            p,
            |_, w, _| platform::hide(w),
        ));
        #[cfg(target_os = "macos")]
        let bar = column()
            .w_full()
            .flex_shrink_0()
            .child(bar)
            .child(row().w_full().h(px(48.)).pr(px(9.)).child(leading));
        self.header_drag.bind(bar)
    }
    pub(super) fn open_header_panel(&mut self, page: Page, w: &mut Window, c: &mut Context<Self>) {
        platform::hide(w);
        self.present(page, w, c);
    }
    fn show_update_settings(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.jump_to_preferences(w, c, crate::panel::Panel::focus_updates);
    }
    pub(super) fn show_shortcuts(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.jump_to_preferences(w, c, crate::panel::Panel::focus_shortcuts);
    }
    fn jump_to_preferences(
        &mut self,
        w: &mut Window,
        c: &mut Context<Self>,
        focus: fn(&mut crate::panel::Panel, &mut Window, &mut Context<crate::panel::Panel>),
    ) {
        self.open_header_panel(Page::Settings, w, c);
        if let Some((handle, weak)) = self.pages.get("settings")
            && let Some(view) = weak.upgrade()
        {
            let _ = handle.update(c, |_, win, c| view.update(c, |s, c| focus(s, win, c)));
        }
    }
    fn preview_brand(&mut self, c: &mut Context<Self>) {
        match selected_sound(&self.store, self.status.clipboard_mode.get()) {
            Ok(Some((sound, custom))) => {
                #[cfg(any(windows, target_os = "macos"))]
                crate::sounds::preview(&sound, custom);
                #[cfg(not(any(windows, target_os = "macos")))]
                let _ = (sound, custom);
            }
            Ok(None) => {}
            Err(error) => {
                self.notice = error.to_string();
                c.notify();
            }
        }
    }
}
fn selected_sound(
    store: &Store,
    clipboard_only: bool,
) -> Result<Option<(String, Option<PathBuf>)>> {
    if clipboard_only {
        return Ok(None);
    }
    let (sound,path):(String,Option<String>) = store.db.query_row(
        "SELECT coalesce(json_extract(document,'$.sound'),'default'),json_extract(document,'$.customSoundPath') FROM reminder_profiles WHERE id='completion'",
        [], |r| Ok((r.get(0)?,r.get(1)?)))?;
    if sound == "muted" {
        return Ok(None);
    }
    let custom = if sound == "custom" {
        Some(store.managed_sound(path.as_deref().unwrap_or_default())?)
    } else {
        None
    };
    Ok(Some((sound, custom)))
}
fn header_button(
    id: &'static str,
    glyph: &'static str,
    title: &'static str,
    count: usize,
    issue: bool,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let tint = if issue { p.attention } else { p.accent };
    icon_control(id, p)
        .relative()
        .tooltip(move |w, c| {
            Tooltip::element(move |_, _| {
                let name = crate::locale::ui(title);
                if count == 0 {
                    name.to_owned()
                } else {
                    format!("{name} ({count})")
                }
            })
            .build(w, c)
        })
        .on_click(click)
        .child(icon(glyph, if issue { tint } else { p.sub }, 18.))
        .when_some(badge_text(count, issue), |v, text| {
            v.child(
                row()
                    .absolute()
                    .top(px(-3.))
                    .right(px(-2.))
                    .min_w(px(14.))
                    .h(px(14.))
                    .px(px(3.))
                    .rounded_full()
                    .justify_center()
                    .bg(rgb(tint))
                    .child(label(text, 9., p.on_accent).font_weight(FontWeight::NORMAL)),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{badge_text, selected_sound};
    use crate::design::HeaderDrag;
    use crate::store::Store;
    use anyhow::Result;
    use gpui::{point, px};

    #[test]
    fn fast_move_beyond_the_header_starts_only_one_window_drag() {
        let header = HeaderDrag::default();
        let down = point(px(84.), px(23.));
        let outside = point(px(-24.), px(118.));
        assert_eq!(header.track(outside, true), None);
        header.press(down);
        assert_eq!(header.track(outside, true), Some(outside - down));
        assert_eq!(header.track(outside, true), None);
        assert!(header.moved());
        // The release delivered after a system move must not play a sound
        // or open the version link. A new press enables a normal click.
        header.release();
        assert!(header.moved());
        header.press(down);
        assert!(!header.moved());
    }

    #[test]
    fn small_movements_and_cancelled_presses_allow_clicks() {
        let header = HeaderDrag::default();
        let down = point(px(124.), px(21.));
        header.press(down);
        assert_eq!(header.track(point(px(126.), px(23.)), true), None);
        header.release();
        assert_eq!(header.track(point(px(224.), px(101.)), true), None);
        assert!(!header.moved());
        header.press(down);
        assert_eq!(header.track(down, false), None);
        assert_eq!(header.track(point(px(164.), px(21.)), true), None);
        assert!(!header.moved());
    }

    #[::core::prelude::v1::test]
    fn hidden_zero() {
        assert_eq!(badge_text(0, false), None);
        assert_eq!(badge_text(0, true), None);
    }

    #[::core::prelude::v1::test]
    fn issue_count_one_shows_icon_but_no_badge() {
        assert_eq!(badge_text(1, true), None);
    }

    #[::core::prelude::v1::test]
    fn connected_count_one_displays() {
        assert_eq!(badge_text(1, false), Some("1".to_string()));
    }

    #[::core::prelude::v1::test]
    fn truncation_cutoffs() {
        assert_eq!(badge_text(99, false), Some("99".to_string()));
        assert_eq!(badge_text(100, false), Some("99+".to_string()));
        assert_eq!(badge_text(99, true), Some("99".to_string()));
        assert_eq!(badge_text(100, true), Some("99+".to_string()));
    }

    #[::core::prelude::v1::test]
    fn stored_numbers_above_visual_cap() {
        assert_eq!(badge_text(usize::MAX, false), Some("99+".to_string()));
        assert_eq!(badge_text(usize::MAX, true), Some("99+".to_string()));
        assert_eq!(badge_text(101, false), Some("99+".to_string()));
        assert_eq!(badge_text(101, true), Some("99+".to_string()));
    }
    #[::core::prelude::v1::test]
    fn brand_reads_current_selection_without_a_notification_or_unmanaged_path() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path(), false)?;
        assert_eq!(
            selected_sound(&store, false)?.map(|v| v.0),
            Some("default".into())
        );
        assert!(selected_sound(&store, true)?.is_none());
        store.db.execute("UPDATE reminder_profiles SET document=json_set(document,'$.sound','muted') WHERE id='completion'",[])?;
        assert!(selected_sound(&store, false)?.is_none());
        store.db.execute("UPDATE reminder_profiles SET document=json_set(document,'$.sound','custom','$.customSoundPath','C:/synthetic-outside.wav') WHERE id='completion'",[])?;
        assert!(selected_sound(&store, false).is_err());
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM activity", [], |r| r.get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
    #[::core::prelude::v1::test]
    fn initial_count_combines_current_local_evidence_with_last_explicit_filesystem_inspection()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path(), false)?;
        let tx = store.db.unchecked_transaction()?;
        let doc = serde_json::json!({"id":"header-mcp","type":"mcp","title":"test MCP","content":"{}","createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:00Z"});
        crate::bridge::library_api::insert_resource(&tx, &doc)?;
        tx.execute("INSERT INTO resource_evidence(section,resource_id,client,project,event,ok,at,detail,count) VALUES('library','header-mcp','synthetic','/fixture','loaded',0,7,'',1)",[])?;
        tx.commit()?;
        let version: String = store.db.query_row(
            "SELECT version FROM resource_policy WHERE id='header-mcp'",
            [],
            |r| r.get(0),
        )?;
        store.set_setting(
            "dingdong.header.lastInspectedFilesystemIssues",
            &serde_json::json!([
            {"id":"header-mcp","version":version,"count":3},
            {"id":"header-mcp","version":"stale","count":9},
            {"id":"deleted","version":"gone","count":8}])
            .to_string(),
        )?;
        assert_eq!(
            crate::resource_manager::initial_header_counts(&store)?,
            (4, 1)
        );
        assert_eq!(crate::resource_manager::current_failure_count(&store)?, 1);
        store.db.execute("UPDATE resource_evidence SET ok=1", [])?;
        assert_eq!(
            crate::resource_manager::initial_header_counts(&store)?,
            (4, 0)
        );
        Ok(())
    }
}
