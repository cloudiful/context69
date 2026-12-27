use anyhow::Result;
use chrono::{DateTime, Utc};
use cloudiful_tasks::{Failure, TaskStatus};
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::db::Database;
use crate::db::task_file_dedup::{
    FileSourceAdmission, claim_failed_item_file_slots, claim_file_processing_slots_with,
    claim_unfinished_item_file_slots,
};

use super::INITIAL_ITEM_STAGE;
use super::execution::{ExecutionContext, native_utc};
use super::types::{
    AttachTaskItemArtifactRequest, FinishTaskItemRequest, RerunTaskItem, StoredTask,
    TaskItemArtifactRow, WaitTaskItemRequest,
};

/// The guarded identity of one running task-item file binding.
///
/// Grouping the fence keeps the caller-transaction binding signature narrow
/// without weakening the exact run identity the guarded SQL statement checks.
#[derive(Debug, Clone, Copy)]
pub struct TaskItemFileFence {
    pub task_id: Uuid,
    pub item_id: Uuid,
    pub token: Uuid,
    pub execution_task_id: Uuid,
    pub execution_generation: i64,
}

/// Whether the library refused the transition because the caller no longer
/// owns the lease of the segment.
///
/// A refused transition is not a failure of the worker: the segment and the
/// domain stay as they are, and the caller learns that it must not report
/// success.
fn is_lease_lost(error: &cloudiful_tasks::Error) -> bool {
    matches!(
        error,
        cloudiful_tasks::Error::LeaseLost { .. } | cloudiful_tasks::Error::InvalidTaskState { .. }
    )
}

/// Recompute the parent projection inside the item transition's own
/// transaction.
///
/// `task_items` is the execution-state source of truth and the parent counters
/// are a projection of it, so the item write and `recompute.sql` must commit
/// together: separate transactions let a reader observe an item row the parent
/// does not account for yet.
async fn recompute_parent(tx: &mut Transaction<'_, Postgres>, task_id: Uuid) -> Result<()> {
    sqlx::query_file!("src/sql/db/tasks/recompute.sql", task_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The result of one authoritative renewal and its best-effort mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthorityRenewal {
    /// The authority and the domain mirror both carry the renewed deadline.
    Refreshed(DateTime<Utc>),
    /// The authority is renewed; the page transaction currently holds the mirror.
    BusyOwned(DateTime<Utc>),
    /// The captured grant no longer describes the live item.
    Lost,
}

/// The trusted proof of one successful library lease renewal.
///
/// The fields and the constructor stay private to this module: the only
/// production path that can build a proof is the successful renewal below, and
/// it binds the proof to the exact item, fencing token, library task and
/// execution generation the library renewed. Consumers can read the bound
/// identity and deadline but can never mint a future deadline from caller input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseRenewalProof {
    item_id: Uuid,
    token: Uuid,
    execution_task_id: Uuid,
    generation: i64,
    lease_until: DateTime<Utc>,
}

impl LeaseRenewalProof {
    fn new(execution: &ExecutionContext, lease_until: DateTime<Utc>) -> Self {
        Self {
            item_id: execution.item_id,
            token: execution.fencing_token(),
            execution_task_id: execution.task_id(),
            generation: execution.generation,
            lease_until,
        }
    }

    /// The item this renewal belongs to.
    #[must_use]
    pub fn item_id(&self) -> Uuid {
        self.item_id
    }

    /// The fencing token the library renewed.
    #[must_use]
    pub fn token(&self) -> Uuid {
        self.token
    }

    /// The library task of the renewed segment.
    #[must_use]
    pub fn execution_task_id(&self) -> Uuid {
        self.execution_task_id
    }

    /// The execution generation of the renewed segment.
    #[must_use]
    pub fn generation(&self) -> i64 {
        self.generation
    }

    /// The authoritative deadline the library returned.
    #[must_use]
    pub fn lease_until(&self) -> DateTime<Utc> {
        self.lease_until
    }

    /// Whether this proof was minted for exactly the given captured grant.
    ///
    /// A proof of one segment can never authorize the write of another item, a
    /// superseded attempt of the same item, or a different execution
    /// generation.
    #[must_use]
    pub(crate) fn binds(
        &self,
        item_id: Uuid,
        token: Uuid,
        execution_task_id: Uuid,
        generation: i64,
    ) -> bool {
        self.item_id == item_id
            && self.token == token
            && self.execution_task_id == execution_task_id
            && self.generation == generation
    }
}

/// The result of one best-effort lease mirror write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeaseMirror {
    /// The mirror row was updated with the authoritative deadline.
    Refreshed,
    /// The row is held by a transaction of the captured owner.
    BusyOwned,
    /// The captured grant no longer describes the row.
    Lost,
}

/// Classifies one mirror write and its ownership probe.
fn classify_lease_mirror(refreshed_rows: u64, ownership_matches: bool) -> LeaseMirror {
    if refreshed_rows > 0 {
        LeaseMirror::Refreshed
    } else if ownership_matches {
        LeaseMirror::BusyOwned
    } else {
        LeaseMirror::Lost
    }
}

/// The row of one requeued item.
///
/// The segment link is part of the row: a requeued item that the library does
/// not execute yet needs a fresh segment before it can be claimed.
#[derive(Debug, Clone, sqlx::FromRow)]
struct RequeuedItem {
    id: Uuid,
    execution_task_id: Option<Uuid>,
}

/// The row of one fresh-source fork item (issue 1138 P17).
///
/// The payload is the canonical submission options only; no saved section,
/// checkpoint, progress, or staged object reference is inherited.
#[derive(Debug, Clone, sqlx::FromRow)]
struct SourceRerunItem {
    file_id: Option<Uuid>,
    payload: Value,
}

/// The locked domain item of one worker.
///
/// The row is locked before the worker touches its library segment, so the
/// domain order is item -> epoch -> segment -> task on every path.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct LockedTaskItem {
    pub(crate) status: String,
    /// The captured grant still describes the item.
    pub(crate) owned: bool,
    /// The captured execution is the item's persistent segment identity.
    ///
    /// `execution_task_id` and `execution_generation` survive the terminal
    /// transition, so an already-succeeded item can prove that a late worker
    /// belongs to the exact execution the activation sealed.
    pub(crate) matches_execution: bool,
}

