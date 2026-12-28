use crate::wire::Cipher;
use anyhow::{Context, Result, ensure};
use base64::{
    Engine as _,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};
use num_bigint::BigUint;
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use std::sync::LazyLock;

// The fixed RFC 5054 group and padded SHA-256 encoding used by Flutter LanPairingCrypto.
static N: LazyLock<BigUint> = LazyLock::new(|| {
    BigUint::parse_bytes(
        concat!(
            "AC6BDB41324A9A9BF166DE5E1389582FAF72B6651987EE07FC3192943DB56050",
            "A37329CBB4A099ED8193E0757767A13DD52312AB4B03310DCD7F48A9DA04FD50",
            "E8083969EDB767B0CF6095179A163AB3661A05FBD5FAAAE82918A9962F0B93B8",
            "55F97993EC975EEAA80D740ADBF4FF747359D041D5C33EA71D281E446B14773B",
            "CA97B43A23FB801676BD207A436C6481F1D2B9078717461A5B9D32E688F87748",
            "544523B524B0D57D5EA77A2775D2ECFA032CFBDBF52FB3786160279004E57AE6",
            "AF874E7303CE53299CCC041C7BC308D82A5698F3A8D0C38271AE35F8E9DBFBB6",
            "94B5C803D89F7AE435DE236D525F54759B65E372FCD68EF20FA7111F9E4AFF73"
        )
        .as_bytes(),
        16,
    )
    .unwrap()
});
static G: LazyLock<BigUint> = LazyLock::new(|| BigUint::from(2u8));
static K: LazyLock<BigUint> = LazyLock::new(|| number(&[&pad(&N), &pad(&G)]));
fn random<const S: usize>() -> Result<[u8; S]> {
    let mut bytes = [0; S];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("无法生成配对随机数"))?;
    Ok(bytes)
}
pub(super) fn token<const S: usize>() -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(random::<S>()?))
}
pub(super) fn code() -> Result<String> {
    loop {
        let n = u32::from_le_bytes(random()?);
        if n < u32::MAX - (u32::MAX % 1_000_000) {
            return Ok(format!("{:06}", n % 1_000_000));
        }
    }
}
pub(super) fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}
fn pad(n: &BigUint) -> [u8; 256] {
    let bytes = n.to_bytes_be();
    let mut out = [0u8; 256];
    out[256 - bytes.len()..].copy_from_slice(&bytes);
    out
}
fn number(parts: &[&[u8]]) -> BigUint {
    BigUint::from_bytes_be(digest(&SHA256, &parts.concat()).as_ref())
}
fn x(salt: &str, code: &str) -> Result<BigUint> {
    let digits = code
        .strip_prefix("dingdong-address-discovery-v1:")
        .unwrap_or(code);
    ensure!(valid_code(digits) && salt.len() <= 64, "配对码无效");
    let salt = URL_SAFE_NO_PAD.decode(salt.trim_end_matches('='))?;
    ensure!(salt.len() == 16, "配对挑战无效");
    Ok(number(&[
        &salt,
        digest(&SHA256, format!("dingdong-lan-v1:{code}").as_bytes()).as_ref(),
    ]))
}
fn read_public(text: &str) -> Result<BigUint> {
    ensure!(
        !text.is_empty() && text.len() <= 512 && text.bytes().all(|c| c.is_ascii_hexdigit()),
        "配对挑战无效"
    );
    let value = BigUint::parse_bytes(text.as_bytes(), 16).context("配对挑战无效")?;
    ensure!(value > BigUint::from(1u8) && value < *N, "配对挑战无效");
    Ok(value)
}
fn private() -> Result<BigUint> {
    Ok(BigUint::from_bytes_be(&random::<32>()?) + 1u8)
}
fn scramble(a: &BigUint, b: &BigUint) -> Result<BigUint> {
    let u = number(&[&pad(a), &pad(b)]);
    ensure!(u != BigUint::ZERO, "配对挑战无效");
    Ok(u)
}
fn cipher(shared: BigUint) -> Result<Cipher> {
    ensure!(shared > BigUint::from(1u8), "配对挑战无效");
    Cipher::new(&URL_SAFE.encode(digest(&SHA256, &pad(&shared)).as_ref()))
}
pub(super) struct Client {
    secret: BigUint,
    public: BigUint,
}
impl Client {
    pub(super) fn new() -> Result<Self> {
        let secret = private()?;
        let public = G.modpow(&secret, &N);
        Ok(Self { secret, public })
    }
    pub(super) fn public(&self) -> String {
        self.public.to_str_radix(16)
    }
    pub(super) fn finish(self, b: &str, salt: &str, code: &str) -> Result<Cipher> {
        let b = read_public(b)?;
        let x = x(salt, code)?;
        let u = scramble(&self.public, &b)?;
        let base = (&b + &*N - (&*K * G.modpow(&x, &N)) % &*N) % &*N;
        cipher(base.modpow(&(self.secret + u * x), &N))
    }
}
pub(super) fn server(a: &str, code: &str) -> Result<(String, String, Cipher)> {
    let a = read_public(a)?;
    let salt = token::<16>()?;
    let b = private()?;
    let verifier = G.modpow(&x(&salt, code)?, &N);
    let public = (&*K * &verifier + G.modpow(&b, &N)) % &*N;
    let u = scramble(&a, &public)?;
    let shared = (a * verifier.modpow(&u, &N)).modpow(&b, &N);
    Ok((salt, public.to_str_radix(16), cipher(shared)?))
}
