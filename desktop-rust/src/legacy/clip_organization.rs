use anyhow::Result;
use rusqlite::Transaction;
use serde_json::Value;
use std::{io::Read, path::Path};

use crate::skill_packages::open_selected_child;
use crate::store::{clip_groups, clip_rules};

const FILES: [&str; 2] = [
    "clipboard-group-order.json",
    "clipboard-category-rules.json",
];

enum Input {
    Groups(Vec<String>),
    Rules(Vec<crate::store::clip_rules::CategoryRule>),
}

fn load(dir: &Path, name: &str) -> Result<Option<Input>> {
    let path = dir.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }

    let file = open_selected_child(dir, name)?;
    let mut buf = Vec::new();
    file.take(8 * 1024 * 1024 + 1).read_to_end(&mut buf)?;
    if buf.len() > 8 * 1024 * 1024 {
        return Err(anyhow::anyhow!("配置文件超过 8 MiB"));
    }

    let value: Value = serde_json::from_slice(&buf)?;
    if value["version"] != 1 {
        return Err(anyhow::anyhow!("配置版本无效"));
    }

    if name == FILES[0] {
        let groups: Vec<String> = serde_json::from_value(value["groups"].clone())?;
        let groups = clip_groups::unique(&groups);
        let groups: Vec<String> = groups
            .into_iter()
            .filter(|g| clip_groups::is_custom(g))
            .collect();
        Ok(Some(Input::Groups(groups)))
    } else {
        let mut rules: Vec<crate::store::clip_rules::CategoryRule> =
            serde_json::from_value(value["rules"].clone())?;
        if rules.is_empty() {
            rules = clip_rules::defaults();
        }
        clip_rules::validate(&rules)?;
        Ok(Some(Input::Rules(rules)))
    }
}

pub(super) fn read(tx: &Transaction, dir: &Path, report: &mut super::Imported) -> Result<()> {
    for name in FILES {
        let marked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM imported WHERE section='clip-settings' AND id=?1)",
            [name],
            |row| row.get(0),
        )?;
        if marked {
            continue;
        }

        let input = match load(dir, name) {
            Ok(Some(input)) => input,
            Ok(None) => continue,
            Err(e) => {
                report
                    .clip_warnings
                    .push(format!("{} 未导入：{:#}", name, e));
                continue;
            }
        };

        let key_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)",
            [if name == FILES[0] {
                clip_groups::KEY
            } else {
                clip_rules::KEY
            }],
            |row| row.get(0),
        )?;

        if key_exists {
            tx.execute(
                "INSERT OR IGNORE INTO imported (section, id) VALUES ('clip-settings', ?1)",
                [name],
            )?;
            continue;
        }

        match input {
            Input::Groups(groups) => {
                crate::store::clip_groups::store_order(tx, &groups)?;
                report.clip_group_count += groups.len();
            }
            Input::Rules(rules) => {
                crate::store::clip_rules::save_rules(tx, &rules)?;
                report.clip_rule_count += rules.len();
            }
        }

        tx.execute(
            "INSERT OR IGNORE INTO imported (section, id) VALUES ('clip-settings', ?1)",
            [name],
        )?;
    }
    Ok(())
}

pub(super) fn present(dir: &Path) -> bool {
    FILES
        .iter()
        .any(|name| std::fs::symlink_metadata(dir.join(name)).is_ok())
}
