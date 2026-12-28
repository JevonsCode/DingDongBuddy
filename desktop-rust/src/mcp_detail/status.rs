use super::{normalize_client, normalize_path};
use crate::{mcp::config::Client, store::resources::Evidence};
use std::collections::HashMap;

pub(super) fn summarize(rows: &[Evidence], client: Client, project: &str) -> [String; 3] {
    let requested = normalize_path(project);
    let mut matches = [None; 3];
    let mut paths = HashMap::new();
    for row in rows {
        let index = match row.event.as_str() {
            "configured" => 0,
            "connected" => 1,
            "invoked" => 2,
            _ => continue,
        };
        if matches[index].is_some() || normalize_client(&row.client) != client.id() {
            continue;
        }
        let Some(path) = client.reported_path(&row.project) else {
            continue;
        };
        if *paths
            .entry(path)
            .or_insert_with(|| normalize_path(path) == requested)
        {
            matches[index] = Some(row);
            if matches.iter().all(Option::is_some) {
                break;
            }
        }
    }
    matches.map(|result| {
        let Some(row) = result else {
            return "暂无记录".into();
        };
        let time = chrono::DateTime::from_timestamp_millis(row.at)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_default();
        format!(
            "{} · {} · {} 次",
            if row.ok { "成功" } else { "失败" },
            time,
            row.count
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(client: &str, project: &str, event: &str, count: i64) -> Evidence {
        Evidence {
            event: event.into(),
            ok: true,
            at: 0,
            detail: String::new(),
            client: client.into(),
            project: project.into(),
            count,
        }
    }

    #[test]
    fn latest_stage_uses_the_selected_client_and_project() {
        let data = [
            sample("cursor", "alpha", "configured", 90),
            sample("codex", "beta", "configured", 80),
            sample("codex", "global:alpha", "connected", 60),
            sample("Codex Desktop", "alpha", "configured", 3),
            sample("codex", "alpha", "configured", 2),
            sample("codex", "alpha", "invoked", 5),
        ];
        let labels = summarize(&data, Client::Codex, "alpha");
        assert!(labels[0].ends_with("3 次"));
        assert_eq!(labels[1], "暂无记录");
        assert!(labels[2].ends_with("5 次"));
    }

    #[test]
    fn global_configuration_requires_a_global_receipt() {
        let data = [
            sample("claude-desktop", "alpha", "invoked", 10),
            sample("claude-desktop", "global:alpha", "configured", 4),
        ];
        let labels = summarize(&data, Client::ClaudeDesktop, "alpha");
        assert!(labels[0].ends_with("4 次"));
        assert_eq!(labels[2], "暂无记录");
    }
}
