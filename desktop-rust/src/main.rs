#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod activity_feed;
mod agent_adapters;
mod agent_hooks;
mod agent_install;
mod agent_setup;
mod api_port;
mod bridge;
mod classify;
mod clip_edit_panel;
mod clip_group_menu;
mod clip_organizer;
mod clipboard;
mod clipboard_mode;
mod design;
mod desktop_instance;
mod desktop_profile;
mod device_panel;
mod devices;
mod legacy;
mod library_folder;
mod lifecycle;
mod locale;
#[cfg(any(target_os = "macos", test))]
mod macos_clipboard;
mod manager_companion;
mod manager_tokens;
mod mcp;
mod mcp_detail;
mod paged_list;
mod panel;
mod platform;
mod prompt_options;
mod release_panel;
mod releases;
mod reminder_panel;
mod reminder_timing_editor;
mod resource_manager;
mod resource_transfer;
mod scope_editor;
mod screenshot_plugin;
mod selection_plugin;
mod session_launch;
mod session_return;
mod shortcuts;
mod skill_detail;
mod skill_packages;
mod skill_store;
mod sound_bank;
#[cfg(any(windows, target_os = "macos"))]
mod sounds;
mod startup;
mod startup_preferences;
mod store;
mod template_form;
mod templates;
mod voice_catalog;
#[cfg(windows)]
mod windows_clipboard;
mod workspace;

use gpui::{prelude::*, *};
use gpui_component::Root;
use std::{env, path::PathBuf, rc::Rc, sync::Arc};
use store::Store;
use workspace::Workspace;

fn desktop_application() -> Application {
    let app = Application::new();
    #[cfg(target_os = "macos")]
    app.on_reopen(|_| platform::reopen());
    app
}

