//! Flutter 1.12 stores immutable JSON snapshots under the selected library.
//! Only hashes become filenames. Never unpack entries, follow URLs or apply modes.
use super::{Manifest, Snapshot};
use crate::skill_packages::{
    Objects, PackageHistory, objects, open_selected_child, pin_selected_directory, valid_relative,
};
use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{
    Deserialize, Serialize,
    de::{Error as _, MapAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Cursor, Read},
    path::Path,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Index {
    format: u8,
    resource_id: String,
    versions: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    number: usize,
    created_at: chrono::DateTime<chrono::Utc>,
    source: Source,
    snapshot_id: String,
    restored_from: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Initial,
    Manual,
    Online,
    Restored,
}

// Kept by version number, since two events with the same files can have
// different titles, provenance or executable flags. Never grant new permissions.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(in crate::skill_packages) struct Origin {
    entry: Entry,
    title: String,
    package: bool,
    executable: Vec<String>,
    // None denotes an old/native record with unknown provenance. Empty
    // denotes a local snapshot with no supported update link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored<'a> {
    title: String,
    document: String,
    #[serde(rename = "sourceUrl")]
    source_url: Option<String>,
    has_package: bool,
    directories: Vec<String>,
    #[serde(borrow, deserialize_with = "unique_files")]
    files: BTreeMap<String, Encoded<'a>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Encoded<'a> {
    data: &'a str,
    executable: bool,
}

fn unique_files<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<String, Encoded<'de>>, D::Error> {
    struct Files;
    impl<'de> Visitor<'de> for Files {
        type Value = BTreeMap<String, Encoded<'de>>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a unique map of Skill files")
        }
        fn visit_map<M: MapAccess<'de>>(
            self,
            mut map: M,
        ) -> std::result::Result<Self::Value, M::Error> {
            let mut files = BTreeMap::new();
            while let Some((name, file)) = map.next_entry()? {
                if files.len() >= 4096 || files.insert(name, file).is_some() {
                    return Err(M::Error::custom("duplicate or excessive Skill files"));
                }
            }
            Ok(files)
        }
    }
    d.deserialize_map(Files)
}

fn read(dir: &Path, name: &str, limit: u64) -> io::Result<Vec<u8>> {
    let f = open_selected_child(dir, name)?;
    let size = f.metadata()?.len();
    if size > limit {
        return Err(io::Error::other("oversized Skill history"));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    f.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(io::Error::other("Skill history changed"));
    }
    Ok(bytes)
}

impl PackageHistory {
    pub(crate) fn imported_at(&self, index: usize) -> Option<chrono::DateTime<chrono::Utc>> {
        self.flutter
            .get(index)
            .map(|origin| origin.entry.created_at)
            .filter(|date| date.timestamp_millis() != 0)
    }

    /// Expand the single current revision only after validating the entire chain.
    pub(crate) fn import_flutter(&mut self, selected: &Path, id: &str) -> Result<usize> {
        if self.events.len() != 1 || !self.flutter.is_empty() {
            return Ok(0);
        }
        let Some(original) = index_bytes(selected, id)? else {
            return Ok(0);
        };
        self.expand(selected, id, original, true)
    }

    pub(crate) fn flutter_text(
        profile: &Path,
        selected: &Path,
        id: &str,
        body: &str,
    ) -> Result<Option<Self>> {
        let Some(original) = index_bytes(selected, id)? else {
            return Ok(None);
        };
        let objects = Objects::profile(profile)?;
        let current = text_snapshot(&objects, body)?;
        let mut history = Self {
            events: vec![current.digest()],
            current,
            flutter: Vec::new(),
        };
        history.expand(selected, id, original, false)?;
        Ok(Some(history))
    }

