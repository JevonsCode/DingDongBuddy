use super::{Resource, Skill, config};
use crate::{
    agent_adapters::{Repository, targets::ResourceTargets},
    resource_manager::issues::{Issue, cleanup::Conflict, inspect::skill::skill_name},
    skill_packages::{DeliveryLedger, DeliveryStatus, pin_selected_directory},
};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub(super) fn inspect(
    db: &Connection,
    repo: &Repository,
    targets: &ResourceTargets,
    skills: &[Skill],
    issues: &mut Vec<Issue>,
) -> Result<()> {
    struct Root<'a> {
        client: &'a str,
        names: BTreeMap<&'a str, Vec<&'a Resource>>,
    }
    let has_ledger: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='dingdong_skill_packages_v2')",
        [],
        |row| row.get(0),
    )?;
    let mut roots: BTreeMap<PathBuf, Root<'_>> = BTreeMap::new();
    let mut names: BTreeMap<&str, Vec<&Resource>> = BTreeMap::new();
    for skill in skills {
        names.entry(&skill.name).or_default().push(&skill.row);
        let paths = if skill.projects.is_empty() {
            targets
                .global_skills
                .iter()
                .map(|(root, client)| (root.clone(), client.as_str()))
                .collect::<Vec<_>>()
        } else {
            skill
                .projects
                .iter()
                .filter(|project| {
                    project.is_absolute() && project.parent().is_some() && project.is_dir()
                })
                .flat_map(|project| {
                    targets
                        .project_skills
                        .iter()
                        .map(move |(root, client)| (project.join(root), client.as_str()))
                })
                .collect()
        };
        for (root, client) in paths {
            let target = roots.entry(root).or_insert_with(|| Root {
                client,
                names: BTreeMap::new(),
            });
            target
                .names
                .entry(&skill.name)
                .or_default()
                .push(&skill.row);
        }
    }
    for (root, target) in roots {
        let Ok(_protected) = pin_selected_directory(&root) else {
            continue;
        };
        let dirs = fs::read_dir(&root)?;
        for file in dirs.flatten() {
            let name = file.file_name();
            let Some(name) = name.to_str() else { continue };
            let lookup = if cfg!(windows) {
                name.to_ascii_lowercase()
            } else {
                name.to_owned()
            };
            let Some(resources) = target.names.get(lookup.as_str()) else {
                continue;
            };
            let path = file.path();
            for item in resources {
                if !owned(db, &path, &item.id, has_ledger)? {
                    issues.push(Issue::external(
                        item,
                        name.to_owned(),
                        Conflict::Skill {
                            client: target.client.to_owned(),
                            path: path.clone(),
                            plugin: None,
                        },
                    ));
                }
            }
        }
    }
    if targets.claude_plugins {
        for ((plugin, name), path) in claude_plugins(&repo.home) {
            for item in names.get(name.as_str()).into_iter().flatten() {
                issues.push(Issue::external(
                    item,
                    name.clone(),
                    Conflict::Skill {
                        client: "Claude Code".into(),
                        path: path.clone(),
                        plugin: Some(plugin.clone()),
                    },
                ));
            }
        }
    }
    Ok(())
}

fn owned(db: &Connection, path: &Path, id: &str, has_ledger: bool) -> Result<bool> {
    if crate::skill_packages::open_selected_file(path, ".dingdong-managed").is_ok() {
        return Ok(true);
    }
    if let Some(r) = config::json(&path.join(".dingdong-skill-deployment.json"))
        && r["schemaVersion"] == 1
        && r["managedBy"] == "DingDong"
        && r["resourceId"] == id
        && ["deploymentKey", "destinationKey", "contentDigest"]
            .iter()
            .all(|k| r.get(*k).is_some_and(Value::is_string))
    {
        return Ok(true);
    }
    if !has_ledger {
        return Ok(false);
    }
    let ledger: Option<String> = db
        .query_row(
            "SELECT ledger FROM dingdong_skill_packages_v2 WHERE id=?",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(ledger) = ledger else {
        return Ok(false);
    };
    let Ok(ledger) = serde_json::from_str::<DeliveryLedger>(&ledger) else {
        return Ok(false);
    };
    let Ok(actual) = path.canonicalize() else {
        return Ok(false);
    };
    let digests = ledger
        .rows()
        .values()
        .filter(|entry| {
            entry.status == DeliveryStatus::Installed
                && entry
                    .location
                    .as_deref()
                    .and_then(|p| p.canonicalize().ok())
                    .as_deref()
                    == Some(&actual)
        })
        .filter_map(|entry| entry.installed_digest.as_ref())
        .collect::<Vec<_>>();
    Ok(!digests.is_empty()
        && crate::skill_packages::Snapshot::inspect_selected(path)
            .is_ok_and(|snapshot| digests.contains(&&snapshot.digest())))
}

fn claude_plugins(home: &Path) -> BTreeMap<(String, String), PathBuf> {
    let mut skills = BTreeMap::new();
    let claude = home.join(".claude");
    let Some(settings) = config::json(&claude.join("settings.json")) else {
        return skills;
    };
    let Some(enabled) = settings["enabledPlugins"].as_object() else {
        return skills;
    };
    if !enabled.values().any(|v| v.as_bool() == Some(true)) {
        return skills;
    }
    let Some(installed) = config::json(&claude.join("plugins/installed_plugins.json")) else {
        return skills;
    };
    for (id, _) in enabled.iter().filter(|(_, v)| v.as_bool() == Some(true)) {
        for record in installed["plugins"][id].as_array().into_iter().flatten() {
            let Some(folder) = record["installPath"]
                .as_str()
                .map(str::trim)
                .map(Path::new)
                .filter(|p| p.is_absolute())
            else {
                continue;
            };
            let root = folder.join("skills");
            let Ok(_protected) = pin_selected_directory(&root) else {
                continue;
            };
            let Ok(items) = fs::read_dir(&root) else {
                continue;
            };
            for entry in items.flatten() {
                if !entry.file_type().is_ok_and(|m| m.is_dir()) {
                    continue;
                }
                let path = entry.path().join("SKILL.md");
                if let Ok(text) = config::text(&path, 32 * 1024 * 1024)
                    && let Ok(name) = skill_name(&text)
                {
                    skills.insert((id.clone(), name), path);
                }
            }
        }
    }
    skills
}
