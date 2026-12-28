use regex::RegexSet;
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;

const PRIVATE_TITLES: [&str; 6] = [
    "DingDong 配对链接",
    "私钥",
    "AWS 密钥",
    "GitHub 令牌",
    "API 密钥或令牌",
    "API 密钥或令牌",
];
static PRIVATE_TEXT: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        r"(?:^|#)pair=[A-Za-z0-9_-]{40,}$",
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
        r"(?-u:\b)AKIA[0-9A-Z]{16}(?-u:\b)",
        r"(?-u:\b)gh[pousr]_[A-Za-z0-9_]{24,}(?-u:\b)",
        r"(?-u:\b)sk-[A-Za-z0-9_-]{20,}(?-u:\b)",
        r"(?i)(?-u:\b)(api[_-]?key|secret|token|password|passwd|pwd|authorization|bearer)(?-u:\b)\s*[:=]\s*\S{8,}",
    ]).expect("built-in clipboard patterns")
});

pub(crate) fn private_card_label(title: &str) -> &str {
    if PRIVATE_TITLES.contains(&title) {
        title
    } else {
        "敏感内容"
    }
}

pub fn private_title(text: &str) -> Option<&'static str> {
    PRIVATE_TEXT
        .matches(text.trim())
        .iter()
        .next()
        .map(|i| PRIVATE_TITLES[i])
}

pub fn classify(value: &str) -> &'static str {
    let s = value.trim();
    if private_title(s).is_some() {
        return "sensitive";
    }
    if (s.starts_with('{') || s.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(s).is_ok()
    {
        return "json";
    }
    if let Some(authority) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        && !s.contains(char::is_whitespace)
        && !authority
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .is_empty()
    {
        return "url";
    }
    if !s.contains(char::is_whitespace)
        && s.split_once('@')
            .is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.contains('@'))
    {
        return "email";
    }
    if s.split_whitespace()
        .next()
        .is_some_and(|v| ["git", "cargo", "npm", "flutter", "python", "pnpm"].contains(&v))
    {
        return "command";
    }
    let bytes = s.as_bytes();
    if s.starts_with(['/', '~'])
        || s.starts_with(r"\\")
        || bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && b"/\\".contains(&bytes[2])
    {
        return "path";
    }
    if s.lines().count() > 1 && (s.lines().any(|l| l.starts_with("    ")) || s.contains("{\n")) {
        return "code";
    }
    "text"
}
pub fn title(value: &str) -> String {
    if let Some(safe) = private_title(value) {
        return safe.into();
    }
    let first = value
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("");
    let mut g = first.graphemes(true);
    let mut result: String = g.by_ref().take(60).collect();
    if g.next().is_some() {
        result.push('…');
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_text_is_classified_before_urls_codes_and_titles() {
        for text in [
            format!("https://example.invalid/app/#pair={}", "x".repeat(40)),
            "-----BEGIN EXAMPLE PRIVATE KEY-----".into(),
            format!("AKIA{}", "Z".repeat(16)),
            format!("ghp_{}", "a".repeat(24)),
            format!("sk-{}", "0".repeat(20)),
            "这是 API_KEY=synthetic_case_12345".into(),
        ] {
            assert_eq!(classify(&text), "sensitive");
            assert!(!title(&text).contains(&text));
        }
        for plain in ["password: short", "pair=abcd", "access_token explanation"] {
            assert!(private_title(plain).is_none());
        }
    }
    #[test]
    fn types_and_titles() {
        assert_eq!(classify("2026"), "text");
        assert_eq!(classify("https://example.com/"), "url");
        assert_eq!(classify("https:///"), "text");
        assert_eq!(classify("{\"色\":1}"), "json");
        assert_eq!(classify("cargo build"), "command");
        assert_eq!(title("\n 界面\n内容"), "界面");
        assert_eq!(title(&"家".repeat(61)).graphemes(true).count(), 61);
    }
}