impl LockedTaskItem {
    /// Whether the worker may still act on the segment of this item.
    ///
    /// An item that is already succeeded keeps its segment only for the exact
    /// captured execution: the rebuild activation completes the owner item and
    /// seals that segment in its own transaction, and the worker that arrives
    /// afterwards must recognize the committed completion without resealing or
    /// undoing it. A succeeded item of another generation is still refused.
    pub(crate) fn may_act(&self) -> bool {
        self.owned || (self.status == "succeeded" && self.matches_execution)
    }
}

/// Locks the domain item of one worker on the transaction of the caller and
/// reports whether it may act.
///
/// The lock is the ordering half of the fence: the worker takes its domain
/// item before it seals, fails, renews or parks the library segment, exactly
/// like a cancellation takes the item before it requests the cancellation of
/// that segment. The grant comparison is the safety half: a worker whose
/// lease, token or generation is gone must not touch the segment at all.
///
/// The lock is held by the caller's transaction until it commits, so the
/// segment of the item is only touched while the item is still locked.
pub(crate) async fn lock_task_item_for_worker_in(
    tx: &mut Transaction<'_, Postgres>,
    item_id: Uuid,
    execution: &ExecutionContext,
) -> Result<Option<LockedTaskItem>> {
    let locked = sqlx::query_file_as!(
        LockedTaskItem,
        "src/sql/db/tasks/lock_task_item.sql",
        item_id,
        execution.fencing_token(),
        execution.task_id(),
        execution.generation,
        None::<DateTime<Utc>>
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(locked)
}

impl Database {
    /// Ends the segment of a running item and projects the outcome into the
    /// domain.
    ///
    /// The library seals the attempt first and the domain transition follows
    /// in the same transaction. A segment whose cancellation was requested
    /// ends as cancelled, and the domain follows that outcome instead of the
    /// one the worker reported. A transition the domain refuses rolls the
    /// library seal back with it, so a stale worker never leaves a sealed
    /// segment behind a domain row it did not own.
    pub async fn finish_task_item(&self, request: FinishTaskItemRequest<'_>) -> Result<bool> {
        let mut tx = self.pool().begin().await?;
        // The domain item is locked and its grant is checked before the
        // library segment is touched: the domain order is item -> epoch ->
        // segment -> task, and a worker that lost its item must not seal the
        // segment it no longer owns.
        let locked =
            lock_task_item_for_worker_in(&mut tx, request.item_id, &request.execution).await?;
        let Some(locked) = locked else {
            // The item is gone: the segment and the domain stay as they are, so
            // a stale worker never reports a success.
            tx.rollback().await.ok();
            return Ok(false);
        };
        if !locked.may_act() {
            // The grant of this worker is not the one the item carries any
            // more: the segment and the domain stay as they are, so a stale
            // worker never reports a success.
            tx.rollback().await.ok();
            return Ok(false);
        }
        // The rebuild activation marks its owner item succeeded and seals the
        // captured segment in one transaction. A late worker of the exact same
        // execution then finds this true and must recognize the committed
        // completion instead of resealing it. Any other execution is refused by
        // `may_act` above.
        let completed_by_activation = locked.status == "succeeded" && locked.matches_execution;
        let queue = self.execution_queue().await?;
        let attempt = &request.execution.attempt;
        let outcome = match if request.status == "failed" {
            // The domain owns the retry budget of an item, so the segment of a
            // failed item ends for good: the library never retries it.
            queue
                .fail_in(
                    &mut tx,
                    &[cloudiful_tasks::FailureReport::new(
                        attempt,
                        &Failure::permanent(
                            request
                                .failure_stage
                                .map(|stage| serde_json::json!({ "stage": stage })),
                        ),
                    )],
                )
                .await?
        } else {
            queue
                .complete_in(&mut tx, &[cloudiful_tasks::Completion::new(attempt, None)])
                .await?
        }
        .pop()
        .expect("one attempt outcome")
        {
            Ok(outcome) => outcome,
            Err(error) if is_lease_lost(&error) => {
                if completed_by_activation && request.status == "succeeded" {
                    // The activation already sealed this exact execution, so the
                    // lease is gone for the right reason: project the parent and
                    // report the recognized completion without resealing.
                    recompute_parent(&mut tx, request.task_id).await?;
                    tx.commit().await?;
                    return Ok(true);
                }
                // The lease is gone: the segment and the domain stay as they
                // are, so a stale worker never reports a success.
                tx.rollback().await.ok();
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        };
        let status = if outcome.status() == TaskStatus::Cancelled {
            "cancelled"
        } else {
            request.status
        };
        let payload_override = if status == "succeeded" {
            let payload: Value = sqlx::query_file_scalar!(
                "src/sql/db/tasks/finish_item_payload.sql",
                request.item_id
            )
            .fetch_one(&mut *tx)
            .await?;
            crate::services::library::parse_stage_history(&payload).and_then(|_| {
                crate::services::library::payload_with_stage_completion(
                    &payload,
                    crate::services::library::PipelineProgressStage::Finalizing,
                    Utc::now(),
                )
                .ok()
            })
        } else {
            None
        };
        // `updated` is the item transition, never the attempt row count: an
        // attempt that maintenance already interrupted (or that the worker
        // fenced out with a stale id) still leaves the item terminal, and the
        // parent must be recomputed for it.
        let updated: bool = sqlx::query_file_scalar!(
            "src/sql/db/tasks/finish_item.sql",
            request.item_id,
            status,
            request.resource_id,
            request.failure_stage,
            request.error_message,
            request.retryable,
            request.execution.fencing_token(),
            request.attempt_id,
            request.execution.task_id(),
            request.execution.generation,
            payload_override
        )
        .fetch_one(&mut *tx)
        .await?;
        if !updated {
            // The rebuild activation marks its owner item succeeded in the same
            // transaction as the activation. A worker that reaches its normal
            // success path afterwards finds an already-finished item; keep the
            // sealed attempt and project the parent instead of discarding the
            // committed completion. Any other refused transition still rolls
            // the whole write back.
            if completed_by_activation {
                recompute_parent(&mut tx, request.task_id).await?;
                tx.commit().await?;
                return Ok(true);
            }
            // The domain does not own this attempt: the seal of the library
            // is undone with the transition, so the two never disagree.
            tx.rollback().await.ok();
            return Ok(false);
        }
        if status == "failed"
            && request.failure_stage == Some("parsing")
            && let Some(job) = sqlx::query_file_as!(
                crate::db::StoredDoclingRemoteJob,
                "src/sql/db/tasks/docling_remote_jobs/get_active_by_item.sql",
                request.item_id
            )
            .fetch_optional(&mut *tx)
            .await?
        {
            sqlx::query_file_scalar!(
                "src/sql/db/tasks/docling_remote_jobs/enqueue_cleanup_for_item.sql",
                job.id,
                "permanent_failure",
            )
            .fetch_all(&mut *tx)
            .await?;
        }
        // The file row is the business fact: a terminal item must leave
        // its file succeeded or failed, never stuck running/pending.
        sqlx::query_file!(
            "src/sql/db/tasks/project_file_status.sql",
            request.item_id,
            status,
            request.error_message
        )
        .execute(&mut *tx)
        .await?;
        recompute_parent(&mut tx, request.task_id).await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn recompute_task(&self, task_id: Uuid) -> Result<()> {
        sqlx::query_file!("src/sql/db/tasks/recompute.sql", task_id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Renews the lease of a running item.
    ///
    /// The library owns the deadline and the authority of the claim, so the
    /// renewal commits in its own short transaction and never takes the domain
    /// item lock: a page transaction that holds the item for a long install
    /// cannot delay the authoritative renewal past its timeout. The domain
    /// mirror then follows best-effort on its own transaction. A mirror the
    /// page transaction currently holds is busy, not a lost lease, and a plain
    /// ownership probe separates that case from a real loss. A renewal the
    /// library refuses changes nothing, so a worker that lost its lease learns
    /// about it instead of extending a lease it does not hold.
    pub async fn heartbeat_task_item(&self, execution: &ExecutionContext) -> Result<bool> {
        Ok(matches!(
            self.renew_authority(execution).await?,
            AuthorityRenewal::Refreshed(_) | AuthorityRenewal::BusyOwned(_)
        ))
    }

    /// Renews the library authority and returns its trusted proof.
    ///
    /// The page-start caller must open its write with exactly this proof; it
    /// may not reuse the background heartbeat's success boolean, because a busy
    /// mirror is not a refreshed page fence. `None` means the captured grant is
    /// gone, so the page must stop without a write. The proof is minted only
    /// here, after the library accepted the renewal, and it is bound to the
    /// exact captured item, token, library task and generation.
    pub async fn renew_task_item_lease(
        &self,
        execution: &ExecutionContext,
    ) -> Result<Option<LeaseRenewalProof>> {
        Ok(match self.renew_authority(execution).await? {
            AuthorityRenewal::Refreshed(lease_until) | AuthorityRenewal::BusyOwned(lease_until) => {
                Some(LeaseRenewalProof::new(execution, lease_until))
            }
            AuthorityRenewal::Lost => None,
        })
    }

    /// The authoritative renewal and its best-effort mirror.
    async fn renew_authority(&self, execution: &ExecutionContext) -> Result<AuthorityRenewal> {
        let queue = self.execution_queue().await?;
        let lease_until = match queue
            .renew(std::slice::from_ref(&execution.attempt))
            .await?
            .pop()
            .expect("one attempt outcome")
        {
            Ok(lease_until) => native_utc(lease_until),
            Err(error) if is_lease_lost(&error) => return Ok(AuthorityRenewal::Lost),
            Err(error) => return Err(error.into()),
        };
        Ok(
            match self.mirror_task_item_lease(execution, lease_until).await? {
                LeaseMirror::Refreshed => AuthorityRenewal::Refreshed(lease_until),
                LeaseMirror::BusyOwned => AuthorityRenewal::BusyOwned(lease_until),
                LeaseMirror::Lost => AuthorityRenewal::Lost,
            },
        )
    }

    /// Mirrors one authoritative lease deadline into the domain item.
    ///
    /// The update never waits for the item lock and never moves the deadline
    /// backwards. When the item is busy the ownership probe still reports the
    /// last committed grant, so the caller learns that the mirror is stale but
    /// still owned: the authoritative lease is renewed and the page-start write
    /// mirrors the returned deadline inside its own fenced transaction.
    async fn mirror_task_item_lease(
        &self,
        execution: &ExecutionContext,
        lease_until: DateTime<Utc>,
    ) -> Result<LeaseMirror> {
        let mut tx = self.pool().begin().await?;
        let refreshed = sqlx::query_file!(
            "src/sql/db/tasks/heartbeat_item_skip_locked.sql",
            execution.item_id,
            execution.fencing_token(),
            lease_until,
            execution.task_id(),
            execution.generation
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let ownership_matches = if refreshed == 0 {
            sqlx::query_file_scalar!(
                "src/sql/db/tasks/probe_item_lease.sql",
                execution.item_id,
                execution.fencing_token(),
                execution.task_id(),
                execution.generation
            )
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
        } else {
            false
        };
        let outcome = classify_lease_mirror(refreshed, ownership_matches);
        if refreshed > 0 {
            tx.commit().await?;
        } else {
            tx.rollback().await.ok();
        }
        if outcome == LeaseMirror::BusyOwned {
            tracing::debug!(
                target: "task_lifecycle",
                task_id = %execution.task_id(),
                item_id = %execution.item_id,
                attempt_id = %execution.attempt_id(),
                "task item lease mirror is busy under its own owner; the authoritative lease was renewed"
            );
        }
        Ok(outcome)
    }

    /// Reports the progress of a running item and requeues it.
    ///
    /// The yield is a defensive release: the work of this segment is done, so
    /// the segment ends successfully with an opaque deferred result and the
    /// item is released for the next segment. The segment close and the domain
    /// release commit together, so two segments of one item never overlap.
    pub async fn progress_task_item(
        &self,
        task_id: Uuid,
        item_id: Uuid,
        execution: &ExecutionContext,
        attempt_id: i64,
    ) -> Result<bool> {
        let mut tx = self.pool().begin().await?;
        // The domain item is locked and its grant is checked before the
        // library segment is closed, so a worker that lost its item never
        // releases the segment of that item.
        let locked = lock_task_item_for_worker_in(&mut tx, item_id, execution).await?;
        if !locked.is_some_and(|locked| locked.owned) {
            tx.rollback().await.ok();
            return Ok(false);
        }
        let queue = self.execution_queue().await?;
        if let Err(error) = queue
            .complete_in(
                &mut tx,
                &[cloudiful_tasks::Completion::new(
                    &execution.attempt,
                    Some(serde_json::json!({
                        "outcome": "deferred",
                        "reason": "progressed",
                    })),
                )],
            )
            .await?
            .pop()
            .expect("one attempt outcome")
        {
            if is_lease_lost(&error) {
                // The lease is gone: the segment and the domain stay as they
                // are, so a stale worker never releases the item.
                tx.rollback().await.ok();
                return Ok(false);
            }
            return Err(error.into());
        }
        let updated: bool = sqlx::query_file_scalar!(
            "src/sql/db/tasks/progress_item.sql",
            item_id,
            execution.fencing_token(),
            attempt_id,
            execution.task_id(),
            execution.generation
        )
        .fetch_one(&mut *tx)
        .await?;
        if !updated {
            // A refused transition leaves the segment and the item untouched.
            tx.rollback().await.ok();
            return Ok(false);
        }
        recompute_parent(&mut tx, task_id).await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn set_task_item_file(
        &self,
        task_id: Uuid,
        item_id: Uuid,
        execution: &ExecutionContext,
        file_id: Uuid,
    ) -> Result<bool> {
        let mut tx = self.pool().begin().await?;
        let updated = sqlx::query_file!(
            "src/sql/db/tasks/set_file.sql",
            item_id,
            execution.fencing_token(),
            file_id,
            execution.task_id(),
            execution.generation
        )
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if updated {
            recompute_parent(&mut tx, task_id).await?;
        }
        tx.commit().await?;
        Ok(updated)
    }

    /// Binds the file of one running task item on a caller transaction.
    ///
    /// The guarded item statement and the caller's content/mutation commit
    /// together, so an image file row is never visible without the task file
    /// association that authorizes it.
    pub async fn set_task_item_file_in(
        &self,
        connection: &mut sqlx::PgConnection,
        fence: TaskItemFileFence,
        file_id: Uuid,
    ) -> Result<bool> {
        let updated = sqlx::query_file!(
            "src/sql/db/tasks/set_file.sql",
            fence.item_id,
            fence.token,
            file_id,
            fence.execution_task_id,
            fence.execution_generation
        )
        .execute(&mut *connection)
        .await?
        .rows_affected()
            > 0;
        if updated {
            sqlx::query_file!("src/sql/db/tasks/recompute.sql", fence.task_id)
                .execute(&mut *connection)
                .await?;
        }
        Ok(updated)
    }

    /// The file of one running task item, keeping its staged input attached.
    ///
    /// An ordinary replacement binds the upcoming file before the switch but
    /// must keep reading its freshly staged source, so this variant never
    /// clears `input_storage_object_id`.
    pub async fn set_task_item_file_keep_input(
        &self,
        task_id: Uuid,
        item_id: Uuid,
        execution: &ExecutionContext,
        file_id: Uuid,
    ) -> Result<bool> {
        let mut tx = self.pool().begin().await?;
        let updated = sqlx::query_file_scalar!(
            "src/sql/db/tasks/set_task_item_file_keep_input.sql",
            item_id,
            execution.fencing_token(),
            file_id,
            execution.task_id(),
            execution.generation
        )
        .fetch_optional(&mut *tx)
        .await?
        .is_some();
        if updated {
            recompute_parent(&mut tx, task_id).await?;
        }
        tx.commit().await?;
        Ok(updated)
    }

    /// The file of one running task item on a caller transaction.
    ///
    /// The atomic first insert binds the file it creates on the same
    /// transaction that creates the file and claims its durable run, so the
    /// binding is guarded exactly like the pool variant but commits with the
    /// creation.
    pub async fn set_task_item_file_keep_input_in(
        &self,
        connection: &mut sqlx::PgConnection,
        item_id: Uuid,
        token: Uuid,
        execution_task_id: Uuid,
        execution_generation: i64,
        file_id: Uuid,
    ) -> Result<bool> {
        Ok(sqlx::query_file_scalar!(
            "src/sql/db/tasks/set_task_item_file_keep_input.sql",
            item_id,
            token,
            file_id,
            execution_task_id,
            execution_generation
        )
        .fetch_optional(connection)
        .await?
        .is_some())
    }

    /// Drops the cached ingest state of one running task item.
    ///
    /// An item that enters the atomic ingest mode must read its own current
    /// source, so the parsed sections, the indexing checkpoint of that parse,
    /// the pipeline progress and the sections artifact of the item are
    /// dropped. No document, point, version or result is touched.
    pub async fn clear_task_item_ingest_cache_in(
        &self,
        connection: &mut sqlx::PgConnection,
        item_id: Uuid,
        token: Uuid,
        execution_task_id: Uuid,
        execution_generation: i64,
    ) -> Result<bool> {
        Ok(sqlx::query_file_scalar!(
            "src/sql/db/tasks/clear_task_item_ingest_cache.sql",
            item_id,
            token,
            execution_task_id,
            execution_generation
        )
        .fetch_optional(connection)
        .await?
        .is_some())
    }

    /// Bind a streamed staged input object to a running item and persist the
    /// matching payload in the same guarded statement.
    ///
    /// The object reference and the payload are one recovery unit: the worker
    /// resumes a URL item from `input_storage_object_id`, and the payload
    /// carries the resolved source metadata that a re-claim cannot re-derive
    /// without re-downloading. Writing them together (single statement, same
    /// `running` + captured-execution guard) means a re-claim sees both or
    /// neither.
    pub async fn set_task_item_input_storage_object(
        &self,
        item_id: Uuid,
        execution: &ExecutionContext,
        object_id: Uuid,
        payload: &Value,
    ) -> Result<bool> {
        Ok(sqlx::query_file!(
            "src/sql/db/tasks/set_task_item_input_storage_object.sql",
            item_id,
            execution.fencing_token(),
            object_id,
            payload,
            execution.task_id(),
            execution.generation
        )
        .execute(self.pool())
        .await?
        .rows_affected()
            > 0)
    }

    /// Writes the payload of a running item on a borrowed connection, guarded
    /// by the whole captured grant.
    ///
    /// A task checkpoint runs inside the guarded write of its grant, so the
    /// payload and the grant commit together and a superseded generation can
    /// never overwrite the checkpoint of its successor.
    pub async fn set_task_item_payload_guarded_in(
        &self,
        connection: &mut sqlx::PgConnection,
        item_id: Uuid,
        token: Uuid,
        execution_task_id: Uuid,
        generation: i64,
        payload: &Value,
    ) -> Result<bool> {
        Ok(sqlx::query_file!(
            "src/sql/db/tasks/set_payload_fenced.sql",
            item_id,
            token,
            execution_task_id,
            generation,
            payload
        )
        .execute(connection)
        .await?
        .rows_affected()
            > 0)
    }

    /// Writes the payload of a running item.
    ///
    /// The write is fenced by the lease of the item: the fencing token of the
    /// library attempt, the running status and the deadline of the lease. The
    /// execution generation is not carried by every call site of this
    /// primitive, so the lease itself is what fences the write.
    pub async fn set_task_item_payload(
        &self,
        item_id: Uuid,
        lease_token: Uuid,
        payload: &Value,
    ) -> Result<bool> {
        Ok(sqlx::query_file!(
            "src/sql/db/tasks/set_payload.sql",
            item_id,
            lease_token,
            payload
        )
        .execute(self.pool())
        .await?
        .rows_affected()
            > 0)
    }

    /// Attach one verified artifact reference to a running, leased item and
    /// remove only that kind's migrated inline bytes in the same statement.
    ///
    /// Returns `false` without any mutation when the item's lease, status or
    /// task group no longer match, when the registry object is not the declared
    /// identity, or when that object is not in the item's own group. The
    /// reference insert takes the same object-key lock the cleanup worker's
    /// `FOR UPDATE` excludes, so verified bytes cannot be released between the
    /// guard and the commit.
    pub async fn attach_task_item_artifact(
        &self,
        request: AttachTaskItemArtifactRequest<'_>,
    ) -> Result<bool> {
        let mut connection = self.pool().acquire().await?;
        self.attach_task_item_artifact_in(&mut connection, request)
            .await
    }

    /// The attach statement on a borrowed connection.
    ///
    /// A task-owned attach runs on the connection of its fenced write
    /// transaction, so the reference and the inline-byte removal commit with the
    /// grant that authorized them.
    pub async fn attach_task_item_artifact_in(
        &self,
        connection: &mut sqlx::PgConnection,
        request: AttachTaskItemArtifactRequest<'_>,
    ) -> Result<bool> {
        let attached: i64 = sqlx::query_file_scalar!(
            "src/sql/db/tasks/attach_task_item_artifact.sql",
            request.item_id,
            request.lease_token,
            request.storage_object_id,
            request.sha256,
            request.size_bytes,
            request.storage_backend,
            request.kind.kind(),
            request.kind.encoding()
        )
        .fetch_one(connection)
        .await?;
        Ok(attached > 0)
    }

    /// Load the raw joined projection of one existing artifact reference.
    ///
    /// The row is returned whenever the reference exists, even when its registry
    /// identity is unusable; callers validate group, backend and encoding before
    /// any object read.
    pub async fn get_task_item_artifact(
        &self,
        item_id: Uuid,
        kind: &str,
    ) -> Result<Option<TaskItemArtifactRow>> {
        Ok(sqlx::query_file_as!(
            TaskItemArtifactRow,
            "src/sql/db/tasks/get_task_item_artifact.sql",
            item_id,
            kind
        )
        .fetch_optional(self.pool())
        .await?)
    }

    /// Parks a running item and ends its library segment.
    ///
    /// Parking is not a failure: the segment ends successfully with an opaque
    /// deferred result, and the domain item waits for the reason it named. The
    /// segment and the domain transition commit together, so a parked item
    /// never leaves a running segment behind.
    pub async fn wait_task_item(&self, request: WaitTaskItemRequest<'_>) -> Result<bool> {
        let mut tx = self.pool().begin().await?;
        // The domain item is locked and its grant is checked before the
        // library segment is closed, so a worker that lost its item never
        // parks the item of that segment.
        let locked =
            lock_task_item_for_worker_in(&mut tx, request.item_id, &request.execution).await?;
        if !locked.is_some_and(|locked| locked.owned) {
            tx.rollback().await.ok();
            return Ok(false);
        }
        let queue = self.execution_queue().await?;
        let deferred = serde_json::json!({
            "outcome": "deferred",
            "waiting_reason": request.waiting_reason,
            "dependency_key": request.dependency_key,
        });
        if let Err(error) = queue
            .complete_in(
                &mut tx,
                &[cloudiful_tasks::Completion::new(
                    &request.execution.attempt,
                    Some(deferred),
                )],
            )
            .await?
            .pop()
            .expect("one attempt outcome")
        {
            if is_lease_lost(&error) {
                // The lease is gone: the segment and the domain stay as they
                // are, so a stale worker never parks the item.
                tx.rollback().await.ok();
                return Ok(false);
            }
            return Err(error.into());
        }
        let updated: bool = sqlx::query_file_scalar!(
            "src/sql/db/tasks/wait_item.sql",
            request.item_id,
            request.execution.fencing_token(),
            request.waiting_reason,
            request.dependency_key,
            request.next_attempt_at,
            request.error_message,
            request.execution.task_id(),
            request.execution.generation
        )
        .fetch_one(&mut *tx)
        .await?;
        if !updated {
            tx.rollback().await.ok();
            return Ok(false);
        }
        recompute_parent(&mut tx, request.task_id).await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn retry_task_items(&self, task_id: Uuid, user_id: i64) -> Result<Vec<Uuid>> {
        let mut tx = self.pool().begin().await?;
        // Take the same per-file locks as a new submission before the
        // retry's active-sibling check, so a concurrent create/rerun cannot
        // put a second active item on one of these files.
        let task = sqlx::query_file_as!(StoredTask, "src/sql/db/tasks/get_internal.sql", task_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| crate::domain_errors::DomainError::not_found("task not found"))?;
        claim_failed_item_file_slots(&mut tx, task.group_id, task_id).await?;
        let retried = sqlx::query_file!("src/sql/db/tasks/retry_items.sql", task_id, user_id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|row| {
                let id = row.id.ok_or_else(|| {
                    crate::domain_errors::DomainError::conflict(
                        "Cannot retry: the files for the failed items are already queued, running or waiting in other items.",
                    )
                })?;
                Ok(RequeuedItem {
                    id,
                    execution_task_id: row.execution_task_id,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if !retried.is_empty() {
            // A requeued row without an execution segment stays unclaimable:
            // the claim path leaves an item the library does not execute
            // alone. The retry opens the segment in the same transaction as
            // the requeue, so the item can be claimed right away and its
            // history stays on the same row.
            self.link_unlinked_rows(&mut tx, &retried).await?;
            sqlx::query_file!("src/sql/db/tasks/recompute.sql", task_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(retried.into_iter().map(|item| item.id).collect())
    }

    /// Reopen a cancelled (or partly failed) task's unfinished items in place.
    ///
    /// Resume is the same-row counterpart of [`Database::retry_task_items`]: no
    /// replacement parent task is inserted, so the queue keeps one visible
    /// record per submission and the existing `task_items`/`task_attempts` rows
    /// keep their history. The item writes and the parent projection commit
    /// together, and the per-file processing locks are taken first so the
    /// active-sibling guard cannot race a concurrent submission for one of the
    /// task's files.
    ///
    /// Returns the reopened item ids. An empty result means there was nothing
    /// left to reopen, which is the expected outcome of a repeated or
    /// concurrent resume: the first call already moved those items to
    /// `queued`, so the second one matches no row instead of duplicating work.
    ///
    /// A resume that reopens nothing also leaves the parent completely alone:
    /// no recompute, so no `updated_at` bump and no task event. A losing
    /// concurrent or repeated caller must be invisible to the queue's SSE
    /// stream, not only to the item rows.
    ///
    /// A reopened row that the library does not execute yet takes its own
    /// execution segment in this transaction, exactly as a retry does: without
    /// it the reopened item stays unclaimable, because the claim path leaves an
    /// item the library does not execute alone.
    pub async fn resume_task_items(&self, task_id: Uuid, user_id: i64) -> Result<Vec<Uuid>> {
        let mut tx = self.pool().begin().await?;
        let task = sqlx::query_file_as!(StoredTask, "src/sql/db/tasks/get_internal.sql", task_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| crate::domain_errors::DomainError::not_found("task not found"))?;
        claim_unfinished_item_file_slots(&mut tx, task.group_id, task_id).await?;
        let resumed = sqlx::query_file_as!(
            RequeuedItem,
            "src/sql/db/tasks/resume_items.sql",
            task_id,
            user_id
        )
        .fetch_all(&mut *tx)
        .await?;
        if !resumed.is_empty() {
            self.link_unlinked_rows(&mut tx, &resumed).await?;
            // The parent leaves `cancelled`/`failed` through its own projection:
            // once an item is active again the recomputed status is that item's.
            sqlx::query_file!("src/sql/db/tasks/recompute.sql", task_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(resumed.into_iter().map(|item| item.id).collect())
    }

    /// Reopen a cancelled task's own cancelled items in place for bounded batch
    /// recovery (issue 1138 P2).
    ///
    /// Same-row semantics as [`Database::resume_task_items`], but the predicate
    /// is atomic and cancelled-only: `task.status = 'cancelled'` plus
    /// `item.status = 'cancelled'` in the guarded UPDATE means a concurrent
    /// failure or resume matches no row instead of reopening anything, so a
    /// batch call can never fork a task or resume a failed item through the
    /// cancelled path. Returns an empty result when there was nothing left to
    /// reopen, which the batch service reports as `skipped`.
    pub async fn resume_cancelled_task_items(
        &self,
        task_id: Uuid,
        user_id: i64,
    ) -> Result<Vec<Uuid>> {
        let mut tx = self.pool().begin().await?;
        let task = sqlx::query_file_as!(StoredTask, "src/sql/db/tasks/get_internal.sql", task_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| crate::domain_errors::DomainError::not_found("task not found"))?;
        claim_unfinished_item_file_slots(&mut tx, task.group_id, task_id).await?;
        let resumed = sqlx::query_file_as!(
            RequeuedItem,
            "src/sql/db/tasks/resume_cancelled_items.sql",
            task_id,
            user_id
        )
        .fetch_all(&mut *tx)
        .await?;
        if !resumed.is_empty() {
            self.link_unlinked_rows(&mut tx, &resumed).await?;
            sqlx::query_file!("src/sql/db/tasks/recompute.sql", task_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(resumed.into_iter().map(|item| item.id).collect())
    }

    /// Reopens the exact parked item of a paused vector rebuild (issue 1212 P3).
    ///
    /// The item row is locked before the epoch row, keeping the canonical
    /// item-then-epoch order. The requeue only matches the waiting item whose
    /// `vector_rebuild_paused` dependency is owned by the running barrier; the
    /// pause flag is then reread under the epoch lock and must still describe
    /// that item before it is cleared. A stale or superseded resume therefore
    /// reopens nothing and undoes its own requeue.
    ///
    /// The resume keeps the committed cursor and only restarts the collapsed
    /// item at `processing`; the explicit resume also recharges the attempt
    /// count, so waiting behind the pause never spent one.
    pub async fn resume_paused_rebuild_item(&self, task_id: Uuid) -> Result<bool> {
        let mut tx = self.pool().begin().await?;
        let resumed = sqlx::query_file_as!(
            RequeuedItem,
            "src/sql/db/tasks/resume_paused_rebuild_item.sql",
            task_id
        )
        .fetch_all(&mut *tx)
        .await?;
        if resumed.is_empty() {
            tx.rollback().await?;
            return Ok(false);
        }
        self.lock_search_registry_epoch_in(&mut tx).await?;
        let barrier = self.read_rebuild_barrier_in(&mut tx).await?;
        let owned = barrier.pause_requested
            && barrier.state == crate::db::RebuildBarrierState::Running
            && barrier
                .owner_item_id
                .is_some_and(|owner| resumed.iter().any(|row| row.id == owner));
        if !owned {
            tx.rollback().await?;
            return Ok(false);
        }
        let owner = barrier
            .owner_item_id
            .expect("the checked barrier has an owner");
        if !self.resume_rebuild_in(&mut tx, owner).await? {
            tx.rollback().await?;
            return Ok(false);
        }
        self.link_unlinked_rows(&mut tx, &resumed).await?;
        sqlx::query_file!("src/sql/db/tasks/recompute.sql", task_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Opens the execution segment of every requeued row the library does not
    /// execute yet.
    ///
    /// The segment is produced in the caller's transaction, so the link and the
    /// requeue commit together: a requeued row without a segment stays
    /// unclaimable until the next start adopts it. A row that already carries a
    /// segment keeps it, and a requeue that reopened nothing opens no segment
    /// at all.
    async fn link_unlinked_rows(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        rows: &[RequeuedItem],
    ) -> Result<()> {
        let unlinked = rows
            .iter()
            .filter(|row| row.execution_task_id.is_none())
            .map(|row| row.id)
            .collect::<Vec<_>>();
        if unlinked.is_empty() {
            return Ok(());
        }
        let queue = self.execution_queue().await?;
        super::execution::produce_and_link_item_segments(
            queue,
            tx,
            &unlinked,
            super::execution::SegmentLink::Queued,
        )
        .await?;
        Ok(())
    }

    /// Forks a new task (new id, no idempotency-key binding) from a source
    /// task, copying every item that did not already succeed.
    ///
    /// This is the explicit duplicate-record primitive: submissions whose
    /// original idempotency key must stay bound to the old task use it. The
    /// user-facing queue recovery path uses [`Database::resume_task_items`]
    /// instead, which reopens the same task row so a cancelled submission never
    /// gains a second visible task.
    pub async fn rerun_task(&self, task_id: Uuid) -> Result<(Uuid, Vec<Uuid>)> {
        let mut tx = self.pool().begin().await?;
        let source = sqlx::query_file_as!(StoredTask, "src/sql/db/tasks/get_internal.sql", task_id)
            .fetch_one(&mut *tx)
            .await?;
        // Same shared per-file locks as create/retry: rerun's active-sibling
        // filter must not race a concurrent submission for the same file.
        claim_unfinished_item_file_slots(&mut tx, source.group_id, task_id).await?;
        let new_task_id = Uuid::new_v4();
        let items =
            sqlx::query_file_as!(RerunTaskItem, "src/sql/db/tasks/rerun_items.sql", task_id)
                .fetch_all(&mut *tx)
                .await?;
        if items.is_empty() {
            return Err(crate::domain_errors::DomainError::invalid_argument(
                "rerun requires at least one item whose file is not already covered by an active processing task",
            )
            .into());
        }
        let total = items.len() as i64;
        sqlx::query_file!(
            "src/sql/db/tasks/create.sql",
            new_task_id,
            source.user_id,
            source.group_id,
            source.kind,
            source.group_path,
            source.source_key,
            "rerun",
            total
        )
        .fetch_one(&mut *tx)
        .await?;
        let item_ids: Vec<_> = items.iter().map(|_| Uuid::new_v4()).collect();
        let queue = self.execution_queue().await?;
        let payloads: Vec<_> = item_ids
            .iter()
            .map(|&id| {
                super::execution::SegmentPayload::new(
                    id,
                    new_task_id,
                    super::execution::FIRST_GENERATION,
                )
            })
            .collect();
        let segments = super::execution::produce_segments(queue, &mut tx, &payloads).await?;
        for (ordinal, ((item, &item_id), segment)) in
            items.iter().zip(&item_ids).zip(segments).enumerate()
        {
            // The forked item owns its own segment, produced in the same
            // transaction as the item itself.
            sqlx::query_file!(
                "src/sql/db/tasks/insert_item.sql",
                item_id,
                new_task_id,
                ordinal as i32,
                item.payload,
                INITIAL_ITEM_STAGE,
                item.file_id,
                item.input_storage_object_id,
                segment.as_uuid(),
                super::execution::FIRST_GENERATION
            )
            .execute(&mut *tx)
            .await?;
            // The rerun item inherits the source item's references in the same
            // transaction, while the source task row lock is still held, so a
            // concurrent delete can never leave the new item pointing at
            // released bytes or lose the source payload's sections.
            sqlx::query_file!(
                "src/sql/db/tasks/copy_task_item_artifacts.sql",
                item.id,
                item_id,
                new_task_id
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok((new_task_id, item_ids))
    }

    /// Forks a fresh-source replacement task from a succeeded file/url/text
    /// parent (issue 1138 P17, activated publicly in issue 1138 P28).
    ///
    /// Every new item is a new id with no inherited staged input, sections,
    /// artifact, checkpoint, progress, or Docling job; only the canonical
    /// submission options survive, and the processor reads the current source
    /// again.
    ///
    /// The source task row is locked before any payload read, and the per-file
    /// processing slots are claimed before the active-sibling check, so a
    /// concurrent submission can never create a second active task for one
    /// file.
    ///
    /// The two refusals are distinct and typed: an `invalid_argument` means the
    /// parent holds no rerunnable source, and a `conflict` means every
    /// candidate file is already covered by an active processing task.
    pub async fn rerun_task_source(&self, task_id: Uuid) -> Result<(Uuid, Vec<Uuid>)> {
        self.rerun_task_source_inner(task_id, None).await
    }

    /// Forks a fresh-source replacement task and pins one chunk budget into
    /// every new item payload.
    ///
    /// A user-initiated source fork is a new task, so it captures the live
    /// configuration at creation time instead of falling back to the legacy
    /// character budget on its first processing. The budget is validated and
    /// written inside the same task-creation transaction, before the first
    /// item insert, so an invalid budget creates nothing. The retry/rerun of an
    /// existing task keeps its stored payload untouched.
    pub async fn rerun_task_source_with_chunk_budget(
        &self,
        task_id: Uuid,
        budget: &crate::chunking::ChunkBudget,
    ) -> Result<(Uuid, Vec<Uuid>)> {
        self.rerun_task_source_inner(task_id, Some(budget)).await
    }

    async fn rerun_task_source_inner(
        &self,
        task_id: Uuid,
        chunk_budget: Option<&crate::chunking::ChunkBudget>,
    ) -> Result<(Uuid, Vec<Uuid>)> {
        let mut tx = self.pool().begin().await?;
        if let Some(budget) = chunk_budget {
            budget.validate()?;
        }
        let file_ids =
            sqlx::query_file_scalar!("src/sql/db/tasks/source_rerun_file_ids.sql", task_id)
                .fetch_all(&mut *tx)
                .await?
                .into_iter()
                .flatten()
                .collect::<Vec<Uuid>>();
        if file_ids.is_empty() {
            return Err(crate::domain_errors::DomainError::invalid_argument(
                "source rerun requires a succeeded file, url, or text task with at least one succeeded item",
            )
            .into());
        }
        let source = sqlx::query_file_as!(StoredTask, "src/sql/db/tasks/get_internal.sql", task_id)
            .fetch_one(&mut *tx)
            .await?;
        // A URL source rerun downloads the current source URI, so releasing the
        // cached bytes of the earlier download does not make it unavailable.
        // Stored file and text sources keep the strict released-source refusal.
        let admission = if source.kind == "url_batch" {
            FileSourceAdmission::UrlSource
        } else {
            FileSourceAdmission::StoredSource
        };
        claim_file_processing_slots_with(&mut tx, source.group_id, &file_ids, admission).await?;
        let items = sqlx::query_file_as!(
            SourceRerunItem,
            "src/sql/db/tasks/rerun_source_items.sql",
            task_id
        )
        .fetch_all(&mut *tx)
        .await?;
        if items.is_empty() {
            // Every candidate file is already covered by an active processing
            // task, so the source is busy. The conflict is explicit instead of
            // a generic failure, and the caller reports it per item.
            return Err(crate::domain_errors::DomainError::conflict(
                "source rerun requires a source that is not already covered by an active processing task",
            )
            .into());
        }
        let new_task_id = Uuid::new_v4();
        let total = items.len() as i64;
        sqlx::query_file!(
            "src/sql/db/tasks/create.sql",
            new_task_id,
            source.user_id,
            source.group_id,
            source.kind,
            source.group_path,
            source.source_key,
            "rerun_source",
            total
        )
        .fetch_one(&mut *tx)
        .await?;
        let item_ids: Vec<_> = items.iter().map(|_| Uuid::new_v4()).collect();
        let queue = self.execution_queue().await?;
        let payloads: Vec<_> = item_ids
            .iter()
            .map(|&id| {
                super::execution::SegmentPayload::new(
                    id,
                    new_task_id,
                    super::execution::FIRST_GENERATION,
                )
            })
            .collect();
        let segments = super::execution::produce_segments(queue, &mut tx, &payloads).await?;
        for (ordinal, ((item, &item_id), segment)) in
            items.iter().zip(&item_ids).zip(segments).enumerate()
        {
            let payload = match chunk_budget {
                Some(budget) => crate::chunking::payload_with_chunk_budget(&item.payload, budget),
                None => item.payload.clone(),
            };
            sqlx::query_file!(
                "src/sql/db/tasks/insert_item.sql",
                item_id,
                new_task_id,
                ordinal as i32,
                payload,
                INITIAL_ITEM_STAGE,
                item.file_id,
                Option::<Uuid>::None,
                segment.as_uuid(),
                super::execution::FIRST_GENERATION
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok((new_task_id, item_ids))
    }
}

#[cfg(test)]
mod heartbeat_mirror_tests {
    use super::{LeaseMirror, LeaseRenewalProof, classify_lease_mirror};
    use chrono::{DateTime, Utc};
    use uuid::Uuid;

    #[test]
    fn a_refreshed_mirror_is_not_a_lost_lease() {
        assert_eq!(classify_lease_mirror(1, false), LeaseMirror::Refreshed);
    }

    #[test]
    fn a_busy_row_with_a_matching_grant_is_the_own_owner() {
        assert_eq!(classify_lease_mirror(0, true), LeaseMirror::BusyOwned);
    }

    #[test]
    fn a_busy_row_without_a_matching_grant_is_a_lost_lease() {
        assert_eq!(classify_lease_mirror(0, false), LeaseMirror::Lost);
    }

    #[test]
    fn a_renewal_proof_only_binds_its_exact_captured_grant() {
        let item_id = Uuid::new_v4();
        let token = Uuid::new_v4();
        let execution_task_id = Uuid::new_v4();
        let proof = LeaseRenewalProof {
            item_id,
            token,
            execution_task_id,
            generation: 3,
            lease_until: DateTime::<Utc>::MAX_UTC,
        };

        assert!(proof.binds(item_id, token, execution_task_id, 3));
        assert!(!proof.binds(item_id, token, execution_task_id, 4));
        assert!(!proof.binds(Uuid::new_v4(), token, execution_task_id, 3));
        assert!(!proof.binds(item_id, Uuid::new_v4(), execution_task_id, 3));
        assert!(!proof.binds(item_id, token, Uuid::new_v4(), 3));
    }
}
