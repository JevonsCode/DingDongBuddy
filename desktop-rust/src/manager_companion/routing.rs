use super::{config::Config, provider};
use crate::{bridge::content_version, store::Store};
use anyhow::Result;
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeSet, VecDeque},
    sync::LazyLock,
};

#[derive(Serialize)]
pub(crate) struct Candidate {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    pub version: String,
}
pub(crate) type Selection = Option<BTreeSet<String>>;
#[derive(Default)]
pub(crate) struct Router {
    config_hash: String,
    entries: VecDeque<(String, Selection)>,
}
static CREDENTIALS: LazyLock<regex::RegexSet> = LazyLock::new(|| {
    regex::RegexSet::new([
    r#"(?i)(?:api[ _-]?key|access[ _-]?key|client[ _-]?secret|password|passwd|pwd|secret|token|authorization|cookie|密码|口令|密钥|令牌|凭据)\s*["']?\s*[:=：]\s*["']?\s*\S+"#,
    r"(?i)(?:password|passwd|secret|api[ _-]?key|access[ _-]?token|密码|口令|密钥|令牌)\s*(?:is\s+|为|是)\s*\S+",
    r"(?i)\b(?:bearer|basic)\s+[A-Za-z0-9+/_.=-]+",
    r"-----BEGIN [A-Z ]*(?:PRIVATE KEY|CERTIFICATE)-----",
    r"\b(?:sk-(?:proj-)?|gh[pousr]_|github_pat_|xox[baprs]-|AKIA|ASIA|AIza)[A-Za-z0-9_-]{8,}",
    r"\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+",
    r"[A-Za-z0-9_+/=-]{32,}",
]).expect("routing privacy patterns")
});
static OPAQUE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"[A-Za-z0-9!@#$%^&*_-]{12,}").expect("opaque credential pattern")
});
fn safe(value: &str, key: Option<&str>) -> bool {
    !value.contains(['\0', '\x1b'])
        && !key.is_some_and(|k| !k.is_empty() && value.contains(k))
        && !CREDENTIALS.is_match(value)
        && !OPAQUE.find_iter(value).any(|s| {
            let s = s.as_str();
            s.bytes().any(|b| b.is_ascii_lowercase())
                && s.bytes().any(|b| b.is_ascii_uppercase())
                && s.bytes().any(|b| b.is_ascii_digit())
        })
}
pub(crate) fn enabled(store: &Store) -> bool {
    Config::load(store).is_ok_and(|cfg| cfg.auto_resource_selection)
}
pub(crate) fn named(task: &str, name: &str) -> bool {
    let name = name.trim().to_lowercase();
    if name.chars().count() < 2 {
        return false;
    }
    let task = task.to_lowercase();
    let boundary =
        |v: Option<char>| !v.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    task.match_indices(&name).any(|(i, _)| {
        boundary(task[..i].chars().next_back()) && boundary(task[i + name.len()..].chars().next())
    })
}
impl Router {
    pub(crate) fn choose(
        &mut self,
        store: &Store,
        scope: [&str; 4],
        task: &str,
        context: &str,
        items: &[Candidate],
    ) -> Result<Selection> {
        let cfg = Config::load(store)?;
        if !cfg.auto_resource_selection
            || task.trim().is_empty()
            || task.chars().count() > 4000
            || context.chars().count() > 4000
            || items.len() > 64
        {
            return Ok(None);
        }
        if items.is_empty() {
            return Ok(Some(BTreeSet::new()));
        }
        let key = Config::key(store)?;
        let config_hash = content_version(&(&cfg, key.as_deref()));
        if self.config_hash != config_hash {
            self.entries.clear();
            self.config_hash = config_hash;
        }
        let cache_key = content_version(&(&self.config_hash, scope, task, context, items));
        if let Some(at) = self.entries.iter().position(|(k, _)| k == &cache_key) {
            let entry = self.entries.remove(at).expect("existing routing entry");
            let hit = entry.1.clone();
            self.entries.push_back(entry);
            return Ok(hit);
        }
        if !safe(task, key.as_deref()) || !safe(context, key.as_deref()) {
            return Ok(None);
        }
        let mut resources = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let title: String = item.title.chars().take(120).collect();
            let description: String = item.description.chars().take(500).collect();
            if !safe(&title, key.as_deref()) || !safe(&description, key.as_deref()) {
                return Ok(None);
            }
            resources.push(json!({"id":format!("r{i}"),"type":item.kind,"title":title,"description":description}));
        }
        let data = json!({"task":task,"taskContext":context,"resources":resources});
        let result =
            provider::select(&cfg, key.as_deref(), &data)
                .ok()
                .and_then(|(chosen, reply)| {
                    super::record(&store.dir, "resourceSelection", &reply);
                    chosen?
                        .iter()
                        .map(|alias| {
                            let index: usize = alias.strip_prefix('r')?.parse().ok()?;
                            if alias != &format!("r{index}") {
                                return None;
                            }
                            items.get(index).map(|it| it.id.clone())
                        })
                        .collect()
                });
        if Config::load(store)? != cfg || Config::key(store)? != key {
            return Ok(None);
        }
        if self.entries.len() == 64 {
            self.entries.pop_front();
        }
        self.entries.push_back((cache_key, result.clone()));
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::{named, safe};
    #[test]
    fn explicit_names_and_private_routing_input_match_flutter() {
        assert!(named("use (Review Kit) please", "review kit"));
        assert!(!named("use Review-Kit-extra", "Review-Kit"));
        assert!(safe("打开 T:/work 中的排版规范", None));
        assert!(!safe("密码为示例口令", None));
        assert!(!safe("foo BarQwerty123456", None));
        assert!(!safe("x-device-test", Some("device-test")));
    }
}
