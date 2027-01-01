// src/store/clip_rules/model.rs

use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub(crate) const KINDS: &[&str] = &[
    "text",
    "url",
    "command",
    "code",
    "json",
    "path",
    "email",
    "file",
    "image",
    "sensitive",
];

#[derive(Deserialize, Serialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CategoryRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub content_pattern: String,
    #[serde(default)]
    pub source_pattern: String,
    #[serde(default)]
    pub min_characters: Option<u32>,
    #[serde(default)]
    pub max_characters: Option<u32>,
    #[serde(default)]
    pub case_sensitive: bool,
}

impl CategoryRule {
    pub(crate) fn display_name(&self) -> &str {
        Self::label(&self.id, &self.name)
    }

    pub(crate) fn label<'a>(id: &str, name: &'a str) -> &'a str {
        match (id, name) {
            ("links", "Links") => crate::locale::ui("链接"),
            ("images", "Images") => crate::locale::ui("图片"),
            ("files", "Files") => crate::locale::ui("文件"),
            ("text", "Text") => crate::locale::ui("文本"),
            _ => name,
        }
    }
}

fn default_enabled() -> bool {
    true
}

pub(crate) fn defaults() -> Vec<CategoryRule> {
    [
        ("links", "Links", &["url"][..]),
        ("images", "Images", &["image"]),
        ("files", "Files", &["file"]),
        (
            "text",
            "Text",
            &["text", "command", "code", "json", "path", "email"],
        ),
    ]
    .into_iter()
    .map(|(id, name, kinds)| CategoryRule {
        id: id.into(),
        name: name.into(),
        enabled: true,
        kinds: kinds.iter().map(|v| (*v).into()).collect(),
        content_pattern: String::new(),
        source_pattern: String::new(),
        min_characters: None,
        max_characters: None,
        case_sensitive: false,
    })
    .collect()
}
struct CompiledRule {
    rule: CategoryRule,
    content: Option<Pattern>,
    source: Option<Pattern>,
}

pub(crate) struct CompiledRules(Vec<CompiledRule>);

impl CompiledRules {
    pub(crate) fn new(rules: &[CategoryRule]) -> anyhow::Result<Self> {
        anyhow::ensure!(rules.len() <= 128, "最多支持 128 条分类规则");
        let total: usize = rules
            .iter()
            .map(|r| r.content_pattern.len() + r.source_pattern.len())
            .sum();
        anyhow::ensure!(total <= 32 * 1024, "全部规则的表达式合计超过 32 KiB");
        let mut seen = HashSet::new();
        let mut compiled = Vec::new();
        for rule in rules {
            let id = rule.id.trim();
            let name = rule.name.trim();
            if id.is_empty() {
                anyhow::bail!("分类标识不能为空");
            }
            if name.is_empty() {
                anyhow::bail!("分类名称不能为空");
            }
            if !seen.insert(id) {
                anyhow::bail!("分类标识重复：{id}");
            }
            anyhow::ensure!(
                rule.kinds.iter().all(|k| KINDS.contains(&k.as_str())),
                "规则「{name}」含未知内容类型"
            );
            if matches!((rule.min_characters,rule.max_characters),(Some(min),Some(max)) if min>max)
            {
                anyhow::bail!("规则「{name}」的最小长度超过最大长度");
            }
            let content = Pattern::new(&rule.content_pattern, rule.case_sensitive)
                .with_context(|| format!("规则「{name}」的内容表达式无效"))?;
            let source = Pattern::new(&rule.source_pattern, rule.case_sensitive)
                .with_context(|| format!("规则「{name}」的来源表达式无效"))?;
            if !rule.enabled {
                continue;
            }
            compiled.push(CompiledRule {
                rule: rule.clone(),
                content,
                source,
            });
        }
        Ok(CompiledRules(compiled))
    }
}

