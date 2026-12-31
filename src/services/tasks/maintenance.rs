use std::time::Duration;

use anyhow::Result;

use context69_contracts::pagination::OffsetPageQuery;
use context69_contracts::{
    CancelActiveTasksResponse, DoclingCleanupPageResponse, DoclingCleanupQuery,
    DoclingRemoteTasksQuery, DoclingRemoteTasksResponse, Pagination, TaskQueueStateResponse,
    UpdateTaskQueueStateRequest,
};

use super::TaskService;
use crate::db::TaskQueueState;
use crate::domain::UserRecord;

/// The wire projection of the durable global admission state.
fn task_queue_state_response(state: TaskQueueState) -> TaskQueueStateResponse {
    TaskQueueStateResponse {
        paused: state.paused,
        updated_at: state.updated_at,
    }
}

/// Cadence for local-owner recovery and bounded detached remote cleanup.
const DOCLING_RECOVERY_INTERVAL: Duration = Duration::from_secs(30);

pub(super) fn start(service: &TaskService) {
    start_with_shutdown(service, tokio_util::sync::CancellationToken::new());
}

/// Owned handles for the maintenance writers started with a recovery profile.
pub(crate) struct MaintenanceHandles {
    source_cleanup: Option<tokio::task::JoinHandle<()>>,
    docling_recovery: Option<tokio::task::JoinHandle<()>>,
}

impl MaintenanceHandles {
    /// Await both loops after their shared token has been cancelled, so no
    /// statement can still be running when the caller migrates.
    ///
    /// Cancellation-safe: each handle is awaited by mutable reference and only
    /// released after it is observed to finish, so an interrupted wait can be
    /// resumed by the bounded stop.
    pub(crate) async fn wait(&mut self) {
        if let Some(handle) = self.source_cleanup.as_mut() {
            let _ = (&mut *handle).await;
            self.source_cleanup = None;
        }
        if let Some(handle) = self.docling_recovery.as_mut() {
            let _ = (&mut *handle).await;
            self.docling_recovery = None;
        }
    }
}

/// Wakeable source-cleanup wiring (issues 389/391): task history is never
/// auto-deleted, so only the shared source-cleanup dispatcher runs here
/// (startup drain, immediate wake after commit, 5-minute fallback).
/// `shutdown` cancels the dispatcher loop for tests and graceful shutdown;
/// production also aborts the task on process exit.
pub(super) fn start_with_shutdown(
    service: &TaskService,
    shutdown: tokio_util::sync::CancellationToken,
) {
    drop(start_with_shutdown_owned(service, shutdown));
}

/// Shutdown-aware start that returns both owned loop handles.
pub(super) fn start_with_shutdown_owned(
    service: &TaskService,
    shutdown: tokio_util::sync::CancellationToken,
) -> MaintenanceHandles {
    let release_service = service.clone();
    let release_shutdown = shutdown.clone();
    let source_cleanup = tokio::spawn(async move {
        // Fail-closed startup gate: no source-cleanup write runs while the
        // execution latch reports abandoned legacy work or an unusable library
        // schema. The latch logs the blocker once and never re-evaluates.
        if !release_service.execution_readiness().await.is_ready() {
            return;
        }
        let dispatcher = release_service
            .library()
            .source_cleanup_dispatcher()
            .unwrap_or_default();
        dispatcher
            .run(release_service.library().clone(), release_shutdown)
            .await;
    });
    // Docling remote-reference recovery (issue 650 P3): one pass at startup
    // so rows left by the previous process are fenced before the first
    // dispatch drain, then the periodic pass. Shutdown-aware for tests.
    let recovery_service = service.clone();
    let docling_recovery = tokio::spawn(async move {
        // Same fail-closed startup gate as the source-cleanup loop: no Docling
        // recovery, adoption or cleanup runs while the latch is blocked.
        if !recovery_service.execution_readiness().await.is_ready() {
            return;
        }
        run_docling_recovery(&recovery_service, shutdown).await;
    });
    MaintenanceHandles {
        source_cleanup: Some(source_cleanup),
        docling_recovery: Some(docling_recovery),
    }
}

