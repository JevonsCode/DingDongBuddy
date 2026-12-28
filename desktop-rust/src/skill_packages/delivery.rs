use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

#[path = "delivery_disk.rs"]
mod disk;
pub(crate) use disk::install_owned as publish_owned;

/// Delivery mode for a target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryMode {
    OnDemand,
    NativeProject,
    NativeGlobal,
}

/// A delivery target identified by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryTarget {
    pub id: String,
    pub mode: DeliveryMode,
    pub skills_root: Option<PathBuf>,
}

/// Status of a delivery attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryStatus {
    AwaitingMatch,
    Installed,
    Conflict,
    Failed,
}

/// Result of a single delivery attempt.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeliveryOutcome {
    pub target: DeliveryTarget,
    pub slug: String,
    pub requested_digest: String,
    pub installed_digest: Option<String>,
    pub status: DeliveryStatus,
    pub location: Option<PathBuf>,
    pub detail: String,
}

/// Ledger of delivery outcomes keyed by target id.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeliveryLedger {
    records: BTreeMap<String, DeliveryOutcome>,
}

impl DeliveryLedger {
    /// Read-only view of all records.
    pub fn rows(&self) -> &BTreeMap<String, DeliveryOutcome> {
        &self.records
    }

    /// Deliver snapshot content to each distinct target in input order.
    pub fn deliver_selected(
        &mut self,
        s: &Snapshot,
        slug: &str,
        targets: &[DeliveryTarget],
    ) -> Vec<DeliveryOutcome> {
        let digest = s.digest();
        let mut results = Vec::new();
        let mut seen = BTreeMap::new();
        for t in targets {
            if seen.contains_key(&t.id) {
                continue;
            }
            seen.insert(t.id.clone(), ());
            let outcome = self.deliver_one(s, slug, &digest, t);
            self.records.insert(t.id.clone(), outcome.clone());
            results.push(outcome);
        }
        results
    }

    /// Retry a previously failed or conflicted target for exactly `id`.
    pub fn retry_failed(
        &mut self,
        s: &Snapshot,
        slug: &str,
        id: &str,
    ) -> io::Result<DeliveryOutcome> {
        let target = self
            .records
            .get(id)
            .map(|r| r.target.clone())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "记录不存在"))?;
        self.retry_selected(s, slug, &target)
    }
    pub fn retry_selected(
        &mut self,
        s: &Snapshot,
        slug: &str,
        target: &DeliveryTarget,
    ) -> io::Result<DeliveryOutcome> {
        let prior = self
            .records
            .get(&target.id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "记录不存在"))?;
        if prior.slug != slug {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "slug 不匹配"));
        }
        if prior.requested_digest != s.digest() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "digest 不匹配"));
        }
        if !matches!(
            prior.status,
            DeliveryStatus::Failed | DeliveryStatus::Conflict
        ) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "状态不允许重试",
            ));
        }
        let outcome = self.deliver_one(s, slug, &s.digest(), target);
        self.records.insert(target.id.clone(), outcome.clone());
        Ok(outcome)
    }
    fn deliver_one(
        &self,
        s: &Snapshot,
        slug: &str,
        digest: &str,
        target: &DeliveryTarget,
    ) -> DeliveryOutcome {
        let prior = self.records.get(&target.id);
        let preserve = prior
            .filter(|p| p.slug == slug && p.target == *target)
            .and_then(|p| p.installed_digest.clone());

        match target.mode {
            DeliveryMode::OnDemand => DeliveryOutcome {
                target: target.clone(),
                slug: slug.to_string(),
                requested_digest: digest.to_string(),
                installed_digest: preserve,
                status: DeliveryStatus::AwaitingMatch,
                location: None,
                detail: String::new(),
            },
            DeliveryMode::NativeProject | DeliveryMode::NativeGlobal => {
                let root = match &target.skills_root {
                    Some(r) if !r.as_os_str().is_empty() => r,
                    _ => {
                        return DeliveryOutcome {
                            target: target.clone(),
                            slug: slug.to_string(),
                            requested_digest: digest.to_string(),
                            installed_digest: preserve,
                            status: DeliveryStatus::Failed,
                            location: None,
                            detail: "native modes require explicit nonempty root".to_string(),
                        };
                    }
                };
                match disk::install(s, root, slug, preserve.as_deref()) {
                    Ok(path) => DeliveryOutcome {
                        target: target.clone(),
                        slug: slug.to_string(),
                        requested_digest: digest.to_string(),
                        installed_digest: Some(digest.to_string()),
                        status: DeliveryStatus::Installed,
                        location: Some(path),
                        detail: String::new(),
                    },
                    Err(e) => {
                        let status = if e.kind() == io::ErrorKind::AlreadyExists {
                            DeliveryStatus::Conflict
                        } else {
                            DeliveryStatus::Failed
                        };
                        DeliveryOutcome {
                            target: target.clone(),
                            slug: slug.to_string(),
                            requested_digest: digest.to_string(),
                            installed_digest: preserve,
                            status,
                            location: None,
                            detail: e.to_string(),
                        }
                    }
                }
            }
        }
    }
}

pub use super::Snapshot;