    fn expand(
        &mut self,
        selected: &Path,
        id: &str,
        original: Vec<u8>,
        package: bool,
    ) -> Result<usize> {
        let root = selected.join("Skill History");
        let index: Index = serde_json::from_slice(&original)?;
        ensure!(
            index.format == 1
                && index.resource_id == id
                && !id.is_empty()
                && (1..=4096).contains(&index.versions.len())
        );
        for (i, e) in index.versions.iter().enumerate() {
            ensure!(e.number == i + 1 && objects::valid_hash(&e.snapshot_id));
            if let Some(n) = e.restored_from {
                ensure!(matches!(e.source, Source::Restored) && (1..=i).contains(&n));
            }
        }
        let snapshots = root.join("snapshots");
        let _pins = pin_selected_directory(&snapshots)?;
        let mut budget = 1_u64 << 30;
        let mut events = Vec::new();
        let mut origins = Vec::new();
        let mut metadata = 0;
        for entry in index.versions.into_iter().rev() {
            let bytes = read(
                &snapshots,
                &format!("{}.json", entry.snapshot_id),
                budget.min(216 << 20),
            )?;
            budget -= bytes.len() as u64;
            ensure!(format!("{:x}", Sha256::digest(&bytes)) == entry.snapshot_id);
            let (snapshot, origin) = decode(self.current.objects()?, entry, &bytes)?;
            let digest = snapshot.digest();
            if events.is_empty() {
                ensure!(origin.package == package && digest == self.current_digest());
            }
            metadata += serde_json::to_vec(&origin)?.len();
            ensure!(metadata <= 4 << 20);
            snapshot.persist_manifest()?;
            events.push(digest);
            origins.push(origin);
        }
        ensure!(index_bytes(selected, id)?.as_ref() == Some(&original));
        events.reverse();
        origins.reverse();
        self.events = events;
        self.flutter = origins;
        Ok(self.events.len())
    }
}

fn decode(objects: &Objects, entry: Entry, bytes: &[u8]) -> Result<(Snapshot, Origin)> {
    let stored: Stored<'_> = serde_json::from_slice(bytes)?;
    ensure!(
        stored.directories.len() <= 4096
            && stored.document.len() <= 32 << 20
            && stored.title.len() <= 65536
    );
    let mut empty_dirs = BTreeSet::new();
    for dir in stored.directories {
        valid_relative(&dir)?;
        ensure!(empty_dirs.insert(dir));
    }
    let mut files = BTreeMap::new();
    let mut executable = Vec::new();
    if !stored.has_package {
        ensure!(stored.files.is_empty() && empty_dirs.is_empty());
        files.insert(
            "SKILL.md".into(),
            objects.capture(&mut Cursor::new(stored.document.as_bytes()), 32 << 20)?,
        );
    } else {
        let mut total = 0;
        for (name, encoded) in stored.files {
            valid_relative(&name)?;
            ensure!(encoded.data.len() <= (32_usize << 20).div_ceil(3) * 4);
            let data = STANDARD.decode(encoded.data)?;
            total += data.len();
            ensure!(total <= 128 << 20 && data.len() <= 32 << 20);
            if name == "SKILL.md" {
                ensure!(data == stored.document.as_bytes() && !data.contains(&0));
            }
            if encoded.executable {
                executable.push(name.clone());
            }
            let mut file = objects.capture(&mut Cursor::new(data), 32 << 20)?;
            file.executable = cfg!(unix) && encoded.executable;
            files.insert(name, file);
        }
    }
    // Flutter lists every directory. The native manifest keeps only empty leaves.
    let mut parents = BTreeSet::new();
    for path in files.keys().chain(empty_dirs.iter()) {
        let mut current = path.as_str();
        while let Some((parent, _)) = current.rsplit_once('/') {
            ensure!(empty_dirs.contains(parent));
            parents.insert(parent.to_owned());
            current = parent;
        }
    }
    empty_dirs.retain(|p| !parents.contains(p));
    let snapshot = Snapshot {
        manifest: Manifest { files, empty_dirs },
        objects: Some(objects.clone()),
    };
    snapshot.validate()?;
    for blob in snapshot.files().values() {
        objects.copy_verified(blob, &mut io::sink())?;
    }
    Ok((
        snapshot,
        Origin {
            entry,
            title: stored.title,
            package: stored.has_package,
            update: Some(
                stored
                    .source_url
                    .as_deref()
                    .filter(|_| stored.has_package)
                    .and_then(crate::bridge::library_api::historical_source)
                    .unwrap_or_default()
                    .to_owned(),
            ),
            executable,
        },
    ))
}

