use crate::store::Store;
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;

pub(crate) enum Intent {
    Create {
        fields: Value,
    },
    Attach {
        id: String,
        body: String,
        before: Value,
        fields: Value,
    },
    Refresh {
        id: String,
        body: String,
        source: String,
    },
}

const EDIT_KEYS: [&str; 6] = [
    "pinned",
    "enabled",
    "triggerGroupIds",
    "agentSessionName",
    "hideInAgentConversation",
    "note",
];
impl Intent {
    pub(super) fn verify(&self, db: &Connection, current: Option<&Value>) -> Result<()> {
        match self {
            Self::Create { fields } | Self::Attach { fields, .. } => {
                if let Self::Attach {
                    id, body, before, ..
                } = self
                {
                    let doc = current.context("该本地 Skill 已被移除")?;
                    ensure!(
                        doc["id"] == *id
                            && doc["content"] == *body
                            && doc["updateURL"].as_str().unwrap_or("").is_empty(),
                        "Skill 或来源在下载期间已修改，请重新打开"
                    );
                    for key in EDIT_KEYS {
                        let previous = &before[key];
                        let next = &fields[key];
                        let actual = doc.get(key).cloned().unwrap_or_else(|| match key {
                            "pinned" | "hideInAgentConversation" => json!(false),
                            "enabled" => json!(true),
                            "triggerGroupIds" => json!([]),
                            _ => json!(""),
                        });
                        ensure!(
                            previous == next || actual == *previous || actual == *next,
                            "资源设置已在其他窗口中修改，请重新打开"
                        );
                    }
                } else {
                    ensure!(current.is_none(), "该来源已在资源库中，请打开原有 Skill");
                }
                for group in fields["triggerGroupIds"].as_array().into_iter().flatten() {
                    let group = group.as_str().context("触发分组无效")?;
                    let found: bool = db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM trigger_groups WHERE id=?)",
                        [group],
                        |r| r.get(0),
                    )?;
                    ensure!(found, "所选的触发分组已删除，请重新打开");
                }
            }
            Self::Refresh { id, body, source } => {
                ensure!(
                    current.is_some_and(|doc| doc["id"] == *id
                        && doc["content"] == *body
                        && doc["updateURL"] == *source),
                    "Skill 或来源在下载期间已修改，请重新打开"
                );
            }
        }
        Ok(())
    }

    pub(super) fn apply(&self, doc: &mut Value, name: &str) {
        doc["title"] = json!(name);
        let (fields, before) = match self {
            Self::Create { fields } => {
                doc["source"] = json!("本地");
                (fields, None)
            }
            Self::Attach { fields, before, .. } => (fields, Some(before)),
            Self::Refresh { .. } => return,
        };
        for key in EDIT_KEYS {
            if let Some(value) = fields.get(key)
                && before.is_none_or(|v| v.get(key) != Some(value))
            {
                doc[key] = value.clone();
            }
        }
    }
}
pub(crate) struct Installed {
    pub id: String,
    pub title: String,
    pub body: String,
    pub source: String,
}
pub(crate) fn resolve(dir: &Path, source: &str, intent: Intent) -> Result<Installed> {
    let url = url::Url::parse(source).context("请填写 GitHub 仓库、文件夹或 SKILL.md 链接")?;
    super::github::identity(&url)
        .map_err(|_| anyhow::anyhow!("请填写 GitHub 仓库、文件夹或 SKILL.md 链接"))?;
    let store = Store::open(dir, false)?;
    let mut input = json!({"source":source});
    if let Intent::Refresh { id, .. } | Intent::Attach { id, .. } = &intent {
        input["resourceId"] = json!(id);
    }
    let (code, result) = super::install::install_inner(&store, &input, Some(&intent))?;
    ensure!(
        code < 300,
        "{}",
        result["message"].as_str().unwrap_or("保存 Skill 失败")
    );
    let item = &result["item"];
    let id = item["id"].as_str().context("未返回资源 ID")?;
    let stored = super::document::get(&store.db, id)?.context("该资源已被移除")?;
    Ok(Installed {
        id: id.into(),
        title: stored["title"].as_str().context("缺少 Skill 名称")?.into(),
        body: stored["content"].as_str().context("缺少 SKILL.md")?.into(),
        source: stored["updateURL"]
            .as_str()
            .context("缺少 Skill 来源")?
            .into(),
    })
}

#[cfg(test)]
mod tests;