fn main() -> anyhow::Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    api_port::wait_for_previous(&args)?;
    let preview = cfg!(feature = "preview");
    let explicit_profile = args.iter().any(|arg| arg == "--profile");
    let (profile, from_beta) = if let Some(i) = args.iter().position(|s| s == "--profile") {
        (
            PathBuf::from(
                args.get(i + 1)
                    .ok_or_else(|| anyhow::anyhow!("--profile requires a directory"))?,
            ),
            false,
        )
    } else {
        let root = env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("XDG_DATA_HOME"))
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|v| PathBuf::from(v).join(".local/share")))
            .ok_or_else(|| anyhow::anyhow!("Cannot locate local app data"))?;
        desktop_profile::resolve(&root, preview)?
    };
    if args.iter().any(|s| s == "--discover-agents") {
        println!(
            "{}",
            serde_json::to_string(&agent_adapters::discover(&profile)?)?
        );
        return Ok(());
    }
    if args.iter().any(|v| v == "--upgrade-agent-hooks") {
        return agent_install::upgrade_hooks(&profile, &args);
    }
    if args.iter().any(|v| v == "--observe-submission") {
        agent_hooks::observe(&profile);
        return Ok(());
    }
    let opened = args.iter().any(|v| v == "--acknowledge-session-start");
    if opened
        || args
            .iter()
            .any(|v| v == "--notify-stop" || v == "--agent-progress")
    {
        agent_hooks::run(&profile, &args, opened);
        return Ok(());
    }
    if args
        .iter()
        .any(|s| s == "--claude-statusline" || s == "--claude-receipt-hook")
    {
        let hook = args.iter().any(|s| s == "--claude-receipt-hook");
        return bridge::statusline::run(&profile, hook);
    }
    if args.iter().any(|s| s == "--mcp" || s == "--mcp-server") {
        return bridge::stdio::run(&profile, &args);
    }
    let requested_port = args
        .iter()
        .position(|s| s == "--api-port")
        .map(|ix| {
            args.get(ix + 1)
                .and_then(|s| s.to_str())
                .ok_or_else(|| anyhow::anyhow!("--api-port requires an integer"))?
                .parse::<u16>()
                .map_err(anyhow::Error::from)
        })
        .transpose()?;
    let import_path = args
        .iter()
        .position(|s| s == "--import-legacy")
        .map(|i| {
            args.get(i + 1)
                .map(PathBuf::from)
                .ok_or_else(|| anyhow::anyhow!("--import-legacy requires a directory"))
        })
        .transpose()?;
    let discover_upgrade =
        !explicit_profile && !args.iter().any(|s| s == "--demo" || s == "--empty");
    let examples =
        preview && args.iter().any(|s| s == "--demo") && !args.iter().any(|s| s == "--empty");
    if let Some(folder) = import_path {
        if from_beta {
            desktop_profile::backup_once(&profile)?;
        }
        let mut store = Store::open(&profile, false)?;
        let result = legacy::import(&mut store, &folder)?;
        println!("{result}");
        return Ok(());
    }
    if let Some(index) = args.iter().position(|s| s == "--notify") {
        let text = args
            .get(index + 1)
            .and_then(|v| v.to_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("--notify requires a message"))?;
        let source = args
            .iter()
            .position(|s| s == "--source")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.to_str())
            .unwrap_or("DingDong");
        let now = chrono::Utc::now();
        let nonce =
            bridge::content_version(&(std::process::id(), now.timestamp_nanos_opt(), source, text));
        let input =
            serde_json::json!({"source":source,"message":text,"deliveryId":nonce, "createdAt":now});
        match bridge::stdio::request(&profile, "POST", "/ding", &input) {
            Ok((200, _)) => {}
            Ok((code, value)) => anyhow::bail!(
                "本地提醒服务返回 {code}：{}",
                value["message"].as_str().unwrap_or("请求失败")
            ),
            Err(_) => {
                if from_beta {
                    desktop_profile::backup_once(&profile)?;
                }
                Store::open(&profile, examples)?.notify(&input)?;
            }
        }
        return Ok(());
    }
    let voice_issue = args
        .iter()
        .filter_map(|s| s.to_str())
        .filter(|s| s.starts_with("dingdong://voice/") || s.starts_with("dingdong-dev://voice/"))
        .find_map(|s| voice_catalog::issue_number(s, preview));
    let Some(owner) = desktop_instance::enter(
        &profile,
        voice_issue,
        args.iter().any(|v| v == "--login-startup"),
    )?
    else {
        return Ok(());
    };
    let service_lock = owner.try_clone()?;
    let show_panel =
        voice_issue.is_some() || startup_preferences::show_panel_on_launch(preview, &args);
    desktop_application()
        .with_assets(design::Glyphs)
        .run(move |cx| {
            #[cfg(target_os = "macos")]
            cx.on_app_quit(|_| {
                platform::shutdown();
                std::future::ready(())
            })
            .detach();
            gpui_component::init(cx);
            locale::load_startup(&profile);
            let initial = Bounds::centered(None, size(px(390.), px(725.)), cx);
            let progress = Arc::new(store::IndexProgress::default());
            let mut startup = None;
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(initial)),
                        // GPUI must allocate an NSPanel with the nonactivating
                        // style from the start. Configure its Spaces policy
                        // before the first order-front, even on a cold start.
                        #[cfg(target_os = "macos")]
                        kind: WindowKind::PopUp,
                        show: show_panel && !cfg!(target_os = "macos"),
                        focus: show_panel && !cfg!(target_os = "macos"),
                        window_min_size: Some(size(px(350.), px(440.))),
                        titlebar: Some(design::workspace_titlebar(preview)),
                        ..Default::default()
                    },
                    |w, c| {
                        #[cfg(target_os = "macos")]
                        platform::prepare_workspace_panel(w, show_panel);
                        #[cfg(windows)]
                        if !show_panel {
                            startup_preferences::position_hidden_window(w, initial);
                        }
                        let view = c.new(|cc| startup::Startup::new(progress.clone(), cc));
                        startup = Some(view.downgrade());
                        w.on_window_should_close(c, |_, c| {
                            c.quit();
                            true
                        });
                        c.new(|cc| Root::new(view, w, cc))
                    },
                )
                .expect("create main GPUI window");
            let loading = startup.expect("startup view initialized");
            let (send, receive) = async_channel::unbounded();
            let service_sender = send.clone();
            let metering_dir = profile.clone();
            let job = cx.background_executor().spawn(async move {
                if from_beta {
                    desktop_profile::backup_once(&profile)?;
                }
                let store = Store::open_desktop(&profile, examples, &progress)?;
                let source = legacy::upgrade::Source::discover(discover_upgrade);
                let allow_defaults = discover_upgrade && source.is_none();
                if bridge::library_api::bundled::on_start(&store, allow_defaults).is_err() {
                    // Optional local content must not prevent opening the app.
                    eprintln!("内置资源未能载入，可从资源管理补回。");
                }
                let service = bridge::transport::Service::start_claimed(
                    &profile,
                    service_lock,
                    requested_port
                        .or_else(|| api_port::preference(&store))
                        .unwrap_or(if preview { 0 } else { api_port::DEFAULT }),
                    service_sender,
                );
                Ok::<_, anyhow::Error>((store, service, source))
            });
            cx.spawn(async move |c| {
                let result = job.await;
                let mut service_guard = None;
                let attached = window.update(c, |_, w, c| {
                    let (store, source) = match result {
                        Ok((store, service, source)) => {
                            service_guard = Some(service);
                            (Rc::new(store), source)
                        }
                        Err(error) => {
                            let _ = loading.update(c, |s, c| {
                                s.error = Some(error.to_string());
                                c.notify();
                            });
                            if !show_panel {
                                platform::show(w);
                            }
                            return None;
                        }
                    };
                    locale::load(&store);
                    design::apply_appearance(
                        store.setting("theme").as_deref().unwrap_or("light"),
                        None,
                        c,
                    );

                    let view = c.new(|cc| Workspace::new(store, source, send.clone(), w, cc));
                    if let Some(state) = &service_guard {
                        view.update(c, |s, c| {
                            s.set_agent_endpoint(
                                state.as_ref().map(|v| v.port()).map_err(|e| e.to_string()),
                                c,
                            );
                        });
                    }
                    let weak = view.downgrade();
                    let _ = loading.update(c, |s, c| {
                        s.workspace = Some(view.clone());
                        c.notify();
                    });
                    view.read(c).sync_pending();
                    w.focus(&view.read(c).focus);
                    Some((
                        weak,
                        view.read(c).status.monitoring.clone(),
                        view.read(c).status.clipboard_mode.clone(),
                    ))
                });
                let Ok(Some((weak, monitoring, mode))) = attached else {
                    return;
                };
                let _service = service_guard;
                let _folder_sync =
                    library_folder::watch(metering_dir.clone(), mode.clone(), send.clone(), c);
                let mut metering = manager_tokens::TokenUsageBackground::start(
                    metering_dir,
                    explicit_profile,
                    mode.get(),
                );
                if let Some(n) = voice_issue
                    && !mode.get()
                {
                    let _ = send.try_send(platform::Event::Voice(n));
                }
                if show_panel && mode.modules().count() == 0 {
                    let _ = send.try_send(platform::Event::Settings);
                }
                let tray = platform::start(send, monitoring, mode.clone());
                window
                    .update(c, move |_, w, c| {
                        if !show_panel && !tray {
                            platform::show(w);
                        }
                        w.on_window_should_close(c, move |w, c| {
                            if tray {
                                platform::hide(w);
                                false
                            } else {
                                c.quit();
                                true
                            }
                        })
                    })
                    .ok();
                while let Ok(event) = receive.recv().await {
                    let _ = window.update(c, |_, w, c| match event {
                        platform::Event::Screenshot => {
                            if !mode.modules().library || !mode.modules().clipboard {
                                return;
                            }
                            let _ = weak.update(c, |s, _| {
                                let _ = s.status.screenshot.borrow_mut().capture();
                            });
                        }
                        platform::Event::GlobalShortcut => {
                            let _ = weak.update(c, |s, c| s.handle_global_shortcut(w, c));
                        }
                        platform::Event::Toggle => {
                            let _ = weak.update(c, |s, c| s.open_tray(true, w, c));
                        }
                        platform::Event::ShowCurrent => {
                            let _ = weak.update(c, |s, c| s.open_tray(false, w, c));
                        }
                        platform::Event::PendingRequests => {
                            if !mode.get() {
                                platform::show(w);
                                let _ = weak.update(c, |s, c| s.show_requests(w, c));
                            }
                        }
                        platform::Event::Clipboard => {
                            if !mode.modules().clipboard {
                                return;
                            }
                            let _ = weak.update(c, |s, c| {
                                s.navigate(2, w, c);
                                platform::show(w);
                                w.focus(&s.focus);
                            });
                        }
                        platform::Event::Devices => {
                            let _ = weak.update(c, |s, c| s.present(panel::Page::Devices, w, c));
                        }
                        platform::Event::Plugins => {
                            let _ = weak.update(c, |s, c| {
                                s.present(
                                    panel::Page::ManagerAt(resource_manager::Destination::Plugins),
                                    w,
                                    c,
                                )
                            });
                        }
                        platform::Event::AgentApi => {
                            let _ = weak.update(c, |s, c| s.present(panel::Page::AgentApi, w, c));
                        }
                        platform::Event::ResourceManager => {
                            let _ = weak.update(c, |s, c| s.present(panel::Page::Manager, w, c));
                        }
                        platform::Event::SetMonitoring(on) => {
                            let _ = weak.update(c, |s, c| s.set_monitoring(on, c));
                        }
                        platform::Event::ClipboardModeChanged => {
                            let _ = weak.update(c, |s, c| s.apply_clipboard_mode(w, c));
                            let _ = weak.update(c, |s, _| s.sync_pending());
                            metering.set_clipboard_only(mode.get());
                        }
                        platform::Event::Voice(issue) => {
                            if !mode.get() {
                                let _ = weak
                                    .update(c, |s, c| s.present(panel::Page::Voice(issue), w, c));
                            }
                        }
                        platform::Event::ShowWorkspace(index) => {
                            if mode.modules().allows(index) {
                                let _ = weak.update(c, |s, c| {
                                    if index == s.tab {
                                        s.refresh_on_show(c);
                                    } else {
                                        s.navigate(index, w, c);
                                    }
                                    platform::show(w);
                                    w.focus(&s.focus);
                                });
                            }
                        }
                        platform::Event::ClipboardIo(request) => request.run(w, c, &mode),
                        platform::Event::ClipboardCaptured => {
                            let _ = weak.update(c, |s, c| s.captured_mascot(c));
                        }
                        platform::Event::ContentChanged => {
                            let _ = weak.update(c, |s, c| {
                                s.reload(c);
                                s.refresh_manager(c);
                            });
                        }
                        platform::Event::Changed => {
                            let _ = weak.update(c, |s, c| {
                                if mode.modules().clipboard && s.status.monitoring.get() {
                                    s.capture(c)
                                }
                            });
                        }
                        platform::Event::DevPanel => {
                            if preview {
                                platform::hide(w);
                                let _ = weak
                                    .update(c, |s, c| s.present(panel::Page::Development, w, c));
                            }
                        }
                        platform::Event::DevAction(action) => {
                            if preview {
                                let _ = weak.update(c, |s, c| s.development_action(action, w, c));
                            }
                        }
                        platform::Event::Settings => {
                            let _ = weak.update(c, |s, c| s.present(panel::Page::Settings, w, c));
                        }
                        platform::Event::Resources => {
                            let _ = weak.update(c, |s, c| s.refresh_manager_receipts(c));
                        }
                        platform::Event::ConversationOpened => {
                            let _ = weak.update(c, |s, c| {
                                s.refresh_activity(c);
                                s.refresh_manager_receipts(c);
                                s.phone_activity(None, c);
                            });
                        }
                        platform::Event::AgentProgress => {
                            let _ = weak.update(c, |s, c| {
                                s.phone_activity(None, c);
                                s.refresh_activity(c);
                            });
                        }
                        platform::Event::RemindersChanged => {
                            let _ = weak.update(c, |s, c| {
                                s.phone_activity(None, c);
                                s.reminders_changed(c)
                            });
                        }
                        platform::Event::Reminder(reminder) => {
                            if mode.get() {
                                return;
                            }
                            let _ = weak.update(c, |s, c| {
                                if !s.store.can_deliver(reminder.id) {
                                    s.phone_activity(None, c);
                                    return;
                                }
                                s.phone_activity(Some(reminder.id), c);
                                platform::set_card_dark(gpui_component::Theme::global(c).is_dark());
                                platform::deliver(&reminder);
                                if reminder.consumed {
                                    s.reminders_changed(c)
                                } else {
                                    s.refresh_activity(c)
                                }
                            });
                        }
                        platform::Event::SnoozeActivity(id) => {
                            let _ = weak.update(c, |s, c| s.postpone(id, false, c));
                        }
                        platform::Event::UndoSnoozeActivity(id) => {
                            let _ = weak.update(c, |s, c| s.postpone(id, true, c));
                        }
                        platform::Event::OpenActivity(id) => {
                            let _ = weak.update(c, |s, c| s.show_return(id, w, c));
                        }
                        platform::Event::Quit => c.quit(),
                    });
                }
            })
            .detach();
            if show_panel {
                cx.activate(true);
            }
        });
    Ok(())
}
