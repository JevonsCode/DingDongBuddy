//! Installed x64 builds use the same interactive Inno Setup release as
//! a manual upgrade. Neither the metadata cache nor the feed supplies commands.
use super::{REPO, VERSION, Version, release_number};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::Duration,
};
mod native;
#[cfg(test)]
mod tests;

const LIMIT: u64 = 256 * 1024 * 1024;
const SUMS: &str = "SHA256SUMS.txt";

pub(crate) fn installed() -> bool {
    if cfg!(feature = "preview") || std::env::args_os().any(|a| a == "--profile") {
        return false;
    }
    std::env::current_exe().is_ok_and(|e| installed_in(&e))
}

fn installed_in(exe: &Path) -> bool {
    let Some(parent) = exe.parent() else {
        return false;
    };
    exe.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("DingDong.exe"))
        && ["unins000.exe", "unins000.dat"].iter().all(|name| {
            parent
                .join(name)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        })
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Target(String);
impl Target {
    pub(crate) fn new(v: &Version, beta: bool) -> Option<Self> {
        let version = release_number(&v.version)?;
        let current = release_number(VERSION)?;
        if version <= current
            || (!version.pre.is_empty() && !beta)
            || v.page != format!("{REPO}/tag/v{version}")
        {
            return None;
        }
        Some(Self(v.version.clone()))
    }
    fn file(&self) -> String {
        format!("DingDong-{}-windows-x64-Setup.exe", self.0)
    }
    fn url(&self, name: &str) -> String {
        format!("{REPO}/download/v{}/{name}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Progress {
    Preparing,
    Download(u64, Option<u64>),
    Verifying,
    Opening,
}

fn expected(data: &str, file: &str) -> Result<String> {
    let mut sums = data.lines().filter_map(|line| {
        let mut parts = line.split_ascii_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?;
        (name.strip_prefix('*').unwrap_or(name) == file).then_some((hash, parts.next()))
    });
    let (hash, tail) = sums.next().context("missing checksum")?;
    ensure!(
        sums.next().is_none()
            && tail.is_none()
            && hash.len() == 64
            && hash.bytes().all(|v| v.is_ascii_hexdigit()),
        "invalid checksum"
    );
    Ok(hash.to_ascii_lowercase())
}

fn redirect(location: &str) -> Result<url::Url> {
    let next = url::Url::parse(location)?;
    ensure!(
        next.scheme() == "https"
            && next.host_str() == Some("release-assets.githubusercontent.com")
            && next.port().is_none()
            && next.username().is_empty()
            && next.password().is_none()
            && next.fragment().is_none()
            && next.path().starts_with("/github-production-release-asset/"),
        "invalid redirect"
    );
    Ok(next)
}

fn get(
    raw: &str,
    cap: u64,
    mut active: impl FnMut() -> Result<()>,
) -> Result<(ureq::Body, Option<u64>)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(240)))
        .timeout_connect(Some(Duration::from_secs(12)))
        .timeout_recv_body(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut url = url::Url::parse(raw)?;
    for _ in 0..3 {
        active()?;
        let r = agent
            .get(url.as_str())
            .header("User-Agent", "DingDongBuddy-Updates")
            .header("Accept-Encoding", "identity")
            .call()?;
        if matches!(r.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            url = redirect(
                r.headers()
                    .get("Location")
                    .context("missing redirect")?
                    .to_str()?,
            )?;
            continue;
        }
        ensure!(r.status().as_u16() == 200, "download unavailable");
        let size = r
            .headers()
            .get("Content-Length")
            .map(|n| n.to_str()?.parse::<u64>().map_err(anyhow::Error::from))
            .transpose()?;
        ensure!(size.is_none_or(|n| (1..=cap).contains(&n)), "invalid size");
        return Ok((r.into_body(), size));
    }
    anyhow::bail!("redirect limit")
}

// The guards outlive the read-back and the handoff. Drop files and directory
// handles before TempDir so cancellation and errors also remove partial data.
pub(crate) struct Ready {
    _file: fs::File,
    _guards: Vec<fs::File>,
    dir: tempfile::TempDir,
    file: String,
}
impl Ready {
    pub(crate) fn open(self) -> Result<()> {
        ensure!(installed(), "not installed");
        native::open(&self.dir.path().join(&self.file))
    }
}

fn copy_verified(
    mut input: impl Read,
    mut out: impl Write,
    size: Option<u64>,
    digest: &str,
    progress: &mut impl FnMut(Progress) -> Result<()>,
) -> Result<()> {
    let mut buf = [0; 65536];
    let mut hash = Sha256::new();
    let mut last = None;
    let mut total = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(
            total <= size.unwrap_or(LIMIT).min(LIMIT),
            "download too large"
        );
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        let bucket = size.map_or(total / 524288, |n| total * 100 / n.max(1));
        if last != Some(bucket) {
            progress(Progress::Download(total, size))?;
            last = Some(bucket);
        }
    }
    ensure!(
        total != 0 && size.is_none_or(|n| n == total) && format!("{:x}", hash.finalize()) == digest,
        "checksum mismatch"
    );
    Ok(())
}

fn stage(
    target: &Target,
    source: impl Read,
    size: Option<u64>,
    digest: &str,
    mut progress: impl FnMut(Progress) -> Result<()>,
    check: impl FnOnce(&Path, &str) -> Result<()>,
) -> Result<Ready> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
    let dir = tempfile::Builder::new()
        .prefix("DingDong-update-")
        .tempdir()?;
    let guards = crate::skill_packages::pin_config_directory(dir.path())?;
    let file = target.file();
    let path = dir.path().join(&file);
    let mut out = fs::File::create_new(&path)?;
    copy_verified(source, &mut out, size, digest, &mut progress)?;
    out.sync_all()?;
    drop(out);
    progress(Progress::Verifying)?;
    check(&path, &target.url(&file))?;
    let mut pinned = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)?;
    ensure!(pinned.metadata()?.is_file(), "invalid file");
    progress(Progress::Verifying)?;
    copy_verified(&mut pinned, std::io::sink(), size, digest, &mut |_| {
        progress(Progress::Verifying)
    })?;
    Ok(Ready {
        _file: pinned,
        _guards: guards,
        dir,
        file,
    })
}

pub(crate) fn prepare(
    target: &Target,
    mut progress: impl FnMut(Progress) -> Result<()>,
) -> Result<Ready> {
    let (mut sums, _) = get(&target.url(SUMS), 65536, || progress(Progress::Preparing))?;
    progress(Progress::Preparing)?;
    let digest = expected(
        &sums.with_config().limit(65536).read_to_string()?,
        &target.file(),
    )?;
    let (mut source, size) = get(&target.url(&target.file()), LIMIT, || {
        progress(Progress::Download(0, None))
    })?;
    progress(Progress::Download(0, None))?;
    stage(
        target,
        source.as_reader(),
        size,
        &digest,
        progress,
        native::check,
    )
}
