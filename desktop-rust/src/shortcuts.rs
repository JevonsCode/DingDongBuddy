pub(crate) mod host;
pub(crate) mod model;
#[cfg(test)]
mod tests;

use crate::platform::Event;
use crate::store::Store;
use anyhow::Result;
use async_channel::Sender;

#[cfg(all(test, windows))]
mod windows_test;
use model::{Chord, Config, GLOBAL_KEY, WORKSPACE_KEY, parse_global, saved_workspaces};
pub(crate) struct Shortcuts {
    pub config: model::Config,
    host: Option<host::GlobalHost>,
    problem: String,
    failed_registration: Option<(String, i32)>,
}

impl Shortcuts {
    pub(crate) fn new(store: &Store, sender: Sender<Event>) -> Self {
        let (config, mut problem) = load_config(store);
        if !crate::clipboard_mode::Modules::load(store).clipboard {
            return Self {
                config,
                host: None,
                problem,
                failed_registration: None,
            };
        }
        let mut host = match host::GlobalHost::new(sender) {
            Ok(host) => Some(host),
            Err(error) => {
                problem.push_str(&format!(" {error:#}"));
                None
            }
        };
        let mut failed_registration = None;
        if let Some(h) = &mut host
            && let Err(error) = h.change(&config.global, || Ok(()))
        {
            problem.push_str(&format!(" {error:#}"));
            failed_registration = registration_error(&error, &config.global);
        }
        Self {
            config,
            host,
            problem: problem.trim().to_string(),
            failed_registration,
        }
    }
    pub(crate) fn clipboard_changed(
        &mut self,
        store: &Store,
        sender: Sender<Event>,
        enabled: bool,
    ) {
        if enabled {
            *self = Self::new(store, sender);
        } else {
            self.host = None;
        }
    }
    pub(crate) fn chord(&self, target: Target) -> &model::Chord {
        match target {
            Target::Global => &self.config.global,
            Target::Workspace(i) => self.config.workspaces.get(i).unwrap_or(&self.config.global),
        }
    }
    pub(crate) fn active_global(&self) -> Option<String> {
        self.host.as_ref()?.active().map(|chord| chord.label())
    }
    pub(crate) fn global_status(&self) -> String {
        if self.config.global.disabled() {
            return crate::locale::ui("已停用").to_string();
        }
        if let Some(label) = self.active_global() {
            crate::locale::message("全局 {shortcut}", &[("shortcut", &label)])
        } else {
            crate::locale::ui("全局快捷键未注册").to_string()
        }
    }
    pub(crate) fn note(&self) -> String {
        if matches!(self.failed_registration, Some((_, 1409))) {
            return crate::locale::ui("这个快捷键已被占用，请换一个组合。").to_owned();
        }
        if crate::locale::language_code() != "zh"
            && let Some((key, code)) = &self.failed_registration
        {
            return crate::locale::message(
                "无法注册全局快捷键 {shortcut}（Windows {code}）",
                &[("shortcut", key), ("code", &code.to_string())],
            );
        }
        self.problem.clone()
    }
    pub(crate) fn change(&mut self, store: &Store, target: Target, candidate: Chord) -> Result<()> {
        let index = match target {
            Target::Global => None,
            Target::Workspace(i) => Some(i),
        };
        self.config.validate_change(index, &candidate)?;
        anyhow::ensure!(
            !crate::screenshot_plugin::conflicts(store, &candidate),
            "这个快捷键已用于截图，请换一个组合。"
        );
        match target {
            Target::Global => {
                let data = candidate.global_json()?;
                let host = self
                    .host
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("全局快捷键窗口不可用"))?;
                if let Err(e) = host.change(&candidate, || store.set_setting(GLOBAL_KEY, &data)) {
                    self.problem = format!("{e:#}");
                    self.failed_registration = registration_error(&e, &candidate);
                    return Err(e);
                }
                self.config.global = candidate;
                self.problem.clear();
                self.failed_registration = None;
            }
            Target::Workspace(i) => {
                let mut next = self.config.clone();
                next.workspaces[i] = candidate;
                store.set_setting(WORKSPACE_KEY, &next.workspace_json()?)?;
                self.config = next;
            }
        }
        Ok(())
    }
    pub(crate) fn apply_imported(
        &mut self,
        store: &Store,
        global_written: bool,
        workspaces_written: bool,
    ) -> Result<()> {
        let (candidate, _) = load_config(store);
        if !crate::clipboard_mode::Modules::load(store).clipboard {
            self.config = candidate;
            return Ok(());
        }
        if global_written {
            let registration = self
                .host
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("全局快捷键窗口不可用"))
                .and_then(|host| host.change(&candidate.global, || Ok(())));
            if let Err(e) = registration {
                self.problem = format!("{e:#}");
                self.failed_registration = registration_error(&e, &candidate.global);
                let conflicts = workspaces_written
                    && candidate
                        .workspaces
                        .iter()
                        .any(|n| n.matches(&self.config.global));
                let tx = store.db.unchecked_transaction()?;
                let rollback = |key: &str, expected: String| -> Result<()> {
                    if tx.execute(
                        "DELETE FROM settings WHERE key=?1 AND value=?2",
                        (key, &expected),
                    )? == 1
                    {
                        tx.execute(
                            "DELETE FROM imported WHERE section='shortcut-settings' AND id=?1",
                            [key],
                        )?;
                    }
                    Ok(())
                };
                rollback(GLOBAL_KEY, candidate.global.global_json()?)?;
                if conflicts {
                    rollback(WORKSPACE_KEY, candidate.workspace_json()?)?;
                }
                tx.commit()?;
                if workspaces_written && !conflicts {
                    self.config.workspaces = candidate.workspaces;
                }
                return Err(e);
            }
            self.config.global = candidate.global;
            self.problem.clear();
            self.failed_registration = None;
        }
        if workspaces_written {
            self.config.workspaces = candidate.workspaces;
        }
        Ok(())
    }
}
fn registration_error(error: &anyhow::Error, chord: &Chord) -> Option<(String, i32)> {
    error
        .downcast_ref::<std::io::Error>()?
        .raw_os_error()
        .map(|code| (chord.label(), code))
}
fn load_config(store: &Store) -> (Config, String) {
    let mut config = Config::default();
    let mut notes = Vec::new();
    if let Some(raw) = store.setting(GLOBAL_KEY) {
        match parse_global(&raw) {
            Ok(chord) => config.global = chord,
            Err(_) => notes.push("已保存的全局快捷键格式无效。"),
        }
    }
    if let Some(raw) = store.setting(WORKSPACE_KEY) {
        match saved_workspaces(&raw) {
            Ok(chords) => config.workspaces = chords,
            Err(_) => notes.push("已保存的工作区快捷键格式无效。"),
        }
    }
    if config.workspaces.iter().any(|c| c.matches(&config.global)) {
        config = Config::default();
        notes.push("已保存的快捷键有冲突，已使用默认组合。");
    }
    (config, notes.join(" "))
}
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Global,
    Workspace(usize),
}

impl Target {
    pub const ALL: [Self; 4] = [
        Target::Global,
        Target::Workspace(0),
        Target::Workspace(1),
        Target::Workspace(2),
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Target::Global => "全局唤起",
            Target::Workspace(0) => "动态",
            Target::Workspace(1) => "资源库",
            Target::Workspace(2) => "剪贴板",
            _ => "未知",
        }
    }

    pub fn default_chord(&self) -> model::Chord {
        match self {
            Target::Global => model::Chord::global_default(),
            Target::Workspace(i) => model::Chord::workspace_default(*i),
        }
    }
}
