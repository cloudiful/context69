//! Wakeable source-cleanup dispatcher (issue 389).
//!
//! The durable outbox (`library_storage_object_cleanup`) is the source of
//! truth: every release commits its intent in the same transaction as
//! `source_released_at`. This dispatcher only decides *when* to drain that
//! outbox. It never changes the safety order (identity lock, reference
//! check, S3 delete, row delete) and never waits for physical S3 deletion
//! inside the release request.
//!
//! Schedule:
//! - startup drain once, so a crash between commit and wake loses nothing;
//! - immediate drain after [`SourceCleanupDispatcher::wake`], which release
//!   call sites invoke only after their transaction commits;
//! - low-frequency fallback drain every [`SOURCE_CLEANUP_FALLBACK_INTERVAL`]
//!   (5 minutes) when no wake arrives;
//! - shutdown via [`CancellationToken`].
//!
//! A single intent failure never blocks later intents: each intent runs in
//! its own transaction inside `run_source_object_cleanup`, and a drain
//! failure only logs and continues.

use std::{sync::Arc, time::Duration};

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// Low-frequency safety net when no wake arrives. Manual and auto releases
/// wake the dispatcher immediately after commit, so this only fires for
/// crash recovery and missed wakes.
pub const SOURCE_CLEANUP_FALLBACK_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Staged-input orphan grace (issue 391 Task 4): only staged storage objects
/// whose lease expired more than 24 hours ago are eligible. Matches the
/// pre-391 `STAGED_OBJECT_GRACE_HOURS` so dispatcher drains (startup, wake,
/// 5-minute fallback) never delete an in-flight task input. Frequent drains
/// are safe because the 24-hour grace filters everything recent.
pub const STAGED_SWEEP_GRACE: Duration = Duration::from_secs(24 * 60 * 60);

/// Bounded staged-sweep page per drain. Same order as the source-object
/// cleanup batch so one drain never holds the queue.
pub const STAGED_SWEEP_BATCH_SIZE: i64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrainReason {
    Startup,
    Woken,
    Fallback,
}

impl DrainReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::Woken => "woken",
            Self::Fallback => "fallback",
        }
    }
}

/// Process-level shared dispatcher. Clones share one [`Notify`], so every
/// release call site wakes the same background loop.
#[derive(Clone, Debug)]
pub struct SourceCleanupDispatcher {
    wake: Arc<Notify>,
    fallback_interval: Duration,
}

impl Default for SourceCleanupDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceCleanupDispatcher {
    /// Shared dispatcher with the production 5-minute fallback.
    pub fn new() -> Self {
        Self {
            wake: Arc::new(Notify::new()),
            fallback_interval: SOURCE_CLEANUP_FALLBACK_INTERVAL,
        }
    }

