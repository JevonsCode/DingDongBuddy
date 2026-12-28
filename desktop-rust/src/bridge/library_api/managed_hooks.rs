use super::{delivery_disk, knowledge::display_path};
use crate::{session_launch::codex_rpc, skill_packages};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
const EVENTS: [&str; 2] = ["PostToolUse", "Stop"];
const RECEIPT: &str = ".dingdong-hook-receipts.json";
const LIMIT: u64 = 2 * 1024 * 1024;
fn is_safe_relative_path(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    for seg in s.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
        if !seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        {
            return false;
        }
    }
    s.rsplit('/').next() == Some("impeccable")
}

fn is_dingdong_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("dingdong:") else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    URL_SAFE_NO_PAD.decode(rest).is_ok()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn command(folder: &str, id: &str, digest: &str) -> Result<String> {
    ensure!(
        is_safe_relative_path(folder) && is_dingdong_id(id) && is_sha256_hex(digest),
        "Invalid managed design-check reference"
    );
    Ok(format!(
        "node {} --dingdong-deployment-id {} --dingdong-artifact-digest {}",
        json!(format!("{folder}/scripts/hook.mjs")),
        json!(id),
        json!(digest)
    ))
}
fn definitions(cmd: &str) -> Value {
    json!({"PostToolUse":{"matcher":"Edit|Write|apply_patch","hooks":[{"type":"command","command":cmd,"timeout":5,"statusMessage":"Checking UI changes"}]},
    "Stop":{"hooks":[{"type":"command","command":cmd,"timeout":30,"statusMessage":"Design deep pass"}]}})
}
fn family(v: &Value) -> bool {
    match v {
        Value::String(s) => s
            .replace('\\', "/")
            .contains("skills/impeccable/scripts/hook.mjs"),
        Value::Array(a) => a.iter().any(family),
        Value::Object(m) => m.values().any(family),
        _ => false,
    }
}
fn exact(hooks: &Value, entries: &Value) -> bool {
    EVENTS.iter().all(|&e| {
        hooks[e]
            .as_array()
            .is_some_and(|a| a.iter().filter(|row| **row == entries[e]).count() == 1)
    })
}
fn same_path(a: &str, b: &Path) -> bool {
    if a.is_empty() {
        return false;
    }
    let norm = |p: &Path| {
        display_path(&p.canonicalize().unwrap_or_else(|_| p.to_owned()))
            .replace('\\', "/")
            .to_lowercase()
    };
    norm(Path::new(a)) == norm(b)
}
fn checked_inventory(
    inventory: &Value,
    project: &Path,
    cmd: &str,
    local_family: bool,
) -> Result<bool> {
    let entries = inventory["data"]
        .as_array()
        .context("Codex did not return a project Hook inventory")?;
    let matched = entries
        .iter()
        .filter(|r| r["cwd"].as_str().is_some_and(|p| same_path(p, project)))
        .collect::<Vec<_>>();
    ensure!(
        matched.len() == 1,
        "Codex did not confirm a unique selected project"
    );
    let row = matched[0];
    ensure!(
        row["errors"].is_null() || row["errors"].as_array().is_some_and(Vec::is_empty),
        "Codex reported Hook configuration errors"
    );
    let installed = project.join(".codex/hooks.json");
    let inline = project.join(".codex/config.toml");
    let mut events = Vec::new();
    for entry in row["hooks"]
        .as_array()
        .context("Incomplete Codex Hook inventory")?
    {
        let path = entry["sourcePath"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("Codex Hook is missing its source")?;
        ensure!(
            !same_path(path, &inline),
            "Project inline Hooks already use .codex/config.toml"
        );
        if same_path(path, &installed) {
            continue;
        }
        let handler = entry["handlerType"]
            .as_str()
            .context("Invalid Codex Hook handler")?;
        if !handler.eq_ignore_ascii_case("command") {
            continue;
        }
        let value = entry["command"]
            .as_str()
            .context("Incomplete Codex Hook command")?;
        if !family(&json!(value)) {
            continue;
        }
        let event = entry["eventName"].as_str().context("Missing Hook event")?;
        ensure!(
            !local_family && entry["enabled"] == true && value == cmd,
            "Another Codex source has an overlapping Impeccable Hook"
        );
        events.push(event.replace('_', "").to_lowercase());
    }
    if events.is_empty() {
        return Ok(false);
    }
    events.sort();
    ensure!(
        events == ["posttooluse", "stop"],
        "Incomplete or duplicate externally managed design Hooks"
    );
    Ok(true)
}
fn inventory(project: &Path) -> Result<Value> {
    let program = std::env::var_os("CODEX_CLI_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .or_else(|| crate::session_launch::executable("codex"))
        .context(
            "Codex App Server is unavailable; review project Hooks in Codex and reconcile again",
        )?;
    let root = project.to_owned();
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    codex_rpc::run(
        &program,
        home.as_deref(),
        Duration::from_secs(8),
        move |reader, writer| {
            let mut rpc = codex_rpc::Connection::start(
                reader,
                writer,
                json!({"experimentalApi":true,"requestAttestation":false}),
            )?;
            rpc.request("hooks/list", json!({"cwds":[root]}))
        },
    )
}
fn read(dir: &Path, name: &str) -> Result<Option<String>> {
    match fs::symlink_metadata(dir.join(name)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(_) => {
            let mut s = String::new();
            let f = skill_packages::open_selected_file(dir, name)?;
            ensure!(
                f.metadata()?.len() <= LIMIT,
                "Codex Hook configuration exceeds 2 MiB"
            );
            f.take(LIMIT + 1).read_to_string(&mut s)?;
            ensure!(
                s.len() <= LIMIT as usize,
                "Codex Hook configuration exceeds 2 MiB"
            );
            Ok(Some(s))
        }
    }
}
fn replace(dir: &Path, name: &str, old: Option<&str>, next: Option<&str>) -> Result<()> {
    let tmp = if let Some(text) = next {
        let mut t = tempfile::NamedTempFile::new_in(dir)?;
        t.write_all(text.as_bytes())?;
        t.as_file().sync_all()?;
        Some(t)
    } else {
        None
    };
    ensure!(
        read(dir, name)?.as_deref() == old,
        "Codex Hook file changed while editing"
    );
    match tmp {
        Some(t) if old.is_some() => {
            t.persist(dir.join(name))?;
        }
        Some(t) => {
            t.persist_noclobber(dir.join(name))?;
        }
        None if old.is_some() => fs::remove_file(dir.join(name))?,
        None => (),
    };
    Ok(())
}
fn decode(raw: Option<&str>) -> Result<Value> {
    let value = raw
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_else(|| json!({}));
    ensure!(
        value.is_object(),
        "Codex Hook configuration must be a JSON object"
    );
    Ok(value)
}
pub(super) fn reconcile(
    project: &Path,
    folder: &Path,
    id: &str,
    digest: Option<&str>,
) -> Result<(&'static str, &'static str)> {
    reconcile_with(project, folder, id, digest, inventory)
}
fn reconcile_with(
    project: &Path,
    folder: &Path,
    id: &str,
    digest: Option<&str>,
    fetch: impl FnOnce(&Path) -> Result<Value>,
) -> Result<(&'static str, &'static str)> {
    let relative = folder
        .to_str()
        .context("Invalid Agent Skill folder")?
        .replace('\\', "/");
    let cmd = digest.map(|d| command(&relative, id, d)).transpose()?;
    let dir = delivery_disk::ensure_tree(project, Path::new(".codex"), false)?;
    if !dir.try_exists()? {
        if digest.is_none() {
            return Ok(("absent", "unknown"));
        }
        let info = fetch(project)?;
        if checked_inventory(&info, project, cmd.as_deref().unwrap_or(""), false)? {
            return Ok(("externalSatisfied", "unknown"));
        }
        delivery_disk::ensure_tree(project, Path::new(".codex"), true)?;
        return disk(
            &dir,
            &relative,
            id,
            digest,
            cmd.as_deref(),
            Some((&info, project)),
        );
    }
    let info = if cmd.is_some() {
        Some(fetch(project)?)
    } else {
        None
    };
    disk(
        &dir,
        &relative,
        id,
        digest,
        cmd.as_deref(),
        info.as_ref().map(|v| (v, project)),
    )
}
fn disk(
    dir: &Path,
    relative: &str,
    id: &str,
    digest: Option<&str>,
    cmd: Option<&str>,
    inventory: Option<(&Value, &Path)>,
) -> Result<(&'static str, &'static str)> {
    let (_pins, _) = skill_packages::writable_owned_child(dir, "hooks.json")?;
    let lock = dir.join(".dingdong-hook-integration.lock");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)
    {
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    };
    let lock = skill_packages::open_selected_file(dir, ".dingdong-hook-integration.lock")?;
    lock.try_lock()
        .context("Codex Hook configuration is being edited")?;
    let before = read(dir, "hooks.json")?;
    let receipt_before = read(dir, RECEIPT)?;
    let mut manifest = decode(before.as_deref())?;
    let mut receipt = decode(receipt_before.as_deref())?;
    if receipt_before.is_none() {
        receipt = json!({"schemaVersion":1,"deployments":{}});
    }
    ensure!(
        receipt["schemaVersion"] == 1 && receipt["deployments"].is_object(),
        "Malformed DingDong Hook receipt"
    );
    if manifest.get("hooks").is_none() {
        manifest["hooks"] = json!({});
    }
    ensure!(
        manifest["hooks"]
            .as_object()
            .is_some_and(|o| o.values().all(Value::is_array)),
        "Codex Hook events must contain arrays"
    );
    let key = format!("dingdong:codex-project:{id}");
    let owned = receipt["deployments"].get(&key).cloned();
    let mut old_entries = json!({});
    if let Some(previous) = &owned {
        ensure!(
            previous["deploymentId"] == id,
            "DingDong Hook receipt identifies another deployment"
        );
        let previous_command = command(
            relative,
            id,
            previous["artifactDigest"]
                .as_str()
                .context("Missing owned Hook digest")?,
        )?;
        let expected = definitions(&previous_command);
        let list = previous["ownedEntries"]
            .as_array()
            .context("Invalid owned Hook receipt")?;
        ensure!(list.len() == EVENTS.len(), "Incomplete Hook receipt");
        for &event in &EVENTS {
            let row = list
                .iter()
                .find(|r| r["event"] == event)
                .context("Missing owned Hook event")?;
            ensure!(
                row["ownedKey"] == format!("{key}:{event}") && row["definition"] == expected[event],
                "Invalid design Hook ownership"
            );
            old_entries[event] = row["definition"].clone();
        }
        ensure!(
            exact(&manifest["hooks"], &old_entries),
            "Owned Codex Hook entries changed after installation"
        );
    }
    let family_count = manifest["hooks"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|a| a.as_array().into_iter().flatten())
        .filter(|v| family(v))
        .count();
    if let (Some((info, project)), Some(cmd)) = (inventory, cmd)
        && checked_inventory(info, project, cmd, owned.is_some() || family_count > 0)?
    {
        return Ok(("externalSatisfied", "unknown"));
    }
    let next_entries = cmd.map(definitions);
    if owned.is_none() {
        if let Some(entries) = &next_entries {
            if family_count == EVENTS.len() && exact(&manifest["hooks"], entries) {
                return Ok(("externalSatisfied", "unknown"));
            }
            ensure!(
                family_count == 0,
                "A different Impeccable Hook already exists"
            );
        } else {
            return Ok((
                if family_count == 0 {
                    "absent"
                } else {
                    "externalSatisfied"
                },
                "unknown",
            ));
        }
    } else {
        ensure!(
            family_count == EVENTS.len(),
            "Unexpected duplicate Impeccable Hook entries"
        );
        if next_entries.as_ref() == Some(&old_entries) {
            return Ok(("unchanged", "pending"));
        }
        for &event in &EVENTS {
            manifest["hooks"][event]
                .as_array_mut()
                .context("Missing Hook event")?
                .retain(|row| row != &old_entries[event]);
        }
    }
    if let Some(entries) = &next_entries {
        for &event in &EVENTS {
            if manifest["hooks"].get(event).is_none() {
                manifest["hooks"][event] = json!([]);
            }
            manifest["hooks"][event]
                .as_array_mut()
                .context("Malformed Hook event")?
                .push(entries[event].clone());
        }
        let owned_rows=EVENTS.iter().map(|&event|json!({"ownedKey":format!("{key}:{event}"),"event":event,"definition":entries[event]})).collect::<Vec<_>>();
        receipt["deployments"][&key] = json!({"deploymentId":id,"artifactDigest":digest.context("Missing verified artifact")?,"trustState":"pending","ownedEntries":owned_rows});
    } else {
        receipt["deployments"].as_object_mut().unwrap().remove(&key);
    }
    let next_manifest = serde_json::to_string_pretty(&manifest)? + "\n";
    let next_receipt = if receipt["deployments"].as_object().unwrap().is_empty() {
        None
    } else {
        Some(serde_json::to_string_pretty(&receipt)? + "\n")
    };
    replace(dir, "hooks.json", before.as_deref(), Some(&next_manifest))?;
    if let Err(e) = replace(
        dir,
        RECEIPT,
        receipt_before.as_deref(),
        next_receipt.as_deref(),
    ) {
        replace(dir, "hooks.json", Some(&next_manifest), before.as_deref())
            .context("Hook receipt write and rollback failed; review project settings")?;
        return Err(e);
    }
    Ok((
        if next_entries.is_none() {
            "removed"
        } else if owned.is_some() {
            "updated"
        } else {
            "installed"
        },
        "pending",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_hook_uses_two_fixed_owned_definitions_preserves_external_entries_and_requires_inventory()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let folder = Path::new(".agents/skills/impeccable");
        let id = "dingdong:cWE";
        let hash = "0".repeat(64);
        fs::create_dir(root.join(".codex"))?;
        let target = root.join(".codex/hooks.json");
        let initial=json!({"custom":{"keep":true},"hooks":{"Stop":[{"hooks":[{"type":"command","command":"user-custom"}]}]}}).to_string();
        fs::write(&target, &initial)?;
        let inventory = |p: &Path| Ok(json!({"data":[{"cwd":p,"hooks":[],"errors":[]}]}));
        assert!(
            reconcile_with(root, folder, id, Some(&hash), |_| anyhow::bail!(
                "test inventory unavailable"
            ))
            .is_err()
        );
        assert_eq!(fs::read_to_string(&target)?, initial);
        assert_eq!(
            reconcile_with(root, folder, id, Some(&hash), inventory)?.0,
            "installed"
        );
        let written = fs::read_to_string(&target)?;
        let mut doc: Value = serde_json::from_str(&written)?;
        assert_eq!(doc["custom"]["keep"], true);
        assert_eq!(
            doc["hooks"]["Stop"][0]["hooks"][0]["command"],
            "user-custom"
        );
        assert_eq!(
            doc["hooks"]["PostToolUse"][0]["matcher"],
            "Edit|Write|apply_patch"
        );
        let cmd = doc["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert_eq!(
            cmd,
            format!(
                "node \".agents/skills/impeccable/scripts/hook.mjs\" --dingdong-deployment-id \"{id}\" --dingdong-artifact-digest \"{hash}\""
            )
        );
        assert_eq!(
            reconcile_with(root, folder, id, Some(&hash), inventory)?.0,
            "unchanged"
        );
        doc["hooks"]["PostToolUse"][0]["hooks"][0]["timeout"] = json!(9);
        let edited = doc.to_string();
        fs::write(&target, &edited)?;
        assert!(reconcile_with(root, folder, id, None, inventory).is_err());
        assert_eq!(fs::read_to_string(&target)?, edited);
        fs::write(&target, written)?;
        assert_eq!(
            reconcile_with(root, folder, id, None, inventory)?.0,
            "removed"
        );
        let r: Value = serde_json::from_slice(&fs::read(&target)?)?;
        assert_eq!(r["hooks"]["Stop"].as_array().unwrap().len(), 1);
        let external = |p: &Path| {
            Ok(
                json!({"data":[{"cwd":p,"hooks":[{"sourcePath":p.join(".codex/config.toml"),"handlerType":"command","command":"user-custom","eventName":"Stop","enabled":true}]}]}),
            )
        };
        assert!(reconcile_with(root, folder, id, Some(&hash), external).is_err());
        assert!(!root.join(".codex").join(RECEIPT).exists());
        Ok(())
    }
}
