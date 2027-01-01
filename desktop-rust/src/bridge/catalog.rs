use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Manifest = BTreeMap<String, Vec<(String, [u8; 32])>>;
struct Snapshot {
    scope: String,
    hash: String,
    manifest: Manifest,
}

#[derive(Default)]
pub(super) struct CatalogCache {
    entries: VecDeque<Snapshot>,
}

fn digest(value: &impl Serialize) -> [u8; 32] {
    let mut h = Sha256::new();
    serde_json::to_writer(&mut h, value).expect("serialization of JSON data");
    h.finalize().into()
}
pub(crate) fn version(value: &impl Serialize) -> String {
    let bytes = digest(value);
    let mut text = String::with_capacity(64);
    use std::fmt::Write;
    for b in bytes {
        write!(&mut text, "{b:02x}").expect("format into String");
    }
    text
}

impl CatalogCache {
    pub fn reply(
        &mut self,
        scope: &str,
        mut active: Value,
        known: Option<&str>,
        delta: bool,
        presentation: &Value,
    ) -> Value {
        let hash = version(&(scope, &active, presentation));
        let hash = &hash[..12];
        let known = known.filter(|s| !s.is_empty());
        let mut change = None;
        if delta && let Some(next) = manifest(&active) {
            if known != Some(hash)
                && let Some(base) = self
                    .entries
                    .iter()
                    .find(|e| e.scope == scope && known == Some(e.hash.as_str()))
            {
                change = Some(diff(&base.manifest, &next, &mut active));
            }
            self.entries.retain(|e| e.scope != scope || e.hash != hash);
            self.entries.push_back(Snapshot {
                scope: scope.into(),
                hash: hash.into(),
                manifest: next,
            });
            if self.entries.len() > 64 {
                self.entries.pop_front();
            }
        }
        if known == Some(hash) {
            return json!({"status":"ok","unchanged":true,"hash":hash});
        }
        if let Some(change) = change {
            let mut response = json!({"status":"ok","mode":"delta","baseHash":known,"hash":hash});
            response["delta"] = change;
            return response;
        }
        let mut response = json!({"status":"ok","hash":hash});
        response["active"] = active;
        response
    }
}
fn manifest(active: &Value) -> Option<Manifest> {
    let mut output = Manifest::new();
    let mut total = 0;
    for (category, items) in active.as_object()? {
        let items = items.as_array()?;
        total += items.len();
        if total > 512 {
            return None;
        }
        let mut versions = Vec::with_capacity(items.len());
        for item in items {
            versions.push((item["id"].as_str()?.to_owned(), digest(item)));
        }
        output.insert(category.clone(), versions);
    }
    Some(output)
}
fn diff(previous: &Manifest, current: &Manifest, active: &mut Value) -> Value {
    let mut upsert = Map::new();
    let mut remove = Map::new();
    let mut order = Map::new();
    for key in previous
        .keys()
        .chain(current.keys())
        .collect::<BTreeSet<_>>()
    {
        let from = previous.get(key).map(Vec::as_slice).unwrap_or_default();
        let to = current.get(key).map(Vec::as_slice).unwrap_or_default();
        let old: BTreeMap<_, _> = from.iter().map(|(id, hash)| (id, hash)).collect();
        let now: BTreeSet<_> = to.iter().map(|(id, _)| id).collect();
        let changed = to
            .iter()
            .enumerate()
            .filter(|(_, (id, v))| old.get(id).copied() != Some(v))
            .map(|(index, _)| active[key][index].take())
            .collect::<Vec<_>>();
        let removed = from
            .iter()
            .filter(|(id, _)| !now.contains(id))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        if !changed.is_empty() {
            upsert.insert(key.clone(), Value::Array(changed));
        }
        if !removed.is_empty() {
            remove.insert(key.clone(), json!(removed));
        }
        if !from.iter().map(|i| &i.0).eq(to.iter().map(|i| &i.0)) {
            order.insert(
                key.clone(),
                json!(to.iter().map(|i| &i.0).collect::<Vec<_>>()),
            );
        }
    }
    let mut delta = json!({"remove":remove,"order":order});
    delta["upsert"] = Value::Object(upsert);
    delta
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_and_delta_replies_transfer_large_prompt_buffers() {
        let mut cache = CatalogCache::default();
        let mut known = None;
        for stamp in ["first", "second"] {
            let active = json!({"prompts":[{"id":"p","content":stamp.repeat(100_000)}]});
            let body = active["prompts"][0]["content"].as_str().unwrap().as_ptr();
            let expected = version(&("session", &active, &Value::Null));
            let out = cache.reply("session", active, known.as_deref(), true, &Value::Null);
            let list = if known.is_some() {
                &out["delta"]["upsert"]
            } else {
                &out["active"]
            };
            assert_eq!(
                list["prompts"][0]["content"].as_str().unwrap().as_ptr(),
                body
            );
            assert_eq!(out["hash"], &expected[..12]);
            known = Some(expected[..12].to_owned());
        }
    }
    #[test]
    fn acknowledgement_delta_order_and_scope() {
        let mut cache = CatalogCache::default();
        let a = json!({"prompts":[{"id":"b","content":"aa"},{"id":"a","content":"b"}],"knowledge":[{"id":"k"}]});
        let b = json!({"prompts":[{"id":"a","content":"B"},{"id":"b","content":"aa"}]});
        let initial = cache.reply("one", a.clone(), None, true, &Value::Null);
        let known = initial["hash"].as_str();
        assert_eq!(
            cache.reply("one", a.clone(), None, true, &Value::Null)["active"],
            a
        );
        assert_eq!(
            cache.reply("one", a.clone(), known, true, &Value::Null)["unchanged"],
            true
        );
        assert_eq!(
            cache.reply("two", a.clone(), known, true, &Value::Null)["active"],
            a
        );
        let changed = cache.reply("one", b.clone(), known, true, &Value::Null);
        assert_eq!(
            changed["delta"],
            json!({"upsert":{"prompts":[{"id":"a","content":"B"}]},"remove":{"knowledge":["k"]},"order":{"knowledge":[],"prompts":["a","b"]}})
        );
        assert_eq!(
            cache.reply("two", b.clone(), known, true, &Value::Null)["active"],
            b
        );
        let large =
            json!({"prompts":(0..513).map(|n|json!({"id":n.to_string()})).collect::<Vec<_>>()});
        assert!(
            cache
                .reply("one", large, known, true, &Value::Null)
                .get("active")
                .is_some()
        );
    }
}
