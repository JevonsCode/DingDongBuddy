use super::{
    Issue,
    external::{Resource, Resources, Skill},
};
use crate::{
    agent_adapters::Repository,
    mcp::Server,
    store::{Store, resources::server_name},
};
use anyhow::Result;
use rusqlite::Connection;
use std::{collections::BTreeMap, path::Path};

pub(super) mod skill;

pub(super) struct Report {
    pub(super) items: Vec<Issue>,
    pub(super) filesystem: String,
    pub(super) failures: usize,
}
pub(super) fn collect(store: &Store) -> Result<Report> {
    let repo = Repository::for_profile(&store.dir)?;
    let tx = store.db.unchecked_transaction()?;
    anyhow::ensure!(
        crate::clipboard_mode::Modules::read(&tx)?.library,
        "内容管理已关闭"
    );
    let report = inspect(&tx, Some(&repo))?;
    tx.commit()?;
    Ok(report)
}
#[cfg(test)]
pub(super) fn collect_with(store: &Store, repo: &Repository) -> Result<Vec<Issue>> {
    let tx = store.db.unchecked_transaction()?;
    let found = collect_in(&tx, repo)?;
    tx.commit()?;
    Ok(found)
}
pub(super) fn collect_in(db: &Connection, repo: &Repository) -> Result<Vec<Issue>> {
    Ok(inspect(db, Some(repo))?.items)
}
pub(super) const FILESYSTEM_COUNT: &str = "dingdong.header.lastInspectedFilesystemIssues";
pub(crate) fn initial_header_counts(store: &Store) -> Result<(usize, usize)> {
    let tx = store.db.unchecked_transaction()?;
    if !crate::clipboard_mode::Modules::read(&tx)?.library {
        return Ok((0, 0));
    }
    let report = inspect(&tx, None)?;
    let cached: i64 = tx.query_row(
        "SELECT coalesce(sum(json_extract(j.value,'$.count')),0) FROM settings s,
         json_each(CASE WHEN json_valid(s.value) THEN s.value ELSE '[]' END) j
         JOIN resource_policy p ON p.id=json_extract(j.value,'$.id') AND p.version=json_extract(j.value,'$.version')
         JOIN items i ON i.section='library' AND i.id=p.id AND i.enabled=1
         WHERE s.key=? AND j.type='object' AND json_type(j.value,'$.count')='integer' AND json_extract(j.value,'$.count')>0",
         [FILESYSTEM_COUNT], |r|r.get(0))?;
    let cached = usize::try_from(cached)?;
    Ok((
        report
            .items
            .len()
            .saturating_sub(report.failures)
            .saturating_add(cached),
        report.failures,
    ))
}
pub(crate) fn current_failure_count(store: &Store) -> Result<usize> {
    if !crate::clipboard_mode::Modules::read(&store.db)?.library {
        return Ok(0);
    }
    Ok(usize::try_from(store.db.query_row("SELECT count(*) FROM resource_evidence e JOIN list_cards c ON c.section='library' AND c.id=e.resource_id WHERE e.ok=0", [], |r| r.get::<_, i64>(0))?)?)
}
fn inspect(db: &Connection, repo: Option<&Repository>) -> Result<Report> {
    let mut found = stored_failures(db)?;
    let failures = found.len();
    let mut filesystem = BTreeMap::<String, usize>::new();
    let mut external = Resources::default();
    let mut names = BTreeMap::<String, Vec<(String, String, String)>>::new();
    {
        let mut query = db.prepare(
            "SELECT i.id,i.title,i.kind,i.body,json_extract(m.document,'$.packagePath'),
            json_extract(m.document,'$.skillProjectPaths'),h.id IS NOT NULL,p.version,p.policy FROM items i JOIN resource_policy p ON p.id=i.id
            LEFT JOIN item_meta m USING(section,id) LEFT JOIN managed_skill_heads h ON h.id=i.id
            WHERE i.section='library' AND i.enabled=1 AND i.kind IN ('mcp','skill') ORDER BY i.id",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let id = row.get_ref(0)?.as_str()?;
            let title = row.get_ref(1)?.as_str()?;
            let body = row.get_ref(3)?.as_str()?;
            let resource = Resource {
                id: id.into(),
                title: title.into(),
                version: row.get(7)?,
            };
            let mut report = |name: &'static str, detail: String| {
                found.push(Issue::problem(id, title, name, detail))
            };
            if row.get_ref(2)?.as_str()? == "mcp" {
                match Server::parse(body, &server_name(title, id)) {
                    Ok(_) if repo.is_none() => {}
                    Ok(server) => external.add_mcp(
                        resource,
                        &server,
                        serde_json::from_str(row.get_ref(8)?.as_str()?)?,
                    ),
                    Err(_) => report(
                        "MCP 配置无效",
                        "打开资源以检查传输方式和服务器配置。".into(),
                    ),
                }
                continue;
            }
            let name = match skill::skill_name(body) {
                Ok(name) => name,
                Err(error) => {
                    report("Skill 格式无效", error.to_owned());
                    continue;
                }
            };
            names.entry(name.clone()).or_default().push((
                id.to_owned(),
                title.to_owned(),
                row.get(7)?,
            ));
            if repo.is_some()
                && !row.get::<_, bool>(6)?
                && let Some(path) = row.get::<_, Option<String>>(4)?
                && !path.is_empty()
                && !Path::new(&path).join("SKILL.md").is_file()
            {
                report("找不到 Skill 包", path);
                *filesystem.entry(id.to_owned()).or_default() += 1;
            }
            if repo.is_none() {
                continue;
            }
            let roots: Option<String> = row.get(5)?;
            let projects = roots
                .as_deref()
                .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
                .unwrap_or_default();
            for root in &projects {
                let p = Path::new(root);
                if !p.is_absolute() || p.parent().is_none() || !p.is_dir() {
                    report("项目目录无效", root.clone());
                    *filesystem.entry(id.to_owned()).or_default() += 1;
                }
            }
            external.skills.push(Skill {
                row: resource,
                name,
                projects: projects.into_iter().map(Into::into).collect(),
            });
        }
    }
    for (slug, entries) in names {
        if entries.len() > 1 {
            for (id, title, version) in entries {
                found.push(Issue::duplicate(&id, &title, slug.clone(), version));
            }
        }
    }
    if let Some(repo) = repo {
        let before = found.len();
        external.inspect(db, repo, &mut found)?;
        for issue in &found[before..] {
            *filesystem.entry(issue.id.clone()).or_default() += 1;
        }
    }
    found.sort_by(|a, b| {
        a.warning
            .cmp(&b.warning)
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.kind.cmp(b.kind))
            .then_with(|| a.detail.cmp(&b.detail))
    });
    // The cached file-system findings belong only to the exact live revision that was inspected.
    let filesystem: String = if filesystem.is_empty() {
        "[]".into()
    } else {
        db.query_row(
            "SELECT json_group_array(json_object('id',j.key,'count',j.value,'version',p.version))
                       FROM json_each(?) j JOIN resource_policy p ON p.id=j.key",
            [serde_json::to_string(&filesystem)?],
            |r| r.get(0),
        )?
    };
    Ok(Report {
        items: found,
        filesystem,
        failures,
    })
}

fn stored_failures(db: &Connection) -> Result<Vec<Issue>> {
    let mut q = db.prepare(
        "SELECT c.id,c.title,e.event,e.client,e.at FROM resource_evidence e
        JOIN list_cards c ON c.section='library' AND c.id=e.resource_id WHERE e.ok=0",
    )?;
    let items = q
        .query_map([], |r| {
            let event: String = r.get(2)?;
            let kind = match event.as_str() {
                "connected" => "连接检测失败",
                "configured" => "配置写入失败",
                "invoked" => "实际调用失败",
                "loaded" => "正文加载失败",
                "delivered" => "文件交付失败",
                _ => "资源未就绪",
            };
            let at: i64 = r.get(4)?;
            let stamp = chrono::DateTime::from_timestamp_millis(at)
                .map(|v| {
                    v.with_timezone(&chrono::Local)
                        .format("%m/%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            Ok(Issue {
                id: r.get(0)?,
                title: r.get(1)?,
                kind,
                detail: format!("{}　{stamp}", r.get::<_, String>(3)?),
                warning: false,
                duplicate: None,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(items)
}
