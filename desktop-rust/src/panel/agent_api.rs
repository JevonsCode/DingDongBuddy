use super::*;
use crate::resource_manager::Destination;
use serde_json::json;
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Clients,
    Manual,
    Advanced,
}

#[derive(Default)]
pub(super) struct State {
    manual_scroll: ScrollHandle,
    advanced_scroll: ScrollHandle,
    directory_scroll: ScrollHandle,
    running: bool,
    healthy: bool,
    checked: bool,
    tab: Tab,
    message: String,
    recent: String,
    content_allowed: bool,
    setup_needs_update: bool,
    copied: Option<String>,
}
impl Panel {
    pub(super) fn agent_paging(&self, event: &KeyDownEvent, cx: &App) -> bool {
        let handle = match (&self.page, self.api_center.tab) {
            (Page::AgentApi, Tab::Manual) => &self.api_center.manual_scroll,
            (Page::AgentApi, Tab::Advanced) => &self.api_center.advanced_scroll,
            (Page::Agents, _) if self.manual_connection => &self.api_center.directory_scroll,
            _ => {
                return self
                    .batch
                    .as_ref()
                    .is_some_and(|b| scroll_page(b.read(cx).active_scroll(), event));
            }
        };
        scroll_page(handle, event)
    }

    pub(super) fn back_from_agent_page(&mut self, c: &mut Context<Self>) -> bool {
        match self.page {
            Page::AgentApi if self.api_center.tab != Tab::Clients => {
                self.api_center.tab = Tab::Clients;
            }
            Page::Agents if self.manual_connection => {
                if self.pending_connection.is_none() {
                    self.manual_connection = false;
                }
                self.reset_manual_review();
            }
            Page::Agents | Page::AgentApi => {
                return self
                    .batch
                    .as_ref()
                    .is_some_and(|b| b.update(c, |v, c| v.back(c)));
            }
            _ => return false,
        }
        c.notify();
        true
    }

