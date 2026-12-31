//! Deterministic file-level snapshot planning (issue #28 phase P2).
//!
//! A new target is compared with the active generation's manifest by
//! repository path and provider blob id, never by fetching content. A path
//! with the same blob id is unchanged and can be seeded from the baseline; a
//! changed or added path must be fetched and processed; a path the new listing
//! no longer selects simply disappears from the new generation. The comparison
//! is bounded by the already-selected listing and the stored manifest size.

use std::collections::BTreeMap;

use super::model::TreeFileEntry;

/// One path whose baseline rows and bytes are copied unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeededFile {
    pub path: String,
    pub provider_blob_sha: String,
    /// Baseline row's stored byte count, so coverage stays exact without
    /// reading the bytes again.
    pub byte_count: i64,
}

/// What one target listing means relative to the baseline manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SnapshotPlan {
    pub seeded: Vec<SeededFile>,
    pub fetched: Vec<TreeFileEntry>,
    pub deleted_path_count: usize,
}

impl SnapshotPlan {
    pub(crate) fn reused_file_count(&self) -> usize {
        self.seeded.len()
    }

    pub(crate) fn changed_file_count(&self) -> usize {
        self.fetched.len()
    }
}

/// The baseline manifest projected to exactly path and blob id plus byte count.
pub(crate) type BaselineManifest = BTreeMap<String, (String, i64)>;

/// Compares the selected target entries with the baseline manifest.
///
/// Paths are unique in both inputs, so one pass over the target decides every
/// addition, change, and copy, and the leftover baseline paths are the
/// deletions. Nothing here decides eligibility: the target list has already
/// passed selection and limits, and the baseline is the manifest that actually
/// served the previous snapshot.
pub(crate) fn plan_incremental_snapshot(
    target: Vec<TreeFileEntry>,
    baseline: &BaselineManifest,
) -> SnapshotPlan {
    let mut plan = SnapshotPlan::default();
    let mut remaining: std::collections::BTreeSet<&str> =
        baseline.keys().map(String::as_str).collect();
    for entry in target {
        let path = entry.path.as_str();
        match baseline.get(path) {
            Some((blob_sha, byte_count)) if blob_sha == entry.blob_sha.as_str() => {
                remaining.remove(path);
                plan.seeded.push(SeededFile {
                    path: path.to_string(),
                    provider_blob_sha: blob_sha.clone(),
                    byte_count: *byte_count,
                });
            }
            Some(_) => {
                remaining.remove(path);
                plan.fetched.push(entry);
            }
            None => plan.fetched.push(entry),
        }
    }
    plan.deleted_path_count = remaining.len();
    plan
}
