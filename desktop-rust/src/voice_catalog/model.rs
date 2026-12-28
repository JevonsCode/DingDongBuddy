use regex::Regex;
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};
pub(super) const REPOSITORY: &str = "JevonsCode/dingdong-voices";
static LOGIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9-]{1,39}$").unwrap());
static ATTACHMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://(?:raw\.githubusercontent\.com/JevonsCode/dingdong-voices/[a-f0-9]{40}/audio/[A-Za-z0-9_-]+\.wav|github\.com/user-attachments/files/[0-9]+/[A-Za-z0-9_.-]+(?i:\.wav))$").unwrap()
});
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://[^\s<>\[\]\(\)]+").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^### (.+?)\s*$").unwrap());
pub(super) fn attachment_url(raw: &str) -> bool {
    ATTACHMENT.is_match(raw)
}
pub(crate) fn issue_number(input: &str, preview: bool) -> Option<u32> {
    let number = input
        .strip_prefix(if preview {
            "dingdong-dev://voice/"
        } else {
            "dingdong://voice/"
        })
        .or_else(|| input.strip_prefix("https://github.com/JevonsCode/dingdong-voices/issues/"))?;
    if number.starts_with('0') || !number.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    number
        .parse::<u32>()
        .ok()
        .filter(|v| (1..=2147483647).contains(v))
}
#[derive(Clone, Debug)]
pub(super) struct Voice {
    pub number: u32,
    pub title: String,
    pub description: String,
    pub author: String,
    pub license: String,
    pub source: String,
    pub meta: String,
    pub audio: String,
    pub issue: String,
    pub created: i64,
    pub likes: u64,
    pub dislikes: u64,
}
impl Voice {
    pub fn from_issue(issue: &Value) -> Option<Self> {
        if issue["state"] != "open" || issue.get("pull_request").is_some() {
            return None;
        }
        let n = issue["number"].as_u64()?;
        let issue_url = issue["html_url"].as_str()?;
        if !(1..=2147483647).contains(&n)
            || issue_url != format!("https://github.com/{REPOSITORY}/issues/{n}")
        {
            return None;
        }
        let title = issue["title"].as_str()?;
        let author = issue["user"]["login"].as_str()?;
        let body = issue["body"].as_str()?;
        if title.trim().is_empty()
            || title.encode_utf16().count() > 256
            || body.encode_utf16().count() > 65536
            || !LOGIN.is_match(author)
        {
            return None;
        }
        let mut fields = BTreeMap::<&str, String>::new();
        let mut field = None;
        for line in body.lines() {
            if let Some(caps) = HEADING.captures(line) {
                let key = caps.get(1)?.as_str();
                if fields.insert(key, String::new()).is_some() {
                    return None;
                }
                field = Some(key);
            } else if let Some(text) = field.and_then(|k| fields.get_mut(k)) {
                text.push_str(line);
                text.push('\n');
            }
        }
        let value = |key: &str, max: usize| {
            fields.get(key).map(|s| s.trim()).filter(|s| {
                !s.is_empty() && *s != "_No response_" && s.encode_utf16().count() <= max
            })
        };
        let description = value("Description", 2000)?;
        let license = value("License", 500)?;
        let source = value("Source", 2000)?;
        let rights = value("Rights confirmation", 65536)?;
        if !rights.to_ascii_lowercase().contains("- [x]") {
            return None;
        }
        let mut urls = LINK.find_iter(fields.get("Audio")?);
        let audio = urls.next()?.as_str();
        if urls.next().is_some() || !attachment_url(audio) {
            return None;
        }
        let display = title.strip_prefix("🕵🏻‍♀️[DOT]").unwrap_or(title).trim_start();
        let display = if display
            .get(..7)
            .is_some_and(|v| v.eq_ignore_ascii_case("[Voice]"))
        {
            display[7..].trim()
        } else {
            display.trim()
        };
        let created = chrono::DateTime::parse_from_rfc3339(issue["created_at"].as_str()?)
            .ok()?
            .timestamp();
        chrono::DateTime::parse_from_rfc3339(issue["updated_at"].as_str()?).ok()?;
        Some(Self {
            number: n as u32,
            title: if display.is_empty() {
                title.trim()
            } else {
                display
            }
            .into(),
            description: description.into(),
            author: author.into(),
            source: source.into(),
            license: license.into(),
            audio: audio.into(),
            issue: issue_url.into(),
            meta: serde_json::json!([title, description, audio, source, license, rights])
                .to_string(),
            created,
            likes: issue["reactions"]["+1"].as_u64().unwrap_or(0),
            dislikes: issue["reactions"]["-1"].as_u64().unwrap_or(0),
        })
    }
}
