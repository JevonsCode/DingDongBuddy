use anyhow::{Result, anyhow, ensure};
use base64::{
    Engine as _,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

pub const MAX_FRAME_BYTES: usize = 256 * 1024;
const MAX_QR_BYTES: usize = 10 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pairing {
    #[serde(rename = "v", alias = "version")]
    version: u8,
    pub room: String,
    secret: String,
    pub host_id: String,
    pub host_name: String,
    pub relay: Url,
}

fn decode(text: &str) -> Result<Vec<u8>> {
    if text.ends_with('=') {
        URL_SAFE.decode(text)
    } else {
        URL_SAFE_NO_PAD.decode(text)
    }
    .map_err(|_| anyhow!("编码无效"))
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("无法获取系统随机数"))?;
    Ok(bytes)
}

fn relay_ok(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "ws" | "wss")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.as_str().len() <= 2048
}

impl Pairing {
    pub fn new(host_id: &str, host_name: &str, relay: &Url) -> Result<Self> {
        let value = Self {
            version: 1,
            room: URL_SAFE_NO_PAD.encode(random::<16>()?),
            secret: URL_SAFE_NO_PAD.encode(random::<32>()?),
            host_id: host_id.trim().into(),
            host_name: host_name.trim().into(),
            relay: relay.clone(),
        };
        value.validate()?;
        Ok(value)
    }
    pub fn parse_input(input: &str) -> Result<Self> {
        let input = input.trim();
        ensure!(input.len() <= MAX_QR_BYTES, "配对链接过长");
        let body = input
            .split_once("#pair=")
            .map(|(_, v)| v)
            .or_else(|| input.strip_prefix("pair="))
            .unwrap_or(input);
        let out: Self =
            serde_json::from_slice(&decode(body)?).map_err(|_| anyhow!("配对链接无效"))?;
        out.validate()?;
        Ok(out)
    }
    fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "不支持此配对版本");
        ensure!(
            (20..=64).contains(&self.room.len())
                && self
                    .room
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
            "房间标识无效"
        );
        ensure!(
            self.secret.len() == 43
                && URL_SAFE_NO_PAD
                    .decode(&self.secret)
                    .is_ok_and(|v| v.len() == 32),
            "配对密钥无效"
        );
        ensure!(
            !self.host_id.trim().is_empty()
                && self.host_id.encode_utf16().count() <= 160
                && !self.host_name.trim().is_empty()
                && self.host_name.encode_utf16().count() <= 160,
            "主机信息无效"
        );
        ensure!(relay_ok(&self.relay), "中继地址无效");
        Ok(())
    }
    pub fn qr_url(&self, base: &Url) -> Result<Url> {
        let mut url = base.clone();
        url.set_fragment(None);
        ensure!(
            matches!(url.scheme(), "http" | "https") && relay_ok(&url),
            "配对页面地址无效"
        );
        let value = URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?);
        url.set_fragment(Some(&format!("pair={value}")));
        ensure!(url.as_str().len() <= MAX_QR_BYTES, "配对链接过长");
        Ok(url)
    }
    pub fn socket_url(&self, host: bool) -> Result<Url> {
        let mut url = self.relay.clone();
        let scheme = if matches!(url.scheme(), "https" | "wss") {
            "wss"
        } else {
            "ws"
        };
        url.set_scheme(scheme)
            .map_err(|_| anyhow!("中继地址无效"))?;
        url.path_segments_mut()
            .map_err(|_| anyhow!("中继地址无效"))?
            .pop_if_empty()
            .extend(["v1", "rooms", &self.room]);
        url.set_query(Some(if host { "side=host" } else { "side=peer" }));
        Ok(url)
    }
    pub fn cipher(&self) -> Result<Cipher> {
        Cipher::new(&self.secret)
    }
}

pub struct Cipher(aead::LessSafeKey);
impl Cipher {
    pub fn new(encoded: &str) -> Result<Self> {
        ensure!(encoded.len() <= 44, "配对密钥无效");
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &decode(encoded)?)
            .map_err(|_| anyhow!("配对密钥无效"))?;
        Ok(Self(aead::LessSafeKey::new(key)))
    }
    pub fn seal(&self, message: &Value) -> Result<String> {
        ensure!(message.is_object(), "消息需要 JSON 对象");
        let mut out = serde_json::to_vec(message)?;
        let nonce = random::<12>()?;
        let total = (out.len() + nonce.len() + aead::AES_256_GCM.tag_len()) * 4;
        ensure!(
            total.div_ceil(3) + 28 <= MAX_FRAME_BYTES,
            "消息超过中继大小限制"
        );
        self.0
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::empty(),
                &mut out,
            )
            .map_err(|_| anyhow!("消息加密失败"))?;
        let mut envelope = Vec::with_capacity(nonce.len() + out.len());
        envelope.extend_from_slice(&nonce);
        envelope.extend_from_slice(&out);
        Ok(URL_SAFE_NO_PAD.encode(envelope))
    }
    pub fn open(&self, envelope: &str) -> Result<Value> {
        ensure!(envelope.len() <= MAX_FRAME_BYTES, "密文超过大小限制");
        let mut bytes = decode(envelope)?;
        ensure!(bytes.len() >= 12 + aead::AES_256_GCM.tag_len(), "密文无效");
        let (prefix, ciphertext) = bytes.split_at_mut(12);
        let nonce =
            aead::Nonce::try_assume_unique_for_key(prefix).map_err(|_| anyhow!("密文无效"))?;
        let plain = self
            .0
            .open_in_place(nonce, aead::Aad::empty(), ciphertext)
            .map_err(|_| anyhow!("消息未通过验证"))?;
        let value: Value = serde_json::from_slice(plain).map_err(|_| anyhow!("消息格式无效"))?;
        ensure!(value.is_object(), "消息需要 JSON 对象");
        Ok(value)
    }
}

pub fn data_frame(envelope: &str) -> Result<String> {
    ensure!(envelope.len() < MAX_FRAME_BYTES, "消息超过中继大小限制");
    let frame = serde_json::to_string(&json!({"type":"data","payload":envelope}))?;
    ensure!(frame.len() <= MAX_FRAME_BYTES, "消息超过中继大小限制");
    Ok(frame)
}
pub fn replaced(code: u16, reason: &str) -> bool {
    code == 1008 && reason.eq_ignore_ascii_case("Replaced by a newer connection")
}
