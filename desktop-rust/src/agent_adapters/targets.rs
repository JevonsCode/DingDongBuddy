use super::{Repository, model::user_path};
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, path::PathBuf};

pub(crate) struct McpFile {
    pub(crate) format: String,
    // The first is the installed client. All known readers share this file's scope.
    pub(crate) readers: Vec<(String, String)>,
}
#[derive(Default)]
pub(crate) struct ResourceTargets {
    pub(crate) global_skills: BTreeMap<PathBuf, String>,
    pub(crate) project_skills: BTreeMap<PathBuf, String>,
    pub(crate) mcp_files: BTreeMap<PathBuf, McpFile>,
    pub(crate) claude_plugins: bool,
}

impl Repository {
    pub(crate) fn resource_targets(&self) -> Result<ResourceTargets> {
        let mut adapters = self.effective()?;
        adapters.sort_by_key(|a| !a.directory_exists);
        let mut targets = ResourceTargets::default();
        for agent in adapters {
            if agent.directory_exists {
                if agent.id == "claude-code" {
                    targets.claude_plugins = true;
                }
                if let Some(skills) = agent.skills {
                    targets
                        .global_skills
                        .entry(user_path(&self.home, &skills.global)?)
                        .or_insert_with(|| agent.display_name.clone());
                    targets
                        .project_skills
                        .entry(PathBuf::from(skills.project))
                        .or_insert_with(|| agent.display_name.clone());
                }
            }
            let Some(mcp) = agent.mcp else { continue };
            let file = user_path(&self.home, &mcp.file)?;
            if !agent.directory_exists && !targets.mcp_files.contains_key(&file) {
                continue;
            }
            let target = targets.mcp_files.entry(file).or_insert_with(|| McpFile {
                format: mcp.format.clone(),
                readers: Vec::new(),
            });
            ensure!(
                target.format == mcp.format,
                "多个 Agent Adapter 为同一配置指定了不同格式"
            );
            let aliases = if agent.id == "antigravity" {
                vec![
                    agent.display_name.as_str(),
                    "Antigravity App",
                    "Antigravity IDE",
                ]
            } else {
                vec![agent.display_name.as_str()]
            };
            for source in aliases {
                if !target.readers.iter().any(|(_, name)| name == source) {
                    target.readers.push((agent.id.clone(), source.to_owned()));
                }
            }
        }
        Ok(targets)
    }
}