pub(super) enum Decision<'a> {
    Matched(&'a str),
    None,
    Limited(&'a str),
}
impl CompiledRules {
    pub(super) fn body_limit(&self) -> usize {
        self.0
            .iter()
            .map(|e| {
                if e.rule.min_characters.is_some()
                    || e.rule.max_characters.is_some()
                    || matches!(&e.content, Some(Pattern::Linear(_)))
                {
                    MAX_LINEAR_BYTES
                } else if e.content.is_some() {
                    16 * 1024
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0)
    }
    pub(super) fn decide(
        &self,
        kind: &str,
        body: Option<&str>,
        bytes: usize,
        sources: &[String],
    ) -> Decision<'_> {
        let mut budget = ScanBudget::new();
        let mut length = None;
        for entry in &self.0 {
            let r = &entry.rule;
            if !r.kinds.is_empty() && !r.kinds.iter().any(|k| k == kind) {
                continue;
            }
            if kind == "sensitive"
                && (entry.content.is_some()
                    || r.min_characters.is_some()
                    || r.max_characters.is_some())
            {
                continue;
            }
            let mut uncertain = false;
            if r.min_characters.is_some() || r.max_characters.is_some() {
                let min = r.min_characters.unwrap_or(0) as usize;
                let max = r.max_characters.map_or(usize::MAX, |n| n as usize);
                if bytes < min || bytes.div_ceil(3) > max {
                    continue;
                }
                if body.is_none() {
                    uncertain = bytes.div_ceil(3) < min || bytes > max;
                } else {
                    let count =
                        *length.get_or_insert_with(|| body.unwrap_or("").encode_utf16().count());
                    if count < min || count > max {
                        continue;
                    }
                }
            }
            if let Some(pattern) = &entry.source {
                let mut outcome = PatternMatch::No;
                for value in sources {
                    if budget.spent() {
                        outcome = PatternMatch::Limited;
                        break;
                    }
                    match pattern.test(value, &mut budget) {
                        PatternMatch::Yes => {
                            outcome = PatternMatch::Yes;
                            break;
                        }
                        PatternMatch::Limited => outcome = PatternMatch::Limited,
                        PatternMatch::No => {}
                    }
                }
                match outcome {
                    PatternMatch::No => continue,
                    PatternMatch::Limited => uncertain = true,
                    PatternMatch::Yes => {}
                }
            }
            if let Some(pattern) = &entry.content {
                match body.map_or(PatternMatch::Limited, |text| {
                    pattern.test(text, &mut budget)
                }) {
                    PatternMatch::No => continue,
                    PatternMatch::Limited => uncertain = true,
                    PatternMatch::Yes => {}
                }
            }
            return if uncertain {
                Decision::Limited(&r.id)
            } else {
                Decision::Matched(&r.id)
            };
        }
        Decision::None
    }
}

use anyhow::Result;
use fancy_regex::RegexBuilder as FancyRegexBuilder;
use regex::RegexBuilder;

const MAX_PATTERN_BYTES: usize = 2048;

enum Pattern {
    Linear(regex::Regex),
    Advanced(fancy_regex::Regex),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PatternMatch {
    Yes,
    No,
    Limited,
}

impl Pattern {
    fn new(raw: &str, cs: bool) -> Result<Option<Self>> {
        // Reject blank patterns
        if raw.trim().is_empty() {
            return Ok(None);
        }
        // Reject patterns exceeding maximum length
        anyhow::ensure!(raw.len() <= MAX_PATTERN_BYTES, "正则表达式超过 2 KiB");

        // Compile linear regex first with bounded size limits
        let linear_builder = RegexBuilder::new(raw)
            .case_insensitive(!cs)
            .multi_line(true)
            .size_limit(1 << 20)
            .dfa_size_limit(1 << 20)
            .build();

        if let Ok(re) = linear_builder {
            return Ok(Some(Pattern::Linear(re)));
        }

        // If linear parser rejects a feature, try bounded fancy regex
        let fancy_builder = FancyRegexBuilder::new(raw)
            .case_insensitive(!cs)
            .multi_line(true)
            .backtrack_limit(2048)
            .delegate_size_limit(1 << 20)
            .delegate_dfa_size_limit(1 << 20)
            .build();

        match fancy_builder {
            Ok(re) => Ok(Some(Pattern::Advanced(re))),
            Err(e) => Err(e.into()),
        }
    }

    fn test(&self, text: &str, budget: &mut ScanBudget) -> PatternMatch {
        if text.len() > MAX_LINEAR_BYTES || budget.spent() {
            return PatternMatch::Limited;
        }
        match self {
            Pattern::Linear(re) => {
                // The automaton scans at most MAX_LINEAR_BYTES per evaluation.
                if re.is_match(text) {
                    PatternMatch::Yes
                } else {
                    PatternMatch::No
                }
            }
            Pattern::Advanced(re) => {
                // Advanced regex has runtime limits; large texts return Limited
                if text.len() > 16 * 1024 || budget.advanced == 0 {
                    return PatternMatch::Limited;
                }
                budget.advanced -= 1;
                match re.is_match(text) {
                    Ok(true) => PatternMatch::Yes,
                    Ok(false) => PatternMatch::No,
                    Err(_) => PatternMatch::Limited,
                }
            }
        }
    }
}

const MAX_LINEAR_BYTES: usize = 4 * 1024 * 1024;
struct ScanBudget {
    started: std::time::Instant,
    advanced: u8,
}
impl ScanBudget {
    fn new() -> Self {
        Self {
            started: std::time::Instant::now(),
            advanced: 4,
        }
    }
    fn spent(&self) -> bool {
        self.started.elapsed() >= std::time::Duration::from_millis(20)
    }
}

#[cfg(test)]
#[test]
fn a_small_vm_budget_marks_an_ordinary_failed_candidate() {
    let pattern = FancyRegexBuilder::new(r"^(cat|c)\1$")
        .backtrack_limit(0)
        .build()
        .unwrap();
    let start = std::time::Instant::now();
    assert!(matches!(
        Pattern::Advanced(pattern).test("catalog", &mut ScanBudget::new()),
        PatternMatch::Limited
    ));
    eprintln!("small VM budget returned in {:?}", start.elapsed());
}
