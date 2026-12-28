use crate::store::Store;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub(crate) const KEY: &str = "dingdong.aiCompanion.settings.v1";
const SECRET: &str = "ai-provider-key-dpapi.v1";
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Config {
    pub auto_resource_selection: bool,
    pub include_internal_in_global: bool,
    pub provider_endpoint: String,
    pub model: String,
    pub protocol: Protocol,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Protocol {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "openAI")]
    OpenAi,
    #[serde(rename = "anthropic")]
    Anthropic,
}
impl Config {
    pub(crate) fn load(store: &Store) -> Result<Self> {
        store
            .setting(KEY)
            .map(|v| serde_json::from_str(&v))
            .transpose()
            .map(|v| v.unwrap_or_default())
            .map_err(|_| anyhow::anyhow!("模型设置格式无效"))
    }
    pub(super) fn has_key(store: &Store) -> bool {
        store.setting(SECRET).is_some()
    }
    pub(super) fn key(store: &Store) -> Result<Option<String>> {
        store
            .setting(SECRET)
            .map(|v| super::secret::open(&v))
            .transpose()
    }
    pub(super) fn save(
        &self,
        store: &Store,
        expected: &Self,
        new_key: Option<&str>,
        clear: bool,
    ) -> Result<()> {
        if !self.provider_endpoint.is_empty() || !self.model.is_empty() {
            super::provider::validate(self)?;
        }
        if let Some(key) = new_key {
            ensure!(
                key.len() <= 512 && !key.chars().any(char::is_whitespace),
                "模型密钥格式无效"
            );
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &store.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        ensure!(
            &Self::load(store)? == expected,
            "模型设置已有更新，请重新打开"
        );
        if clear || self.provider_endpoint != expected.provider_endpoint || new_key.is_some() {
            tx.execute("DELETE FROM settings WHERE key=?", [SECRET])?;
            if !clear && let Some(key) = new_key.filter(|k| !k.is_empty()) {
                store.set_setting(SECRET, &super::secret::seal(key)?)?;
            }
        }
        store.set_setting(KEY, &serde_json::to_string(self)?)?;
        tx.commit()?;
        Ok(())
    }
}
pub(crate) const LEGACY_KEYS: [&str; 3] = [
    KEY,
    "dingdong.aiCompanion.providerApiKey.v1",
    "dingdong.dev.aiCompanion.providerApiKey.v1",
];
pub(crate) fn import(
    tx: &rusqlite::Transaction<'_>,
    values: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Result<usize> {
    let Some(raw) = values.get(KEY) else {
        return Ok(0);
    };
    let json = if let Some(raw) = raw.as_str() {
        serde_json::from_str(raw).map_err(|_| anyhow::anyhow!("AI+ 旧设置格式无效"))?
    } else {
        raw.clone()
    };
    let cfg: Config =
        serde_json::from_value(json).map_err(|_| anyhow::anyhow!("AI+ 旧设置格式无效"))?;
    if !cfg.provider_endpoint.is_empty() || !cfg.model.is_empty() {
        super::provider::validate(&cfg)?;
    }
    if tx.query_row("SELECT EXISTS (SELECT 1 FROM settings WHERE key=?1) OR EXISTS(SELECT 1 FROM imported WHERE section='presentation' AND id=?1)",[KEY],|r|r.get::<_,bool>(0))? {return Ok(0);}
    let key = if cfg!(feature = "preview") {
        values
            .get(LEGACY_KEYS[2])
            .or_else(|| values.get(LEGACY_KEYS[1]))
    } else {
        values.get(LEGACY_KEYS[1])
    };
    let encoded = key
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(|key| {
            ensure!(
                key.len() <= 512 && !key.chars().any(char::is_whitespace),
                "模型密钥格式无效"
            );
            super::secret::seal(key)
        })
        .transpose()?;
    tx.execute(
        "INSERT INTO settings VALUES(?,?)",
        (KEY, serde_json::to_string(&cfg)?),
    )?;
    if let Some(value) = encoded {
        tx.execute(
            "INSERT OR IGNORE INTO settings VALUES(?,?)",
            (SECRET, value),
        )?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO imported VALUES('presentation',?)",
        [KEY],
    )?;
    Ok(1)
}
