use super::*;
use crate::{clipboard, platform, store::Section};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Welcome,
    #[cfg(windows)]
    TraySleeping,
    Completion,
    Attention,
    Temporary,
    Rich,
    Burst,
    PhoneText,
    PhoneFile,
    Automatic,
    Manual,
    Devices,
}

impl Panel {
    pub(crate) fn finish_development(&mut self, result: anyhow::Result<()>, c: &mut Context<Self>) {
        self.dev_running = false;
        self.dev_result = result.map_or_else(
            |e| e.to_string(),
            |_| crate::locale::ui("操作已完成").to_owned(),
        );
        c.notify();
    }
    pub(super) fn development(
        &self,
        p: Palette,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use self::Action::*;
        let sections: &[(&str, &[(Action, &str)])] = &[
            ("新用户体验", &[(Welcome, "连接本机 Agent")]),
            #[cfg(windows)]
            (
                "任务栏小伙伴",
                &[(TraySleeping, "睡眠状态（2 秒，未读提醒优先）")],
            ),
            (
                "Agent 提醒",
                &[
                    (Completion, "完成提醒"),
                    (Attention, "需要输入"),
                    (Temporary, "临时提醒"),
                    (Rich, "富文本完成提醒"),
                    (Burst, "连续三条提醒"),
                ],
            ),
            (
                "设备与剪贴板",
                &[
                    (PhoneText, "模拟手机文字"),
                    (PhoneFile, "模拟手机文件"),
                    (Automatic, "自动同步剪贴板"),
                    (Manual, "主动发送到设备"),
                    (Devices, "打开设备管理"),
                ],
            ),
        ];
        let width = w.viewport_size().width;
        let pane_width = width.min(px(780.));
        let gutter = (width - pane_width).max(px(0.)) / 2.;
        let state = w.use_keyed_state("development-list", cx, |w, c| {
            let focus = c.focus_handle().tab_stop(false);
            w.focus(&focus);
            (focus, ScrollHandle::new())
        });
        let (focus, scroll) = state.read(cx).clone();
        let mut content = column()
            .id("development-tests")
            .size_full()
            .track_scroll(&scroll)
            .overflow_y_scroll()
            .px(px(22.))
            .pt(px(if cfg!(windows) { 6. } else { 22. }))
            .pb(px(22.))
            .gap(px(12.));
        for &(heading, actions) in sections {
            let mut card = form_card(p);
            for (index, &(action, title)) in actions.iter().enumerate() {
                let id = SharedString::from(format!("dev-{action:?}"));
                let row = form_row(
                    p,
                    title,
                    index != 0,
                    button(
                        id,
                        if action.is_preview() {
                            "预览"
                        } else {
                            "运行"
                        },
                        false,
                        p,
                        cx.listener(move |s, _, _, c| {
                            if !s.dev_running
                                && s.status
                                    .events
                                    .try_send(platform::Event::DevAction(action))
                                    .is_ok()
                            {
                                s.dev_running = true;
                                s.dev_result = crate::locale::ui("正在运行…").to_owned();
                                c.notify();
                            }
                        }),
                    ),
                );
                card = card.child(focus_group(
                    row,
                    ("dev-action", action as usize),
                    &scroll,
                    w,
                    cx,
                ));
            }
            content = content
                .child(label(heading, 15., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(card);
        }
        column()
            .size_full()
            .items_center()
            .track_focus(&focus)
            .when(cfg!(windows), |v| {
                v.child(
                    row()
                        .w(width)
                        .h(px(60.))
                        .flex_none()
                        .pr(px(16.))
                        .child(
                            row()
                                .h_full()
                                .flex_1()
                                .min_w_0()
                                .pl(px(22.) + gutter)
                                .map(zoomable_title)
                                .child(
                                    label(self.page.caption(), 18., p.ink)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate(),
                                ),
                        )
                        .child(close_control(
                            p,
                            cx.listener(|s, _, w, c| s.request_close(w, c)),
                        )),
                )
            })
            .child(scroll_region(&scroll, content).w(pane_width))
            .when(!self.dev_result.is_empty(), |v| {
                v.child(
                    label(self.dev_result.clone(), 13., p.sub)
                        .w(pane_width)
                        .px(px(22.))
                        .py(px(10.))
                        .flex_none()
                        .max_h(px(96.))
                        .id("dev-result")
                        .overflow_y_scroll(),
                )
            })
            .on_key_down(move |event, w, c| {
                if scroll_page(&scroll, event) {
                    c.stop_propagation();
                    w.refresh();
                }
            })
            .into_any_element()
    }
}

impl Action {
    fn is_preview(self) -> bool {
        match self {
            Self::Welcome => true,
            #[cfg(windows)]
            Self::TraySleeping => true,
            _ => false,
        }
    }
}

fn sample_clip(store: &Store, action: Action) -> anyhow::Result<Item> {
    let (title, content, source) = match action {
        Action::PhoneText => (
            "DEV 手机文字样例",
            "DingDong DEV 测试：这段文字模拟用户在手机输入框粘贴内容并主动点击“发送”。",
            "来自 DEV 测试手机",
        ),
        Action::PhoneFile => ("DEV 手机文件样例", "", "来自 DEV 测试手机"),
        Action::Automatic => (
            "DEV 电脑自动同步样例",
            "DingDong DEV 测试：由电脑创建，仅发送给开启“自动同步”的已连接设备。",
            "DingDong DEV",
        ),
        Action::Manual => (
            "DEV 主动发送样例",
            "DingDong DEV 测试：请选择一个已连接设备主动发送这段文字。",
            "DingDong DEV",
        ),
        _ => anyhow::bail!(crate::locale::ui("该操作不创建剪贴板样例")),
    };
    let source = crate::locale::ui(source);
    let mut sample_file = None;
    let payload = if action == Action::PhoneFile {
        let folder = store.dir.join("device-transfers");
        std::fs::create_dir_all(&folder)?;
        let f = tempfile::Builder::new()
            .prefix("dingdong-dev-phone-")
            .suffix(".txt")
            .tempfile_in(folder)?;
        std::fs::write(f.path(), b"DingDong DEV phone file sample")?;
        let path = f.path().to_string_lossy().into_owned();
        let bytes = clipboard::files_bytes(std::slice::from_ref(&path))
            .ok_or_else(|| anyhow::anyhow!("文件路径无效"))?;
        sample_file = Some(f);
        clipboard::Payload {
            body: path,
            kind: "file".into(),
            formats: vec![(clipboard::FILES.to_owned(), bytes)],
        }
    } else {
        clipboard::Payload::text(crate::locale::ui(content).to_owned())
    };
    let mut tags = vec!["dev-test".to_owned()];
    if matches!(action, Action::PhoneText | Action::PhoneFile) {
        tags.push("device-origin:dev-test-mobile".to_owned());
    }
    let id = store
        .capture_tagged_if(&payload, source, &tags, |_| Ok(true))?
        .ok_or_else(|| anyhow::anyhow!(crate::locale::ui("未生成样例")))?;
    if let Some(f) = sample_file {
        f.keep()?;
    }
    let title = crate::locale::ui(title);
    // A title change invalidates the list card used to validate phone sends.
    // Publish the label and its safe projection in the same transaction.
    let tx = store.db.unchecked_transaction()?;
    tx.execute(
        "UPDATE items SET title=?1 WHERE section='clip' AND id=?2 AND title<>?1",
        rusqlite::params![title, id],
    )?;
    crate::store::refresh_search(&tx)?;
    tx.commit()?;
    Ok(Item {
        section: Section::Clipboard,
        id,
        kind: payload.kind,
        title: title.into(),
        body: payload.body,
        groups: vec![],
        source: source.into(),
        updated: chrono::Utc::now().timestamp_millis(),
        pinned: false,
        enabled: true,
        copies: 1,
    })
}

impl Workspace {
    pub(crate) fn development_action(
        &mut self,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use self::Action::*;
        if !cfg!(feature = "preview") {
            return;
        }
        match action {
            #[cfg(windows)]
            TraySleeping => {
                self.preview_tray_sleep(cx);
                self.development_completed(Ok(()), cx);
            }
            Welcome => {
                self.preview_onboarding(w, cx);
                self.development_completed(Ok(()), cx);
            }
            Devices => {
                self.present(Page::Devices, w, cx);
                self.development_completed(Ok(()), cx);
            }
            PhoneText | PhoneFile | Automatic | Manual => match sample_clip(&self.store, action) {
                Ok(item) => {
                    if action == Automatic {
                        self.status.devices.read(cx).captured(item.id.clone());
                    }
                    if action == Manual {
                        platform::show(w);
                        self.present(Page::Share(item), w, cx);
                    }
                    self.reload(cx);
                    self.refresh_manager(cx);
                    self.development_completed(Ok(()), cx);
                }
                Err(e) => {
                    self.development_completed(Err(e), cx);
                }
            },
            Completion | Attention | Temporary | Rich | Burst => {
                if self.status.clipboard_mode.get() {
                    self.development_completed(
                        Err(anyhow::anyhow!(crate::locale::ui("仅剪贴板模式已暂停提醒"))),
                        cx,
                    );
                    return;
                }
                let dir = self.store.dir.clone();
                cx.spawn(async move |view, c| {
                    let result = c
                        .background_executor()
                        .spawn(async move { post_notifications(&dir, action) })
                        .await;
                    let _ = view.update(c, |s, c| s.development_completed(result, c));
                })
                .detach();
            }
        }
    }
}

fn post_notifications(dir: &std::path::Path, action: Action) -> anyhow::Result<()> {
    use serde_json::json;
    let send = |path, body| {
        let (status, _) = crate::bridge::stdio::request(dir, "POST", path, &body)?;
        anyhow::ensure!(status == 200, "DEV {path} returned HTTP {status}");
        Ok::<_, anyhow::Error>(())
    };
    let (title, detail, kind) = match action {
        Action::Attention => (
            "需要输入",
            "创建一条需要你确认的 DEV 提醒。悬停到托盘小伙伴上即可查看计数。",
            "attention",
        ),
        Action::Temporary => (
            "临时提醒",
            "创建一次绿色本地提醒，播放清亮声；使用后自动移除临时配置。",
            "attention",
        ),
        Action::Rich => (
            "DEV 测试：跨设备任务已完成",
            "这是测试面板生成的模拟完成说明，用来检查手机卡片的长描述、来源、完成时间与震动开关。它不代表真实 Agent 任务结果。",
            "completion",
        ),
        _ => (
            "DEV 测试：Agent 已完成本轮任务",
            "这是测试面板生成的基础完成提醒，不代表真实 Agent 任务结果。",
            "completion",
        ),
    };
    let mut body = json!({"source":"DingDong DEV","message":crate::locale::ui(title),"detail":crate::locale::ui(detail),"notificationKind":kind,"flashCount":4,"sound":"default"});
    if action == Action::Temporary {
        let id = format!("dev-temporary-{}", chrono::Utc::now().timestamp_micros());
        send(
            "/settings/reminders",
            json!({"action":"upsert","id":id,"name":crate::locale::ui(title),"description":crate::locale::ui(detail),"temporary":true,"kind":kind,"color":"green","sound":"dingBright","toPhone":false}),
        )?;
        body["reminderId"] = json!(id);
    }
    let count = if action == Action::Burst { 3 } else { 1 };
    for i in 1..=count {
        if count > 1 {
            body["source"] = json!(format!("DingDong DEV {i}"));
            body["detail"] = json!(crate::locale::ui(
                "用于检查未读数字、时间顺序和手机端连续接收；这是模拟测试数据。"
            ));
            body["message"] = json!(format!("{} · {i}", crate::locale::ui("连续三条提醒")));
        }
        if i > 1 {
            std::thread::sleep(std::time::Duration::from_millis(220));
            body["sound"] = json!("muted");
        }
        send("/ding", body.clone())?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::{Action, sample_clip};
    use crate::store::{Section, Store};

    #[test]
    fn sync_examples_are_ready_for_immediate_phone_delivery() -> anyhow::Result<()> {
        let profile = tempfile::tempdir()?;
        let db = Store::open(profile.path(), false)?;
        for action in [Action::Automatic, Action::Manual, Action::Automatic] {
            let item = sample_clip(&db, action)?;
            let payload = db.phone_item(Section::Clipboard, &item.id)?;
            assert_eq!(payload["content"], item.body);
            assert_eq!(payload["title"], item.title);
            assert_eq!(payload["sensitive"], false);
        }
        Ok(())
    }

    #[test]
    fn developer_phone_samples_share_the_normal_file_and_history_formats() -> anyhow::Result<()> {
        let profile = tempfile::tempdir()?;
        let db = Store::open(profile.path(), false)?;
        let file = sample_clip(&db, Action::PhoneFile)?;
        let text = sample_clip(&db, Action::PhoneText)?;
        assert!(std::path::Path::new(&file.body).starts_with(profile.path()));
        assert_eq!(
            std::fs::read(&file.body)?,
            b"DingDong DEV phone file sample"
        );
        assert_eq!(db.body(Section::Clipboard, &text.id)?, text.body);
        let formats:i64 = db.db.query_row("SELECT count(*) FROM clipboard_formats WHERE section='clip' AND id=? AND format='CF_HDROP'", [&file.id], |r| r.get(0))?;
        assert_eq!(formats, 1);
        assert_ne!(text.id, file.id);
        Ok(())
    }
}