/// Recovery loop for durable Docling remote ids: fences rows whose
/// owner is gone (crash/restart/cancel) and adopts legacy parked items back
/// into the claimable queue. Never polls, fetches, or claims remote work;
/// the blocking worker owns the conversion lifecycle.
async fn run_docling_recovery(
    service: &TaskService,
    shutdown: tokio_util::sync::CancellationToken,
) {
    reconcile_once(service).await;
    if let Err(_error) = super::docling_cleanup::run_once(service, &shutdown).await {
        tracing::warn!("docling cleanup pass failed; pending claims will expire");
    }
    drain_vector_collection_retirement_once(service).await;
    drain_rebuild_staging_cleanup_once(service).await;
    let mut tick = tokio::time::interval(DOCLING_RECOVERY_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The first interval tick completes immediately. Consume it so the first
    // periodic pass runs a full interval after the startup pass above.
    tick.tick().await;
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = tick.tick() => {
                reconcile_once(service).await;
                if let Err(_error) = super::docling_cleanup::run_once(service, &shutdown).await {
                    tracing::warn!("docling cleanup pass failed; pending claims will expire");
                }
                drain_vector_collection_retirement_once(service).await;
                drain_rebuild_staging_cleanup_once(service).await;
            },
        }
    }
}

/// Drain at most one queued rebuild staging target on this existing tick.
///
/// Completion and cancellation enqueue their own target atomically with the
/// barrier change; remaining staging rows are the progress, so no timer or
/// job kind is added for them.
async fn drain_rebuild_staging_cleanup_once(service: &TaskService) {
    if let Err(error) = crate::services::rebuild_staging_cleanup::run_once(service.db()).await {
        tracing::warn!(
            "rebuild staging cleanup pass failed; the target stays queued: {}",
            crate::services::metadata_payload_sync::sanitize_failure_reason(&error)
        );
    }
}

/// Drain at most one due retired document collection on this existing tick.
///
/// The grace period and retry backoff are persisted cutoffs the claim filters
/// on, so no timer, task, or scheduler is added for them.
async fn drain_vector_collection_retirement_once(service: &TaskService) {
    if let Err(error) = crate::services::vector_collection_retirement::run_once(service.db()).await
    {
        tracing::warn!(
            "vector collection retirement pass failed; the row stays pending: {error:#}"
        );
    }
}

async fn reconcile_once(service: &TaskService) {
    match service.db().reconcile_docling_remote_state().await {
        Ok(summary) => {
            if summary.adopted_items + summary.cancelled_remote_jobs > 0 {
                tracing::info!(
                    target: "docling_recovery",
                    adopted = summary.adopted_items,
                    cancelled = summary.cancelled_remote_jobs,
                    "docling remote recovery fenced rows",
                );
                if summary.adopted_items > 0 {
                    service.notify_dispatch();
                }
            }
        }
        Err(_error) => {
            tracing::warn!("docling remote recovery failed; continuing");
        }
    }
}

fn validate_remote_query(query: &DoclingRemoteTasksQuery) -> Result<()> {
    query
        .validate()
        .map_err(|error| crate::domain_errors::DomainError::invalid_argument(error.to_string()))?;
    Ok(())
}

fn validate_cleanup_query(query: &DoclingCleanupQuery) -> Result<()> {
    query
        .validate()
        .map_err(|error| crate::domain_errors::DomainError::invalid_argument(error.to_string()))?;
    Ok(())
}

