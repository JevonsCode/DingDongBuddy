use super::Store;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_SECONDS: u32 = 15;

pub(super) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS reminder_audio(digest TEXT PRIMARY KEY, name TEXT NOT NULL, bytes INTEGER NOT NULL); CREATE TABLE IF NOT EXISTS voice_subscriptions (sound_key TEXT PRIMARY KEY,issue INTEGER NOT NULL,name TEXT NOT NULL,bytes INTEGER NOT NULL,metadata TEXT NOT NULL,subscribed INTEGER NOT NULL DEFAULT 1); CREATE INDEX IF NOT EXISTS voice_subscription_issue ON voice_subscriptions(issue)")?;
    Ok(())
}
fn physical_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            m.is_file() && m.file_attributes() & 0x400 == 0
        }
        #[cfg(not(windows))]
        {
            m.is_file()
        }
    })
}
fn check_wav(bytes: &[u8]) -> Result<()> {
    validate_wav(bytes, false)
}
pub(crate) fn validate_wav(bytes: &[u8], catalog: bool) -> Result<()> {
    ensure!(
        bytes.len() >= 44 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
        "请选择 PCM WAV 文件"
    );
    let u16le = |x: &[u8]| u16::from_le_bytes([x[0], x[1]]);
    let u32le = |x: &[u8]| u32::from_le_bytes([x[0], x[1], x[2], x[3]]);
    let end = 8usize
        .checked_add(u32le(&bytes[4..8]) as usize)
        .context("无效的 WAV 长度")?;
    ensure!(end <= bytes.len() && end >= 44, "WAV 文件不完整");
    ensure!(
        !catalog || (end == bytes.len() && bytes.len() as u64 <= MAX_BYTES),
        "公共铃声的 WAV 文件长度无效"
    );
    let mut at = 12;
    let mut format = None;
    let mut data = None;
    while at + 8 <= end {
        let tag = &bytes[at..at + 4];
        let size = u32le(&bytes[at + 4..at + 8]) as usize;
        let start = at + 8;
        let stop = start
            .checked_add(size)
            .filter(|x| *x <= end)
            .context("WAV 音频块不完整")?;
        match tag {
            b"fmt " => {
                ensure!(size >= 16 && format.is_none(), "WAV 采样格式无效");
                let f = &bytes[start..stop];
                ensure!(
                    !catalog || size == 16 || (size == 18 && f[16..18] == [0, 0]),
                    "公共铃声必须为标准 PCM WAV"
                );
                let channels = u16le(&f[2..]);
                let bits = u16le(&f[14..]);
                let rate = u32le(&f[4..]);
                let stride = u16le(&f[12..]);
                let bytes_per_second = u32le(&f[8..]);
                ensure!(
                    u16le(f) == 1
                        && (1..=2).contains(&channels)
                        && matches!(bits, 8 | 16 | 24 | 32)
                        && rate > 0
                        && stride == channels * (bits / 8)
                        && rate.checked_mul(u32::from(stride)) == Some(bytes_per_second),
                    "需要单声道或双声道 PCM WAV"
                );
                format = Some((bytes_per_second, usize::from(stride)));
            }
            b"data" => {
                ensure!(data.is_none(), "WAV 包含重复音频数据");
                data = Some(size);
            }
            _ => {}
        }
        at = stop + (size & 1);
    }
    ensure!(!catalog || at == end, "公共铃声的音频块无效");
    let (bps, stride) = format.context("缺少 WAV 采样格式")?;
    let length = data.context("缺少音频数据")?;
    ensure!(
        length > 0
            && length % stride == 0
            && length as u64 <= u64::from(bps) * u64::from(MAX_SECONDS),
        "铃声时长须在 15 秒内"
    );
    ensure!(
        !catalog || length as u64 <= u64::from(bps) * 3,
        "公共铃声最长为 3 秒"
    );
    Ok(())
}
pub(crate) fn store_recording(
    db: &Connection,
    dir: &Path,
    file: fs::File,
    name: &str,
    expected: Option<&str>,
) -> Result<(Value, usize)> {
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 64,
        "铃声名称需要 1–64 个字符"
    );

    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= MAX_BYTES,
        "铃声文件最大 5 MiB"
    );

    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "铃声文件最大 5 MiB");
    check_wav(&bytes)?;

    let digest = format!("{:x}", Sha256::digest(&bytes));
    if let Some(expected) = expected {
        ensure!(digest == expected, "铃声摘要与预期不符");
    }

    let filename = format!("{digest}.wav");
    save_bytes(dir, &filename, &bytes)?;

    let added = if expected.is_some() {
        db.execute(
            "INSERT OR IGNORE INTO reminder_audio(digest,name,bytes) VALUES(?1,?2,?3)",
            params![digest, name, bytes.len() as i64],
        )?
    } else {
        db.execute(
            "INSERT INTO reminder_audio(digest,name,bytes) VALUES(?1,?2,?3) ON CONFLICT(digest) DO UPDATE SET name=excluded.name",
            params![digest, name, bytes.len() as i64],
        )?
    };

    Ok((
        json!({"path": dir.join("sounds").join(&filename), "name": name, "byteCount": bytes.len()}),
        added,
    ))
}