fn index_bytes(selected: &Path, id: &str) -> io::Result<Option<Vec<u8>>> {
    let dir = selected.join("Skill History").join("manifests");
    let name = format!("{:x}.json", Sha256::digest(id.as_bytes()));
    match read(&dir, &name, 4 << 20) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}

fn text_snapshot(objects: &Objects, body: &str) -> Result<Snapshot> {
    let snapshot = Snapshot::from_bytes(objects, &[("SKILL.md", body.as_bytes())])?;
    snapshot.persist_manifest()?;
    Ok(snapshot)
}

impl PackageHistory {
    pub(crate) fn update_source(&self, index: usize) -> Option<&str> {
        let origin = self.flutter.get(index)?;
        if !origin.package {
            return Some("");
        }
        let url = origin.update.as_deref()?;
        Some(crate::bridge::library_api::historical_source(url).unwrap_or_default())
    }

    // Other platforms retain Flutter's markers for comparison without
    // ever applying Unix modes to their files.
    pub(crate) fn comparison_snapshot(&self, index: usize) -> Result<Snapshot> {
        let mut snapshot = self.revision(index)?;
        if !cfg!(unix)
            && let Some(origin) = self.flutter.get(index)
        {
            for name in &origin.executable {
                snapshot
                    .manifest
                    .files
                    .get_mut(name)
                    .ok_or_else(|| io::Error::other("invalid file mode record"))?
                    .executable = true;
            }
        }
        Ok(snapshot)
    }

    pub(crate) fn text_title(&self, index: usize) -> Option<&str> {
        self.flutter.get(index).map(|v| v.title.as_str())
    }
    pub(crate) fn text_only(&self, index: usize) -> bool {
        self.flutter.get(index).is_some_and(|v| !v.package)
    }
    pub(crate) fn first_text(profile: &Path, title: &str, body: &str, stamp: i64) -> Result<Self> {
        let current = text_snapshot(&Objects::profile(profile)?, body)?;
        let mut history = Self {
            current,
            events: Vec::new(),
            flutter: Vec::new(),
        };
        history.note_text(title, stamp, None)?;
        Ok(history)
    }
    pub(crate) fn append_text(
        &mut self,
        title: &str,
        body: &str,
        stamp: i64,
        restored: Option<usize>,
    ) -> Result<()> {
        self.current = text_snapshot(self.current.objects()?, body)?;
        self.note_text(title, stamp, restored)
    }
    fn note_text(&mut self, title: &str, stamp: i64, restored: Option<usize>) -> Result<()> {
        ensure!(self.events.len() == self.flutter.len());
        let source = if restored.is_some() {
            Source::Restored
        } else if self.events.is_empty() {
            Source::Initial
        } else {
            Source::Manual
        };
        let digest = self.current.digest();
        self.events.push(digest.clone());
        self.flutter.push(Origin {
            title: title.into(),
            package: false,
            update: Some(String::new()),
            executable: Vec::new(),
            entry: Entry {
                number: self.events.len(),
                created_at: chrono::DateTime::from_timestamp_millis(stamp).unwrap_or_default(),
                source,
                snapshot_id: digest,
                restored_from: restored.map(|index| index + 1),
            },
        });
        Ok(())
    }
}

