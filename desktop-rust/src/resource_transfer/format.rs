use crate::store::resources::Rule;
use anyhow::{Context, Result, bail, ensure};
use chrono::DateTime;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub(super) doc: Value,
    pub(super) link: Option<String>,
    pub(super) local_backup: bool,
    pub(super) recovery: Option<super::recovery::Package>,
    pub(super) review: bool,
    pub(super) rules: Vec<Value>,
}
impl Candidate {
    pub(super) fn id(&self) -> &str {
        self.doc["id"].as_str().unwrap_or_default()
    }
    pub(super) fn kind(&self) -> &str {
        self.doc["type"].as_str().unwrap_or_default()
    }
    pub(super) fn title(&self) -> &str {
        self.doc["title"].as_str().unwrap_or_default()
    }
    pub(super) fn body(&self) -> &str {
        self.doc["content"].as_str().unwrap_or_default()
    }
}
pub(super) fn parse_bundle(raw: &[u8]) -> Result<Vec<Candidate>> {
    let raw = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    let root: Value = serde_json::from_slice(raw).context("资源包不是有效的 UTF-8 JSON")?;
    ensure!(
        root["schemaVersion"].as_u64() == Some(2),
        "不支持此资源包版本"
    );
    ensure!(
        root["service"].is_null()
            || matches!(root["service"].as_str(), Some("DingDongBuddy" | "DingDong")),
        "该文件属于其他服务"
    );
    let items = root["items"].as_array().context("资源包缺少 items 列表")?;
    let selected = root["selectedIds"].as_array().map(|values| {
        values
            .iter()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>()
    });
    let mut prepared = Vec::new();
    for raw in items {
        ensure!(raw.is_object(), "资源条目必须为对象");
        let Some(id) = raw["id"].as_str() else {
            continue;
        };
        if selected.as_ref().is_some_and(|set| !set.contains(id)) || raw["type"] == "clipboard" {
            continue;
        }
        ensure!(!id.is_empty(), "资源 ID 为空");
        let (mut doc, link) = shared_document(raw)?;
        let rules = portable_rules(&raw["portableRules"])?;
        let review = requires_review(raw);
        if review {
            doc["enabled"] = json!(false);
            doc["requiresRuleReview"] = json!(true);
        }
        if let Some(ref url) = link {
            doc["updateURL"] = json!(url);
        }
        prepared.push(Candidate {
            doc,
            local_backup: false,
            recovery: None,
            link,
            review,
            rules,
        });
    }
    Ok(prepared)
}

