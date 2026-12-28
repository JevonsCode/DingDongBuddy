use anyhow::{Result, anyhow};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};
static COLLECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_-]+").expect("constant token pattern"));
static DIGEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[a-z0-9\u{4e00}-\u{9fff}]+").expect("constant token pattern"));
fn split(input: &str, pattern: &Regex) -> Vec<String> {
    let lower = input.to_lowercase();
    let mut seen = HashSet::new();
    pattern
        .find_iter(&lower)
        .map(|m| m.as_str())
        .filter(|s| s.encode_utf16().count() >= 2 && seen.insert(*s))
        .map(str::to_owned)
        .collect()
}
pub(super) fn digest_tokens(input: &str) -> Vec<String> {
    split(input, &DIGEST)
}
pub(super) fn collection_tokens(input: &str) -> Vec<String> {
    split(input, &COLLECTION)
}
pub(super) fn decoded(value: &str) -> Result<String> {
    let mut result = Vec::with_capacity(value.len());
    let mut bytes = value.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            result.push(b);
            continue;
        }
        let mut digit = || {
            bytes
                .next()
                .and_then(|d| char::from(d).to_digit(16))
                .ok_or_else(|| anyhow!("Invalid percent encoding"))
        };
        result.push((digit()? * 16 + digit()?) as u8);
    }
    Ok(String::from_utf8(result)?)
}
pub(super) fn normalized_alias(value: &str) -> Option<String> {
    let s = decoded(value).ok()?.trim().to_lowercase();
    (!s.is_empty()).then_some(s)
}
pub(super) fn record_aliases(tags: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    for tag in tags {
        if let Some(tag) = normalized_alias(tag)
            && let Some(name) = tag.strip_prefix("alias:")
            && !names.iter().any(|v| v == name)
        {
            names.push(name.to_owned());
        }
    }
    names
}
pub(super) fn unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter_map(|item| {
            let s = item.trim();
            (!s.is_empty() && seen.insert(s.to_lowercase())).then(|| s.to_owned())
        })
        .collect()
}