pub(crate) fn save_bytes(dir: &Path, filename: &str, bytes: &[u8]) -> Result<()> {
    let native = std::path::absolute(dir)?;
    let _root_pins = crate::skill_packages::pin_selected_directory(&native)?;
    let absolute_parent = native.join("sounds");
    match fs::create_dir(&absolute_parent) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let (_pins, path) = crate::skill_packages::writable_owned_child(&absolute_parent, filename)?;
    let parent = path.parent().context("数据目录无效")?;
    let existing = || -> Result<()> {
        let open = crate::skill_packages::open_selected_child(&absolute_parent, filename)?;
        ensure!(
            open.metadata()?.len() == bytes.len() as u64,
            "已保存的铃声文件损坏"
        );
        let mut stored = Vec::new();
        open.take(MAX_BYTES + 1).read_to_end(&mut stored)?;
        ensure!(stored == bytes, "已保存的铃声文件损坏");
        Ok(())
    };

    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            temp.write_all(bytes)?;
            temp.as_file().sync_all()?;
            if let Err(e) = temp.into_temp_path().persist_noclobber(&path) {
                if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(e.error.into());
                }
                existing()?;
            }
        }
        Ok(meta) => {
            ensure!(meta.is_file(), "已保存的铃声文件损坏");
            existing()?;
        }
        Err(e) => return Err(e.into()),
    };

    Ok(())
}

impl Store {
    fn sound_path(&self, digest: &str) -> PathBuf {
        self.dir.join("sounds").join(format!("{digest}.wav"))
    }
    pub(crate) fn sound_catalog(&self) -> Result<Vec<Value>> {
        let mut q = self
            .db
            .prepare_cached("SELECT digest,name,bytes,NULL FROM reminder_audio UNION ALL SELECT sound_key,name,bytes,metadata FROM voice_subscriptions WHERE subscribed=1 ORDER BY 2,1")?;
        Ok(q.query_map([], |r| {
            let key: String = r.get(0)?;
            let mut data = r
                .get::<_, Option<String>>(3)?
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or_else(|| json!({}));
            data["path"] = json!(self.sound_path(&key));
            data["name"] = json!(r.get::<_, String>(1)?);
            data["byteCount"] = json!(r.get::<_, i64>(2)?);
            Ok(data)
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn import_sound(&self, source: &Path, name: &str) -> Result<Value> {
        ensure!(source.is_absolute(), "请选择本地音频文件");
        let source = source.canonicalize().context("无法打开选中的音频文件")?;
        #[cfg(windows)]
        ensure!(
            matches!(source.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_))),
            "请选择本地磁盘中的音频文件"
        );
        let file = fs::File::open(source)?;
        let (sound, _) = store_recording(&self.db, &self.dir, file, name, None)?;
        Ok(json!({"status":"ok","sound":sound,"sounds":self.sound_catalog()?}))
    }
    pub(crate) fn managed_sound(&self, path: &str) -> Result<PathBuf> {
        let requested = Path::new(path);
        let key = requested
            .file_stem()
            .and_then(|v| v.to_str())
            .context("请先导入本地铃声")?;
        ensure!(
            (key.len() == 64 && key.bytes().all(|c| c.is_ascii_hexdigit()))
                || crate::voice_catalog::sound_key(key).is_some(),
            "请先导入本地铃声"
        );
        let path = self.sound_path(key);
        ensure!(
            path == requested
                && physical_file(&path)
                && self
                    .db
                    .query_row("SELECT 1 FROM reminder_audio WHERE digest=?1 UNION ALL SELECT 1 FROM voice_subscriptions WHERE sound_key=?1", [key], |r| r
                        .get::<_, u8>(
                        0
                    ))
                    .optional()?
                    .is_some(),
            "找不到已导入的本地铃声"
        );
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn importing_pcm_by_content_keeps_one_copy_and_rejects_truncated_input() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(&dir.path().join("profile"), false)?;
        let src = dir.path().join("chime.wav");
        let pcm = include_bytes!("../../assets/Sounds/ding-soft.wav");
        fs::write(&src, pcm)?;
        let first = store.import_sound(&src, "轻响")?;
        store.import_sound(&src, "我的铃声")?;
        assert_eq!(store.sound_catalog()?.len(), 1);
        let saved = store.managed_sound(first["sound"]["path"].as_str().unwrap())?;
        assert_eq!(fs::read(saved)?, pcm.as_slice());
        assert!(store.managed_sound(src.to_str().unwrap()).is_err());
        fs::write(&src, &pcm[..30])?;
        assert!(store.import_sound(&src, "坏文件").is_err());
        Ok(())
    }
}
