use anyhow::{Result, ensure};

pub fn protect(bytes: &[u8]) -> Result<Vec<u8>> {
    transform(bytes, true)
}
pub fn unprotect(bytes: &[u8]) -> Result<Vec<u8>> {
    transform(bytes, false)
}

#[cfg(windows)]
fn transform(bytes: &[u8], seal: bool) -> Result<Vec<u8>> {
    use std::{ptr, slice};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    // Pairing documents are bounded by the QR decoder. Allow for DPAPI's envelope overhead.
    let maximum = if seal { 16 * 1024 } else { 64 * 1024 };
    ensure!(
        !bytes.is_empty() && bytes.len() <= maximum,
        "设备配对数据长度无效"
    );
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let success = unsafe {
        if seal {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    ensure!(success != 0, "当前 Windows 用户无法打开或保存配对凭据");
    ensure!(!output.pbData.is_null(), "Windows 返回空配对数据");
    let length = output.cbData as usize;
    let result = if length > 0 && length <= 64 * 1024 {
        // DPAPI owns this allocation and documents the length in cbData.
        let data = unsafe { slice::from_raw_parts_mut(output.pbData, length) };
        let owned = data.to_vec();
        if !seal {
            for byte in data {
                unsafe { ptr::write_volatile(byte, 0) };
            }
        }
        Ok(owned)
    } else {
        Err(anyhow::anyhow!("Windows 返回的配对数据长度无效"))
    };
    unsafe {
        LocalFree(output.pbData.cast());
    }
    result
}

#[cfg(target_os = "macos")]
fn transform(bytes: &[u8], seal: bool) -> Result<Vec<u8>> {
    mac::transform("device-link.v1", bytes, seal)
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use security_framework::os::macos::keychain::SecKeychain;
    use zeroize::Zeroizing;
    const SERVICE: &str = "com.dingdongbuddy.device-link";
    const NOT_FOUND: i32 = -25300;
    const DUPLICATE: i32 = -25299;

    pub(super) fn transform(account: &str, bytes: &[u8], seal: bool) -> Result<Vec<u8>> {
        envelope::validate(bytes, seal)?;
        let store = SecKeychain::default()?;
        let read = || store.find_generic_password(SERVICE, account);
        let (key, _) = match read() {
            Ok(item) => item,
            Err(err) if seal && err.code() == NOT_FOUND => {
                let mut fresh = Zeroizing::new([0u8; 32]);
                envelope::random(&mut fresh[..])?;
                // Only add, never update. A concurrent first run may have won the race.
                if let Err(err) = store.add_generic_password(SERVICE, account, &fresh[..])
                    && err.code() != DUPLICATE
                {
                    return Err(err.into());
                }
                read()?
            }
            Err(err) => return Err(err.into()),
        };
        envelope::transform(key.as_ref(), bytes, seal)
    }

    #[cfg(test)]
    #[test]
    #[ignore = "uses a temporary synthetic item in the user's macOS Keychain"]
    fn mac_keychain_roundtrip() -> Result<()> {
        let mut id = [0u8; 16];
        envelope::random(&mut id)?;
        let account = format!("test.{id:02x?}");
        let store = SecKeychain::default()?;
        let find = || store.find_generic_password(SERVICE, &account);
        ensure!(matches!(find(), Err(e) if e.code()==NOT_FOUND));
        let sealed = transform(&account, b"synthetic pairing", true)?;
        let (_, item) = find()?;
        let opened = transform(&account, &sealed, false);
        item.delete();
        ensure!(matches!(find(), Err(e) if e.code()==NOT_FOUND));
        assert_eq!(opened?, b"synthetic pairing");
        assert!(transform(&account, &sealed, false).is_err());
        ensure!(matches!(find(), Err(e) if e.code()==NOT_FOUND));
        Ok(())
    }
}

#[cfg(any(test, target_os = "macos"))]
mod envelope {
    use super::*;
    use ring::{
        aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
        rand::{SecureRandom, SystemRandom},
    };
    const FORMAT: &[u8; 4] = b"DDB1";
    const MAX: usize = 16 * 1024;
    const HEADER: usize = FORMAT.len() + 12;

    pub(super) fn random(out: &mut [u8]) -> Result<()> {
        SystemRandom::new()
            .fill(out)
            .map_err(|_| anyhow::anyhow!("系统随机源不可用"))
    }
    pub(super) fn validate(bytes: &[u8], seal: bool) -> Result<()> {
        let overhead = if seal {
            0
        } else {
            HEADER + AES_256_GCM.tag_len()
        };
        ensure!(
            bytes.len() > overhead
                && bytes.len() <= MAX + overhead
                && (seal || bytes.starts_with(FORMAT)),
            "设备配对数据格式无效"
        );
        Ok(())
    }
    pub(super) fn transform(key: &[u8], bytes: &[u8], seal: bool) -> Result<Vec<u8>> {
        validate(bytes, seal)?;
        let error = |_| anyhow::anyhow!("无法打开或保存配对凭据");
        let cipher = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).map_err(error)?);
        let aad = Aad::from(FORMAT);
        if seal {
            let mut nonce = [0u8; 12];
            random(&mut nonce)?;
            let mut out = [FORMAT.as_slice(), &nonce, bytes].concat();
            let tag = cipher
                .seal_in_place_separate_tag(
                    Nonce::assume_unique_for_key(nonce),
                    aad,
                    &mut out[HEADER..],
                )
                .map_err(error)?;
            out.extend_from_slice(tag.as_ref());
            Ok(out)
        } else {
            let nonce =
                Nonce::try_assume_unique_for_key(&bytes[FORMAT.len()..HEADER]).map_err(error)?;
            let mut out = bytes[HEADER..].to_vec();
            let len = cipher
                .open_in_place(nonce, aad, &mut out)
                .map_err(error)?
                .len();
            out.truncate(len);
            Ok(out)
        }
    }
    #[test]
    fn mac_storage_envelope_roundtrip() -> Result<()> {
        let key = [7u8; 32];
        let data = b"synthetic pairing";
        let mut sealed = transform(&key, data, true)?;
        assert_ne!(sealed, transform(&key, data, true)?);
        assert_eq!(transform(&key, &sealed, false)?, data);
        assert!(transform(&[8; 32], &sealed, false).is_err());
        assert!(transform(&key, &sealed[..HEADER], false).is_err());
        sealed[HEADER] ^= 1;
        assert!(transform(&key, &sealed, false).is_err());
        assert!(transform(&key, b"", true).is_err());
        assert!(transform(&key, &vec![1; MAX + 1], true).is_err());
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn transform(_: &[u8], _: bool) -> Result<Vec<u8>> {
    anyhow::bail!("当前系统尚未支持保存配对凭据")
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_uses_per_user_encryption_and_detects_tampering() -> Result<()> {
        let original = b"__only_synthetic_pairing_values__";
        let mut stored = protect(original)?;
        assert_ne!(stored.as_slice(), original.as_slice());
        assert!(!stored.windows(original.len()).any(|w| w == original));
        assert_eq!(unprotect(&stored)?, original);
        *stored.last_mut().unwrap() ^= 0x55;
        assert!(unprotect(&stored).is_err());
        assert!(protect(&[]).is_err());
        Ok(())
    }
}