impl PackageHistory {
    /// A native package may predate per-version labels. Keep unknown dates
    /// unknown, and never infer the type from the number of files.
    pub(crate) fn record_package_events(&mut self, title: &str) {
        self.note_package_source(title, None);
    }

    pub(crate) fn note_package_source(&mut self, title: &str, installed: Option<&str>) {
        let link = installed.and_then(crate::bridge::library_api::historical_source);
        if self.flutter.is_empty() && link.is_none() {
            return;
        }
        while self.flutter.len() < self.events.len() {
            let idx = self.flutter.len();
            let current = idx + 1 == self.events.len();
            self.flutter.push(Origin {
                title: title.into(),
                package: true,
                update: None,
                executable: if current {
                    self.current
                        .files()
                        .iter()
                        .filter(|(_, v)| v.executable)
                        .map(|(k, _)| k.clone())
                        .collect()
                } else {
                    Vec::new()
                },
                entry: Entry {
                    number: idx + 1,
                    source: Source::Manual,
                    snapshot_id: self.events[idx].clone(),
                    restored_from: None,
                    created_at: if current {
                        chrono::Utc::now()
                    } else {
                        Default::default()
                    },
                },
            });
        }
        if let Some(url) = link
            && let Some(current) = self.flutter.last_mut()
        {
            current.update = Some(url.to_owned());
            current.entry.source = Source::Online;
        }
    }

    pub(crate) fn adopt_text(&mut self, prior: Self, title: &str) -> Result<()> {
        ensure!(self.events.len() == 1 && self.flutter.is_empty());
        ensure!(
            prior.events.len() == prior.flutter.len() && prior.text_only(prior.events.len() - 1)
        );
        ensure!(self.current.objects()?.directory() == prior.current.objects()?.directory());
        self.events.splice(..0, prior.events);
        self.flutter = prior.flutter;
        self.record_package_events(title);
        Ok(())
    }

    /// Select by event, not by content hash. Equal bytes can represent
    /// distinct titles, or the transition from a document to a one-file package.
    pub(crate) fn restored_event(&self, index: usize, title: &str, managed: bool) -> Result<Self> {
        ensure!(index < self.events.len() - 1);
        let mut next = self.clone();
        next.record_package_events(title);
        let mut selected = next.flutter.get(index).cloned();
        let target = &self.events[index];
        if !next.restore(target)? {
            for path in next.current.files().keys() {
                next.current.copy_file(path, &mut io::sink())?;
            }
            next.events.push(target.clone());
        }
        if !managed {
            ensure!(
                self.text_only(index)
                    && next.current.files().len() == 1
                    && next.current.empty_directories().is_empty(),
                "历史版本包含附件，不能只恢复正文"
            );
        }
        if let Some(origin) = &mut selected {
            origin.package = managed;
            origin.entry.number = next.events.len();
            origin.entry.created_at = chrono::Utc::now();
            origin.entry.source = Source::Restored;
            origin.entry.restored_from = Some(index + 1);
            if origin.title.trim().is_empty() {
                origin.title = title.to_owned();
            }
            next.flutter.push(origin.clone());
        }
        Ok(next)
    }

    pub(crate) fn is_distinct_version(
        &self,
        index: usize,
        current_title: &str,
        managed: bool,
    ) -> bool {
        let current = self.events.len() - 1;
        index < current
            && (self.events[index] != self.current_digest()
                || self.text_only(index) == managed
                // A known local version can detach an active URL even when
                // a native event has no corresponding source metadata.
                || self.update_source(index).is_some_and(|url| Some(url) != self.update_source(current))
                || (!cfg!(unix)
                    && self.flutter.get(index).is_some_and(|v| {
                        v.executable.as_slice()
                            != self
                                .flutter
                                .get(current)
                                .map_or(&[][..], |v| v.executable.as_slice())
                    }))
                || self
                    .text_title(index)
                    .is_some_and(|name| !name.trim().is_empty() && name != current_title))
    }
}
