mod status;

use std::{path::PathBuf, sync::Arc, time::Duration};

use crate::{
    locale::{message, ui},
    resource_manager::widgets,
};
use gpui::{prelude::*, *};
use gpui_component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};

use crate::design::*;
use crate::mcp::{
    Server, Transport,
    config::{Client, install},
    probe,
};
use crate::store::{Section, Store, resources::record_evidence};

pub(crate) struct McpDetail {
    embedded: bool,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) dir: PathBuf,
    pub(crate) appearance: Appearance,
    pub(crate) scroll: ScrollHandle,
    pub(crate) path: Entity<InputState>,
    pub(crate) client: Option<Client>,
    pub(crate) server: Result<Server, String>,
    pub(crate) status: [String; 3],
    pub(crate) notice: String,
    pub(crate) busy: bool,
    evidence: Option<Arc<Vec<crate::store::resources::Evidence>>>,
    status_generation: u64,
    status_task: Option<Task<()>>,
}

impl McpDetail {
    pub(crate) fn embedded(mut self) -> Self {
        self.embedded = true;
        self
    }

    pub(crate) fn new(
        id: String,
        title: String,
        dir: PathBuf,
        appearance: Appearance,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let server = Store::reader(&dir)
            .and_then(|db| db.body(Section::Library, &id))
            .map_err(|_| "无法读取 MCP 配置".to_string())
            .and_then(|body| {
                let namespace = crate::store::resources::server_name(&title, &id);
                let mut server = Server::parse(&body, &namespace)?;
                server.name = namespace;
                Ok(server)
            });

        let path =
            cx.new(|c| InputState::new(w, c).placeholder(ui("输入所选客户端的项目或全局配置目录")));

        cx.subscribe(&path, |s, _, ev: &InputEvent, c| {
            if matches!(ev, InputEvent::Change) {
                s.notice.clear();
                s.schedule_status(true, c);
                c.notify();
            }
        })
        .detach();

        Self {
            embedded: false,
            id,
            title,
            dir,
            appearance,
            scroll: Default::default(),
            path,
            client: None,
            server,
            status: std::array::from_fn(|_| "暂无记录".into()),
            notice: String::new(),
            busy: false,
            evidence: None,
            status_generation: 0,
            status_task: None,
        }
    }
}

impl McpDetail {
    pub(crate) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        self.evidence = None;
        self.schedule_status(false, cx);
        cx.notify();
    }

    fn schedule_status(&mut self, typing: bool, cx: &mut Context<Self>) {
        self.status_task = None;
        self.status_generation = self.status_generation.wrapping_add(1);
        let generation = self.status_generation;
        let project = self.path.read(cx).value().trim().to_owned();
        let Some(client) = self.client.filter(|_| !project.is_empty()) else {
            self.status = std::array::from_fn(|_| "暂无记录".into());
            return;
        };
        let (id, dir, cached) = (self.id.clone(), self.dir.clone(), self.evidence.clone());
        // Coalesce input before touching the store or resolving Windows paths.
        self.status_task = Some(cx.spawn(async move |this, c| {
            if typing {
                c.background_executor()
                    .timer(Duration::from_millis(65))
                    .await;
            }
            let output = c
                .background_executor()
                .spawn(async move {
                    let rows = match cached {
                        Some(rows) => rows,
                        None => Arc::new(Store::reader(&dir)?.evidence(&id)?),
                    };
                    let labels = status::summarize(&rows, client, &project);
                    Ok::<_, anyhow::Error>((rows, labels))
                })
                .await;
            let _ = this.update(c, |s, c| {
                if s.status_generation != generation {
                    return;
                }
                match output {
                    Ok((rows, labels)) => {
                        s.evidence = Some(rows);
                        s.status = labels;
                    }
                    Err(_) => s.status = std::array::from_fn(|_| "无法读取记录".into()),
                }
                c.notify();
            });
        }));
    }

    fn pick_path(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let client = self.client;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(if client.is_some_and(|c| c.global()) {
                ui("选择全局配置目录").into()
            } else {
                ui("选择项目目录").into()
            }),
        });
        cx.spawn_in(w, async move |this, aw| {
            let result = dialog.await;
            let _ = aw.update(|window, app| {
                this.update(app, |s, c| {
                    if s.client != client {
                        return;
                    }
                    match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.first().and_then(|p| p.to_str()) {
                                s.path.update(c, |field, c| {
                                    field.set_value(path.to_owned(), window, c)
                                });
                            }
                        }
                        Ok(Ok(None)) => {}
                        _ => {
                            s.notice = "无法打开目录选择器".into();
                            c.notify();
                        }
                    }
                })
            });
        })
        .detach();
    }

    fn select(&mut self, client: Client, w: &mut Window, cx: &mut Context<Self>) {
        if self.client.is_some_and(|old| {
            old.global() != client.global()
                || (old.global() && old.config_path() != client.config_path())
        }) {
            self.path.update(cx, |field, c| field.set_value("", w, c));
        }
        self.client = Some(client);
        self.notice.clear();
        self.schedule_status(false, cx);
        cx.notify();
    }
}

