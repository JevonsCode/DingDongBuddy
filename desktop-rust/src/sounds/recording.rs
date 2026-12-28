use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

/// Store::managed_sound resolved this path before enqueue. Open the managed
/// file once and verify the same bytes we pass to the decoder, even if the
/// file changed while waiting behind another sound.
pub(super) fn read(path: &Path) -> Option<Vec<u8>> {
    const MAX_BYTES: u64 = 5 * 1024 * 1024;
    let name = path.file_name()?.to_str()?;
    let key = name.strip_suffix(".wav")?;
    let digest = crate::voice_catalog::sound_key(key).map_or(key, |(_, digest)| digest);
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let file = crate::skill_packages::open_selected_child(path.parent()?, name).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES || format!("{:x}", Sha256::digest(&bytes)) != digest {
        return None;
    }
    crate::store::reminder_audio::validate_wav(&bytes, false).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_and_community_recordings_reject_replacement_before_playback() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let pcm = crate::sound_bank::tone("default").unwrap();
        let digest = format!("{:x}", Sha256::digest(pcm));
        for key in [digest.clone(), format!("voice-123-{digest}")] {
            let path = dir.path().join(format!("{key}.wav"));
            std::fs::write(&path, pcm)?;
            assert_eq!(read(&path).as_deref(), Some(pcm));
            std::fs::write(&path, crate::sound_bank::tone("dingSoft").unwrap())?;
            assert!(read(&path).is_none());
        }
        let bad = b"not a sound";
        let invalid = dir.path().join(format!("{:x}.wav", Sha256::digest(bad)));
        std::fs::write(&invalid, bad)?;
        assert!(read(&invalid).is_none());
        Ok(())
    }
}
