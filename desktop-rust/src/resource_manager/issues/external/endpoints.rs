use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) fn url(raw: &str) -> Option<[u8; 32]> {
    let value = url::Url::parse(raw.trim()).ok()?;
    let host = value.host_str()?.to_lowercase();
    let path = value.path().strip_suffix('/').unwrap_or(value.path());
    Some(hash(&(
        "url",
        value.scheme(),
        host,
        value.port(),
        path,
        value.query(),
    )))
}
pub(super) fn command(command: &str, args: &[String]) -> Option<[u8; 32]> {
    let command = command.trim();
    (!command.is_empty()).then(|| hash(&("command", command, args)))
}
pub(super) fn external(entry: &Value) -> Option<[u8; 32]> {
    if let Some(raw) = ["url", "httpUrl", "serverUrl"]
        .iter()
        .find_map(|k| entry.get(k).filter(|v| !v.is_null()))
    {
        return raw.as_str().and_then(url);
    }
    match &entry["command"] {
        Value::String(cmd) => {
            let args = entry["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>();
            command(cmd, &args)
        }
        Value::Array(parts) => {
            let (head, args) = parts.split_first()?;
            let args = args
                .iter()
                .map(|a| Some(a.as_str()?.to_owned()))
                .collect::<Option<Vec<_>>>()?;
            command(head.as_str()?, &args)
        }
        _ => None,
    }
}
pub(super) fn entry_proof(entry: &Value) -> [u8; 32] {
    hash(entry)
}
fn hash(value: &impl serde::Serialize) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(value).expect("JSON endpoint fields serialize")).into()
}
