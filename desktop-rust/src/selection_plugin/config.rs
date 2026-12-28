use crate::{manager_companion::secret, store::Store};
use anyhow::{Result, anyhow, ensure};
use sha2::{Digest, Sha256};
use url::Url;
pub(super) const KEY_ENABLED: &str = "dingdong.selection.enabled";
pub(super) const KEY_PROVIDER: &str = "dingdong.selection.provider";
pub(super) const KEY_ENDPOINT: &str = "dingdong.selection.endpoint";
pub(super) const KEY_MODEL: &str = "dingdong.selection.model";
pub(super) const KEY_TARGET_LANGUAGE: &str = "dingdong.selection.targetLanguage";
pub(super) const KEY_UNLOAD_LOCAL_MODEL_AFTER_RESPONSE: &str =
    "dingdong.selection.unloadLocalModelAfterResponse";

pub(super) const DEFAULT_ENABLED: bool = false;
pub(super) const DEFAULT_PROVIDER: &str = "ollama";
pub(super) const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:11434";
pub(super) const DEFAULT_MODEL: &str = "qwen3:0.6b";
pub(super) const DEFAULT_TARGET_LANGUAGE: &str = "简体中文";
pub(super) const DEFAULT_UNLOAD_LOCAL_MODEL_AFTER_RESPONSE: bool = true;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Config {
    pub enabled: bool,
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub target_language: String,
    pub unload_local_model_after_response: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: DEFAULT_ENABLED,
            provider: DEFAULT_PROVIDER.to_string(),
            endpoint: DEFAULT_ENDPOINT.to_string(),
            model: DEFAULT_MODEL.to_string(),
            target_language: DEFAULT_TARGET_LANGUAGE.to_string(),
            unload_local_model_after_response: DEFAULT_UNLOAD_LOCAL_MODEL_AFTER_RESPONSE,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Preset {
    pub id: &'static str,
    pub title: &'static str,
    pub endpoint: &'static str,
    pub model: &'static str,
}
pub(super) const PRESETS: [Preset; 6] = [
    Preset {
        id: "ollama",
        title: "Ollama",
        endpoint: "http://127.0.0.1:11434",
        model: "qwen3:0.6b",
    },
    Preset {
        id: "lmStudio",
        title: "LM Studio",
        endpoint: "http://127.0.0.1:1234/v1",
        model: "local-model",
    },
    Preset {
        id: "openRouter",
        title: "OpenRouter",
        endpoint: "https://openrouter.ai/api/v1",
        model: "openrouter/free",
    },
    Preset {
        id: "gemini",
        title: "Gemini",
        endpoint: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-flash-lite-latest",
    },
    Preset {
        id: "openAICompatible",
        title: "OpenAI-compatible",
        endpoint: "https://api.openai.com/v1",
        model: "gpt-4.1-mini",
    },
    Preset {
        id: "anthropicCompatible",
        title: "Anthropic-compatible",
        endpoint: "https://api.anthropic.com/v1",
        model: "claude-sonnet-4-6",
    },
];
pub(crate) const KEYS: [&str; 6] = [
    KEY_ENABLED,
    KEY_PROVIDER,
    KEY_ENDPOINT,
    KEY_MODEL,
    KEY_TARGET_LANGUAGE,
    KEY_UNLOAD_LOCAL_MODEL_AFTER_RESPONSE,
];
impl Config {
    pub fn preset(&self) -> Preset {
        PRESETS
            .iter()
            .find(|p| p.id == self.provider)
            .copied()
            .unwrap_or(PRESETS[0])
    }
    pub fn switch_provider(&mut self, p: Preset) {
        self.provider = p.id.into();
        self.endpoint = p.endpoint.into();
        self.model = p.model.into();
        self.unload_local_model_after_response = p.id == "ollama";
    }
    pub fn local(&self) -> bool {
        matches!(self.provider.as_str(), "ollama" | "lmStudio")
    }
    fn loopback(url: &Url) -> bool {
        url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    }
    fn url(&self) -> Result<Url> {
        ensure!(
            PRESETS.iter().any(|p| p.id == self.provider),
            "模型服务无效"
        );
        let url =
            Url::parse(self.endpoint.trim()).map_err(|_| anyhow!("请输入有效的服务地址。"))?;
        ensure!(
            url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "请输入有效的服务地址。"
        );
        let local = Self::loopback(&url);
        if self.local() {
            ensure!(local, "本地模型服务必须使用回环 HTTP 地址。");
        } else {
            ensure!(local || url.scheme() == "https", "远程服务必须使用 HTTPS。");
        }
        Ok(url)
    }
    pub fn validate(mut self) -> Result<Self> {
        self.url()?;
        ensure!(!self.model.trim().is_empty(), "请输入模型名称。");
        ensure!(!self.target_language.trim().is_empty(), "请输入目标语言。");
        self.model = self.model.trim().into();
        self.target_language = self.target_language.trim().into();
        self.endpoint = self.endpoint.trim().trim_end_matches('/').into();
        Ok(self)
    }
    pub fn token_required(&self) -> bool {
        matches!(self.provider.as_str(), "openRouter" | "gemini")
            || !self.local() && !self.url().is_ok_and(|u| Self::loopback(&u))
    }
    fn token_key(&self) -> Result<String> {
        ensure!(!self.local(), "本地模型无需 API Token。");
        let origin = self.url()?.origin().ascii_serialization();
        Ok(format!(
            "dingdong.selection.credential.{}.{:x}",
            self.provider,
            Sha256::digest(origin.as_bytes())
        ))
    }
    pub fn has_token(&self, store: &Store) -> bool {
        self.token_key().ok().is_some_and(|key| {
            store
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1 AND length(value)>0)",
                    [key],
                    |r| r.get(0),
                )
                .unwrap_or(false)
        })
    }
    pub fn token(&self, store: &Store) -> Result<Option<String>> {
        if self.local() {
            return Ok(None);
        }
        store
            .setting(&self.token_key()?)
            .map(|s| secret::open(&s))
            .transpose()
    }
    pub fn set_token(&self, store: &Store, input: Option<&str>) -> Result<()> {
        let key = self.token_key()?;
        if let Some(input) = input {
            let input = input.trim();
            ensure!(
                !input.is_empty() && input.len() <= 16384,
                "请输入有效的 API Token。"
            );
            store.set_setting(&key, &secret::seal(input)?)?;
        } else {
            store
                .db
                .execute("DELETE FROM settings WHERE key=?1", [key])?;
        }
        Ok(())
    }
    fn read_fields(mut get: impl FnMut(&str) -> Option<String>) -> Self {
        let mut value = Self {
            enabled: get(KEY_ENABLED).as_deref() == Some("true"),
            ..Self::default()
        };
        if let Some(name) = get(KEY_PROVIDER) {
            value.provider = PRESETS
                .iter()
                .find(|p| p.id == name)
                .copied()
                .unwrap_or(PRESETS[0])
                .id
                .into();
        }
        if let Some(s) = get(KEY_ENDPOINT) {
            value.endpoint = s;
        }
        if let Some(s) = get(KEY_MODEL) {
            value.model = s;
        }
        if let Some(s) = get(KEY_TARGET_LANGUAGE) {
            value.target_language = s;
        }
        if let Some(s) = get(KEY_UNLOAD_LOCAL_MODEL_AFTER_RESPONSE) {
            value.unload_local_model_after_response = s == "true";
        }
        value
    }
    pub fn read(store: &Store) -> Self {
        Self::read_fields(|k| store.setting(k))
            .validate()
            .unwrap_or_default()
    }
    fn values(&self) -> [String; 6] {
        [
            self.enabled.to_string(),
            self.provider.clone(),
            self.endpoint.clone(),
            self.model.clone(),
            self.target_language.clone(),
            self.unload_local_model_after_response.to_string(),
        ]
    }
    pub fn save(&self, store: &Store) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &store.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let values = self.values();
        for (k, v) in KEYS.into_iter().zip(values) {
            tx.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",(k,v))?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// Flutter stores these six fields independently. Validate their effective combination before the first write.
pub(crate) fn migrate(
    tx: &rusqlite::Transaction<'_>,
    doc: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Result<usize> {
    use rusqlite::OptionalExtension;
    if !KEYS.iter().any(|key| doc.contains_key(*key)) {
        return Ok(0);
    }
    let mut fields = std::collections::BTreeMap::new();
    let mut pending = std::collections::BTreeSet::new();
    for key in KEYS {
        let current: Option<String> = tx
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        let done = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM imported WHERE section='presentation' AND id=?1)",
            [key],
            |r| r.get::<_, bool>(0),
        )?;
        if let Some(current) = current {
            fields.insert(key, current);
            if !done && doc.contains_key(key) {
                pending.insert(key);
            }
            continue;
        }
        if done {
            continue;
        }
        let Some(raw) = doc.get(key) else {
            continue;
        };
        let val = if matches!(key, KEY_ENABLED | KEY_UNLOAD_LOCAL_MODEL_AFTER_RESPONSE) {
            raw.as_bool().map(|b| b.to_string())
        } else {
            raw.as_str().map(str::to_owned)
        }
        .ok_or_else(|| anyhow!("旧版划词设置格式无效。"))?;
        fields.insert(key, val);
        pending.insert(key);
    }
    if pending.is_empty() {
        return Ok(0);
    }
    let valid = Config::read_fields(|k| fields.get(k).cloned()).validate()?;
    let mut count = 0;
    for (key, val) in KEYS
        .into_iter()
        .zip(valid.values())
        .filter(|(k, _)| pending.contains(k))
    {
        count += tx.execute(
            "INSERT OR IGNORE INTO settings(key,value) VALUES(?1,?2)",
            (key, val),
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO imported VALUES('presentation',?1)",
            [key],
        )?;
    }
    Ok(count)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrated_settings_validate_together_and_preserve_native_overrides() -> Result<()> {
        use serde_json::json;
        use std::collections::BTreeMap;
        let t = tempfile::tempdir()?;
        let db = Store::open(t.path(), false)?;
        let mut values = BTreeMap::from([
            (KEY_ENABLED.into(), json!(false)),
            (KEY_PROVIDER.into(), json!("lmStudio")),
            (KEY_ENDPOINT.into(), json!("https://bad.example")),
            (KEY_MODEL.into(), json!("fixture-model")),
            (KEY_TARGET_LANGUAGE.into(), json!("Deutsch")),
            (KEY_UNLOAD_LOCAL_MODEL_AFTER_RESPONSE.into(), json!(false)),
        ]);
        db.set_setting(KEY_MODEL, "native-model")?;
        let tx = db.db.unchecked_transaction()?;
        assert!(migrate(&tx, &values).is_err());
        assert_eq!(
            tx.query_row(
                "SELECT count(*) FROM settings WHERE key LIKE 'dingdong.selection.%'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        tx.rollback()?;
        values.insert(KEY_ENDPOINT.into(), json!("http://127.0.0.1:9898/v1"));
        let tx = db.db.unchecked_transaction()?;
        assert_eq!(migrate(&tx, &values)?, 5);
        tx.commit()?;
        assert_eq!(Config::read(&db).model, "native-model");
        assert_eq!(Config::read(&db).target_language, "Deutsch");
        db.db
            .execute("DELETE FROM settings WHERE key=?1", [KEY_TARGET_LANGUAGE])?;
        let tx = db.db.unchecked_transaction()?;
        assert_eq!(migrate(&tx, &values)?, 0);
        tx.commit()?;
        assert!(db.setting(KEY_TARGET_LANGUAGE).is_none());
        Ok(())
    }
    #[test]
    fn endpoint_scope_requires_safe_transport_and_separates_tokens() -> Result<()> {
        let mut c = Config::default();
        for bad in [
            "https://example.test/v1",
            "http://127.0.0.1:99?secret=x",
            "http://token@localhost:112",
            "http://localhost:710/#x",
        ] {
            c.endpoint = bad.into();
            assert!(c.url().is_err());
        }
        c.switch_provider(PRESETS[4]);
        c.endpoint = "http://[::1]:8123/v1".into();
        assert!(c.url().is_ok());
        assert!(!c.token_required());
        c.endpoint = "https://one.example/v1".into();
        let first = c.token_key()?;
        assert!(c.token_required());
        c.endpoint = "https://one.example/other".into();
        assert_eq!(first, c.token_key()?);
        for new_endpoint in ["https://two.example/v1", "https://one.example:9443/v1"] {
            c.endpoint = new_endpoint.into();
            assert_ne!(first, c.token_key()?);
        }
        c.switch_provider(PRESETS[5]);
        c.endpoint = "https://one.example/v1".into();
        assert_ne!(first, c.token_key()?);
        Ok(())
    }
    #[test]
    fn six_legacy_fields_roundtrip_atomically() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path(), false)?;
        let mut c = Config::default();
        c.switch_provider(PRESETS[1]);
        c.enabled = true;
        c.target_language = "Français".into();
        c.save(&db)?;
        assert_eq!(Config::read(&db), c);
        db.db.execute_batch("CREATE TRIGGER sel_fail BEFORE UPDATE ON settings WHEN NEW.key='dingdong.selection.model' BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;
        let mut n = c.clone();
        n.enabled = false;
        n.model = "different".into();
        assert!(n.save(&db).is_err());
        assert_eq!(Config::read(&db), c);
        Ok(())
    }
}
