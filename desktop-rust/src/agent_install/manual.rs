use super::{Change, Plan, persist};
use crate::mcp::config::{self, Client};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const STALE: &str = "配置已从外部更改，请重新预览";
type Fingerprints = BTreeMap<PathBuf, Option<[u8; 32]>>;

struct Selection {
    executable: PathBuf,
    profile: PathBuf,
    directory: PathBuf,
    client: Client,
}

// Keep only paths, file fingerprints and the visible summary while the
// user reviews the proposal. Never send client file contents to the UI.
pub(crate) struct ManualConnection {
    selection: Selection,
    reviewed: Fingerprints,
    summary: String,
    has_changes: bool,
}
impl ManualConnection {
    pub(crate) fn preview(
        executable: &Path,
        profile: &Path,
        directory: &Path,
        client: Client,
    ) -> Result<Self> {
        let selection = Selection {
            executable: executable.into(),
            profile: profile.into(),
            directory: directory.into(),
            client,
        };
        let (plan, summary) = selection.build()?;
        let has_changes = plan.changed().next().is_some();
        Ok(Self {
            selection,
            reviewed: fingerprints(&plan),
            summary,
            has_changes,
        })
    }
    pub(crate) fn directory(&self) -> &Path {
        &self.selection.directory
    }
    pub(crate) fn client(&self) -> Client {
        self.selection.client
    }
    pub(crate) fn summary(&self) -> &str {
        &self.summary
    }
    pub(crate) fn has_changes(&self) -> bool {
        self.has_changes
    }
    pub(crate) fn apply(self, preview_only: bool) -> Result<Option<PathBuf>> {
        ensure!(!preview_only, "DEV 只支持预览");
        let selected = self.selection;
        let (plan, _) = selected.build().context(crate::locale::ui(STALE))?;
        ensure!(
            fingerprints(&plan) == self.reviewed,
            "{}",
            crate::locale::ui(STALE)
        );
        let (base, target) = selected.resolve()?;
        ensure!(
            plan.files.contains_key(&target),
            "{}",
            crate::locale::ui(STALE)
        );
        let _pins = crate::skill_packages::pin_config_directory(&base)?;
        let validate = || -> Result<()> {
            // OpenCode chooses between several filenames. Claude also reads
            // shared settings it must never overwrite (including hook opt-out).
            ensure!(
                selected.resolve()?.1 == target,
                "{}",
                crate::locale::ui(STALE)
            );
            for c in plan.files.values().filter(|c| c.before == c.after) {
                ensure!(
                    persist::read(&c.path)? == c.before,
                    "{}",
                    crate::locale::ui(STALE)
                );
            }
            Ok(())
        };
        persist::apply_checked(&plan, &selected.profile, preview_only, validate)
    }
}
fn fingerprints(plan: &Plan) -> Fingerprints {
    plan.files
        .iter()
        .map(|(p, c)| {
            (
                p.clone(),
                c.before
                    .as_ref()
                    .map(|s| Sha256::digest(s.as_bytes()).into()),
            )
        })
        .collect()
}
fn record(
    plan: &mut Plan,
    path: PathBuf,
    before: Option<String>,
    next: Option<String>,
) -> &'static str {
    let action = match (&before, &next) {
        (_, None) => "配置已一致",
        (None, Some(_)) => "预计创建",
        _ => "预计更新",
    };
    let after = match next {
        None => before.clone(),
        Some(text) if before.as_deref().is_some_and(|s| s.starts_with('\u{feff}')) => {
            Some(format!("\u{feff}{text}"))
        }
        Some(text) => Some(text),
    };
    plan.files.insert(
        path.clone(),
        Change {
            path,
            before,
            after,
            components: Default::default(),
            owners: Default::default(),
            other_clients: Default::default(),
        },
    );
    crate::locale::ui(action)
}
impl Selection {
    fn resolve(&self) -> Result<(PathBuf, PathBuf)> {
        config::manual_target(self.client, &self.directory).map_err(anyhow::Error::msg)
    }
    fn build(&self) -> Result<(Plan, String)> {
        let (base, target) = self.resolve()?;
        let server = crate::agent_setup::client_server(
            &self.executable,
            &self.profile,
            &self.directory,
            self.client,
        )?;
        let mut plan = Plan::default();
        let existing = persist::read_limited(&target, 4 * 1024 * 1024)?;
        let next =
            config::proposed_content(existing.as_deref().map(str::as_bytes), &server, self.client)
                .map_err(anyhow::Error::msg)?;
        let relative = target
            .strip_prefix(&base)?
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let action = record(&mut plan, target, existing, next);
        let mut summary = format!("{action}  {relative}");
        if self.client == Client::Claude {
            let local = base.join(".claude/settings.local.json");
            let shared = base.join(".claude/settings.json");
            let raw = persist::read_limited(&local, 1024 * 1024)?;
            let policy = persist::read_limited(&shared, 1024 * 1024)?;
            let (note, next) = config::claude_status::proposal(
                &self.executable,
                &self.profile,
                raw.as_deref().map(str::as_bytes),
                policy.as_deref().map(str::as_bytes),
            )?;
            let changing = next.is_some();
            let action = record(&mut plan, local, raw, next);
            record(&mut plan, shared, policy, None);
            if changing {
                summary.push_str(&format!("\n{action}  .claude/settings.local.json"));
            }
            summary.push('\n');
            summary.push_str(crate::locale::ui(note));
        }
        Ok((plan, summary))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locale::ui;
    use std::fs;
    fn review(dir: &Path, client: Client) -> Result<ManualConnection> {
        ManualConnection::preview(&dir.join("DingDong.exe"), &dir.join("profile"), dir, client)
    }

    #[test]
    fn changed_contents_require_a_fresh_review_even_if_the_action_is_identical() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let target = dir.join("opencode.jsonc");
        fs::write(&target, "{\n // first\n}")?;
        let first = review(dir, Client::OpenCode)?;
        let edited = "\u{feff}{\n // second\n}";
        fs::write(&target, edited)?;
        let next = review(dir, Client::OpenCode)?;
        assert_eq!(first.summary(), next.summary());
        assert!(first.apply(false).is_err());
        assert_eq!(fs::read_to_string(&target)?, edited);
        assert!(!dir.join("profile").exists());
        let backup = next.apply(false)?.unwrap();
        assert!(!dir.join(".anchor").exists());
        assert_eq!(fs::read_to_string(backup.join("config-0"))?, edited);
        let written = fs::read_to_string(&target)?;
        assert!(written.starts_with('\u{feff}') && written.contains("// second"));
        assert!(review(dir, Client::OpenCode)?.apply(false)?.is_none());
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn writable_directory_still_blocks_renaming_the_selected_project() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("selected");
        let other = root.path().join("changed");
        fs::create_dir(&dir)?;
        let pins = crate::skill_packages::pin_config_directory(&dir)?;
        assert!(fs::rename(&dir, &other).is_err());
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        drop(pins);
        fs::rename(&dir, &other)?;
        Ok(())
    }
    #[test]
    fn alternative_config_cannot_redirect_an_approved_create_or_update() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let first = review(dir, Client::OpenCode)?;
        fs::create_dir(dir.join(".opencode"))?;
        let target = dir.join(".opencode/opencode.jsonc");
        fs::write(&target, "{}")?;
        assert!(first.apply(false).is_err());
        assert!(!dir.join("opencode.json").exists());
        let second = review(dir, Client::OpenCode)?;
        fs::rename(&target, dir.join("opencode.json"))?;
        assert!(second.apply(false).is_err());
        assert_eq!(fs::read_to_string(dir.join("opencode.json"))?, "{}");
        assert!(!dir.join("profile").exists());
        Ok(())
    }
    #[test]
    fn claude_checks_local_and_shared_inputs_before_writing_either_file() -> Result<()> {
        for path in [
            ".mcp.json",
            ".claude/settings.local.json",
            ".claude/settings.json",
        ] {
            let root = tempfile::tempdir()?;
            let dir = root.path();
            let initial = review(dir, Client::Claude)?;
            assert_eq!(
                initial.summary().lines().take(2).collect::<Vec<_>>(),
                [
                    format!("{}  .mcp.json", ui("预计创建")),
                    format!("{}  .claude/settings.local.json", ui("预计创建"))
                ]
            );
            fs::create_dir(dir.join(".claude"))?;
            let source = r#"{"disableAllHooks":true}"#;
            fs::write(dir.join(path), source)?;
            assert!(initial.apply(false).is_err());
            for file in [
                ".mcp.json",
                ".claude/settings.local.json",
                ".claude/settings.json",
            ] {
                if file == path {
                    assert_eq!(fs::read_to_string(dir.join(file))?, source);
                } else {
                    assert!(!dir.join(file).exists());
                }
            }
            assert!(!dir.join("profile").exists());
            if path.ends_with("settings.json") {
                let updated = review(dir, Client::Claude)?;
                assert!(
                    updated
                        .summary()
                        .ends_with(ui("项目已禁用会话钩子，保留原设置"))
                );
                assert!(updated.apply(false)?.is_some());
                assert!(dir.join(".mcp.json").is_file());
                assert!(!dir.join(".claude/settings.local.json").exists());
            }
        }
        Ok(())
    }

    #[test]
    fn failed_second_file_validation_rolls_back_first_and_keeps_backups() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let profile = dir.join("profile");
        let mcp = dir.join(".mcp.json");
        let local = dir.join(".claude/settings.local.json");
        fs::create_dir(dir.join(".claude"))?;
        fs::write(&mcp, "{}")?;
        fs::write(&local, "{}")?;
        let (plan, _) = review(dir, Client::Claude)?.selection.build()?;
        let edited = std::cell::Cell::new(false);
        let result = persist::apply_checked(&plan, &profile, false, || {
            if fs::read_to_string(&local)? != "{}" {
                edited.set(true);
                fs::write(&mcp, "{\"keep\":true}")?;
            }
            Ok(())
        });
        assert!(edited.get() && result.is_err());
        assert_eq!(fs::read_to_string(&local)?, "{}");
        assert_eq!(fs::read_to_string(&mcp)?, "{\"keep\":true}");
        let backup = fs::read_dir(profile.join("agent-install-backups"))?
            .next()
            .unwrap()?
            .path();
        for file in ["config-0", "config-1"] {
            assert_eq!(fs::read_to_string(backup.join(file))?, "{}");
        }
        Ok(())
    }
}