fn normalize_path(raw: &str) -> String {
    let p = std::path::Path::new(raw.trim());
    let resolved = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let text = resolved.to_string_lossy().replace('\\', "/");
    let normalized = if let Some(s) = text.strip_prefix("//?/UNC/") {
        format!("//{}", s)
    } else {
        text.trim_start_matches("//?/").to_owned()
    };
    let normalized = normalized.trim_end_matches('/');
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized.to_owned()
    }
}

fn normalize_client(raw: &str) -> String {
    let mut c = raw.to_lowercase().replace(" ", "-");
    if c == "claude" {
        c = "claude-code".to_string();
    } else if c == "codex-desktop" {
        c = "codex".to_string();
    }
    c
}

impl McpDetail {
    fn act(&mut self, configure: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }

        let client = match self.client {
            Some(c) => c,
            None => {
                self.notice = "请选择客户端".into();
                cx.notify();
                return;
            }
        };

        let raw = self.path.read(cx).value().trim().to_string();
        let path = PathBuf::from(&raw);
        if !path.is_absolute() || !path.is_dir() {
            self.notice = if client.global() {
                "请输入存在的全局配置目录"
            } else {
                "请输入存在的项目绝对目录"
            }
            .into();
            cx.notify();
            return;
        }
        let id = self.id.clone();
        let dir = self.dir.clone();
        let server = self.server.clone();

