-- `file_name` and `document_title` are the collapsed row's human-readable
-- context (issue 723): the focus item's file name and document title, with the
-- fallback chain documented in `items.sql`. The focus item is the lowest-ordinal
-- item that is not yet succeeded, falling back to the first item of an
-- all-succeeded task -- the item a user is looking at when the queue shows the
-- row. One LATERAL row keeps the join from multiplying a task.
SELECT
    task.id,
    task.user_id,
    task.group_id,
    task.kind,
    task.status,
    task.origin,
    task.group_path,
    task.source_key,
    task.total_count,
    task.queued_count,
    task.running_count,
    task.waiting_count,
    task.succeeded_count,
    task.failed_count,
    task.cancelled_count,
    task.failure_stage,
    task.error_summary,
    -- The effective stage is what the queue actually shows: the focus item's
    -- attempt-valid pipeline stage when it has one, else the persisted stage.
    COALESCE(context.focus_progress ->> 'stage', task.stage) AS stage,
    task.waiting_reason,
    task.dependency_key,
    task.next_attempt_at,
    task.pause_state,
    task.paused_at,
    task.deleted_at,
    task.created_at,
    task.started_at,
    task.finished_at,
    task.updated_at,
    context.file_name,
    context.document_title,
    context.focus_progress,
    context.focus_stage_history
FROM context69.tasks task
LEFT JOIN LATERAL (
    SELECT
        -- The focus item's readable context; `items.sql` documents the same
        -- fallback chain for one item.
        COALESCE(
            NULLIF(file.filename, ''),
            NULLIF(item.payload ->> 'filename', ''),
            CASE
                WHEN item.payload ? 'url'
                    THEN NULLIF(
                        regexp_replace(
                            split_part(split_part(item.payload ->> 'url', '?', 1), '#', 1),
                            '^.*/',
                            ''
                        ),
                        ''
                    )
            END
        ) AS file_name,
        COALESCE(
            NULLIF(item.payload ->> 'title', ''),
            NULLIF(doc.title, ''),
            NULLIF(file.metadata_json ->> 'title', '')
        ) AS document_title,
        -- Only the bounded progress record of this same focus item, and only
        -- for the item's current attempt. Stage identity is the minimal
        -- envelope -- version 1, an integral current-attempt identity and a
        -- recognized stage -- so malformed optional metadata never erases a
        -- valid stage. A queued or waiting item suppresses old progress even
        -- before the attempt counter increments; the Rust codec stays the sole
        -- authority for rejecting rich optional fields.
        CASE
            WHEN item.status IN ('running', 'failed', 'cancelled', 'succeeded')
              AND jsonb_typeof(progress.pp) = 'object'
              AND progress.pp ->> 'v' = '1'
              AND jsonb_typeof(progress.pp -> 'v') = 'number'
              AND jsonb_typeof(progress.pp -> 'attempt') = 'number'
              AND (progress.pp ->> 'attempt') ~ '^[0-9]+$'
              AND item.attempt_count::text = progress.pp ->> 'attempt'
              AND jsonb_typeof(progress.pp -> 'stage') = 'string'
              AND progress.pp ->> 'stage' IN ('storage', 'parsing', 'docling', 'chunking', 'indexing', 'finalizing')
                THEN progress.pp
            ELSE NULL
        END AS focus_progress,
        item.payload -> 'pipeline_stage_history' AS focus_stage_history
    FROM context69.task_items item
    CROSS JOIN LATERAL (
        SELECT item.payload -> 'pipeline_progress' AS pp
    ) progress
    LEFT JOIN context69.library_files file ON file.id = item.file_id
    -- The document a file produced is recorded per section, so a plain join
    -- would fan the row out. One LATERAL row picks the first section in
    -- document order, which keeps the projection at one row per item and makes
    -- the choice deterministic. The document must also belong to the group that
    -- owns the file, so a title can never cross a group boundary.
    LEFT JOIN LATERAL (
        SELECT document.title
        FROM context69.library_file_documents link
        JOIN context69.documents document ON document.id = link.document_id
        WHERE link.file_id = file.id
          AND document.group_id = file.group_id
        ORDER BY link.sort_order, link.section_key
        LIMIT 1
    ) doc ON TRUE
    WHERE item.task_id = task.id
    -- The focus item is the lowest-ordinal item that is not yet succeeded, else
    -- the first item of an all-succeeded task: the item a user is looking at
    -- when the queue shows the row. One LATERAL row, so the join can never
    -- multiply a task.
    ORDER BY item.status = 'succeeded', item.ordinal
    LIMIT 1
) context ON TRUE
WHERE task.id = $1
  AND (
      task.user_id = $2
      OR EXISTS (
          WITH RECURSIVE inherited_groups AS (
              SELECT gm.group_id
              FROM context69.group_memberships gm
              WHERE gm.user_id = $2
              UNION ALL
              SELECT child.id
              FROM context69.groups child
              JOIN inherited_groups ON child.parent_group_id = inherited_groups.group_id
          )
          SELECT 1
          FROM inherited_groups
          WHERE inherited_groups.group_id = task.group_id
      )
  )
