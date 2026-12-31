//! The task diagnose projection (issue 702 P3).
//!
//! `GET /v1/tasks/{task_id}/diagnose` answers from three separate reads — the
//! parent row, its items, and the consistency statement — so this module owns
//! the join between them: the per-item lease deadlines and attempt forensics the
//! consistency statement returns are keyed back onto the item rows, and the
//! whole thing becomes one response. `responses.rs` keeps the ordinary task and
//! item projections this one is built beside.

use std::collections::HashMap;

use anyhow::Result;
use chrono::Utc;
use context69_contracts::{
    LibraryDependencyGateResponse, TaskAttemptView, TaskConsistencyReport, TaskDiagnoseItem,
    TaskDiagnoseParent, TaskDiagnoseResponse, TaskItemStatus, TaskKind, TaskStatus,
};
use uuid::Uuid;

use context69_contracts::TaskProgress;

use super::responses::{parse_item_status, parse_kind, parse_status};
use crate::db::{
    StoredTask, StoredTaskAttempt, StoredTaskItem, TaskConsistencyRow, TaskItemDiagnostic,
};

/// Upper bound on the items one diagnose response carries. Diagnose is an
/// operator inspection endpoint, not an export: a task with more items than
/// this reports `items_truncated` and returns its lowest ordinals.
pub(super) const DIAGNOSE_ITEM_LIMIT: i64 = 500;

/// Build the diagnose projection for one task.
///
/// The parent row, its items, and the consistency verdict come from separate
/// reads, so this joins them here: item leases and attempt forensics live in
/// the consistency statement (the one place that reads `task_attempts`) and
/// are keyed back onto the item rows by id. Items missing from the diagnostics
/// array still project, without lease or attempt detail, rather than vanishing.
pub(super) fn task_diagnose_response(
    task: StoredTask,
    items: Vec<StoredTaskItem>,
    items_truncated: bool,
    consistency: TaskConsistencyRow,
    dependency_gates: Vec<LibraryDependencyGateResponse>,
) -> Result<TaskDiagnoseResponse> {
    let diagnostics: HashMap<Uuid, TaskItemDiagnostic> =
        serde_json::from_value(consistency.item_diagnostics.clone())
            .map(|entries: Vec<TaskItemDiagnostic>| {
                entries
                    .into_iter()
                    .map(|entry| (entry.item_id, entry))
                    .collect()
            })
            .map_err(|error| {
                anyhow::anyhow!("task consistency item diagnostics are unreadable: {error}")
            })?;
    let items = items
        .into_iter()
        .map(|item| {
            let diagnostic = diagnostics.get(&item.id);
            TaskDiagnoseItem {
                item_id: item.id,
                ordinal: item.ordinal,
                status: parse_item_status(&item.status).unwrap_or(TaskItemStatus::Failed),
                stage: item.stage,
                waiting_reason: item.waiting_reason,
                dependency_key: item.dependency_key,
                next_attempt_at: item.next_attempt_at,
                failure_stage: item.failure_stage,
                error_message: item.error_message,
                attempt_count: item.attempt_count,
                retryable: item.retryable,
                lease_expires_at: diagnostic.and_then(|entry| entry.lease_expires_at),
                active_attempt: diagnostic
                    .and_then(|entry| entry.active_attempt.as_ref())
                    .map(task_attempt_view),
                latest_attempt: diagnostic
                    .and_then(|entry| entry.latest_attempt.as_ref())
                    .map(task_attempt_view),
                created_at: item.created_at,
                started_at: item.started_at,
                finished_at: item.finished_at,
            }
        })
        .collect();
    let mismatches: Vec<String> = serde_json::from_value(consistency.mismatch_fields.clone())
        .map_err(|error| anyhow::anyhow!("task consistency mismatches are unreadable: {error}"))?;
    Ok(TaskDiagnoseResponse {
        task: TaskDiagnoseParent {
            task_id: task.id,
            kind: parse_kind(&task.kind).unwrap_or(TaskKind::TextBatch),
            status: parse_status(&task.status).unwrap_or(TaskStatus::Failed),
            progress: TaskProgress {
                total: task.total_count,
                queued: task.queued_count,
                running: task.running_count,
                waiting: task.waiting_count,
                succeeded: task.succeeded_count,
                failed: task.failed_count,
                cancelled: task.cancelled_count,
            },
            stage: task.stage,
            waiting_reason: task.waiting_reason,
            dependency_key: task.dependency_key,
            next_attempt_at: task.next_attempt_at,
            failure_stage: task.failure_stage,
            error_summary: task.error_summary,
            lease_expires_at: consistency.scoped_lease_until,
            created_at: task.created_at,
            started_at: task.started_at,
            finished_at: task.finished_at,
            updated_at: task.updated_at,
        },
        items,
        items_truncated,
        dependency_gates,
        consistency: TaskConsistencyReport {
            consistent: mismatches.is_empty(),
            current_item_id: consistency.current_item_id,
            mismatches,
            open_attempt_count: consistency.open_attempt_count,
            near_exhaustion_item_count: consistency.near_exhaustion_item_count,
        },
        observed_at: Utc::now(),
    })
}

fn task_attempt_view(attempt: &StoredTaskAttempt) -> TaskAttemptView {
    TaskAttemptView {
        attempt_id: attempt.attempt_id,
        attempt: attempt.attempt,
        status: attempt.status.clone(),
        retryable: attempt.retryable,
        failure_stage: attempt.failure_stage.clone(),
        error_message: attempt.error_message.clone(),
        started_at: attempt.started_at,
        finished_at: attempt.finished_at,
    }
}
