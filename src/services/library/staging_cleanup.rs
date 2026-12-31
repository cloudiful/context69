//! Rowless staging sweep (issue 667 Phase 2C).
//!
//! A streamed upload can die after its bytes land but before its catalog row
//! commits, so the catalog sweep never sees those bytes. List `staging/`
//! directly, keep only stale in-size keys, and delete through the S3 gate.

use std::future::Future;
use std::time::SystemTime;

use anyhow::Result;
use chrono::{DateTime, Utc};
use tracing::warn;
use uuid::Uuid;

use super::LibraryService;
use super::object_storage::{STAGING_KEY_PREFIX, StagingEntry};

/// One bounded lister page per `start_after` step.
pub(crate) const ROWLESS_STAGING_SWEEP_PAGE_SIZE: usize = 100;

/// Maximum delete attempts one drain may make.
pub(crate) const ROWLESS_STAGING_SWEEP_BATCH_SIZE: usize = 50;

/// Maximum entries one drain may inspect, so a prefix full of fresh, malformed,
/// or oversized keys cannot hold the drain forever.
pub(crate) const ROWLESS_STAGING_SWEEP_SCAN_BUDGET: usize = 1000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RowlessStagingSweepSummary {
    pub scanned: usize,
    pub deleted: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// Parse a strictly `staging/<signed i64 group>/<uuid>` file key. Directory
/// entries, nested or malformed keys, and `objects/` keys are never candidates.
fn staging_key_identity(key: &str) -> Option<(i64, Uuid)> {
    let rest = key.strip_prefix(STAGING_KEY_PREFIX)?;
    let (group, token) = rest.split_once('/')?;
    if token.contains('/') {
        return None;
    }
    Some((group.parse().ok()?, Uuid::parse_str(token).ok()?))
}

/// A key is deletable only when canonical, strictly older than `cutoff`, and no
/// larger than `max_bytes`.
fn staging_entry_is_deletable(entry: &StagingEntry, cutoff: SystemTime, max_bytes: u64) -> bool {
    if staging_key_identity(&entry.key).is_none() {
        return false;
    }
    match entry.modified {
        Some(modified) => modified < cutoff && entry.size_bytes <= max_bytes,
        None => false,
    }
}

/// Drive one bounded rowless sweep within a single drain. `list_page` pages
/// strictly after an owned cursor; a backend that ignores the cursor repeats
/// the page, and the loop stops instead of re-listing forever.
async fn run_rowless_staging_sweep<L, LF, D, DF>(
    mut list_page: L,
    mut delete_object: D,
    cutoff: SystemTime,
    max_bytes: u64,
    page_size: usize,
    batch_size: usize,
    scan_budget: usize,
) -> Result<RowlessStagingSweepSummary>
where
    L: FnMut(Option<String>, usize) -> LF,
    LF: Future<Output = Result<Vec<StagingEntry>>>,
    D: FnMut(String) -> DF,
    DF: Future<Output = Result<()>>,
{
    let page_size = page_size.max(1);
    let batch_size = batch_size.max(1);
    let scan_budget = scan_budget.max(1);
    let mut summary = RowlessStagingSweepSummary::default();
    let mut cursor: Option<String> = None;
    loop {
        let page = list_page(cursor.clone(), page_size).await?;
        let Some(last_key) = page.last().map(|entry| entry.key.clone()) else {
            break;
        };
        let page_len = page.len();
        for entry in page {
            if summary.scanned >= scan_budget || summary.deleted + summary.failed >= batch_size {
                break;
            }
            summary.scanned += 1;
            if !staging_entry_is_deletable(&entry, cutoff, max_bytes) {
                summary.skipped += 1;
                continue;
            }
            let object_key = entry.key;
            match delete_object(object_key.clone()).await {
                Ok(()) => summary.deleted += 1,
                Err(error) => {
                    summary.failed += 1;
                    warn!(%object_key, %error, "rowless staging delete failed; a later drain retries");
                }
            }
        }
        if summary.scanned >= scan_budget || summary.deleted + summary.failed >= batch_size {
            break;
        }
        if cursor.as_deref() == Some(last_key.as_str()) || page_len < page_size {
            break;
        }
        cursor = Some(last_key);
    }
    Ok(summary)
}

impl LibraryService {
    /// Sweep staging bytes with no catalog row. A staging key is never a catalog
    /// `object_key`, so no reference check is needed and no row is removed.
    pub(crate) async fn sweep_rowless_staging_objects(
        &self,
        cutoff: DateTime<Utc>,
    ) -> Result<RowlessStagingSweepSummary> {
        run_rowless_staging_sweep(
            |start_after: Option<String>, limit| {
                let library = self;
                async move {
                    library
                        .list_active_staging_page(start_after.as_deref(), limit)
                        .await
                }
            },
            |key: String| {
                let library = self;
                async move { library.delete_active_storage(&key).await }
            },
            SystemTime::from(cutoff),
            self.max_upload_size_bytes as u64,
            ROWLESS_STAGING_SWEEP_PAGE_SIZE,
            ROWLESS_STAGING_SWEEP_BATCH_SIZE,
            ROWLESS_STAGING_SWEEP_SCAN_BUDGET,
        )
        .await
    }
}