fn text<'a>(raw: &'a Value, key: &str) -> Result<&'a str> {
    raw[key]
        .as_str()
        .with_context(|| format!("资源字段 {key} 需要文本"))
}
fn present(value: &Value) -> bool {
    value.as_array().is_some_and(|list| !list.is_empty())
}
fn requires_review(raw: &Value) -> bool {
    raw["requiresRuleReview"] == true
        || raw["strictProjectSkill"] == true
        || [
            "triggerGroupIds",
            "skillProjectPaths",
            "portableRules",
            "agentTargets",
        ]
        .into_iter()
        .any(|key| present(&raw[key]))
        || !raw["scope"].is_null()
        || raw["skillDeliveryByAgent"]
            .as_object()
            .is_some_and(|m| m.values().any(|v| v == "nativeProject"))
}
fn local_path(value: &str) -> bool {
    let v = value.trim();
    v.starts_with('/')
        || v.starts_with('\\')
        || v.starts_with("~/")
        || v.starts_with("~\\")
        || (v.len() > 2
            && v.as_bytes()[0].is_ascii_alphabetic()
            && v.as_bytes()[1] == b':'
            && matches!(v.as_bytes()[2], b'/' | b'\\'))
}
fn portable_rules(raw: &Value) -> Result<Vec<Value>> {
    let mut result = Vec::new();
    if raw.is_null() {
        return Ok(result);
    }
    for rule in raw.as_array().context("便携规则需要列表")? {
        let field = text(rule, "field")?;
        let op = text(rule, "operator")?;
        let value = text(rule, "value")?;
        ensure!(
            matches!(field, "source" | "repositoryUrl" | "projectPath")
                && matches!(op, "equals" | "contains"),
            "不支持的触发规则"
        );
        let path = value.trim().replace('\\', "/");
        if field == "projectPath"
            || path.is_empty()
            || local_path(&path)
            || path.to_ascii_lowercase().starts_with("file:")
            || path.starts_with("./")
            || path.starts_with("../")
            || path == "~"
        {
            continue;
        }
        let condition = json!({"field":field,"operator":op,"value":value});
        if !result.contains(&condition) {
            result.push(condition)
        }
    }
    Ok(result)
}
fn shared_document(raw: &Value) -> Result<(Value, Option<String>)> {
    let kind = text(raw, "type")?;
    let group_default = match kind {
        "prompt" => "Prompts",
        "skill" => "Skills",
        "mcp" => "MCP",
        "knowledge" => "Knowledge",
        _ => bail!("未知的资源类型"),
    };
    let group = text(raw, "group")?.trim();
    let url = ["contentURL", "sourceURL", "updateURL"]
        .into_iter()
        .find_map(|k| raw[k].as_str().map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_owned);
    let body = if url.is_some() {
        ""
    } else {
        text(raw, "content")?
    };
    let mut doc = json!({"id":text(raw,"id")?,"type":kind,"title":text(raw,"title")?.trim(),"group":if group.is_empty(){group_default}else{group},"content":body});
    for key in [
        "createdAt",
        "updatedAt",
        "lastCandidateAt",
        "lastUsedAt",
        "lastInvokedAt",
    ] {
        if raw[key].is_null() && !matches!(key, "createdAt" | "updatedAt") {
            continue;
        }
        let at = text(raw, key)?;
        DateTime::parse_from_rfc3339(at).with_context(|| format!("资源字段 {key} 的日期无效"))?;
        doc[key] = json!(at);
    }
    let mut tags = Vec::new();
    if !raw["tags"].is_null() {
        for value in raw["tags"].as_array().context("资源标签需要列表")? {
            let tag = value.as_str().context("资源标签需要文本")?.trim();
            if !tag.is_empty() {
                tags.push(tag)
            }
        }
    }
    doc["tags"] = json!(tags);
    for (key, default) in [
        ("enabled", true),
        ("pinned", false),
        ("hideInAgentConversation", false),
    ] {
        let val = if raw[key].is_null() {
            default
        } else {
            raw[key]
                .as_bool()
                .with_context(|| format!("资源字段 {key} 需要布尔值"))?
        };
        if val || key != "hideInAgentConversation" {
            doc[key] = json!(val)
        }
    }
    let default_activation = if doc["pinned"] == true {
        "always"
    } else {
        "taskMatch"
    };
    let activation = raw["activation"].as_str().unwrap_or(default_activation);
    ensure!(
        matches!(activation, "manual" | "always" | "taskMatch"),
        "未知的资源激活方式"
    );
    doc["activation"] = json!(activation);
    for key in ["note", "agentSessionName", "skillPackageDigest"] {
        if key == "skillPackageDigest" && kind != "skill" {
            continue;
        }
        if !raw[key].is_null() {
            let s = text(raw, key)?.trim();
            if !s.is_empty() {
                doc[key] = if key == "agentSessionName" {
                    json!(crate::store::resources::session_name(s))
                } else {
                    json!(s)
                };
            }
        }
    }
    for key in [
        "sortOrder",
        "usageCount",
        "candidateCount",
        "invocationCount",
    ] {
        if raw[key].is_null() {
            continue;
        }
        doc[key] = json!(
            raw[key]
                .as_i64()
                .with_context(|| format!("资源字段 {key} 需要整数"))?
        );
    }
    if doc["usageCount"].is_null() {
        doc["usageCount"] = json!(0)
    }
    if doc["candidateCount"].is_null() {
        doc["candidateCount"] = if kind == "mcp" {
            doc["usageCount"].clone()
        } else {
            json!(0)
        }
    }
    if doc["lastCandidateAt"].is_null() && kind == "mcp" && !doc["lastUsedAt"].is_null() {
        doc["lastCandidateAt"] = doc["lastUsedAt"].clone()
    }
    if doc["invocationCount"].is_null() {
        doc["invocationCount"] = json!(0)
    }
    if kind == "skill" {
        for key in ["skillDeliveryByAgent", "skillHooksEnabledByAgent"] {
            if raw[key].is_null() {
                continue;
            }
            let mut map = Map::new();
            for (agent, value) in raw[key].as_object().context("Agent 配置需要对象")? {
                let name = agent.trim();
                if name.is_empty() {
                    continue;
                }
                if key == "skillDeliveryByAgent" {
                    ensure!(
                        matches!(
                            value.as_str(),
                            Some("dynamic" | "nativeUser" | "nativeProject")
                        ),
                        "未知的 Skill 交付模式"
                    );
                    if value == "nativeProject" {
                        continue;
                    }
                } else {
                    ensure!(value.is_boolean(), "Skill 钩子开关需要布尔值")
                }
                map.insert(name.to_owned(), value.clone());
            }
            if !map.is_empty() {
                doc[key] = Value::Object(map)
            }
        }
    }
    Ok((doc, url))
}