    /// Wake the background loop after a release transaction commits. Cheap
    /// and coalescing: concurrent wakes collapse into one extra drain.
    /// Never call before commit; a rollback must not wake.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn fallback_interval(&self) -> Duration {
        self.fallback_interval
    }

    /// Run until `shutdown` is cancelled. Starts with a startup drain, then
    /// drains on every wake or fallback tick.
    pub async fn run(&self, library: super::LibraryService, shutdown: CancellationToken) {
        self.run_with_interval(library, shutdown, self.fallback_interval)
            .await;
    }

    async fn run_with_interval(
        &self,
        library: super::LibraryService,
        shutdown: CancellationToken,
        fallback: Duration,
    ) {
        self.drain_once(&library, DrainReason::Startup).await;
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = self.wake.notified() => {
                    self.drain_once(&library, DrainReason::Woken).await;
                }
                _ = tokio::time::sleep(fallback) => {
                    self.drain_once(&library, DrainReason::Fallback).await;
                }
            }
        }
    }

    async fn drain_once(&self, library: &super::LibraryService, reason: DrainReason) {
        let started = std::time::Instant::now();
        let reason_str = reason.as_str();
        match reason {
            DrainReason::Startup => {
                tracing::info!(reason = reason_str, "cleanup_fallback_pass reason=startup");
            }
            DrainReason::Woken => {
                // Distinct from release-side `cleanup_woken after ...`,
                // which marks a wake being sent: this marks a dispatcher
                // drain starting after a wake.
                tracing::info!(reason = reason_str, "cleanup_drain_woken reason=woken");
            }
            DrainReason::Fallback => {
                tracing::info!(reason = reason_str, "cleanup_fallback_pass reason=fallback");
            }
        }
        match library
            .retry_pending_source_releases(super::DEFAULT_SOURCE_RELEASE_RETRY_BATCH_SIZE)
            .await
        {
            Ok(summary) if summary.released > 0 || summary.errors > 0 => {
                tracing::info!(
                    released = summary.released,
                    scanned = summary.scanned,
                    skipped_active = summary.skipped_active,
                    skipped_not_succeeded = summary.skipped_not_succeeded,
                    errors = summary.errors,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "pending source releases retried"
                );
            }
            Ok(summary) => {
                tracing::debug!(
                    released = summary.released,
                    scanned = summary.scanned,
                    skipped_active = summary.skipped_active,
                    skipped_not_succeeded = summary.skipped_not_succeeded,
                    errors = summary.errors,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "pending source releases retried without work"
                );
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    reason = reason_str,
                    "source release retry pass failed"
                );
            }
        }
        match library
            .run_source_object_cleanup(super::DEFAULT_SOURCE_OBJECT_CLEANUP_BATCH_SIZE)
            .await
        {
            Ok(summary) if summary.deleted > 0 || summary.failed > 0 || summary.cancelled > 0 => {
                tracing::info!(
                    deleted = summary.deleted,
                    cancelled = summary.cancelled,
                    failed = summary.failed,
                    scanned = summary.scanned,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "source object cleanup pass completed"
                );
            }
            Ok(summary) => {
                tracing::debug!(
                    deleted = summary.deleted,
                    cancelled = summary.cancelled,
                    failed = summary.failed,
                    scanned = summary.scanned,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "source object cleanup pass completed without work"
                );
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    reason = reason_str,
                    "source object cleanup pass failed"
                );
            }
        }
        // Deleted entity purge (issue #1138 P25): every delete records the
        // entity tombstone before its points are removed, so a purge that
        // failed is retried here without holding a connection across the
        // index call. The exclusion is valid whether or not the purge is.
        match library
            .run_deleted_entity_cleanup(super::DEFAULT_DELETED_ENTITY_CLEANUP_BATCH_SIZE)
            .await
        {
            Ok(summary) if summary.purged > 0 || summary.failed > 0 => {
                tracing::info!(
                    purged = summary.purged,
                    failed = summary.failed,
                    scanned = summary.scanned,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "deleted entity cleanup pass completed"
                );
            }
            Ok(summary) => {
                tracing::debug!(
                    purged = summary.purged,
                    failed = summary.failed,
                    scanned = summary.scanned,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "deleted entity cleanup pass completed without work"
                );
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    reason = reason_str,
                    "deleted entity cleanup pass failed"
                );
            }
        }
        // Image vector deletion targets are retried on the same cadence. A full
        // image file delete records its physical target before the file row
        // disappears, so an unreachable index leaves work here instead of
        // silently leaking a point.
        match library
            .run_image_vector_cleanup(super::DEFAULT_IMAGE_VECTOR_CLEANUP_BATCH_SIZE)
            .await
        {
            Ok(summary) if summary.purged > 0 || summary.failed > 0 || summary.reconciled > 0 => {
                tracing::info!(
                    purged = summary.purged,
                    failed = summary.failed,
                    reconciled = summary.reconciled,
                    scanned = summary.scanned,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "image vector cleanup pass completed"
                );
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(
                    %error,
                    reason = reason_str,
                    "image vector cleanup pass failed"
                );
            }
        }
        // Staged-input orphan sweep (issue 391 Task 4): safe to run on every
        // drain because `STAGED_SWEEP_GRACE` (24h) filters recent inputs and
        // the sweep itself re-validates file/task references under a lock
        // before any S3 delete. A failure only logs and never blocks later
        // drains; no task-history row is touched.
        let staged_before = chrono::Utc::now()
            - chrono::Duration::from_std(STAGED_SWEEP_GRACE).unwrap_or(chrono::Duration::hours(24));
        match library
            .sweep_orphaned_storage_objects(staged_before, STAGED_SWEEP_BATCH_SIZE)
            .await
        {
            Ok(deleted) if deleted > 0 => {
                tracing::info!(
                    deleted_staged_objects = deleted,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "staged storage sweep completed"
                );
            }
            Ok(_) => {
                tracing::debug!(
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "staged storage sweep completed without work"
                );
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    reason = reason_str,
                    "staged storage sweep failed"
                );
            }
        }
        // Rowless staging sweep (issue 667 Phase 2C): a streamed upload can die
        // after the physical write and before the catalog row commits, so the
        // catalog-derived sweep above can never see those bytes. Enumerate the
        // `staging/` prefix directly with the same grace; a failed list or
        // delete only logs and a later drain retries, so no audit row is needed.
        match library.sweep_rowless_staging_objects(staged_before).await {
            Ok(summary) if summary.deleted > 0 || summary.failed > 0 => {
                tracing::info!(
                    deleted_rowless_staging_objects = summary.deleted,
                    skipped = summary.skipped,
                    failed = summary.failed,
                    scanned = summary.scanned,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "rowless staging sweep completed"
                );
            }
            Ok(summary) => {
                tracing::debug!(
                    deleted = summary.deleted,
                    skipped = summary.skipped,
                    failed = summary.failed,
                    scanned = summary.scanned,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    reason = reason_str,
                    "rowless staging sweep completed without work"
                );
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    reason = reason_str,
                    "rowless staging sweep failed"
                );
            }
        }
    }
}
