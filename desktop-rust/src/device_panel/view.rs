use super::*;
use crate::devices::{Card, files::Transfer};
use crate::panel::DialogRequest;
use chrono::{Local, TimeZone};
pub(super) enum Edit {
    Local,
    Remark(String),
    Address(String),
}
fn bytes(v: u64) -> String {
    if v >= 1_048_576 {
        format!("{:.1} MiB", v as f64 / 1_048_576.)
    } else if v >= 1024 {
        format!("{:.1} KiB", v as f64 / 1024.)
    } else {
        format!("{v} B")
    }
}
fn pairing_option(
    id: &'static str,
    glyph: &'static str,
    title: &'static str,
    description: &'static str,
    p: Palette,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    row()
        .id(id)
        .flex_1()
        .min_w_0()
        .min_h(px(76.))
        .p(px(14.))
        .gap(px(10.))
        .bg(rgb(p.surface))
        .border_1()
        .border_color(rgb(p.divider))
        .rounded(px(12.))
        .cursor_pointer()
        .hover(move |v| v.border_color(rgb(p.accent)).bg(rgb(p.selection)))
        .child(
            row()
                .size(px(34.))
                .flex_none()
                .justify_center()
                .rounded(px(9.))
                .bg(rgb(p.selection))
                .child(icon(glyph, p.accent, 19.)),
        )
        .child(
            column()
                .flex_1()
                .min_w_0()
                .gap(px(5.))
                .child(label(title, 14., p.ink))
                .child(label(description, 12., p.sub)),
        )
        .on_click(click)
        .child(icon("chevron-right", p.sub, 16.))
}