        self.busy = true;
        self.notice.clear();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let output = cx
                .background_executor()
                .spawn(async move {
                    let db = rusqlite::Connection::open_with_flags(
                        dir.join("dingdong.sqlite3"),
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
                    );

                    let Ok(db) = db else {
                        return "无法打开证据库".to_owned();
                    };

                    if db.busy_timeout(std::time::Duration::from_secs(3)).is_err() {
                        return "无法设置证据库超时".to_owned();
                    }

                    if db.pragma_update(None, "foreign_keys", true).is_err() {
                        return "无法启用证据库外键".to_string();
                    }
                    let result: Result<String, String> = server.and_then(|v| {
                        if configure {
                            install(&v, client, &path)
                        } else {
                            if client == Client::ClaudeDesktop && v.transport != Transport::Stdio {
                                return Err(
                                    "Claude Desktop 的远程连接需在 Claude 连接器中检查".to_owned()
                                );
                            }
                            probe::check(&v).map(|n| {
                                message("连接成功，已读取 {n} 个工具", &[("n", &n.to_string())])
                            })
                        }
                    });

                    let ok = result.is_ok();
                    let detail = result.unwrap_or_else(|e| e);
                    let event = if configure { "configured" } else { "connected" };

                    if record_evidence(
                        &db,
                        &id,
                        client.id(),
                        &client.evidence_path(&raw),
                        event,
                        ok,
                        &detail,
                    )
                    .is_err()
                    {
                        return "操作已结束，证据写入失败".into();
                    }

                    detail
                })
                .await;

            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                s.notice = output;
                s.refresh_status(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

impl McpDetail {
    fn copy_template(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let result: Result<(), String> = Store::reader(&self.dir)
            .and_then(|store| store.body(Section::Library, &self.id))
            .map_err(|_| "无法读取 MCP 配置".to_string())
            .and_then(|raw| crate::mcp::masked::template(&raw))
            .and_then(|safe| {
                crate::clipboard::write_text(w, cx, &safe)
                    .map_err(|_| "无法复制配置模板".to_string())
            });
        self.notice = match result {
            Ok(()) => "已复制配置模板".into(),
            Err(message) => message,
        };
        cx.notify();
    }
}

impl McpDetail {
    fn export_raw(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_new_path(&self.dir, Some("mcp-含凭据.json"));
        let dir = self.dir.clone();
        let id = self.id.clone();
        cx.spawn(async move |this, c| {
            let chosen = match picker.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                _ => {
                    let _ = this.update(c, |s, c| {
                        s.notice = "无法打开文件选择器".into();
                        c.notify();
                    });
                    return;
                }
            };
            let result = c
                .background_executor()
                .spawn(async move {
                    let raw = Store::reader(&dir)
                        .and_then(|db| db.body(Section::Library, &id))
                        .map_err(|_| "无法读取 MCP 配置".to_string())?;
                    crate::mcp::masked::export_new(&chosen, &raw)
                })
                .await;
            let _ = this.update(c, |s, c| {
                s.notice = match result {
                    Ok(()) => "已导出含凭据配置".into(),
                    Err(e) => e,
                };
                c.notify();
            });
        })
        .detach();
    }
}

impl McpDetail {
    fn client_menu(&self, p: Palette, c: &mut Context<Self>) -> AnyElement {
        let selected = self.client;
        let owner = c.weak_entity();
        let caption = selected.map_or_else(|| ui("选择客户端"), |client| ui(client.label()));
        row()
            .rounded(px(8.))
            .bg(rgb(p.field))
            .px(px(2.))
            .child(
                Button::new("mcp-client")
                    .ghost()
                    .dropdown_caret(true)
                    .label(caption)
                    .dropdown_menu(move |mut menu, _, _| {
                        let mut global = false;
                        for candidate in Client::ALL {
                            if !global && candidate.global() {
                                menu = menu.separator();
                                global = true;
                            }
                            let owner = owner.clone();
                            menu = menu.item(
                                PopupMenuItem::new(ui(candidate.label()))
                                    .checked(selected == Some(candidate))
                                    .on_click(move |_, w, c| {
                                        let _ = owner.update(c, |s, c| {
                                            if !s.busy {
                                                s.select(candidate, w, c)
                                            }
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .into_any_element()
    }

    fn server_summary(&self, p: Palette) -> Div {
        let variables: Vec<String> = self
            .server
            .as_ref()
            .map(|s| s.vars().into_iter().collect())
            .unwrap_or_default();
        let missing: Vec<String> = variables
            .iter()
            .filter(|k| std::env::var(k).unwrap_or_default().is_empty())
            .cloned()
            .collect();
        let keys = self
            .server
            .as_ref()
            .map(|s| s.credential_names())
            .unwrap_or_default();
        let transport = match self.server.as_ref().map(|s| &s.transport) {
            Ok(Transport::Http) => "HTTP",
            Ok(Transport::Stdio) => "STDIO",
            Ok(Transport::LegacySse) => "SSE",
            Err(_) => "未知",
        };
        let captions = |names: &[String]| {
            if names.is_empty() {
                ui("无").to_owned()
            } else {
                names.join(", ")
            }
        };
        let mut stats = row().w_full().min_w_0().flex_wrap().gap(px(16.));
        for (name, text) in [
            ("传输方式", ui(transport).to_owned()),
            ("凭据名称", captions(&keys)),
            ("凭据变量", captions(&variables)),
            ("缺少变量", captions(&missing)),
        ] {
            let warning = name == "缺少变量" && !missing.is_empty();
            stats = stats.child(
                column()
                    .min_w(px(106.))
                    .flex_1()
                    .gap(px(5.))
                    .child(label(name, 12., p.sub))
                    .child(
                        label(text, 14., if warning { p.danger } else { p.ink })
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            );
        }
        stats
    }

    fn panel_status(&self, p: Palette, c: &mut Context<Self>) -> Div {
        let mut panel = column().flex_shrink_0().child(
            row()
                .w_full()
                .justify_between()
                .mb(px(5.))
                .child(label("连接状态", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                .child(widgets::action(
                    "refresh",
                    "refresh",
                    "刷新状态",
                    false,
                    p,
                    c.listener(|s, _, _, c| s.refresh_status(c)),
                )),
        );
        if self.client.is_none() || self.path.read(c).value().trim().is_empty() {
            return panel.child(
                label(
                    "选择客户端并填写目录后，可查看该目标的配置、连接和调用记录。",
                    13.,
                    p.sub,
                )
                .py(px(8.)),
            );
        }
        for (index, title) in ["配置写入", "连接检测", "实际调用"].iter().enumerate() {
            let value = &self.status[index];
            let (glyph, ink) = match value.split_once(" · ").map(|(first, _)| first) {
                Some("成功") => ("circle-check", p.success),
                Some("失败") => ("circle-alert", p.danger),
                _ => ("circle-dashed", p.dim),
            };
            let localized = if let Some((state, rest)) = value.split_once(" · ")
                && let Some((time, count)) = rest.split_once(" · ")
                && let Some(n) = count.strip_suffix(" 次")
            {
                message(
                    "{state} · {time} · {count} 次",
                    &[
                        ("state", crate::locale::search_term(state).unwrap_or(state)),
                        ("time", time),
                        ("count", n),
                    ],
                )
            } else {
                crate::locale::search_term(value)
                    .unwrap_or(value)
                    .to_owned()
            };
            panel = panel.child(
                row()
                    .min_h(px(42.))
                    .gap(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(rgb(p.divider))
                    .child(icon(glyph, ink, 16.))
                    .child(label(*title, 13., p.ink).min_w_0().w(relative(0.32)))
                    .child(label(localized, 13., p.sub).min_w_0().flex_1().text_right()),
            );
        }
        panel
    }
}

impl Render for McpDetail {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.colors(w);
        let global = self.client.is_some_and(|candidate| candidate.global());
        let probe_label = if matches!(
            self.server.as_ref().map(|s| &s.transport),
            Ok(Transport::Stdio)
        ) {
            "运行本地 STDIO 检测"
        } else {
            "检测连接"
        };
        let mut connection = column()
            .w_full()
            .flex_shrink_0()
            .gap(px(12.))
            .child(
                row()
                    .w_full()
                    .gap(px(12.))
                    .flex_wrap()
                    .child(label("客户端", 16., p.ink).font_weight(FontWeight::SEMIBOLD))
                    .child(self.client_menu(p, c))
                    .when_some(self.client, |v, client| {
                        v.child(
                            label(client.config_path(), 12., p.sub)
                                .min_w_0()
                                .line_clamp(1)
                                .text_ellipsis(),
                        )
                    }),
            )
            .child(
                column()
                    .gap(px(7.))
                    .child(
                        label(
                            if global {
                                "全局配置目录"
                            } else {
                                "项目目录"
                            },
                            13.,
                            p.ink,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        row()
                            .gap(px(9.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.path).disabled(self.busy)),
                            )
                            .child(widgets::action(
                                "mcp-browse",
                                "folder-open",
                                "浏览…",
                                false,
                                p,
                                c.listener(|s, _, w, c| {
                                    if !s.busy {
                                        s.pick_path(w, c)
                                    }
                                }),
                            )),
                    )
                    .when_some(self.client.filter(|client| client.global()), |v, client| {
                        v.child(label(client.global_hint(), 12., p.sub))
                    }),
            )
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(button(
                        "write",
                        "写入配置",
                        true,
                        p,
                        c.listener(|s, _, _, c| s.act(true, c)),
                    ))
                    .child(button(
                        "check",
                        probe_label,
                        false,
                        p,
                        c.listener(|s, _, _, c| s.act(false, c)),
                    )),
            );
        if self.busy {
            connection = connection.child(label("处理中", 13., p.sub));
        } else if !self.notice.is_empty() {
            connection = connection.child(label(
                crate::locale::search_term(&self.notice)
                    .unwrap_or(&self.notice)
                    .to_owned(),
                13.,
                p.ink,
            ));
        }
        let pane = column()
            .id("mcp-details")
            .track_scroll(&self.scroll)
            .pr(px(14.))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .gap(px(20.))
            .pt(px(8.))
            .child(
                self.server_summary(p)
                    .pb(px(16.))
                    .border_b_1()
                    .border_color(rgb(p.divider)),
            )
            .child(connection)
            .child(self.panel_status(p, c))
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(widgets::action(
                        "mcp-copy-template",
                        "copy",
                        "复制配置模板",
                        false,
                        p,
                        c.listener(|s, _, w, c| s.copy_template(w, c)),
                    ))
                    .child(widgets::action(
                        "mcp-export-credentials",
                        "lock-keyhole",
                        "导出含凭据配置",
                        false,
                        p,
                        c.listener(|s, _, _, c| s.export_raw(c)),
                    )),
            );
        column()
            .size_full()
            .min_w_0()
            .gap(px(12.))
            .bg(rgb(p.surface))
            .when(!self.embedded, |v| {
                v.p(px(18.)).child(preview_header(
                    row()
                        .gap(px(10.))
                        .flex_1()
                        .min_w_0()
                        .child(kind_tile("mcp", p, 32.))
                        .child(
                            label(self.title.clone(), 17., p.ink)
                                .font_weight(FontWeight::SEMIBOLD)
                                .min_w_0()
                                .line_clamp(1)
                                .text_ellipsis(),
                        ),
                    p,
                ))
            })
            .child(scroll_region(&self.scroll, pane).id("mcp-detail-viewport"))
    }
}
