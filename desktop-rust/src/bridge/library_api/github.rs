use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::Duration,
};
use url::Url;
const MAX_TOTAL_BYTES: u64 = 25 * 1024 * 1024;
const MAX_FILES: usize = 600;
const MAX_DEPTH: usize = 32;
const MAX_LISTING_BYTES: u64 = 4 * 1024 * 1024;

struct Location {
    owner: String,
    repo: String,
    rev: Option<String>,
    folder: Vec<String>,
}
fn part(text: &str) -> Result<String> {
    let value = super::decode(text);
    ensure!(
        !value.is_empty()
            && value != "."
            && value != ".."
            && !value.contains(['/', '\\', ':', '\0']),
        "Invalid GitHub path"
    );
    Ok(value)
}
fn parse(url: &Url) -> Result<Location> {
    ensure!(
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Invalid GitHub Skill URL"
    );
    let parts = url
        .path_segments()
        .context("Invalid GitHub path")?
        .filter(|p| !p.is_empty())
        .map(part)
        .collect::<Result<Vec<_>>>()?;
    ensure!(parts.len() >= 2, "Invalid GitHub repository");
    let owner = parts[0].clone();
    let repo = parts[1]
        .strip_suffix(".git")
        .unwrap_or(&parts[1])
        .to_owned();
    ensure!(
        [&owner, &repo].iter().all(|s| !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))),
        "Invalid GitHub repository"
    );
    let last_skill = parts
        .last()
        .is_some_and(|s| s.eq_ignore_ascii_case("skill.md"));
    let (rev, folder) = match url.host_str() {
        Some("github.com") if parts.len() == 2 => (None, vec![]),
        Some("github.com") if parts.len() >= 4 && parts[2] == "tree" => {
            (Some(parts[3].clone()), parts[4..].to_vec())
        }
        Some("github.com") if parts.len() >= 5 && parts[2] == "blob" && last_skill => {
            (Some(parts[3].clone()), parts[4..parts.len() - 1].to_vec())
        }
        Some("raw.githubusercontent.com") if parts.len() >= 4 && last_skill => {
            (Some(parts[2].clone()), parts[3..parts.len() - 1].to_vec())
        }
        _ => anyhow::bail!("Online Skills must use a GitHub repository, folder, or SKILL.md link"),
    };
    Ok(Location {
        owner,
        repo,
        rev,
        folder,
    })
}
pub(super) fn identity(url: &Url) -> Result<String> {
    let p = parse(url)?;
    Ok(format!(
        "github://{}/{}/{}",
        p.owner.to_ascii_lowercase(),
        p.repo.to_ascii_lowercase(),
        p.folder.join("/")
    ))
}
/// Imported metadata is untrusted. Accept only simple GitHub URLs that
/// the update dialog can show in full and the installer can consume verbatim.
/// Check raw segments before URL parsing can collapse dot segments.
pub(crate) fn historical_source(raw: &str) -> Option<&str> {
    let path = raw
        .strip_prefix("https://github.com/")
        .or_else(|| raw.strip_prefix("https://raw.githubusercontent.com/"))?;
    if raw.len() > 192
        || path.split('/').any(|part| {
            part.is_empty()
                || part.len() > 64
                || part.starts_with('.')
                || part.ends_with('.')
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
                || ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "sk-"]
                    .iter()
                    .any(|prefix| part.starts_with(prefix))
        })
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    identity(&url).ok()?;
    Some(raw)
}