impl DeviceScreen {
    fn edit(&mut self, what: Edit, value: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.dirty(cx) {
            if let Some((_, field, _)) = &self.editor {
                field.update(cx, |v, c| v.focus(w, c));
            }
            return;
        }
        let field = cx.new(|c| InputState::new(w, c).default_value(value.clone()));
        field.update(cx, |field, c| field.focus(w, c));
        cx.subscribe(
            &field,
            |s, _, event: &gpui_component::input::InputEvent, c| {
                if matches!(event, gpui_component::input::InputEvent::PressEnter { .. }) {
                    s.save(c);
                }
            },
        )
        .detach();
        self.editor = Some((what, field, value));
        cx.notify();
    }
    pub(crate) fn draft_focus(&self, c: &App) -> Option<FocusHandle> {
        self.editor
            .as_ref()
            .map(|(_, input, _)| input.focus_handle(c))
    }
    pub(crate) fn editing(&self) -> bool {
        self.editor.is_some()
    }
    pub(crate) fn dirty(&self, c: &App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|(_, input, base)| input.read(c).value().as_ref() != base)
    }
    pub(crate) fn cancel(&mut self, c: &mut Context<Self>) {
        self.editor = None;
        c.notify();
    }
    pub(crate) fn save(&mut self, c: &mut Context<Self>) {
        let Some((what, input, _)) = self.editor.take() else {
            return;
        };
        let value = input.read(c).value().to_string();
        self.send(
            match what {
                Edit::Local => Command::RenameLocal(value),
                Edit::Remark(id) => Command::Remark(id, value),
                Edit::Address(id) => Command::Address(id, value),
            },
            c,
        );
        c.notify();
    }
    fn editor(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let (what, input, _) = self.editor.as_ref()?;
        let caption = match what {
            Edit::Local => "本机发现名称",
            Edit::Remark(_) => "设备备注",
            Edit::Address(_) => "已保存的局域网 IP",
        };
        Some(
            form_card(p)
                .p(px(16.))
                .gap(px(8.))
                .child(label(caption, 13., p.ink))
                .child(
                    row()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().child(Input::new(input)))
                        .child(button(
                            "device-edit-save",
                            "保存",
                            true,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.save(c);
                            }),
                        ))
                        .child(button(
                            "device-edit-cancel",
                            "取消",
                            false,
                            p,
                            cx.listener(|_, _, _, c| {
                                c.emit(DialogRequest::Cancel);
                            }),
                        )),
                ),
        )
    }
    fn choose_file(&self, id: String, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::locale::ui("选择要发送的文件").into()),
        });
        cx.spawn(async move |this, c| match picker.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(c, |s, c| s.send(Command::SendFile(id, path), c));
                }
            }
            Ok(Err(e)) => {
                let _ = this.update(c, |s, c| {
                    s.model.update(c, |m, c| {
                        m.current.notice = e.to_string();
                        c.notify();
                    })
                });
            }
            _ => {}
        })
        .detach();
    }
    fn peer_card(&self, peer: &Card, p: Palette, cx: &mut Context<Self>) -> Div {
        let id = peer.id.clone();
        let name = if peer.remark.is_empty() {
            &peer.name
        } else {
            &peer.remark
        };
        let status = if peer.connected {
            if peer.direct {
                "局域网直连"
            } else {
                "加密中继"
            }
        } else if peer.paused {
            "已断开"
        } else {
            "等待连接"
        };
        let mut detail =
            vec![crate::locale::ui(if peer.computer { "电脑" } else { "手机" }).to_owned()];
        if !peer.platform.is_empty() {
            detail.push(peer.platform.clone())
        }
        detail.push(crate::locale::ui(status).to_string());
        if !peer.connected
            && peer.seen > 0
            && let Some(at) = Local.timestamp_millis_opt(peer.seen).single()
        {
            detail.push(format!("{}", at.format("%Y-%m-%d %H:%M")));
        }
        let info = column()
            .min_w_0()
            .flex_1()
            .gap(px(3.))
            .child(label(name.clone(), 14., p.ink).truncate())
            .child(
                label(
                    detail.join(" · "),
                    12.,
                    if peer.connected { p.accent } else { p.sub },
                )
                .truncate(),
            );
        let mut card = form_card(p);
        let mut bar = row()
            .w_full()
            .min_h(px(64.))
            .px(px(16.))
            .py(px(12.))
            .gap(px(12.))
            .child(icon(
                if peer.computer { "monitor" } else { "phone" },
                if peer.connected { p.accent } else { p.sub },
                20.,
            ))
            .child(info);
        if let Some(item) = &self.purpose {
            if self.model.read(cx).modules.clipboard
                && peer.connected
                && !(peer.computer && item.kind == "sensitive")
            {
                let section = item.section;
                let item = item.id.clone();
                bar = bar.child(button(
                    SharedString::from(format!("send-{id}")),
                    "发送",
                    true,
                    p,
                    cx.listener(move |s, _, _, c| {
                        s.send(
                            Command::Share {
                                phone: id.clone(),
                                section,
                                item: item.clone(),
                            },
                            c,
                        )
                    }),
                ));
            }
            return card.child(bar);
        }
        let toggle = id.clone();
        let paused = !peer.paused;
        bar = bar.child(button(
            SharedString::from(format!("device-connect-{id}")),
            if paused { "断开" } else { "连接" },
            false,
            p,
            cx.listener(move |s, _, _, c| s.send(Command::Pause(toggle.clone(), paused), c)),
        ));
        let expanded = self.expanded.as_deref() == Some(&id);
        let key = id.clone();
        bar = bar.child(choice(
            SharedString::from(format!("device-detail-{id}")),
            if expanded { "收起" } else { "详情" },
            false,
            p,
            cx.listener(move |s, _, _, c| {
                s.expanded = if expanded { None } else { Some(key.clone()) };
                s.confirm = None;
                c.notify();
            }),
        ));
        card = card.child(bar);
        if !expanded {
            return card;
        }
        if peer.computer {
            let key = id.clone();
            let remark = peer.remark.clone();
            let address = peer.address.clone();
            let actual = peer.name.clone();
            card = card
                .child(form_row(
                    p,
                    "发现名称",
                    true,
                    label(actual, 12., p.sub).truncate(),
                ))
                .child(form_row(
                    p,
                    "设备备注",
                    true,
                    button(
                        SharedString::from(format!("device-remark-{id}")),
                        "编辑备注",
                        false,
                        p,
                        cx.listener(move |s, _, w, c| {
                            s.edit(Edit::Remark(key.clone()), remark.clone(), w, c)
                        }),
                    ),
                ));
            let key = id.clone();
            let title = if address.is_empty() {
                crate::locale::ui("待发现 IP").into()
            } else {
                address.clone()
            };
            card = card.child(form_row(
                p,
                "连接地址",
                true,
                row()
                    .gap(px(5.))
                    .child(label(title, 12., p.sub))
                    .child(button(
                        SharedString::from(format!("device-address-{id}")),
                        "修改 IP",
                        false,
                        p,
                        cx.listener(move |s, _, w, c| {
                            s.edit(Edit::Address(key.clone()), address.clone(), w, c)
                        }),
                    )),
            ));
        }
        let key = id.clone();
        if self.model.read(cx).modules.clipboard {
            let auto = peer.auto;
            card = card.child(form_row(
                p,
                "自动发送剪贴板",
                true,
                switch_control(
                    SharedString::from(format!("device-auto-{id}")),
                    auto,
                    p,
                    cx.listener(move |s, _, _, c| s.send(Command::Auto(key.clone(), !auto), c)),
                ),
            ));
        }
        if !peer.computer && self.model.read(cx).modules.notifications {
            let key = id.clone();
            let on = peer.agent_sharing;
            card = card.child(form_row(
                p,
                "同步 Agent 动态",
                true,
                switch_control(
                    SharedString::from(format!("phone-agent-{id}")),
                    on,
                    p,
                    cx.listener(move |s, _, _, c| {
                        s.send(Command::AgentSharing(key.clone(), !on), c)
                    }),
                ),
            ));
        }
        let mut actions = row().flex_wrap().gap(px(8.)).px(px(16.)).py(px(12.));
        if peer.connected && self.model.read(cx).modules.clipboard {
            let key = id.clone();
            actions = actions.child(button(
                SharedString::from(format!("choose-file-{id}")),
                "发送文件",
                false,
                p,
                cx.listener(move |s, _, _, c| s.choose_file(key.clone(), c)),
            ));
        }
        if self.confirm.as_deref() == Some(&id) {
            actions = actions
                .child(label("解除后需要重新配对。", 12., p.sub))
                .child(button(
                    "forget-cancel",
                    "取消",
                    false,
                    p,
                    cx.listener(|s, _, _, c| {
                        s.confirm = None;
                        c.notify();
                    }),
                ))
                .child(button(
                    "forget-confirm",
                    "确认解除",
                    true,
                    p.destructive(),
                    cx.listener(move |s, _, _, c| {
                        s.confirm = None;
                        s.expanded = None;
                        s.send(Command::Forget(id.clone()), c);
                        c.notify();
                    }),
                ));
        } else {
            actions = actions.child(button(
                SharedString::from(format!("forget-{id}")),
                "解除配对",
                false,
                p.destructive(),
                cx.listener(move |s, _, _, c| {
                    s.confirm = Some(id.clone());
                    c.notify();
                }),
            ));
        }
        card.child(actions)
    }
    fn transfer(&self, t: &Transfer, p: Palette, cx: &mut Context<Self>) -> Div {
        let status = match t.state.as_str() {
            "preparing" => "正在准备",
            "active" => "传输中",
            "verifying" => "正在校验",
            "waiting" => "等待连接",
            "paused" => "已暂停",
            "failed" => "失败",
            "sent" => "已发送",
            "completed" => "已完成",
            "cancelled" => "已取消",
            _ => "",
        };
        let time = Local
            .timestamp_millis_opt(t.time)
            .single()
            .map(|i| i.format("%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let mut view = form_card(p)
            .p(px(16.))
            .gap(px(6.))
            .child(label(t.name.clone(), 14., p.ink).truncate())
            .child(label(
                format!(
                    "{} · {} · {} · {} / {} · {}",
                    t.device,
                    crate::locale::ui(if t.sending { "发送" } else { "接收" }),
                    crate::locale::ui(status),
                    bytes(t.bytes),
                    bytes(t.size),
                    time
                ),
                12.,
                p.sub,
            ));
        if !t.error.is_empty() {
            let message = match t.error.as_str() {
                "waiting_lan" => "需要双方处在同一局域网",
                "checksum_failed" => "文件校验失败，请重试",
                "source_changed" => "源文件已改变，请重新选择",
                "invalid_offset" | "restart_required" => "传输进度不一致，请重新发送",
                "storage_error" => "无法写入文件，请检查剩余存储空间",
                "too_many_transfers" => "请等待其他文件完成",
                "item_unavailable" => "对方目前无法接收此资源",
                _ => "",
            };
            let message = if message.is_empty() {
                t.error.clone()
            } else {
                crate::locale::ui(message).into()
            };
            view = view.child(label(message, 11., p.sub));
        }
        if t.state == "active" && t.size > 0 {
            let fraction = (t.bytes as f64 / t.size as f64).clamp(0., 1.) as f32;
            view = view.child(
                div()
                    .w_full()
                    .h(px(5.))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgb(p.field))
                    .child(div().w(relative(fraction)).h_full().bg(rgb(p.accent))),
            );
            if t.bytes_per_second > 0 {
                view = view.child(label(
                    format!("{}/s", bytes(t.bytes_per_second)),
                    11.,
                    p.sub,
                ));
            }
        }
        if !t.terminal() {
            let mut actions = row().gap(px(5.));
            let choices: &[(&str, &str)] = if t.version == 1 {
                &[("取消传输", "cancel")]
            } else if matches!(t.state.as_str(), "active" | "preparing" | "verifying") {
                &[("暂停", "pause"), ("取消传输", "cancel")]
            } else {
                &[("继续", "resume"), ("取消传输", "cancel")]
            };
            for &(caption, action) in choices {
                let (peer, id) = (t.peer.clone(), t.id.clone());
                actions = actions.child(button(
                    SharedString::from(format!("file-{peer}-{id}-{action}")),
                    caption,
                    false,
                    p,
                    cx.listener(move |s, _, _, c| {
                        s.send(
                            Command::TransferControl(peer.clone(), id.clone(), action.into()),
                            c,
                        )
                    }),
                ));
            }
            view = view.child(actions);
        }
        view
    }
}
impl Render for DeviceScreen {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let model = self.model.read(cx);
        let modules = model.modules;
        let phone = allows_peer(modules, false);
        let computer = allows_peer(modules, true);
        let mut state = model.current.clone();
        state
            .peers
            .retain(|peer| allows_peer(modules, peer.computer));
        state.transfers.retain(|transfer| transfer.visible(modules));
        let qr = model.qr.clone();
        let mut frame = column().size_full();
        let mut page = column()
            .id("device-content")
            .track_scroll(&self.scroll)
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(12.));
        // Ordinary files land in clipboard history, bundles in the library.
        // With notifications alone there are no transfer actions.
        let history_available = modules.clipboard || modules.library;
        let title = if self.history && history_available {
            "文件传输记录"
        } else {
            "设备"
        };
        if self.purpose.is_none() {
            let hist = self.history;
            let history = focusable_control(row().id("file-history"), p)
                .gap(px(7.))
                .h(px(30.))
                .px(px(9.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |v| v.bg(rgb(p.field)))
                .child(icon(
                    if hist { "chevron-left" } else { "history" },
                    p.sub,
                    16.,
                ))
                .child(label(
                    if hist {
                        "返回设备"
                    } else {
                        "文件传输记录"
                    },
                    13.,
                    p.sub,
                ))
                .on_click(cx.listener(move |s, _, _, c| {
                    s.scroll.set_offset(Point::default());
                    s.history = !hist;
                    s.confirm_clear = false;
                    c.notify();
                }));
            frame = frame.child(
                crate::panel::secondary_header(
                    title,
                    row().when(history_available, |v| v.child(history)),
                    p,
                    cx.listener(|_, _, _, c| c.emit(DialogRequest::Close)),
                )
                .px(px(18.))
                .mt(px(2.))
                .mb(px(2.)),
            );
        }
        if self.history && history_available {
            if state.transfers.is_empty() {
                return frame.child(
                    page.child(
                        column()
                            .items_center()
                            .pt(px(86.))
                            .gap(px(9.))
                            .child(icon("history", p.dim, 28.))
                            .child(label("暂无传输记录", 15., p.ink))
                            .child(label("传输文件后，可在这里查看进度和结果。", 13., p.sub)),
                    ),
                );
            }
            for entry in &state.transfers {
                page = page.child(self.transfer(entry, p, cx));
            }
            if state
                .transfers
                .iter()
                .any(|t| t.terminal() || t.state == "failed")
            {
                if self.confirm_clear {
                    page = page.child(
                        row()
                            .gap(px(6.))
                            .child(label("清除已结束的记录？", 13., p.sub))
                            .child(button(
                                "clear-cancel",
                                "取消",
                                false,
                                p,
                                cx.listener(|s, _, _, c| {
                                    s.confirm_clear = false;
                                    c.notify();
                                }),
                            ))
                            .child(button(
                                "clear-confirm",
                                "确认清除",
                                true,
                                p.destructive(),
                                cx.listener(|s, _, _, c| {
                                    s.confirm_clear = false;
                                    s.send(Command::ClearTransfers, c);
                                    c.notify();
                                }),
                            )),
                    );
                } else {
                    page = page.child(row().child(button(
                        "clear-files",
                        "清除已结束记录",
                        false,
                        p,
                        cx.listener(|s, _, _, c| {
                            s.confirm_clear = true;
                            c.notify();
                        }),
                    )));
                }
            }
            return frame.child(scroll_region(&self.scroll, page));
        }
        if let Some(item) = &self.purpose {
            if !modules.clipboard {
                return frame.child(page);
            }
            let hidden = item.kind == "sensitive";
            let title = if hidden {
                crate::locale::ui("敏感内容已隐藏").to_owned()
            } else if item.title.trim().is_empty() {
                crate::locale::ui(kind_name(&item.kind)).to_owned()
            } else {
                item.title.clone()
            };
            page = page.child(
                row()
                    .w_full()
                    .gap(px(12.))
                    .p(px(14.))
                    .bg(rgb(p.surface))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(p.divider))
                    .child(kind_tile(&item.kind, p, 36.))
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .gap(px(4.))
                            .child(label(title, 14., p.ink).truncate())
                            .when(hidden, |v| {
                                v.child(label("仅向手机发送记录信息，不含正文。", 12., p.sub))
                            })
                            .when(!hidden, |v| {
                                v.child(label(item.source.clone(), 12., p.sub).truncate())
                            }),
                    ),
            );
        } else {
            let name = state.local_name.clone();
            let local = row()
                .w_full()
                .flex_none()
                .gap(px(12.))
                .p(px(14.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(p.divider))
                .bg(rgb(p.surface))
                .child(
                    row()
                        .size(px(36.))
                        .flex_none()
                        .justify_center()
                        .rounded(px(9.))
                        .bg(rgb(p.field))
                        .child(icon("monitor", p.sub, 20.)),
                )
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(label("本机发现名称", 12., p.sub))
                        .child(label(name.clone(), 15., p.ink).truncate())
                        .when(!state.addresses.is_empty(), |v| {
                            v.child(label(state.addresses.join(" · "), 12., p.sub))
                        }),
                )
                .child(choice(
                    "edit-local-name",
                    "修改名称",
                    false,
                    p,
                    cx.listener(move |s, _, w, c| s.edit(Edit::Local, name.clone(), w, c)),
                ));
            page = page.child(local);
        }
        if let Some(editor) = self.editor(p, cx) {
            page = page.child(editor);
        }
        let mut last = None;
        for peer in &state.peers {
            if last != Some(peer.connected) {
                page = page.child(label(
                    if peer.connected {
                        "在线设备"
                    } else {
                        "历史设备"
                    },
                    15.,
                    p.ink,
                ));
                last = Some(peer.connected);
            }
            page = page.child(self.peer_card(peer, p, cx));
        }
        if self.purpose.is_some() && !state.peers.iter().any(|peer| peer.connected) {
            page = page.child(
                column()
                    .items_center()
                    .gap(px(12.))
                    .pt(px(24.))
                    .child(icon("monitor-smartphone", p.dim, 28.))
                    .child(label(
                        if state.peers.is_empty() {
                            "暂无已配对的设备"
                        } else {
                            "暂无在线设备"
                        },
                        14.,
                        p.sub,
                    ))
                    .child(button(
                        "open-devices",
                        "管理设备",
                        true,
                        p,
                        cx.listener(|_, _, _, c| c.emit(ManageDevices)),
                    )),
            );
        }
        if self.purpose.is_none() && (phone || computer) {
            if phone && let Some(link) = state.pairing {
                let stacked = w.viewport_size().width < px(530.);
                let instructions = column()
                    .gap(px(10.))
                    .min_w_0()
                    .when(stacked, |v| v.items_center().w_full())
                    .when(!stacked, |v| v.flex_1())
                    .child(label("配对手机", 16., p.ink))
                    .when(qr.is_some(), |v| {
                        v.child(label("用手机扫描，配对码 5 分钟内有效", 13., p.sub))
                    })
                    .child(
                        row()
                            .flex_wrap()
                            .when(stacked, |v| v.justify_center())
                            .gap(px(8.))
                            .when(modules.clipboard, |v| {
                                v.child(button(
                                    "pair-copy",
                                    "复制配对链接",
                                    false,
                                    p,
                                    move |_, _, c| {
                                        c.write_to_clipboard(ClipboardItem::new_string(
                                            link.clone(),
                                        ))
                                    },
                                ))
                            })
                            .child(choice(
                                "pair-cancel",
                                "取消配对",
                                false,
                                p,
                                cx.listener(|s, _, _, c| s.send(Command::Cancel, c)),
                            )),
                    );
                page = page.child(
                    form_card(p)
                        .p(px(14.))
                        .gap(px(14.))
                        .items_center()
                        .when(!stacked, |v| v.flex_row())
                        .when_some(qr, |v, code| {
                            v.child(
                                div()
                                    .size(px(204.))
                                    .flex_none()
                                    .child(crate::panel::qr_art(code)),
                            )
                        })
                        .child(instructions),
                );
            } else if computer && let Some((addr, code)) = &self.computer_form {
                let mut form =
                    form_card(p)
                        .gap(px(10.))
                        .p(px(18.))
                        .child(label("配对电脑", 16., p.ink));
                if let Some(token) = &state.lan_code {
                    form = form
                        .child(label("在另一台电脑输入此配对码", 12., p.sub))
                        .child(label(token.clone(), 25., p.attention));
                    if !state.lan_lookup_online {
                        form = form.child(label(
                            "在线配对码查找暂不可用。请在另一台电脑的附近列表中选择本机，或按本机内网 IP 搜索后选择，再输入此码。",
                            12.,
                            p.sub,
                        ));
                    }
                }
                form = form.child(
                    row()
                        .flex_wrap()
                        .gap(px(5.))
                        .child(button(
                            "new-lan-code",
                            "刷新配对码",
                            false,
                            p,
                            cx.listener(|s, _, _, c| s.send(Command::ComputerPair, c)),
                        ))
                        .child(button(
                            "close-lan",
                            "取消配对",
                            false,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.computer_form = None;
                                s.nearby = None;
                                s.send(Command::ComputerCancel, c);
                                c.notify();
                            }),
                        )),
                );
                if state.nearby.iter().any(|peer| peer.pairing) {
                    form = form.child(label("附近电脑", 12., p.sub));
                }
                for peer in &state.nearby {
                    if peer.pairing {
                        let id = peer.id.clone();
                        form = form.child(button(
                            SharedString::from(format!("nearby-{id}")),
                            peer.name.clone(),
                            self.nearby.as_ref() == Some(&id),
                            p,
                            cx.listener(move |s, _, _, c| {
                                s.nearby = if s.nearby.as_ref() == Some(&id) {
                                    None
                                } else {
                                    Some(id.clone())
                                };
                                c.notify();
                            }),
                        ));
                    }
                }
                form = form
                    .child(label("对方的六位配对码", 12., p.sub))
                    .child(Input::new(code));
                if self.nearby.is_none() {
                    form = form
                        .child(label("对方电脑的局域网 IPv4 地址（可选）", 12., p.sub))
                        .child(Input::new(addr));
                }
                form = form.child(row().child(button(
                    "join-lan",
                    "连接对方电脑",
                    true,
                    p,
                    cx.listener(|s, _, _, c| {
                        if let Some((addr, code)) = &s.computer_form {
                            s.send(
                                Command::ComputerJoin {
                                    address: addr.read(c).value().to_string(),
                                    code: code.read(c).value().to_string(),
                                    nearby: s.nearby.clone(),
                                },
                                c,
                            );
                        }
                    }),
                )));
                page = page.child(form);
            } else {
                let narrow = w.viewport_size().width < px(536.);
                page = page.child(
                    row()
                        .justify_between()
                        .gap(px(8.))
                        .flex_wrap()
                        .flex_none()
                        .child(label("添加设备", 15., p.ink))
                        .when(state.peers.is_empty(), |v| {
                            v.child(label("暂无已配对的设备", 12., p.sub))
                        }),
                );
                page = page.child(
                    row()
                        .w_full()
                        .flex_none()
                        .gap(px(12.))
                        .when(narrow, |v| v.flex_col().items_start())
                        .when(phone, |v| {
                            v.child(
                                pairing_option(
                                    "pair-phone",
                                    "phone",
                                    "配对手机",
                                    "用手机扫描二维码",
                                    p,
                                    cx.listener(|s, _, _, c| s.send(Command::Pair, c)),
                                )
                                .when(narrow, |v| v.w_full().flex_none()),
                            )
                        })
                        .when(computer, |v| {
                            v.child(
                                pairing_option(
                                    "pair-computer",
                                    "monitor",
                                    "配对电脑",
                                    "使用六位配对码",
                                    p,
                                    cx.listener(|s, _, w, c| {
                                        let addr = c.new(|c| {
                                            InputState::new(w, c).placeholder("192.168.1.20")
                                        });
                                        let code =
                                            c.new(|c| InputState::new(w, c).placeholder("000000"));
                                        s.computer_form = Some((addr, code));
                                        s.send(Command::ComputerPair, c);
                                        c.notify();
                                    }),
                                )
                                .when(narrow, |v| v.w_full().flex_none()),
                            )
                        }),
                );
            }
        }
        if !state.notice.is_empty() {
            page = page.child(label(state.notice, 12., p.sub));
        }
        frame.child(scroll_region(&self.scroll, page))
    }
}