/// Exact worker-written diagnostics that prove a cleanup cause.
///
/// Only these constants (from `super::docling_cleanup`) may map to a
/// specific reason; anything else is `Unspecified` so raw text never reaches
/// the UI. Comparisons are exact equality, never substring or URL parsing.
const MISSING_ENDPOINT_ERROR: &str = "Submit endpoint unavailable; remote termination unconfirmed";
const DEADLINE_ERROR: &str = "Cleanup deadline exceeded; remote termination unconfirmed";
const CANCEL_AUTH_ERROR: &str = "Remote cancellation requires unsupported authentication";
const OBSERVE_AUTH_ERROR: &str = "Remote observation requires unsupported authentication";
const NOT_FOUND_ERROR: &str = "Remote task not found; termination not confirmed";
const NOT_FOUND_OUTCOME: &str = "not_found";

/// Backend-owned cause for one cleanup row, derived only from the stored
/// `status`/`outcome` and the exact worker-written `last_error`.
///
/// Returns `None` for healthy rows (pending/cancelling/done with no issue),
/// a specific code for exact known diagnostics, and `Unspecified` for any
/// other stored error (including `unsupported` with missing detail). No extra
/// SQL or endpoint reads; `last_error` comes from the already-projected row.
fn docling_cleanup_reason_code(
    status: &str,
    outcome: Option<&str>,
    last_error: Option<&str>,
) -> Option<context69_contracts::DoclingCleanupReasonCode> {
    use context69_contracts::DoclingCleanupReasonCode as Code;
    match last_error {
        Some(error) if error == MISSING_ENDPOINT_ERROR => return Some(Code::MissingSubmitEndpoint),
        Some(error) if error == DEADLINE_ERROR => return Some(Code::DeadlineExceeded),
        Some(error) if error == CANCEL_AUTH_ERROR || error == OBSERVE_AUTH_ERROR => {
            return Some(Code::AuthenticationFailed);
        }
        Some(error) if error == NOT_FOUND_ERROR => return Some(Code::RemoteNotFound),
        _ => {}
    }
    if outcome == Some(NOT_FOUND_OUTCOME) {
        return Some(Code::RemoteNotFound);
    }
    if status == "awaiting_terminal" {
        return Some(Code::AwaitingRemoteTerminal);
    }
    if status == "unsupported" || status == "failed" {
        return Some(Code::Unspecified);
    }
    if last_error.is_some() {
        return Some(Code::Unspecified);
    }
    None
}

fn remote_tasks_with_cleanup(
    remote: Result<DoclingRemoteTasksResponse>,
    cleanup: Vec<context69_contracts::DoclingCleanupTask>,
) -> DoclingRemoteTasksResponse {
    let mut response = remote.unwrap_or_else(|_| DoclingRemoteTasksResponse {
        items: Vec::new(),
        has_more: false,
        cleanup: Vec::new(),
        remote_error: Some(
            "Remote activity unavailable; cleanup history is still available".into(),
        ),
    });
    response.cleanup = cleanup;
    response
}

impl TaskService {
    pub async fn admin_cancel_active_tasks(
        &self,
        actor: &UserRecord,
    ) -> Result<CancelActiveTasksResponse> {
        self.require_admin(actor)?;
        Ok(CancelActiveTasksResponse {
            cancelled_tasks: self.db().cancel_all_active_tasks().await?,
        })
    }

    /// Reads the durable global admission state of the task queue.
    ///
    /// Admin-only: the state describes the whole deployment, not one operator's
    /// work.
    pub async fn admin_task_queue_state(
        &self,
        actor: &UserRecord,
    ) -> Result<TaskQueueStateResponse> {
        self.require_admin(actor)?;
        Ok(task_queue_state_response(
            self.db().read_task_queue_state().await?,
        ))
    }

