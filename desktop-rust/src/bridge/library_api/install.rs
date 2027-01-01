use super::{crud, document, github, knowledge::display_path, scan::online_name};
use crate::{
    skill_packages::{self, Objects, PackageHistory, Snapshot},
    skill_store::{self, SkillRecord, WriteAction},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use url::Url;
fn parse(raw: &str) -> Result<Url> {
    let p = Path::new(raw.trim());
    if p.is_absolute() {
        return Url::from_file_path(p).map_err(|_| anyhow::anyhow!("Invalid absolute Skill path"));
    }
    let url = Url::parse(raw.trim())?;
    ensure!(
        matches!(url.scheme(), "file" | "https"),
        "Invalid Skill source"
    );
    Ok(url)
}
fn directory(url: &Url) -> Result<PathBuf> {
    let raw = url
        .to_file_path()
        .map_err(|_| anyhow::anyhow!("Invalid local Skill URL"))?;
    ensure!(raw.is_absolute(), "Invalid local Skill path");
    Ok(
        if raw
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("skill.md"))
        {
            raw.parent().context("Invalid Skill location")?.to_owned()
        } else {
            raw
        },
    )
}
fn key(url: &Url) -> Result<String> {
    if url.scheme() != "file" {
        return github::identity(url);
    }
    let p = directory(url)?;
    let canonical = p.canonicalize().unwrap_or(p);
    let text = display_path(&canonical);
    #[cfg(windows)]
    let text = text.to_lowercase();
    Ok(format!("file:{text}"))
}
fn conflict(code: &str, message: &str) -> (u16, Value) {
    (409, json!({"status":"error","code":code,"message":message}))
}
fn cache_dir(profile: &Path) -> Result<(Vec<fs::File>, PathBuf)> {
    let (pins, cache) = skill_packages::writable_owned_child(profile, "api-skill-sources")?;
    match fs::create_dir(&cache) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    let mut guards = pins;
    // Windows requires a writable parent handle for the atomic child-directory rename.
    guards.extend(skill_packages::writable_owned_child(&cache, "materialized")?.0);
    Ok((guards, cache))
}
pub(crate) fn cache_snapshot(profile: &Path, snapshot: &Snapshot) -> Result<PathBuf> {
    let (_pins, cache) = cache_dir(profile)?;
    let dest = cache.join(snapshot.digest());
    if dest.try_exists()? {
        ensure!(
            Snapshot::inspect_selected(&dest)?.digest() == snapshot.digest(),
            "Stored Skill copy changed"
        );
        return Ok(dest);
    }
    let staged = tempfile::tempdir_in(&cache)?;
    for path in snapshot.empty_directories() {
        fs::create_dir_all(staged.path().join(path))?;
    }
    for name in snapshot.files().keys() {
        let target = staged.path().join(name);
        fs::create_dir_all(target.parent().context("Invalid Skill file")?)?;
        let mut f = fs::File::create_new(target)?;
        snapshot.write_new_file(name, &mut f)?;
    }
    ensure!(
        Snapshot::inspect_selected(staged.path())?.digest() == snapshot.digest(),
        "Skill snapshot verification failed"
    );
    if let Err(error) = fs::rename(staged.path(), &dest)
        && (!dest.is_dir() || Snapshot::inspect_selected(&dest)?.digest() != snapshot.digest())
    {
        return Err(anyhow::Error::from(error).context("publish verified Skill directory"));
    }
    Ok(dest)
}
pub(super) fn source_in_use(db: &Connection, source: &str) -> Result<bool> {
    Ok(!sources(db, &key(&parse(source)?)?)?.is_empty())
}
fn sources(db: &Connection, identity: &str) -> Result<Vec<String>> {
    let mut q=db.prepare_cached("SELECT i.id,json_extract(m.document,'$.updateURL') FROM items i JOIN item_meta m USING(section,id) WHERE i.section='library' AND i.kind='skill' AND json_type(m.document,'$.updateURL')='text'")?;
    let mut rows = q.query([])?;
    let mut matches = vec![];
    while let Some(r) = rows.next()? {
        let raw = r.get_ref(1)?.as_str()?;
        // A remote identity can never match a local directory. Avoid resolving
        // user-owned filesystem paths when installing the bundled Skill.
        if let Ok(url) = parse(raw)
            && (url.scheme() == "file") == identity.starts_with("file:")
            && key(&url).is_ok_and(|k| k == identity)
        {
            matches.push(r.get(0)?);
        }
    }
    Ok(matches)
}
fn exact_names(db: &Connection, name: &str) -> Result<Vec<String>> {
    let mut q=db.prepare_cached("SELECT i.id,i.body FROM resource_policy p JOIN items i ON i.id=p.id AND i.section='library' WHERE i.kind='skill' AND p.skill_name=?1")?;
    let mut rows = q.query([name])?;
    let mut matches = vec![];
    while let Some(r) = rows.next()? {
        if online_name(r.get_ref(1)?.as_str()?).is_ok_and(|s| s == name) {
            matches.push(r.get(0)?);
        }
    }
    Ok(matches)
}
pub(super) fn install(store: &Store, p: &Value) -> Result<(u16, Value)> {
    install_inner(store, p, None)
}
pub(super) fn install_inner(
    store: &Store,
    p: &Value,
    edit: Option<&super::editor_skill::Intent>,
) -> Result<(u16, Value)> {
    let source = parse(p["source"].as_str().context("source is required")?)?;
    let reference = p["sourceReference"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(parse)
        .transpose()?;
    if let Some(r) = &reference {
        ensure!(
            r.scheme() == "file" && source.scheme() == "file",
            "sourceReference must be an absolute local Skill path"
        );
    }
    let identity = reference.as_ref().unwrap_or(&source);
    let identity_key = key(identity)?;
    let title = p["title"].as_str().unwrap_or("").trim();
    let group = p["group"].as_str().unwrap_or("").trim();
    let tags = p
        .get("tags")
        .map(|v| serde_json::from_value::<Vec<String>>(v.clone()))
        .transpose()?;
    let explicit = p["resourceId"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if let Some(id) = explicit
        && document::get(&store.db, id)?.is_none_or(|d| d["type"] != "skill")
    {
        return crud::error(404, "Resource not found");
    }
    let mut staged = None;
    let selected = if source.scheme() == "file" {
        let path = directory(&source)?;
        let _pins = skill_packages::pin_selected_directory(&path)?;
        path
    } else {
        let (_pins, cache) = cache_dir(&store.dir)?;
        let tmp = tempfile::tempdir_in(cache)?;
        github::download(&source, tmp.path())?;
        let path = tmp.path().to_owned();
        staged = Some(tmp);
        path
    };
    let objects = Objects::profile(&store.dir).context("prepare Skill object store")?;
    let next = PackageHistory::import_into(&objects, &selected)
        .context("import validated Skill into object store")?;
    let body = next.current().body()?;
    let name = online_name(&body)?;
    let package = cache_snapshot(&store.dir, next.current())
        .context("materialize accepted Skill snapshot")?;
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let matches = sources(&tx, &identity_key)?;
    if matches.len() > 1 {
        return Ok(conflict(
            "skill_source_conflict",
            "Multiple resources already use this Skill source.",
        ));
    }
    if explicit.is_some_and(|v| matches.first().is_some_and(|s| s != v)) {
        return Ok(conflict(
            "skill_identity_conflict",
            "The requested source and resource identify different Skills.",
        ));
    }
    let target = explicit
        .map(str::to_owned)
        .or_else(|| matches.first().cloned());
    let names = exact_names(&tx, &name)?;
    if names.len() > 1 || names.first().is_some_and(|v| target.as_ref() != Some(v)) {
        return Ok(conflict(
            "skill_name_conflict",
            "A different Skill source already uses this name.",
        ));
    }
    let id = target.clone().map(Ok).unwrap_or_else(|| store.new_id())?;
    let old = document::get(&tx, &id)?;
    if explicit.is_some() && old.as_ref().is_none_or(|d| d["type"] != "skill") {
        return crud::error(404, "Resource not found");
    }
    if let Some(intent) = edit {
        intent.verify(&tx, old.as_ref())?;
    }
    let mut record = if let Some(mut rec) = skill_store::load(store, &id)? {
        if rec.history.current_digest() == next.current_digest()
            && rec.body == body
            && let Some(old) = &old
            && (edit.is_none() || old["title"] == name)
        {
            return Ok((
                200,
                json!({"status":"unchanged","item":document::with_usage(&tx,old,true)?}),
            ));
        }
        let reviewed = rec.history.check_selected(&package)?;
        rec.history.apply_reviewed(&reviewed, reviewed.digest())?;
        rec
    } else {
        SkillRecord {
            id: id.clone(),
            title: name.clone(),
            slug: name.clone(),
            source: selected.clone(),
            body: body.clone(),
            history: next,
            bindings: vec![],
            ledger: Default::default(),
            version: 0,
        }
    };
    let now = chrono::Utc::now().to_rfc3339();
    let created = old.is_none();
    let mut doc=old.unwrap_or_else(||json!({"id":id,"type":"skill","group":"Skills","title":name,"source":"DingDong MCP","tags":[],"enabled":false,"activation":"taskMatch","createdAt":now}));
    if !title.is_empty() {
        doc["title"] = json!(title);
    }
    if !group.is_empty() {
        doc["group"] = json!(group);
    }
    if let Some(tags) = tags {
        doc["tags"] = json!(tags);
    }
    let was_enabled = doc["enabled"].as_bool().unwrap_or(true);
    if let Some(intent) = edit {
        intent.apply(&mut doc, &name);
    }
    record.title = doc["title"].as_str().unwrap_or(&name).into();
    record.slug = name;
    record.source = if staged.is_some() {
        package.clone()
    } else {
        selected
    };
    doc["content"] = json!(body);
    doc["updatedAt"] = json!(now);
    doc["updateURL"] = json!(identity.as_str());
    doc["packagePath"] = json!(display_path(&package));
    doc["skillPackageDigest"] = json!(record.history.current_digest());
    if super::native_delivery::occupied(store, &doc)? {
        return Ok(super::native_delivery::collision());
    }
    if created || record.version == 0 {
        crate::legacy::managed_skills::preserve_resource_scope(&tx, &id, &record.bindings)?;
    }
    skill_store::save_from_source_in(
        &tx,
        &mut record,
        WriteAction::Content,
        Some(identity.as_str()),
    )
    .context("write managed Skill history")?;
    document::replace_resource(&tx, &doc).context("save Skill resource metadata")?;
    tx.commit()?;
    if was_enabled != doc["enabled"].as_bool().unwrap_or(true) {
        super::native_delivery::sync(store, &doc)?;
    } else {
        super::native_delivery::sync_revision(store, &id)?;
    }
    Ok((
        if created { 201 } else { 200 },
        json!({"status":if created{"created"}else{"updated"},"item":document::with_usage(&store.db,&doc,true)?}),
    ))
}
