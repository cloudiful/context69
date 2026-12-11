-- Reopen one cancelled task's own cancelled items in place (issue 1138 P2).
--
-- This is the bounded batch recovery statement: it is `resume_items.sql`
-- restricted to cancelled items, so a concurrent state change can neither
-- resume a failed item through the cancelled path nor create a second parent
-- task. A task that is no longer cancelled matches nothing and the caller
-- reports it as skipped.
--
-- `$1` is the task to resume, `$2` the calling user. `allowed` repeats the
-- ownership/maintainer rule of `retry_items.sql`, so an unauthorized caller
-- updates no row instead of relying on the service-layer check alone.
--
-- Queued/running/waiting items are already active and stay untouched. A repeat
-- of the same resume therefore matches nothing and returns no ids, which is
-- what makes repeated clicks and concurrent requests idempotent instead of
-- duplicating work.
--
-- The per-file processing locks are taken by the caller
-- (`claim_unfinished_item_file_slots`) before this statement, so the
-- active-sibling guard cannot race a concurrent submission for one of these
-- files.
WITH RECURSIVE inherited_groups AS (
    SELECT gm.group_id,
           CASE gm.role WHEN 'owner' THEN 3 WHEN 'maintainer' THEN 2 ELSE 1 END AS role_rank
    FROM context69.group_memberships gm
    WHERE gm.user_id = $2
    UNION ALL
    SELECT child.id, inherited_groups.role_rank
    FROM context69.groups child
    JOIN inherited_groups ON child.parent_group_id = inherited_groups.group_id
), allowed AS (
    SELECT task.id
    FROM context69.tasks task
    WHERE task.id = $1
      AND (
          (task.group_id IS NULL AND task.user_id = $2)
          OR EXISTS (
              SELECT 1
              FROM inherited_groups
              WHERE inherited_groups.group_id = task.group_id
                AND inherited_groups.role_rank >= 2
          )
      )
), resumed AS (
    UPDATE context69.task_items item
    SET payload = (CASE
            WHEN task.kind = 'translation' THEN item.payload - 'job_ids'
            ELSE item.payload
        END) - 'pipeline_progress' - 'pipeline_stage_history',
        status = 'queued',
        stage = 'processing',
        attempt_count = 0,
        paused_attempts = 0,
        released_attempts = 0,
        waiting_reason = NULL,
        dependency_key = NULL,
        next_attempt_at = now(),
        failure_stage = NULL,
        error_message = NULL,
        retryable = TRUE,
        waiting_since = NULL,
        lease_token = NULL,
        lease_until = NULL,
        finished_at = NULL,
        updated_at = now()
    FROM context69.tasks task
    WHERE item.task_id IN (SELECT id FROM allowed)
      AND item.task_id = task.id
      AND task.status = 'cancelled'
      AND task.deleted_at IS NULL
      AND item.status = 'cancelled'
      -- Never requeue a file that already has an active item elsewhere; the
      -- file stays with its current processing slot.
      AND (
          item.file_id IS NULL
          OR NOT EXISTS (
              SELECT 1
              FROM context69.task_items active
              WHERE active.file_id = item.file_id
                AND active.id <> item.id
                AND active.status IN ('queued', 'running', 'waiting')
          )
      )
    RETURNING item.id, item.execution_task_id
)
SELECT id, execution_task_id FROM resumed ORDER BY id
