use anyhow::Result;

#[cfg(windows)]
fn transform(bytes: &[u8], seal: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        anyhow::ensure!(
            ok != 0 && !out.pbData.is_null(),
            "无法访问当前 Windows 账户的模型凭据"
        );
        let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = data.to_vec();
        data.fill(0);
        LocalFree(out.pbData.cast());
        Ok(copy)
    }
}

#[cfg(not(windows))]
fn transform(_: &[u8], _: bool) -> Result<Vec<u8>> {
    anyhow::bail!("此平台的模型凭据存储尚不可用")
}

pub(crate) fn seal(key: &str) -> Result<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    Ok(STANDARD.encode(transform(key.as_bytes(), true)?))
}
pub(crate) fn open(value: &str) -> Result<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let bytes = STANDARD
        .decode(value)
        .map_err(|_| anyhow::anyhow!("模型凭据格式无效"))?;
    String::from_utf8(transform(&bytes, false)?).map_err(|_| anyhow::anyhow!("模型凭据格式无效"))
}