    pub(super) fn check_api(&mut self, test: bool, c: &mut Context<Self>) {
        if self.api_center.running {
            return;
        }
        self.api_center.running = true;
        self.api_center.message.clear();
        self.api_center.setup_needs_update = crate::agent_setup::needs_update(&self.store);
        let dir = self.store.dir.clone();
        self.api_center.content_allowed = self
            .store
            .setting(crate::store::clipboard_api::PERMISSION)
            .as_deref()
            == Some("true");
        self.api_center.recent = self
            .store
            .db
            .query_row(
                "SELECT source FROM activity ORDER BY stamp DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or_default();
        c.notify();
        c.spawn(async move |view, c| {
            let result = c.background_executor().spawn(async move {
                let (method, path, payload) = if test {
                    ("POST", "/ding", json!({"message":"DingDong connection test","source":"DingDong","flashCount":4}))
                } else {
                    ("GET", "/health", json!({}))
                };
                let (code, reply) = crate::bridge::stdio::request(&dir, method, path, &payload)?;
                anyhow::ensure!((200..300).contains(&code), crate::locale::message("本机服务响应错误（{code}）",&[("code",&code.to_string())]));
                if !test {
                    anyhow::ensure!(reply["status"]=="ok" && reply["app"]=="DingDong", crate::locale::ui("未收到叮咚本机服务的正常回复"));
                }
                Ok::<_, anyhow::Error>(())
            }).await;
            let _ = view.update(c, |s, c| {
                let state = &mut s.api_center;
                state.running = false;
                state.checked = true;
                state.healthy = result.is_ok();
                state.message = match result {
                    Ok(()) if test => crate::locale::ui("测试通知已发送").into(),
                    Ok(()) => String::new(),
                    Err(e) => e.to_string(),
                };
                c.notify();
            });
        }).detach();
    }
    fn api_command(
        &self,
        key: &'static str,
        command: String,
        p: Palette,
        c: &mut Context<Self>,
    ) -> AnyElement {
        form_card(p)
            .p(px(14.))
            .child(
                row()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        label(command.clone(), 12., p.ink)
                            .min_w_0()
                            .flex_1()
                            .line_height(px(15.))
                            .font_family("Consolas"),
                    )
                    .child(self.copy_button(key, command, p, c)),
            )
            .into_any_element()
    }
    fn copy_button(
        &self,
        key: &'static str,
        text: String,
        p: Palette,
        c: &mut Context<Self>,
    ) -> AnyElement {
        button(
            key,
            if self.api_center.copied.as_deref() == Some(key) {
                "已复制"
            } else {
                "复制"
            },
            false,
            p,
            c.listener(move |s, _, _, c| {
                c.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                s.api_center.copied = Some(key.into());
                c.notify();
                c.spawn(async move |v, c| {
                    c.background_executor()
                        .timer(std::time::Duration::from_millis(1600))
                        .await;
                    let _ = v.update(c, |s, c| {
                        if s.api_center.copied.as_deref() == Some(key) {
                            s.api_center.copied = None;
                            c.notify();
                        }
                    });
                })
                .detach();
            }),
        )
        .into_any_element()
    }
    pub(super) fn connection_center(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let port = self
            .status
            .api_port
            .get()
            .unwrap_or(self.status.loaded_port_preference);
        let origin = format!("http://127.0.0.1:{port}");
        let state = &self.api_center;
        let status = if state.running {
            "正在检查…"
        } else if state.healthy {
            "本机服务正常"
        } else if state.checked {
            "本机服务未响应"
        } else {
            "等待检查"
        };
        let mut tabs = segment_strip(p);
        for (tab, title) in [
            (Tab::Clients, "客户端接入"),
            (Tab::Manual, "手动设置"),
            (Tab::Advanced, "高级"),
        ] {
            tabs = tabs.child(segment(
                title,
                title,
                state.tab == tab,
                p,
                c.listener(move |s, _, _, c| {
                    s.api_center.tab = tab;
                    c.notify();
                }),
            ));
        }
        let header = row()
            .gap(px(10.))
            .flex_none()
            .child(tile(
                "agent-api-back",
                "chevron-left",
                "返回动态",
                p.sub,
                p.bg,
                p,
                c.listener(|s, _, w, _| {
                    if s.status
                        .events
                        .try_send(crate::platform::Event::ShowWorkspace(0))
                        .is_ok()
                    {
                        w.remove_window();
                    }
                }),
            ))
            .child(
                secondary_header(
                    "Agent 连接中心",
                    row()
                        .gap(px(6.))
                        .child(tile(
                            "agent-api-clients",
                            "manage",
                            "管理 Agent",
                            p.sub,
                            p.bg,
                            p,
                            c.listener(|s, _, w, c| {
                                s.present(Page::ManagerAt(Destination::Agents), w, c)
                            }),
                        ))
                        .child(tile(
                            "agent-api-issues",
                            "circle-help",
                            "打开问题中心",
                            p.sub,
                            p.bg,
                            p,
                            c.listener(|s, _, w, c| {
                                s.present(Page::ManagerAt(Destination::Issues), w, c)
                            }),
                        )),
                    p,
                    |_, w, _| w.remove_window(),
                )
                .flex_1(),
            );
        let failed = state.checked && !state.healthy && !state.running;
        let waiting = !state.checked && !state.healthy;
        let tint = if state.running || waiting {
            p.sub
        } else if failed {
            p.danger
        } else {
            p.success
        };
        let summary = form_card(p)
            .px(px(16.))
            .py(px(13.))
            .gap(px(10.))
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(
                        column()
                            .flex_1()
                            .gap(px(3.))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .child(icon(
                                        if failed {
                                            "circle-alert"
                                        } else if state.running {
                                            "refresh"
                                        } else if waiting {
                                            "circle-dashed"
                                        } else {
                                            "circle-check"
                                        },
                                        tint,
                                        16.,
                                    ))
                                    .child(
                                        label(status, 14., tint).font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(label(origin.clone(), 12., p.sub)),
                    )
                    .child(tile(
                        "agent-api-check",
                        "refresh",
                        "重新检查",
                        p.sub,
                        p.surface,
                        p,
                        c.listener(|s, _, _, c| s.check_api(false, c)),
                    ))
                    .child(
                        button(
                            "agent-api-test",
                            "发送测试通知",
                            false,
                            p,
                            c.listener(|s, _, _, c| s.check_api(true, c)),
                        )
                        .when(state.running, |v| v.opacity(0.55).cursor_default()),
                    ),
            )
            .when(!state.message.is_empty(), |v| {
                v.child(label(state.message.clone(), 12., tint))
            });
        let frame = column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .child(header)
            .child(
                column()
                    .flex_none()
                    .gap(px(14.))
                    .mb(px(12.))
                    .child(summary)
                    .child(row().gap(px(6.)).justify_between().child(tabs).child(tile(
                        "agent-api-discover",
                        "settings-2",
                        "发现 Agent",
                        p.sub,
                        p.bg,
                        p,
                        c.listener(|s, _, w, c| s.present(Page::Agents, w, c)),
                    ))),
            );
        if state.tab == Tab::Clients {
            let Some(batch) = &self.batch else {
                return frame.into_any_element();
            };
            return frame
                .child(div().flex_1().min_h_0().child(batch.clone()))
                .into_any_element();
        }
        let scroll = if state.tab == Tab::Manual {
            &state.manual_scroll
        } else {
            &state.advanced_scroll
        };
        let mut content = column()
            .id(if state.tab == Tab::Manual {
                "agent-api-manual"
            } else {
                "agent-api-advanced"
            })
            .flex_1()
            .min_h_0()
            .track_scroll(scroll)
            .pr(px(10.))
            .overflow_y_scroll()
            .gap(px(12.));
        {
            let exe = std::env::current_exe().unwrap_or_default();
            let config = json!({"mcpServers":{"dingdong":{"command":exe,"args":["--mcp","--profile",self.store.dir]}}});
            if state.tab == Tab::Manual {
                if state.setup_needs_update {
                    content = content.child(form_card(p).child(form_row(
                        p,
                        "重新接入这个 Agent",
                        false,
                        button(
                            "agent-api-ack",
                            "标记为已更新",
                            false,
                            p,
                            c.listener(|s, _, _, c| {
                                match s.store.set_setting(
                                    crate::agent_setup::ACKNOWLEDGED_REVISION,
                                    &crate::agent_setup::CURRENT_REVISION.to_string(),
                                ) {
                                    Ok(()) => s.api_center.setup_needs_update = false,
                                    Err(error) => s.api_center.message = error.to_string(),
                                }
                                c.notify();
                            }),
                        ),
                    )));
                }
                let prompt = crate::agent_setup::setup_prompt(&exe, &self.store.dir);
                content = content
                    .child(
                        row()
                            .justify_between()
                            .child(
                                label("给 Agent 的接入提示词", 14., p.ink)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(self.copy_button("agent-api-prompt", prompt.clone(), p, c)),
                    )
                    .child(form_card(p).p(px(12.)).child(label(prompt, 13., p.ink)))
                    .child(label("MCP 配置", 13., p.ink))
                    .child(self.api_command("agent-api-json", format!("{config:#}"), p, c));
            }
            if state.tab == Tab::Advanced {
                content = content.child(
                    form_card(p)
                        .child(form_row(
                            p,
                            "最近通知",
                            false,
                            label(
                                if state.recent.is_empty() {
                                    crate::locale::ui("暂无通知").to_owned()
                                } else {
                                    state.recent.clone()
                                },
                                12.,
                                p.sub,
                            )
                            .max_w(px(184.))
                            .truncate(),
                        ))
                        .child(form_row(
                            p,
                            "剪贴板正文",
                            true,
                            label(
                                if state.content_allowed {
                                    "允许读取"
                                } else {
                                    "仅元数据"
                                },
                                12.,
                                p.sub,
                            ),
                        )),
                );
                let raw = format!(
                    "\"{}\" --mcp --profile \"{}\"",
                    exe.display(),
                    self.store.dir.display()
                );
                content = content
                    .child(label("运行检查", 13., p.ink))
                    .child(self.api_command(
                        "agent-api-curl",
                        format!("curl --noproxy 127.0.0.1 -sS {origin}/health"),
                        p,
                        c,
                    ))
                    .child(label("核心端点", 13., p.ink));
                let mut endpoints = form_card(p);
                for (method, path, description) in [
                    ("GET", "/health", "服务健康状态"),
                    ("POST", "/ding", "桌面通知"),
                    ("GET", "/library", "搜索资源"),
                    ("POST", "/library", "创建资源"),
                    ("GET", "/clipboard/history", "私有历史元数据"),
                    ("POST", "/clipboard/capture", "捕获当前剪贴板"),
                    ("POST", "/clipboard/restore/{id}", "恢复单个历史条目"),
                ] {
                    endpoints = endpoints.child(
                        row()
                            .gap(px(10.))
                            .p(px(8.))
                            .child(
                                label(method.to_owned(), 10., p.accent)
                                    .w(px(36.))
                                    .font_weight(FontWeight::BOLD),
                            )
                            .child(
                                column()
                                    .gap(px(3.))
                                    .child(label(path.to_owned(), 12., p.ink))
                                    .child(label(description, 11., p.sub)),
                            ),
                    );
                }
                content = content.child(endpoints);
                content = content.child(self.api_command("agent-api-cli", raw, p, c));
            }
        }
        frame
            .child(scroll_region(scroll, content))
            .into_any_element()
    }

    pub(super) fn discover_agents(
        &self,
        p: Palette,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = column()
            .size_full()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(10.))
            .child(
                secondary_header(
                    "发现 Agent",
                    row()
                        .gap(px(6.))
                        .child(tile(
                            "rescan",
                            "refresh",
                            "重新扫描",
                            p.sub,
                            p.bg,
                            p,
                            cx.listener(|s, _, _, c| s.scan(c)),
                        ))
                        .child(button(
                            "open-advanced-adapters",
                            "高级配置",
                            false,
                            p,
                            cx.listener(|s, _, w, c| s.present(Page::AgentAdapters, w, c)),
                        )),
                    p,
                    |_, w, _| w.remove_window(),
                )
                .w(w.viewport_size().width - px(36.)),
            )
            .child(
                row().child(
                    segment_strip(p)
                        .child(segment(
                            "agent-global",
                            "客户端接入",
                            !self.manual_connection,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.manual_connection = false;
                                s.reset_manual_review();
                                c.notify();
                            }),
                        ))
                        .child(segment(
                            "agent-manual-project",
                            "手动选择目录",
                            self.manual_connection,
                            p,
                            cx.listener(|s, _, _, c| {
                                s.manual_connection = true;
                                c.notify();
                            }),
                        )),
                ),
            );
        if !self.manual_connection
            && let Some(view) = &self.batch
        {
            body = body.child(div().min_h_0().flex_1().child(view.clone()));
        } else if let Some(clients) = &self.clients {
            let list_width = w.viewport_size().width - px(36.);
            body = body.child(scroll_region(
                &self.api_center.directory_scroll,
                column()
                    .id("agents-found")
                    .w(list_width)
                    .min_h_0()
                    .pr(px(10.))
                    .track_scroll(&self.api_center.directory_scroll)
                    .flex_1()
                    .gap(px(6.))
                    .overflow_y_scroll()
                    .children(clients.iter().enumerate().map(|(i, a)| {
                        let found = !a.evidence.is_empty();
                        let client = crate::mcp::config::Client::ALL
                            .into_iter()
                            .find(|client| client.id() == a.id);
                        let title = fitted_line(
                            &a.name,
                            w.viewport_size().width - px(250.),
                            13.,
                            FontWeight::SEMIBOLD,
                            w,
                        );
                        let detail =
                            crate::agent_install::BatchView::detection_summary(&a.evidence);
                        row()
                            .w(list_width - px(10.))
                            .min_w_0()
                            .track_focus(&list_focus(
                                "discovery-focus",
                                i,
                                &self.api_center.directory_scroll,
                                w,
                                cx,
                            ))
                            .p(px(12.))
                            .flex_none()
                            .rounded(px(12.))
                            .bg(rgb(p.surface))
                            .gap(px(9.))
                            .child(icon(
                                if found { "check" } else { "manage" },
                                if found { p.success } else { p.dim },
                                16.,
                            ))
                            .child(
                                column()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        label(title, 13., p.ink)
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(label(detail.clone(), 12., p.sub).w_full().truncate())
                                    .id(("manual-client", i))
                                    .tooltip(crate::agent_install::BatchView::client_tip(
                                        if detail.is_empty() {
                                            a.name.clone()
                                        } else {
                                            format!("{}\n{detail}", a.name)
                                        },
                                        p,
                                    )),
                            )
                            .when(client.is_none(), |v| {
                                v.child(label(
                                    if !a.supported {
                                        "不适用"
                                    } else if found {
                                        "已发现"
                                    } else {
                                        "未发现"
                                    },
                                    11.,
                                    p.sub,
                                ))
                            })
                            .when_some(client.filter(|_| self.connecting.is_none()), |v, client| {
                                v.child(button(
                                    SharedString::from(format!("connect-{}", client.id())),
                                    if cfg!(feature = "preview") {
                                        "预览接入…"
                                    } else if client.global() {
                                        "接入客户端…"
                                    } else {
                                        "接入项目…"
                                    },
                                    false,
                                    p,
                                    cx.listener(move |s, _, w, c| {
                                        w.focus(&s.focus);
                                        s.connect_agent(client, c)
                                    }),
                                ))
                            })
                    })),
            ));
        } else {
            body = body.child(label("正在检查本机客户端…", 13., p.sub));
        }
        if self.manual_connection {
            if let Some(client) = self.connecting {
                body = body.child(
                    row()
                        .flex_none()
                        .gap(px(8.))
                        .child(label(client.label(), 13., p.ink).font_weight(FontWeight::SEMIBOLD))
                        .child(label("处理中…", 13., p.sub)),
                );
            } else if let Some(review) = &self.pending_connection {
                let path = review.directory().display().to_string();
                let can_apply = review.has_changes() && !cfg!(feature = "preview");
                let hint = if cfg!(feature = "preview") {
                    "DEV 版可以查看预计修改的文件。"
                } else if can_apply {
                    "确认后将先备份配置，再写入改动。"
                } else {
                    ""
                };
                let summary = column()
                    .flex_none()
                    .rounded(px(12.))
                    .bg(rgb(p.field))
                    .px(px(14.))
                    .py(px(10.))
                    .gap(px(5.))
                    .child(
                        label(review.client().label(), 14., p.ink)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        column()
                            .id("manual-summary")
                            .max_h(px(118.))
                            .overflow_y_scroll()
                            .gap(px(5.))
                            .child(label(path, 12., p.sub).flex_none())
                            .child(label(review.summary().to_owned(), 13., p.ink).flex_none()),
                    );
                body = body.child(summary).child(
                    row()
                        .flex_none()
                        .gap(px(8.))
                        .child(label(hint, 12., p.sub).flex_1().min_w_0())
                        .child(
                            button(
                                "manual-cancel",
                                if can_apply { "取消" } else { "返回" },
                                false,
                                p,
                                cx.listener(|s, _, w, c| {
                                    w.focus(&s.focus);
                                    s.reset_manual_review();
                                    c.notify();
                                }),
                            )
                            .flex_none(),
                        )
                        .when(can_apply, |row| {
                            row.child(
                                button(
                                    "manual-apply",
                                    "确认接入",
                                    true,
                                    p,
                                    cx.listener(|s, _, w, c| {
                                        w.focus(&s.focus);
                                        s.apply_connection(c)
                                    }),
                                )
                                .flex_none(),
                            )
                        }),
                );
            } else if !self.connect_note.is_empty() {
                body = body.child(
                    column()
                        .id("manual-note")
                        .flex_none()
                        .max_h(px(110.))
                        .overflow_y_scroll()
                        .child(label(self.connect_note.clone(), 12., p.sub).flex_none()),
                );
            }
        }
        body.into_any_element()
    }
}
