use crate::skill_packages::{self, Snapshot};
use anyhow::{Context, Result, ensure};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};
pub(super) fn ensure_tree(base: &Path, relative: &Path, create: bool) -> Result<PathBuf> {
    ensure!(
        base.is_absolute() && base.parent().is_some(),
        "Missing explicit project or home"
    );
    let mut parent = base.to_owned();
    let mut pins = skill_packages::pin_selected_directory(base)?;
    for part in relative.components() {
        let Component::Normal(name) = part else {
            anyhow::bail!("Unsafe Agent skill path")
        };
        parent.push(name);
        if create {
            match fs::create_dir(&parent) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            };
        }
        match fs::symlink_metadata(&parent) {
            Ok(_) => pins.extend(skill_packages::pin_selected_directory(&parent)?),
            Err(e) if !create && e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(parent)
}
fn observed(dest: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(dest) {
        Ok(_) => Ok(Some(Snapshot::inspect_selected(dest)?.digest())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn apply(
    snapshot: Option<&Snapshot>,
    root: &Path,
    slug: &str,
    previous: Option<&str>,
) -> Result<(String, Option<String>)> {
    skill_packages::valid_slug(slug)?;
    let dest = root.join(slug);
    let prior = previous.map(str::to_owned);
    if !root.try_exists()? && snapshot.is_none() {
        return Ok(("absent".into(), None));
    }
    let (_pins, anchored) = skill_packages::writable_owned_child(root, slug)?;
    ensure!(dest == anchored, "Invalid destination");
    let actual = match observed(&dest) {
        Ok(actual) => actual,
        Err(_) => {
            return Ok((
                if previous.is_some() {
                    "ownershipConflict"
                } else {
                    "legacyOwnershipRequired"
                }
                .into(),
                prior,
            ));
        }
    };
    if let Some(actual) = actual.as_deref() {
        if previous.is_none() {
            return Ok(("legacyOwnershipRequired".into(), None));
        }
        if Some(actual) != previous {
            return Ok(("ownershipConflict".into(), prior));
        }
    }
    if let Some(s) = snapshot {
        if actual.as_deref() != Some(s.digest().as_str()) {
            skill_packages::publish_owned(s, root, slug, previous)?;
        }
        let digest = observed(&dest)?.context("Skill disappeared after publish")?;
        ensure!(digest == s.digest(), "Published Skill changed");
        return Ok(("present".into(), Some(digest)));
    }
    if let Some(actual) = actual {
        let quarantine = tempfile::Builder::new()
            .prefix(".dingdong-withdraw-")
            .tempdir_in(root)?;
        let parked = quarantine.path().join("previous");
        fs::rename(&dest, &parked)?;
        let path = quarantine.keep();
        if observed(&parked).ok().flatten().as_ref() != Some(&actual) {
            if fs::symlink_metadata(&dest).is_err() {
                fs::rename(&parked, &dest)?;
                let _ = fs::remove_dir(&path);
            }
            return Ok(("ownershipConflict".into(), prior));
        }
        fs::remove_dir_all(&parked)?;
        fs::remove_dir(path)?;
    }
    Ok(("absent".into(), None))
}