    /// Writes the durable global admission state of the task queue.
    ///
    /// The write commits before the caller is acknowledged, so a pause is
    /// durable across a restart and visible to every replica. A resume wakes
    /// this replica's dispatch immediately; another replica picks the queue up
    /// on its existing recovery tick, which is at most the scheduler interval.
    /// The pause is never a cancellation: running items keep their leases.
    pub async fn admin_update_task_queue_state(
        &self,
        actor: &UserRecord,
        request: &UpdateTaskQueueStateRequest,
    ) -> Result<TaskQueueStateResponse> {
        self.require_admin(actor)?;
        let state = self.db().set_task_queue_paused(request.paused).await?;
        if !state.paused {
            self.notify_dispatch();
        }
        Ok(task_queue_state_response(state))
    }

    /// Bounded admin read of the fork's active Docling task identities.
    ///
    /// Issue 84 P1: uses the saved Docling settings only, validates the
    /// `limit`/`offset` bounds, and returns the fork's `has_more` verbatim.
    /// Non-admin callers are denied before any remote access.
    pub async fn admin_docling_remote_tasks(
        &self,
        actor: &UserRecord,
        query: &DoclingRemoteTasksQuery,
    ) -> Result<DoclingRemoteTasksResponse> {
        self.require_admin(actor)?;
        validate_remote_query(query)?;
        let cleanup = self
            .db()
            .list_recent_docling_cleanup(100)
            .await?
            .into_iter()
            .map(|row| {
                let reason_code = docling_cleanup_reason_code(
                    &row.status,
                    row.outcome.as_deref(),
                    row.last_error.as_deref(),
                );
                row.into_cleanup_task(reason_code)
            })
            .collect();
        let remote = self
            .library()
            .list_docling_remote_tasks(query.limit, query.offset)
            .await;
        Ok(remote_tasks_with_cleanup(remote, cleanup))
    }

    /// Genuine admin page over the persisted local cleanup outbox.
    ///
    /// Non-admin callers are denied before any query. Filters are exact matches
    /// on persisted columns and the pagination total is the real server total,
    /// so a page beyond the legacy 100-row window stays reachable.
    pub async fn admin_docling_cleanup_page(
        &self,
        actor: &UserRecord,
        query: &DoclingCleanupQuery,
    ) -> Result<DoclingCleanupPageResponse> {
        self.require_admin(actor)?;
        validate_cleanup_query(query)?;
        let page = OffsetPageQuery {
            page: query.page,
            page_size: query.page_size,
        };
        let offset = page.offset().map_err(|error| {
            crate::domain_errors::DomainError::invalid_argument(error.to_string())
        })?;
        let status = query.status.map(|value| value.as_str());
        let outcome = query.outcome.map(|value| value.as_str());
        let remote_task_id = query.normalized_remote_task_id();
        let total = self
            .db()
            .count_docling_cleanup(status, outcome, remote_task_id)
            .await?;
        let rows = if total == 0 {
            Vec::new()
        } else {
            self.db()
                .list_docling_cleanup_page(
                    status,
                    outcome,
                    remote_task_id,
                    i64::from(query.page_size),
                    offset,
                )
                .await?
        };
        let items = rows
            .into_iter()
            .map(|row| {
                let reason_code = docling_cleanup_reason_code(
                    &row.status,
                    row.outcome.as_deref(),
                    row.last_error.as_deref(),
                );
                row.into_cleanup_task(reason_code)
            })
            .collect();
        let total = u64::try_from(total).map_err(|error| {
            crate::domain_errors::DomainError::invalid_argument(error.to_string())
        })?;
        let pagination =
            Pagination::try_new(query.page, query.page_size, total).map_err(|error| {
                crate::domain_errors::DomainError::invalid_argument(error.to_string())
            })?;
        Ok(DoclingCleanupPageResponse { items, pagination })
    }

    pub async fn admin_docling_cleanup(
        &self,
        actor: &UserRecord,
    ) -> Result<context69_contracts::DoclingCleanupResponse> {
        self.require_admin(actor)?;
        let woken = self.db().wake_due_docling_cleanup().await?.len() as u32;
        Ok(context69_contracts::DoclingCleanupResponse { woken })
    }
}
