use super::{files, format, inbox, persist};
use crate::store::Store;
use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn prepare_link(dir: &std::path::Path, url: &str) -> Result<persist::Prepared> {
    let content = files::fetch_online(url)?;
    let items = format::parse_bundle(content.as_bytes())?;
    anyhow::ensure!(!items.is_empty(), "资源包为空");
    persist::prepare(&Store::reader(dir)?, items, files::fetch_online)
}

pub(super) fn review_device(
    dir: &Path,
    id: &str,
) -> Result<(Vec<format::Candidate>, Vec<persist::Outcome>)> {
    let store = Store::reader(dir)?;
    let content = inbox::read(&store, id)?;
    let items = format::parse_bundle(&content)?;
    let outcomes = persist::inspect(&store, &items)?;
    Ok((items, outcomes))
}

pub(super) fn outbox(store: &Store, ids: &[String]) -> Result<PathBuf> {
    anyhow::ensure!(!ids.is_empty(), "请选择要发送的资源");
    let (_root_pins, outbox_dir) =
        crate::skill_packages::writable_owned_child(&store.dir, "bundle-outbox")?;
    match fs::create_dir(&outbox_dir) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    let send_id = store.new_id()?;
    let (_outbox_pins, send_dir) =
        crate::skill_packages::writable_owned_child(&outbox_dir, &send_id)?;
    fs::create_dir(&send_dir)?;
    let (pins, path) =
        crate::skill_packages::writable_owned_child(&send_dir, "dingdong-resources.json")?;
    let outcome = files::write_export(store, Some(ids), &path, inbox::LIMIT).and_then(|count| {
        anyhow::ensure!(count > 0, "所选资源已移除");
        Ok(())
    });
    drop(pins);
    if let Err(e) = outcome {
        discard_outbox(&store.dir, &path);
        return Err(e);
    }
    Ok(path)
}
/// Delete only a uniquely generated bundle owned by this profile, once the durable transfer no longer needs it.
pub(crate) fn discard_outbox(profile: &Path, path: &Path) {
    let Ok(relative) = path.strip_prefix(profile.join("bundle-outbox")) else {
        return;
    };
    let mut parts = relative.components();
    let (Some(std::path::Component::Normal(id)), Some(std::path::Component::Normal(name)), None) =
        (parts.next(), parts.next(), parts.next())
    else {
        return;
    };
    let Some(id) = id
        .to_str()
        .filter(|v| v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return;
    };
    if name != "dingdong-resources.json" {
        return;
    }
    let outbox = profile.join("bundle-outbox");
    let Ok((_parent, parent)) = crate::skill_packages::writable_owned_child(&outbox, id) else {
        return;
    };
    if let Ok((pins, file)) =
        crate::skill_packages::writable_owned_child(&parent, "dingdong-resources.json")
    {
        let _ = fs::remove_file(file);
        drop(pins);
        let _ = fs::remove_dir(parent.join(".anchor"));
        let _ = fs::remove_dir(parent);
    }
}
