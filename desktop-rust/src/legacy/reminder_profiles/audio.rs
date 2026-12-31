use anyhow::{Context, ensure};
use std::path::Path;

pub(super) fn managed_name<'a>(old: &'a str, selected: &Path) -> anyhow::Result<(&'a str, bool)> {
    ensure!(
        old.trim() == old && !old.is_empty() && old.encode_utf16().count() <= 4096,
        "旧铃声路径无效"
    );
    let normalized = old.replace('\\', "/");
    let bytes = normalized.as_bytes();
    let drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/';
    let unix = old.starts_with('/') && !normalized.starts_with("//");
    let body = if drive {
        &normalized[3..]
    } else if unix {
        &normalized[1..]
    } else {
        &normalized[..]
    };
    let parts = body.split('/');
    ensure!(
        !parts.clone().any(|p| p.is_empty()
            || p == "."
            || p == ".."
            || p.contains(':')
            || p.chars().any(char::is_control)),
        "旧铃声路径无效"
    );
    if !drive && !unix {
        ensure!(parts.count() == 2, "旧铃声相对路径无效");
    }
    let mut parts = old.rsplit(['/', '\\']);
    let name = parts.next().context("旧铃声路径无效")?;
    ensure!(parts.next() == Some("Reminder Sounds"), "旧铃声目录无效");
    let digest = name.strip_suffix(".wav").context("铃声文件名无效")?;
    ensure!(
        crate::voice_catalog::sound_key(digest).is_some()
            || digest.len() == 64
                && digest
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "铃声文件名无效"
    );
    // A relative or relocated reference must prove its content in the selected copy,
    // even when a previous import has already registered the same digest.
    let direct = Path::new(old).parent() == Some(selected.join("Reminder Sounds").as_path());
    Ok((name, !direct))
}

#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    pub selected: &'a Path,
    pub native: &'a Path,
    pub upgrade: bool,
}

pub(super) fn migrate_entry(
    tx: &rusqlite::Transaction<'_>,
    source: Source<'_>,
    old: &str,
    name: &str,
    declared: Option<&str>,
    meta: Option<&serde_json::Value>,
) -> anyhow::Result<(String, usize)> {
    let Source {
        selected,
        native,
        upgrade,
    } = source;
    let (filename, verify_selected) = managed_name(old, selected)?;
    let key = filename.trim_end_matches(".wav");
    if let Some((issue, digest)) = crate::voice_catalog::sound_key(key) {
        use std::io::Read;
        let mut data = serde_json::json!({"audioSha256":digest,"sourceIssue":format!("https://github.com/JevonsCode/dingdong-voices/issues/{issue}")});
        if let Some(m) = meta {
            ensure!(
                declared == Some(digest) && m["sourceIssue"] == data["sourceIssue"],
                "旧公共铃声元数据不匹配"
            );
            for field in [
                "sourceAuthor",
                "sourceLicense",
                "sourceAttribution",
                "metadataSha256",
            ] {
                if let Some(text) = m[field].as_str() {
                    data[field] = serde_json::json!(text);
                }
            }
        }
        let file = crate::skill_packages::open_selected_child(
            &selected.join("Reminder Sounds"),
            filename,
        )?;
        if upgrade {
            // Never restore a subscription from an upgrade or a selected backup.
            // Keep the pinned WAV only, with the same stricter catalog validation.
            return save_local(tx, native, file, name, digest, true);
        }
        let mut bytes = Vec::new();
        ensure!(
            file.metadata()?.len() <= 5 * 1024 * 1024,
            "旧公共铃声文件过大"
        );
        file.take(5 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        use sha2::{Digest, Sha256};
        ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == digest,
            "旧公共铃声摘要不匹配"
        );
        let known: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM imported WHERE section='public-voice' AND id=?)",
            [key],
            |r| r.get(0),
        )?;
        let path = native.join("sounds").join(filename);
        if known
            && crate::skill_packages::open_selected_child(&native.join("sounds"), filename).is_ok()
        {
            return Ok((path.to_string_lossy().into_owned(), 0));
        }
        crate::voice_catalog::store_subscription(tx, native, issue, name, &data, &bytes)?;
        if meta.is_none() {
            tx.execute(
                "UPDATE voice_subscriptions SET subscribed=0 WHERE sound_key=?",
                [key],
            )?;
        }
        let added = tx.execute(
            "INSERT OR IGNORE INTO imported(section,id) VALUES('public-voice',?)",
            [key],
        )?;
        return Ok((path.to_string_lossy().into_owned(), added));
    }
    let digest = filename.trim_end_matches(".wav");
    let managed = selected.join("Reminder Sounds");
    ensure!(declared.is_none_or(|d| d == digest), "声音校验失败");

    let exists: bool = !verify_selected && tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM imported i JOIN reminder_audio a ON a.digest=i.id WHERE i.section='reminder-audio' AND i.id=?)",
            [digest],
            |row| row.get::<_,bool>(0),
        )
        .context("查询导入状态失败")?;
    let reused = exists
        && crate::skill_packages::open_selected_child(&native.join("sounds"), filename).is_ok();
    if reused {
        return Ok((
            native
                .join("sounds")
                .join(filename)
                .to_str()
                .context("新声音路径无效")?
                .to_owned(),
            0,
        ));
    }

    let file = crate::skill_packages::open_selected_child(&managed, filename)?;
    save_local(tx, native, file, name, digest, false)
}

fn save_local(
    tx: &rusqlite::Transaction<'_>,
    native: &Path,
    file: std::fs::File,
    name: &str,
    digest: &str,
    catalog: bool,
) -> anyhow::Result<(String, usize)> {
    let (sound, added) = crate::store::reminder_audio::store_recording(
        tx,
        native,
        file,
        name,
        Some(digest),
        catalog,
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO imported(section, id) VALUES('reminder-audio', ?)",
        [digest],
    )?;
    Ok((
        sound["path"].as_str().context("新声音路径无效")?.to_owned(),
        added,
    ))
}
