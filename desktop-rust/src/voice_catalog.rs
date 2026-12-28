mod model;
#[cfg(test)]
mod tests;
mod view;
use crate::store::reminder_audio;
use anyhow::{Context, Result, bail, ensure};
pub(crate) use model::issue_number;
use model::{REPOSITORY, Voice, attachment_url};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::{io::Read, time::Duration};
pub(crate) use view::VoiceCatalog;
pub(crate) fn sound_key(key: &str) -> Option<(u32, &str)> {
    let (id, digest) = key.strip_prefix("voice-")?.split_once('-')?;
    let number = issue_number(&format!("dingdong://voice/{id}"), false)?;
    (digest.len() == 64
        && digest
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
    .then_some((number, digest))
}
fn allowed_redirect(url: &url::Url) -> bool {
    use regex::Regex;
    use std::sync::LazyLock;
    static S3: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/[0-9]+/[A-Za-z0-9_./-]+$").unwrap());
    static OBJECT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^/github-production-repository-file-5c1aeb/[0-9]+/[0-9]+$").unwrap()
    });
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.port().is_none()
        && (attachment_url(url.as_str())
            || match url.host_str() {
                Some("github-production-user-asset-6210df.s3.amazonaws.com") => {
                    S3.is_match(url.path())
                }
                Some("objects.githubusercontent.com") => OBJECT.is_match(url.path()),
                _ => false,
            })
}
fn download(raw: &str, cap: usize, audio: bool) -> Result<Vec<u8>> {
    let mut url = url::Url::parse(raw)?;
    ensure!(
        if audio {
            attachment_url(raw)
        } else {
            raw.starts_with(&format!("https://api.github.com/repos/{REPOSITORY}/issues"))
        },
        "无效的语音目录请求"
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    for _ in 0..4 {
        let mut response = agent
            .get(url.as_str())
            .header("User-Agent", "DingDongBuddy-Voices")
            .header(
                "Accept",
                if audio {
                    "audio/wav, application/octet-stream"
                } else {
                    "application/vnd.github+json"
                },
            )
            .call()
            .map_err(|_| anyhow::anyhow!("无法连接公共语音目录"))?;
        let status = response.status().as_u16();
        if [301, 302, 303, 307, 308].contains(&status) {
            ensure!(audio, "目录返回了意外的重定向");
            let location = response
                .headers()
                .get("Location")
                .and_then(|v| v.to_str().ok())
                .context("音频地址无效")?;
            let next = url.join(location)?;
            ensure!(allowed_redirect(&next), "语音附件的下载地址无效");
            url = next;
            continue;
        }
        ensure!(
            status != 403 && status != 429,
            "GitHub 请求额度已用完，请稍后重试"
        );
        ensure!(status == 200, "语音目录请求失败（{status}）");
        let mut bytes = vec![];
        response
            .body_mut()
            .as_reader()
            .take(cap as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= cap, "语音目录回复超过大小限制");
        return Ok(bytes);
    }
    bail!("语音下载跳转次数过多")
}
fn page(n: u8) -> Result<(Vec<Voice>, bool)> {
    ensure!((1..=10).contains(&n), "语音目录已到页数上限");
    let url = format!(
        "https://api.github.com/repos/{REPOSITORY}/issues?state=open&per_page=100&sort=created&direction=desc&page={n}"
    );
    let issues: Vec<Value> = serde_json::from_slice(&download(&url, 4 * 1024 * 1024, false)?)?;
    let more = n < 10 && issues.len() == 100;
    Ok((issues.iter().filter_map(Voice::from_issue).collect(), more))
}
fn find(n: u32) -> Result<Voice> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/issues/{n}");
    let v: Value = serde_json::from_slice(&download(&url, 128 * 1024, false)?)?;
    Voice::from_issue(&v)
        .filter(|v| v.number == n)
        .context("这条公共语音已下架或格式无效")
}
fn checked_audio(
    voice: &Voice,
    lookup: impl Fn(u32) -> Result<Voice>,
    read: impl Fn(&str) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    ensure!(
        lookup(voice.number)?.meta == voice.meta,
        "语音信息已更改，请刷新目录"
    );
    let wav = read(&voice.audio)?;
    reminder_audio::validate_wav(&wav, true)?;
    ensure!(
        lookup(voice.number)?.meta == voice.meta,
        "下载期间语音信息已更改，请刷新目录"
    );
    Ok(wav)
}
fn acquire(voice: &Voice) -> Result<Vec<u8>> {
    checked_audio(voice, find, |url| download(url, 5 * 1024 * 1024, true))
}
fn install(dir: &Path, voice: &Voice, bytes: &[u8]) -> Result<()> {
    let digest = format!("{:x}", Sha256::digest(bytes));
    let meta = json!({"sourceIssue":voice.issue,"sourceAuthor":voice.author,"sourceLicense":voice.license,"sourceAttribution":voice.source,
            "audioSha256":digest,"metadataSha256":format!("{:x}",Sha256::digest(voice.meta.as_bytes()))});
    let mut db = rusqlite::Connection::open_with_flags(
        dir.join("dingdong.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    db.busy_timeout(Duration::from_secs(4))?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let others:i64=tx.query_row("SELECT (SELECT count(*) FROM reminder_audio)+(SELECT count(*) FROM voice_subscriptions WHERE subscribed=1 AND issue!=?)",[voice.number],|r|r.get(0))?;
    ensure!(others < 64, "声音库已满（最多 64 个）。");
    tx.execute(
        "UPDATE voice_subscriptions SET subscribed=0 WHERE issue=?",
        [voice.number],
    )?;
    store_subscription(&tx, dir, voice.number, &voice.title, &meta, bytes)?;
    tx.commit()?;
    Ok(())
}
pub(crate) fn store_subscription(
    db: &rusqlite::Connection,
    dir: &Path,
    issue: u32,
    name: &str,
    meta: &Value,
    bytes: &[u8],
) -> Result<std::path::PathBuf> {
    reminder_audio::validate_wav(bytes, true)?;
    let digest = format!("{:x}", Sha256::digest(bytes));
    ensure!(meta["audioSha256"] == digest && issue > 0, "旧语音校验失败");
    let key = format!("voice-{issue}-{digest}");
    let filename = format!("{key}.wav");
    reminder_audio::save_bytes(dir, &filename, bytes)?;
    let mut utf16 = 0;
    let name = name
        .chars()
        .take_while(|c| {
            utf16 += c.len_utf16();
            utf16 <= 64
        })
        .collect::<String>();
    db.execute("INSERT INTO voice_subscriptions(sound_key,issue,name,bytes,metadata) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(sound_key) DO UPDATE SET name=excluded.name,metadata=excluded.metadata,subscribed=1",
        rusqlite::params![key,issue,name,bytes.len() as i64,meta.to_string()])?;
    Ok(dir.join("sounds").join(filename))
}
