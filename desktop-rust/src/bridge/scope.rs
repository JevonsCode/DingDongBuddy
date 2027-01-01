use crate::store::resources::{Policy, Rule};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Default)]
pub(super) struct Scope {
    pub source: String,
    pub workspace: String,
    pub repository: String,
    pub conversation: String,
}
pub(super) fn field<'a>(v: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .filter_map(|s| v.get(*s)?.as_str())
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("")
}
pub(crate) fn client_id(name: &str) -> String {
    match name
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '_'], "-")
        .as_str()
    {
        "claude" | "claude-code" => "claude-code".into(),
        "open-code" | "opencode" => "opencode".into(),
        "codex" | "codex-app" | "codex-desktop" => "codex".into(),
        v => v.into(),
    }
}
fn directory(value: &str, resolve: bool) -> String {
    let path = Path::new(value);
    let resolved = if resolve && path.is_absolute() && path.is_dir() {
        path.canonicalize().ok()
    } else {
        None
    };
    let path = resolved
        .as_deref()
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let path = path
        .strip_prefix("//?/UNC/")
        .map(|v| format!("//{v}"))
        .unwrap_or_else(|| path.trim_start_matches("//?/").to_owned());
    if path.len() <= 1 {
        path
    } else {
        path.trim_end_matches('/').to_lowercase()
    }
}
fn repo(value: &str) -> String {
    let raw = value.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Ok(url) = url::Url::parse(raw)
        && let Some(host) = url.host_str()
    {
        return format!("{}{}", host, url.path())
            .trim_end_matches('/')
            .to_lowercase();
    }
    if let Some((_, tail)) = raw.split_once('@')
        && let Some((host, path)) = tail.split_once(':')
    {
        return format!("{host}/{}", path.trim_start_matches('/')).to_lowercase();
    }
    raw.to_lowercase()
}
impl Scope {
    pub fn from(v: &Value) -> Self {
        let source = field(v, &["source"]);
        Self {
            source: if source.is_empty() {
                "Agent".into()
            } else {
                source.into()
            },
            workspace: field(v, &["workspacePath", "projectPath", "cwd"]).into(),
            repository: field(v, &["repositoryUrl", "repository", "projectUrl"]).into(),
            conversation: field(v, &["conversationId", "sessionId", "threadId"]).into(),
        }
    }
    pub fn same_project(&self, expected: &str) -> bool {
        !expected.is_empty()
            && !self.workspace.is_empty()
            && directory(expected, true) == directory(&self.workspace, true)
    }
    fn matches(&self, rule: &Rule) -> bool {
        let (current, expected) = match rule.field.as_str() {
            "source" => (self.source.to_lowercase(), rule.value.to_lowercase()),
            "repositoryUrl" => (repo(&self.repository), repo(&rule.value)),
            "projectPath" => (
                directory(&self.workspace, rule.operator == "equals"),
                directory(&rule.value, rule.operator == "equals"),
            ),
            _ => return false,
        };
        if current.is_empty() || expected.is_empty() {
            return false;
        }
        match rule.operator.as_str() {
            "equals" => current == expected,
            "contains" => current.contains(&expected),
            _ => false,
        }
    }
    pub fn allows(&self, p: &Policy, groups: &BTreeMap<String, Vec<Rule>>) -> bool {
        if p.exclude_unrecognized {
            return false;
        }
        if !p.clients.is_empty()
            && !p
                .clients
                .iter()
                .any(|c| client_id(c) == client_id(&self.source))
        {
            return false;
        }
        if !p.local_projects.is_empty()
            && !p
                .local_projects
                .iter()
                .any(|r| directory(r, true) == directory(&self.workspace, true))
        {
            return false;
        }
        if p.strict {
            if p.roots.is_empty() || p.groups.is_empty() {
                return false;
            }
            let mut roots = BTreeSet::new();
            for group in &p.groups {
                let Some(rules) = groups.get(group) else {
                    return false;
                };
                if rules.is_empty() {
                    return false;
                }
                for rule in rules {
                    let path = Path::new(&rule.value);
                    if rule.operator != "equals"
                        || rule.field != "projectPath"
                        || !path.is_absolute()
                        || !path.is_dir()
                        || path
                            .canonicalize()
                            .ok()
                            .and_then(|v| v.parent().map(Path::to_path_buf))
                            .is_none()
                    {
                        return false;
                    }
                    roots.insert(directory(&rule.value, true));
                }
            }
            let saved: BTreeSet<_> = p.roots.iter().map(|p| directory(p, true)).collect();
            if roots != saved || !saved.contains(&directory(&self.workspace, true)) {
                return false;
            }
        }
        p.groups.is_empty()
            || p.groups.iter().any(|id| {
                groups
                    .get(id)
                    .is_some_and(|rules| rules.iter().any(|r| self.matches(r)))
            })
    }
}
// The request needs a stable set of terms for FTS. A document only needs
// to prove one match, so borrow its words and stop at the first hit.
fn words(folded: &str) -> impl Iterator<Item = &str> {
    folded
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .flat_map(|word| {
            std::iter::once(word).chain(
                word.split(['-', '_'])
                    .filter(move |part| part.len() < word.len()),
            )
        })
        .filter(|s| s.chars().nth(1).is_some())
}

pub(super) fn terms(v: &str) -> BTreeSet<String> {
    words(&v.to_lowercase()).map(str::to_owned).collect()
}
pub(super) fn matches_text(v: &str, query: &BTreeSet<String>) -> bool {
    let text = v.to_lowercase();
    query
        .iter()
        .any(|term| !term.is_ascii() && text.contains(term))
        || (query.iter().any(|term| term.is_ascii())
            && words(&text).any(|word| word.is_ascii() && query.contains(word)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn streamed_matching_keeps_task_terms_and_unicode_boundaries() {
        fn original(v: &str) -> BTreeSet<String> {
            let mut out = BTreeSet::new();
            for token in v
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '_'))
                .filter(|s| s.chars().count() >= 2)
            {
                out.insert(token.to_owned());
                out.extend(
                    token
                        .split(['-', '_'])
                        .filter(|s| s.chars().count() >= 2)
                        .map(str::to_owned),
                );
            }
            out
        }
        let samples = [
            "",
            "x 工 🧩",
            "X_1",
            "ab-cd-Z_工具",
            "ab",
            "cd",
            "ab-cd",
            "ab-c",
            "ab_1",
            "aBCDef 服务",
            "工具箱",
            "工具",
            "super-clean_REVIEW",
            "cleanup",
            "clean",
            "view",
            "clean项目review",
            "Clean,代码评审!",
            "代码",
            "review",
            "résumé",
            "RÉSUMÉpass",
            "Σίγμα ΣΟΣ",
            "ΣΟ",
            "ÖΩ",
            "İSTANBUL",
            "中--English",
            "-_",
            "ßê",
            "aaa_bbb_Cc",
            "x----y 012345",
            "none 工具 abc",
            "aab cd abcde",
            "v2.0_beta-1",
            "a 👋🏻 中文",
        ];
        for task in samples {
            let query = original(task);
            assert_eq!(terms(task), query);
            for body in samples {
                let folded = body.to_lowercase();
                let tokens = original(&folded);
                let expected = query.iter().any(|s| {
                    if s.is_ascii() {
                        tokens.contains(s)
                    } else {
                        folded.contains(s)
                    }
                });
                assert_eq!(
                    matches_text(body, &query),
                    expected,
                    "task {task}, body {body}"
                );
            }
        }
    }
}