/// Check repository identity inside the restore transaction. Do not resolve
/// any paths or contact any servers while looking for duplicate sources.
pub(crate) fn verify_history_source(db: &rusqlite::Connection, id: &str, raw: &str) -> Result<()> {
    let key = identity(&Url::parse(
        historical_source(raw).context("无效的 Skill 更新地址")?,
    )?)?;
    let mut stmt = db.prepare_cached("SELECT json_extract(m.document,'$.updateURL') FROM items i JOIN item_meta m USING(section,id)
        WHERE i.section='library' AND i.kind='skill' AND i.id<>?1 AND json_type(m.document,'$.updateURL')='text'")?;
    let mut rows = stmt.query([id])?;
    while let Some(row) = rows.next()? {
        let candidate = row.get_ref(0)?.as_str()?;
        ensure!(
            Url::parse(candidate.trim())
                .ok()
                .and_then(|u| identity(&u).ok())
                .as_ref()
                != Some(&key),
            "此更新地址已关联其他 Skill，未恢复。"
        );
    }
    Ok(())
}

fn git_segment(name: &str) -> Result<()> {
    crate::skill_packages::valid_relative(name)?;
    ensure!(
        !name.contains(['/', '\\', ':'])
            && !name.ends_with(['.', ' '])
            && !name.eq_ignore_ascii_case(".git"),
        "Invalid GitHub package filename"
    );
    Ok(())
}
fn download_using(
    source: &Url,
    stage: &Path,
    mut get: impl FnMut(&Url, usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let p = parse(source)?;
    let _pins = crate::skill_packages::pin_selected_directory(stage)?;
    ensure!(
        fs::read_dir(stage)?.next().is_none(),
        "Skill stage must be empty"
    );
    let mut stack = vec![(p.folder.clone(), stage.to_owned())];
    let mut files = 0;
    let mut bytes = 0usize;
    let mut dirs = 0;
    while let Some((parts, dest)) = stack.pop() {
        dirs += 1;
        ensure!(
            dirs <= 1000 && parts.len() - p.folder.len() <= MAX_DEPTH,
            "Skill package contains too many directories"
        );
        let mut url = Url::parse("https://api.github.com/")?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| anyhow::anyhow!("GitHub URL invalid"))?;
            path.clear()
                .extend(["repos", &p.owner, &p.repo, "contents"]);
            path.extend(&parts);
        }
        if let Some(rev) = &p.rev {
            url.query_pairs_mut().append_pair("ref", rev);
        }
        let list: Vec<Value> = serde_json::from_slice(&get(&url, MAX_LISTING_BYTES as usize)?)?;
        for entry in list {
            let name = entry["name"]
                .as_str()
                .context("Invalid GitHub directory entry")?;
            git_segment(name)?;
            let path = dest.join(name);
            match entry["type"].as_str() {
                Some("dir") => {
                    fs::create_dir(&path)?;
                    let mut next = parts.clone();
                    next.push(name.into());
                    stack.push((next, path));
                }
                Some("file")
                    if entry["submodule_git_url"].is_null() && entry["target"].is_null() =>
                {
                    files += 1;
                    ensure!(files <= MAX_FILES, "Skill package contains too many files");
                    let link = Url::parse(
                        entry["download_url"]
                            .as_str()
                            .context("GitHub raw download unavailable")?,
                    )?;
                    ensure!(
                        link.scheme() == "https"
                            && link.host_str() == Some("raw.githubusercontent.com")
                            && link.port().is_none()
                            && link.username().is_empty()
                            && link.password().is_none()
                            && link.query().is_none()
                            && link.fragment().is_none(),
                        "Invalid GitHub download URL"
                    );
                    let remote = link
                        .path_segments()
                        .context("Invalid GitHub raw path")?
                        .map(part)
                        .collect::<Result<Vec<_>>>()?;
                    ensure!(
                        remote.len() == parts.len() + 4
                            && remote[0].eq_ignore_ascii_case(&p.owner)
                            && remote[1].eq_ignore_ascii_case(&p.repo)
                            && remote[3..remote.len() - 1] == parts
                            && remote.last().is_some_and(|s| s == name),
                        "GitHub file is outside selected directory"
                    );
                    let data = get(&link, (MAX_TOTAL_BYTES as usize).saturating_sub(bytes))?;
                    bytes += data.len();
                    ensure!(
                        bytes <= MAX_TOTAL_BYTES as usize,
                        "Skill package exceeds 25 MB"
                    );
                    let mut file = fs::File::create_new(path)?;
                    file.write_all(&data)?;
                }
                _ => anyhow::bail!("Skill packages with links or submodules are unsupported"),
            }
        }
    }
    ensure!(
        stage.join("SKILL.md").is_file(),
        "Selected GitHub directory does not contain SKILL.md"
    );
    Ok(())
}
pub(super) fn download(source: &Url, stage: &Path) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(35)))
        .build()
        .into();
    download_using(source, stage, |url, budget| {
        let mut response = agent
            .get(url.as_str())
            .header("User-Agent", "DingDong")
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(|_| anyhow::anyhow!("GitHub content is unavailable"))?;
        ensure!(
            response.status().is_success(),
            "GitHub content is unavailable"
        );
        let mut bytes = vec![];
        response
            .body_mut()
            .as_reader()
            .take(budget as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= budget,
            "GitHub response exceeds allowed size"
        );
        Ok(bytes)
    })
}
#[test]
fn imported_updates_require_a_visible_unambiguous_github_location() {
    for candidate in [
        "https://github.com/org/repo",
        "https://github.com/org/repo/tree/v2.0/path",
        "https://github.com/org/repo/blob/main/pkg/SKILL.md",
        "https://raw.githubusercontent.com/org/repo/main/pkg/SKILL.md",
    ] {
        assert_eq!(historical_source(candidate), Some(candidate));
    }
    for candidate in [
        "file:///qa/skill",
        "https://example.invalid/org/repo",
        "http://github.com/org/repo",
        "https://github.com:443/org/repo",
        "https://github.com/org//repo",
        "https://guest@github.com/org/repo",
        "https://github.com/org/repo/tree/main/../other",
        "https://github.com/org/repo/tree/main/%2F",
        "https://github.com/org/repo?query",
        "https://github.com/org/repo#fragment",
        "https://github.com/org/repo/tree/main/ghp_example",
        "https://github.com/org/repo/tree/main/.git",
        "https://github.com/org/repo/blob/main/unrelated.txt",
    ] {
        assert_eq!(historical_source(candidate), None);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn contents_api_keeps_nested_binary_files_and_rejects_out_of_tree_files() -> Result<()> {
        let url = Url::parse("https://github.com/example/repo/tree/main/skills/one")?;
        let temp = tempfile::tempdir()?;
        let file = |name: &str, dir: &str| json!({"type":"file","name":name,"download_url":format!("https://raw.githubusercontent.com/example/repo/main/skills/one/{dir}{name}")});
        download_using(&url, temp.path(), |url, _| {
            Ok(match url.host_str() {
                Some("api.github.com") if url.path().ends_with("/assets") => {
                    serde_json::to_vec(&json!([file("icon.bin", "assets/")]))?
                }
                Some("api.github.com") => serde_json::to_vec(
                    &json!([file("SKILL.md",""),{"type":"dir","name":"assets"}]),
                )?,
                Some("raw.githubusercontent.com") => vec![0, 1, 255],
                _ => unreachable!(),
            })
        })?;
        assert_eq!(fs::read(temp.path().join("assets/icon.bin"))?, [0, 1, 255]);
        let other = tempfile::tempdir()?;
        assert!(download_using(&url,other.path(),|_,_|Ok(serde_json::to_vec(&json!([{"type":"file","name":"x","download_url":"https://raw.githubusercontent.com/other/repo/main/x"}]))?)).is_err());
        assert_eq!(
            identity(&url)?,
            identity(&Url::parse(
                "https://raw.githubusercontent.com/example/repo/v2/skills/one/SKILL.md"
            )?)?
        );
        Ok(())
    }
}
