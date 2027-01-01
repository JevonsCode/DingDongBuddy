use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cmp::Ordering, time::Duration};
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod windows_update;
const REPO: &str = "https://github.com/JevonsCode/DingDongBuddy/releases";

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const BETA: &str = "dingdong.updates.allowBeta";
pub(crate) const CONSENT: &str = "dingdong.telemetry.lifecycleConsent";
pub(crate) const WEBSITE: &str = "https://xn--8ovp9s.xn--m8txu.com/DingDongBuddy/";
pub(crate) const PAGE: &str = "https://github.com/JevonsCode/DingDongBuddy/releases/latest";
pub(crate) const BUG: &str =
    "https://github.com/JevonsCode/DingDongBuddy/issues/new?template=bug-report.yml";
pub(crate) const FEATURE: &str =
    "https://github.com/JevonsCode/DingDongBuddy/issues/new?template=feature-request.yml";
const SOURCES: [&str; 4] = [
    "https://dingdong.xn--m8txu.com/dingdong-release.json",
    "https://xn--8ovp9s.xn--m8txu.com/DingDongBuddy/dingdong-release.json",
    "https://jevonscode.github.io/DingDongBuddy/dingdong-release.json",
    "https://raw.githubusercontent.com/JevonsCode/DingDongBuddy/main/docs/dingdong-release.json",
];
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Version {
    pub version: String,
    pub page: String,
    pub notes: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Feed {
    pub stable: Version,
    pub beta: Option<Version>,
    pub website: String,
}
fn parts(s: &str) -> (Vec<u64>, Vec<&str>) {
    let version = s
        .trim()
        .trim_start_matches(['v', 'V'])
        .split('+')
        .next()
        .unwrap_or("");
    let (core, suffix) = version.split_once('-').unwrap_or((version, ""));
    let core = core
        .split('.')
        .map(|s| {
            s[..s.bytes().take_while(u8::is_ascii_digit).count()]
                .parse()
                .unwrap_or(0)
        })
        .collect();
    (
        core,
        if suffix.is_empty() {
            vec![]
        } else {
            suffix.split('.').collect()
        },
    )
}
fn identifier(a: &str, b: &str) -> Ordering {
    match (
        a.bytes().all(|v| v.is_ascii_digit()),
        b.bytes().all(|v| v.is_ascii_digit()),
    ) {
        (true, true) => {
            let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
            a.len().cmp(&b.len()).then(a.cmp(b))
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}
pub(crate) fn compare(a: &str, b: &str) -> Ordering {
    let (left, lpre) = parts(a);
    let (right, rpre) = parts(b);
    for i in 0..left.len().max(right.len()) {
        let d = left.get(i).unwrap_or(&0).cmp(right.get(i).unwrap_or(&0));
        if d != Ordering::Equal {
            return d;
        }
    }
    let stable = lpre.is_empty().cmp(&rpre.is_empty());
    if stable != Ordering::Equal {
        return stable;
    }
    for (a, b) in lpre.iter().zip(&rpre) {
        let d = identifier(a, b);
        if d != Ordering::Equal {
            return d;
        }
    }
    lpre.len().cmp(&rpre.len())
}
impl Feed {
    pub(crate) fn target(&self, beta: bool) -> &Version {
        self.beta
            .as_ref()
            .filter(|v| beta && compare(&v.version, &self.stable.version).is_gt())
            .unwrap_or(&self.stable)
    }
}
pub(crate) fn cached(text: &str) -> Option<Feed> {
    if text.len() > 2 * 1024 * 1024 {
        return None;
    }
    let feed: Feed = serde_json::from_str(text).ok()?;
    for raw in [
        Some(&feed.website),
        Some(&feed.stable.page),
        feed.beta.as_ref().map(|v| &v.page),
    ]
    .into_iter()
    .flatten()
    {
        web_link(&Value::String(raw.clone())).ok()?;
    }
    Some(feed)
}
fn web_link(value: &Value) -> Result<String> {
    let raw = value.as_str().context("版本元数据缺少页面链接")?;
    let url = url::Url::parse(raw)?;
    ensure!(
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "发布链接无效"
    );
    Ok(url.into())
}
fn version(raw: &Value, language: &str) -> Result<Version> {
    let version = raw["latestVersion"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .context("缺少发布版本")?
        .to_owned();
    let notes = raw["notesByLanguage"]
        .get(language)
        .or_else(|| {
            raw["notesByLanguage"].get(language.split(['-', '_']).next().unwrap_or(language))
        })
        .unwrap_or(&raw["notes"]);
    Ok(Version {
        version,
        page: web_link(&raw["releasePage"])?,
        notes: notes
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
    })
}
pub(crate) fn decode(raw: &Value, language: &str) -> Result<Feed> {
    ensure!(
        raw["app"]
            .as_str()
            .is_some_and(|app| app.eq_ignore_ascii_case("dingdong")),
        "更新源与 DingDong 不匹配"
    );
    Ok(Feed {
        stable: version(raw, language)?,
        beta: version(&raw["beta"], language).ok(),
        website: web_link(&raw["website"])?,
    })
}
fn release_number(raw: &str) -> Option<semver::Version> {
    if raw.len() > 64 {
        return None;
    }
    let version = semver::Version::parse(raw).ok()?;
    if !version.build.is_empty() {
        return None;
    }
    if !version.pre.is_empty() {
        let n = version.pre.as_str().strip_prefix("beta.")?;
        if !n.bytes().all(|c| c.is_ascii_digit()) || n.parse::<u32>().ok()? == 0 {
            return None;
        }
    }
    Some(version)
}

// The stable channel is published separately. Only consult GitHub for an
// explicitly enabled beta channel; never interpret links in release notes.
fn atom_beta(raw: &str) -> Result<Option<Version>> {
    let doc = roxmltree::Document::parse(raw)?;
    let root = doc.root_element();
    const ATOM: &str = "http://www.w3.org/2005/Atom";
    ensure!(root.has_tag_name((ATOM, "feed")), "invalid feed");
    let prefix = format!("{REPO}/tag/v");
    Ok(root
        .children()
        .filter(|n| n.has_tag_name((ATOM, "entry")))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name((ATOM, "link")) && n.attribute("rel") == Some("alternate"))
        .filter_map(|n| {
            let link = n.attribute("href")?;
            let raw = link.strip_prefix(&prefix)?;
            let v = release_number(raw)?;
            (!v.pre.is_empty()).then(|| {
                (
                    v,
                    Version {
                        version: raw.into(),
                        page: link.into(),
                        notes: vec![],
                    },
                )
            })
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, v)| v))
}

fn github_beta() -> Result<Option<Version>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(0)
        .build()
        .into();
    let mut reply = agent
        .get(format!("{REPO}.atom"))
        .header("User-Agent", "DingDongBuddy-Updates")
        .call()?;
    ensure!(reply.status().as_u16() == 200, "invalid feed");
    atom_beta(
        &reply
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_string()?,
    )
}

pub(crate) fn fetch(language: &str, include_beta: bool) -> Result<Feed> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .max_redirects(3)
        .build()
        .into();
    for source in SOURCES {
        let result = (|| -> Result<Feed> {
            let mut response = agent
                .get(source)
                .header("Accept", "application/json")
                .call()?;
            decode(
                &response
                    .body_mut()
                    .with_config()
                    .limit(1024 * 1024)
                    .read_json()?,
                language,
            )
        })();
        if let Ok(mut feed) = result {
            if include_beta {
                match github_beta() {
                    Ok(Some(v))
                        if feed
                            .beta
                            .as_ref()
                            .is_none_or(|b| compare(&b.version, &v.version).is_lt()) =>
                    {
                        feed.beta = Some(v)
                    }
                    Err(_) if feed.beta.is_none() => {
                        anyhow::bail!(crate::locale::ui("暂时无法检查测试版，请稍后重试。"))
                    }
                    _ => {}
                }
            }
            return Ok(feed);
        }
    }
    anyhow::bail!(crate::locale::ui("暂时无法获取版本信息，请稍后重试。"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channel_selection_and_short_versions_match_old_desktop() {
        let source = serde_json::json!({"app":"DingDong","latestVersion":"1.2","releasePage":PAGE,"website":WEBSITE,"notes":["english"],"notesByLanguage":{"zh":["中文说明"]},"beta":{"latestVersion":"1.3-beta.11","releasePage":PAGE}});
        assert_eq!(compare("v1.2", "1.2.0+9"), Ordering::Equal);
        assert!(compare("1.3-beta.2", "1.3-beta.11").is_lt());
        let f = decode(&source, "zh-CN").unwrap();
        assert_eq!(f.target(false).notes, ["中文说明"]);
        assert_eq!(f.target(true).version, "1.3-beta.11");
        let mut invalid = source;
        invalid["beta"]["releasePage"] = serde_json::json!("file:///bad");
        assert!(decode(&invalid, "en").unwrap().beta.is_none());
    }
}