pub(super) fn portable(raw: &Value, groups: &BTreeMap<String, Vec<Rule>>) -> Result<Value> {
    portable_for(raw, groups, false)
}
pub(super) fn portable_for(
    raw: &Value,
    groups: &BTreeMap<String, Vec<Rule>>,
    original_mcp: bool,
) -> Result<Value> {
    let (mut doc, link) = shared_document(raw)?;
    if requires_review(raw) {
        doc["requiresRuleReview"] = json!(true);
        doc["enabled"] = json!(false);
        let mut rules = Vec::new();
        if let Some(ids) = raw["triggerGroupIds"].as_array() {
            for id in ids.iter().filter_map(Value::as_str) {
                if let Some(group) = groups.get(id) {
                    rules.extend(
                        serde_json::to_value(group)?
                            .as_array()
                            .into_iter()
                            .flatten()
                            .cloned(),
                    );
                }
            }
        }
        let shareable = portable_rules(&Value::Array(rules))?;
        if !shareable.is_empty() {
            doc["portableRules"] = Value::Array(shareable);
        }
    }
    if let Some(url) = link {
        doc.as_object_mut().unwrap().remove("content");
        doc["contentURL"] = json!(url);
    } else {
        let body = text(raw, "content")?;
        if raw["type"] != "prompt" {
            ensure!(
                !local_path(body),
                "资源正文仅包含本机路径，请在详情中选择要分享的内容"
            );
        }
        if !original_mcp && raw["type"] == "mcp" {
            doc["content"] = json!(crate::mcp::masked::template(body).map_err(anyhow::Error::msg)?);
        }
    }
    Ok(doc)
}

pub(crate) fn content_key(kind: &str, body: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(kind);
    hash.update([0]);
    let mut chars = body.trim().as_bytes();
    while !chars.is_empty() {
        let n = chars
            .iter()
            .position(|b| matches!(b, b' ' | b'\t' | b'\r'))
            .unwrap_or(chars.len());
        hash.update(&chars[..n]);
        chars = &chars[n..];
        if chars.starts_with(b"\r\n") {
            hash.update(b"\n");
            chars = &chars[2..];
        } else if chars.starts_with(b"\r") {
            hash.update(b"\r");
            chars = &chars[1..];
        } else if !chars.is_empty() {
            hash.update(b" ");
            let n = chars
                .iter()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
            chars = &chars[n..];
        }
    }
    hash.finalize().into()
}
