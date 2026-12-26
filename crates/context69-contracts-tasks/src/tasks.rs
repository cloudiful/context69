use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use context69_contracts_core::Visibility;
use context69_contracts_core::common::Pagination;
use context69_contracts_core::pagination::SortDirection;

use context69_contracts_library::{ImportLibraryFileFromUrlRequest, UpsertLibraryTextRequest};
use context69_contracts_namespace::GroupResponse;

pub use context69_contracts_core::TaskRef;

pub use crate::diagnose::{
    TaskAttemptView, TaskConsistencyReport, TaskDiagnoseItem, TaskDiagnoseParent,
    TaskDiagnoseResponse,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    SourceSync,
    TextBatch,
    FileBatch,
    UrlBatch,
    DeleteBatch,
    Translation,
    VectorRebuild,
    GitIndex,
    ImageBatch,
}

impl TaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceSync => "source_sync",
            Self::TextBatch => "text_batch",
            Self::FileBatch => "file_batch",
            Self::UrlBatch => "url_batch",
            Self::DeleteBatch => "delete_batch",
            Self::Translation => "translation",
            Self::VectorRebuild => "vector_rebuild",
            Self::GitIndex => "git_index",
            Self::ImageBatch => "image_batch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    Waiting,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parses a stored task status. An unknown value is refused instead of
    /// being mapped to a guessed status.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "waiting" => Some(Self::Waiting),
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// Cooperative pause state of one parent task.
///
/// It is independent of [`TaskStatus`]: a queued task stays queued while
/// paused, and a running task enters `pausing` until its current attempt parks
/// at a safe checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskPauseState {
    /// No pause was requested, or the task was resumed.
    Unpaused,
    /// A running attempt will park at its next safe checkpoint.
    Pausing,
    /// The task is intentionally parked and is not admitted.
    Paused,
}

impl TaskPauseState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unpaused => "unpaused",
            Self::Pausing => "pausing",
            Self::Paused => "paused",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "unpaused" => Some(Self::Unpaused),
            "pausing" => Some(Self::Pausing),
            "paused" => Some(Self::Paused),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskItemStatus {
    Queued,
    Running,
    Waiting,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskProgress {
    pub total: i64,
    pub queued: i64,
    pub running: i64,
    pub waiting: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskOrigin {
    Manual,
    Rerun,
    /// A succeeded source task forked into a fresh source read (issue 1138 P17).
    ///
    /// It is deliberately distinct from [`Self::Rerun`]: the ordinary rerun
    /// keeps its existing fork/resume semantics, while this origin marks the
    /// internal fresh-source replacement processor.
    RerunSource,
}

impl TaskOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Rerun => "rerun",
            Self::RerunSource => "rerun_source",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskResponse {
    pub task_id: Uuid,
    pub kind: TaskKind,
    pub status: TaskStatus,
    pub origin: TaskOrigin,
    pub group_path: Option<String>,
    pub source_key: Option<String>,
    /// The stage the queue actually shows: the focus item's attempt-valid
    /// pipeline stage when it has one, otherwise the persisted task stage.
    /// Filtering, sorting and counting use this same effective stage.
    pub stage: Option<String>,
    pub waiting_reason: Option<String>,
    pub dependency_key: Option<String>,
    /// The cooperative pause state of this parent task. Missing means the
    /// legacy `unpaused` default.
    pub pause_state: Option<TaskPauseState>,
    /// When the pause last became effective; `None` while unpaused.
    pub paused_at: Option<DateTime<Utc>>,
    pub progress: TaskProgress,
    pub failure_stage: Option<String>,
    pub error_summary: Option<String>,
    pub eta_seconds: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    /// Non-null while the task history row is in the recycle bin. Trashing
    /// only soft-deletes the task record; files, processed text, and vectors
    /// are never affected.
    pub deleted_at: Option<DateTime<Utc>>,
    /// File name of the task's focus item, so a collapsed queue row can be
    /// read by subject instead of by identifier. `None` until the task has an
    /// item with a durable library file.
    pub file_name: Option<String>,
    /// Document title of the same focus item, `None` when the item and its
    /// file carry no title.
    pub document_title: Option<String>,
    /// Attempt-valid pipeline progress of the same focus item that supplies
    /// `file_name` and `document_title`. `stage` already carries the effective
    /// stage, so this record supplies only the rich counters, remote status and
    /// timestamp. `None` when the focus item has no valid progress for its
    /// current attempt; malformed optional metadata drops the record without
    /// changing `stage`.
    pub focus_progress: Option<TaskItemProgress>,
    pub focus_stage_history: Option<Vec<TaskStageCompletion>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskItemResponse {
    pub item_id: Uuid,
    pub ordinal: i32,
    pub status: TaskItemStatus,
    pub active_file_status: Option<TaskItemStatus>,
    pub resource_id: Option<String>,
    pub file_id: Option<Uuid>,
    pub stage: Option<String>,
    pub waiting_reason: Option<String>,
    pub dependency_key: Option<String>,
    pub next_attempt_at: Option<DateTime<Utc>>,
    pub failure_stage: Option<String>,
    pub error_message: Option<String>,
    pub attempt_count: i32,
    pub retryable: bool,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    /// File name of the item's library file, `None` while the item has none.
    pub file_name: Option<String>,
    /// Document title of the item, `None` when neither the item nor its file
    /// carries one.
    pub document_title: Option<String>,
    /// Stage-local progress observed while the item ran. `None` for an item
    /// that never reported progress, or whose recorded progress belongs to an
    /// older attempt.
    pub progress: Option<TaskItemProgress>,
    pub stage_history: Option<Vec<TaskStageCompletion>>,
}

/// Truthful, stage-local progress for one running task item (issue 52).
///
/// Every field is an observation of work that actually happened: the counters
/// are chunk and batch counts of the same chunking run, `stage` is the
/// pipeline stage the item really reached, and `last_progress_at` is when real
/// progress was last observed. There is deliberately no overall percentage, no
/// page count and no estimate — an unknown value stays absent rather than
/// guessed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskItemProgress {
    /// Pipeline stage the item actually reached (`storage`, `parsing`,
    /// `docling`, `chunking`, `indexing`, `finalizing`). A stage hint, not
    /// the persisted item stage.
    pub stage: String,
    /// Attempt this progress belongs to. The server drops progress recorded by
    /// an older attempt, so a client never renders a stale fraction.
    pub attempt: i32,
    /// Chunks embedded, persisted and upserted so far. `None` while the count
    /// is genuinely unknown, never `0` as a stand-in.
    pub completed_chunks: Option<i64>,
    /// Chunks the whole run will produce. `None` until the totals are known.
    pub total_chunks: Option<i64>,
    /// Batches of chunks fully persisted so far.
    pub completed_batches: Option<i64>,
    /// Batches the whole run will produce.
    pub total_batches: Option<i64>,
    /// Remote converter state while a remote conversion is in flight, e.g.
    /// `pending` or `started`. Docling Serve exposes no page counts, so this
    /// is a status and never a page fraction.
    pub remote_status: Option<String>,
    /// When real progress was last observed. A heartbeat or an unchanged
    /// remote status never moves it.
    pub last_progress_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskStageCompletion {
    pub stage: String,
    pub completed_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docling_timing: Option<DoclingTiming>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct DoclingTiming {
    pub processing_ms: u64,
    pub processing_estimated: bool,
    pub estimated_queue_ms: Option<u64>,
    pub page_count: Option<u32>,
    pub default_pipeline: Option<String>,
    pub default_vlm_preset: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskSortBy {
    CreatedAt,
    UpdatedAt,
    Status,
    Kind,
    Stage,
    GroupPath,
    RunningFirst,
}

impl TaskSortBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CreatedAt => "created_at",
            Self::UpdatedAt => "updated_at",
            Self::Status => "status",
            Self::Kind => "kind",
            Self::Stage => "stage",
            Self::GroupPath => "group_path",
            Self::RunningFirst => "running_first",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskListView {
    Processing,
    Completed,
    Trash,
}

impl TaskListView {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Processing => "processing",
            Self::Completed => "completed",
            Self::Trash => "trash",
        }
    }
}

/// User-scoped bulk-clear view (issue 391 Task 2).
///
/// `Completed` maps to untrashed `succeeded` rows; `Trash` maps to trashed
/// terminal rows. No other status or trash combination is clearable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClearTaskHistoryView {
    Completed,
    Trash,
}

impl ClearTaskHistoryView {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Trash => "trash",
        }
    }
}

/// Request body for `POST /v1/tasks/clear`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ClearTaskHistoryRequest {
    pub view: ClearTaskHistoryView,
}

/// Response body for `POST /v1/tasks/clear`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ClearTaskHistoryResponse {
    pub deleted_count: u64,
}

/// v0.18 task list query: typed `view` owns the trash predicate and the
/// legacy `trashed` flag is gone. Unknown fields (including `trashed`) are
/// rejected so old `?trashed=` requests fail instead of silently changing
/// meaning. The service layer requires `view`; callers without one get
/// `invalid_argument`.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct TaskListQuery {
    #[serde(default = "default_page")]
    pub page: u32,
    #[serde(default = "default_page_size")]
    pub page_size: u32,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub kind: Option<TaskKind>,
    #[serde(default)]
    pub status: Option<TaskStatus>,
    /// Typed list view. `processing` lists non-trashed tasks whose status is
    /// not `succeeded`; `completed` lists non-trashed `succeeded` tasks;
    /// `trash` lists trashed tasks. A user-supplied `status` further narrows
    /// the view and never widens it (for example `processing` plus
    /// `status=succeeded` matches nothing). Required at the service layer.
    #[serde(default)]
    pub view: Option<TaskListView>,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub waiting_reason: Option<String>,
    #[serde(default)]
    pub dependency_key: Option<String>,
    #[serde(default)]
    pub sort_by: Option<TaskSortBy>,
    #[serde(default)]
    pub sort_direction: Option<SortDirection>,
}

/// v0.16 canonical task list query: typed `view` is required and the legacy
/// `trashed` flag is gone. Unknown fields (including `trashed`) are rejected.
/// Offset bounds match [`context69_contracts_core::pagination::OffsetPageQuery`].
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams, ToSchema, JsonSchema)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct CanonicalTaskListQuery {
    #[serde(default = "default_page")]
    #[param(minimum = 1, maximum = 10_000)]
    #[schema(minimum = 1, maximum = 10_000)]
    #[schemars(range(min = 1, max = 10_000))]
    pub page: u32,
    #[serde(default = "default_page_size")]
    #[param(minimum = 1, maximum = 100)]
    #[schema(minimum = 1, maximum = 100)]
    #[schemars(range(min = 1, max = 100))]
    pub page_size: u32,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub kind: Option<TaskKind>,
    #[serde(default)]
    pub status: Option<TaskStatus>,
    pub view: TaskListView,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub waiting_reason: Option<String>,
    #[serde(default)]
    pub dependency_key: Option<String>,
    #[serde(default)]
    pub sort_by: Option<TaskSortBy>,
    #[serde(default)]
    pub sort_direction: Option<SortDirection>,
}

impl CanonicalTaskListQuery {
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.page == 0 || self.page > 10_000 {
            return Err(anyhow::anyhow!("page must be between 1 and 10000"));
        }
        if self.page_size == 0 || self.page_size > 100 {
            return Err(anyhow::anyhow!("page_size must be between 1 and 100"));
        }
        Ok(())
    }
}

impl From<CanonicalTaskListQuery> for TaskListQuery {
    fn from(canonical: CanonicalTaskListQuery) -> Self {
        Self {
            page: canonical.page,
            page_size: canonical.page_size,
            query: canonical.query,
            kind: canonical.kind,
            status: canonical.status,
            view: Some(canonical.view),
            stage: canonical.stage,
            waiting_reason: canonical.waiting_reason,
            dependency_key: canonical.dependency_key,
            sort_by: canonical.sort_by,
            sort_direction: canonical.sort_direction,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskPageResponse {
    pub items: Vec<TaskResponse>,
    pub pagination: Pagination,
}

/// Upper bound on the number of task ids one selection snapshot may carry.
///
/// The snapshot is a safety boundary, not a silent truncation: a filter that
/// matches more tasks than this is refused with a clear message instead of
/// returning a partial set.
pub const TASK_SELECTION_LIMIT: u64 = 50_000;

/// Query for `GET /v1/tasks/selection`.
///
/// The membership filter is the task list filter without pagination and
/// sorting: the snapshot is the whole matching set, so the captured ids do not
/// depend on the page the operator happens to look at.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct TaskSelectionQuery {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub kind: Option<TaskKind>,
    #[serde(default)]
    pub status: Option<TaskStatus>,
    /// Typed list view, exactly as in the task list: the view owns the trash
    /// predicate and a user-supplied `status` only narrows it.
    pub view: TaskListView,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub waiting_reason: Option<String>,
    #[serde(default)]
    pub dependency_key: Option<String>,
}

/// One captured task of a selection snapshot.
///
/// Only the id and the status the task had when the snapshot was read are
/// exposed; no task, file or document content is part of a snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskSelectionItem {
    pub task_id: Uuid,
    pub status: TaskStatus,
}

/// Response of `GET /v1/tasks/selection`.
///
/// `total` is the number of captured ids and `limit` the snapshot cap, so a
/// client can state the captured set exactly. A set larger than the cap is
/// refused by the server instead of being truncated here.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskSelectionResponse {
    pub items: Vec<TaskSelectionItem>,
    pub total: u64,
    pub limit: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskItemsResponse {
    pub items: Vec<TaskItemResponse>,
    pub next_cursor: Option<String>,
}

/// Query for `GET /v1/tasks/{task_id}/items` (issue 413 Phase 1).
///
/// Results use fixed active-first ordering (failed, running, queued,
/// waiting, cancelled, succeeded, then `ordinal`) so in-flight and failed
/// items surface first and succeeded items sink. `cursor` is the opaque
/// offset token from `TaskItemsResponse::next_cursor` scoped to the current
/// `status` filter: reset to no cursor when `status` changes, then follow
/// `next_cursor` until null to page through the full filtered set.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
pub struct TaskItemsQuery {
    #[serde(default = "default_item_limit")]
    pub limit: u32,
    #[serde(default)]
    pub cursor: Option<String>,
    /// Narrow items to one status; absent lists every status. `cursor` is
    /// scoped to this filter: reset to no cursor when it changes.
    #[serde(default)]
    pub status: Option<TaskItemStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ScopeSpec {
    pub group_path: String,
    pub name: String,
    pub visibility: Visibility,
    #[serde(default)]
    pub kind: Option<context69_contracts_namespace::GroupKind>,
    #[serde(default)]
    pub metadata_indexes: Vec<ScopeMetadataIndex>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ScopeMetadataIndex {
    pub source_key: String,
    #[serde(flatten)]
    pub definition: context69_contracts_search::CreateMetadataIndexRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EnsureScopeResponse {
    pub group: GroupResponse,
    pub metadata_indexes: Vec<context69_contracts_search::MetadataIndexResponse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TextBatchRequest {
    pub items: Vec<UpsertLibraryTextRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UrlBatchRequest {
    pub items: Vec<ImportLibraryFileFromUrlRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeleteBatchRequest {
    pub items: Vec<context69_contracts_search::DocumentKey>,
}

/// v0.18 canonical file batch item: ingest behavior is owned entirely by
/// the required `options`. Flattened legacy fields are gone; unknown fields
/// (including those legacy keys) are rejected so old payloads fail instead
/// of silently changing meaning.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FileBatchItem {
    pub filename: String,
    pub media_type: String,
    pub content_base64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_sha256: Option<String>,
    #[serde(default)]
    pub folder_id: Option<Uuid>,
    pub options: context69_contracts_library::IngestOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FileBatchRequest {
    pub items: Vec<FileBatchItem>,
}

/// One bounded image ingestion item.
///
/// Exactly one source is supplied: inline image bytes or an http(s) URL. A
/// `parent` names the group-scoped document the occurrence belongs to; a
/// missing parent fails that item and never creates a placeholder. The link
/// fields describe the occurrence, not the shared image bytes.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageBatchItem {
    pub filename: String,
    pub media_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<Uuid>,
    /// The parent document key. Absent keeps the image standalone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<context69_contracts_search::DocumentKey>,
    /// `cover` or `body`; defaults to `body`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<context69_contracts_search::ImageOccurrenceRole>,
    #[serde(default)]
    pub ordinal: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// The page that displayed the image. Falls back to `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_uri: Option<String>,
    #[serde(default)]
    pub options: context69_contracts_library::IngestOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ImageBatchRequest {
    pub items: Vec<ImageBatchItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskSubmitRequest {
    /// Re-process existing library files that already have a file id.
    RetryFileBatch {
        #[serde(default)]
        group_path: Option<String>,
        items: Vec<FileRetryItem>,
    },
    /// Ingest file contents uploaded inline as base64.
    FileBatch {
        #[serde(default)]
        group_path: Option<String>,
        items: Vec<FileBatchItem>,
    },
    /// Ingest image contents with optional parent-document occurrences.
    ImageBatch {
        #[serde(default)]
        group_path: Option<String>,
        items: Vec<ImageBatchItem>,
    },
    TextBatch {
        #[serde(default)]
        group_path: Option<String>,
        items: Vec<UpsertLibraryTextRequest>,
    },
    UrlBatch {
        #[serde(default)]
        group_path: Option<String>,
        items: Vec<ImportLibraryFileFromUrlRequest>,
    },
    DeleteBatch {
        #[serde(default)]
        group_path: Option<String>,
        items: Vec<context69_contracts_search::DocumentKey>,
    },
    SourceSync {
        #[serde(default)]
        group_path: Option<String>,
        source_key: String,
    },
    TranslationBatch {
        #[serde(default)]
        group_path: Option<String>,
        items: Vec<TranslationSubmitItem>,
    },
    VectorRebuild,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct FileRetryItem {
    pub file_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TranslationSubmitItem {
    pub document_id: i64,
    #[serde(default)]
    pub target_locales: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskRetryResponse {
    pub task: TaskRef,
    pub retried_items: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct RerunTaskResponse {
    pub task: TaskRef,
}

/// Maximum number of task ids one `POST /v1/tasks/batch/retry` call accepts.
pub const TASK_BATCH_RETRY_MAX: usize = 100;

/// One bounded batch recovery request (issue 1138 P2).
///
/// Each id is recovered independently through the existing per-task
/// authorization and in-place lifecycle: a failed task retries its own failed
/// items, a cancelled task resumes its own cancelled items, and every other
/// state is skipped instead of forked. The list is ordered and every requested
/// id keeps its position in the response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchRetryRequest {
    pub task_ids: Vec<Uuid>,
}

/// The per-id result vocabulary of a batch recovery call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskBatchRetryOutcome {
    /// At least one of the task's own items was reopened in place.
    Accepted,
    /// The task was readable but not recovered; `reason` says why.
    Skipped,
    /// The item could not be processed; `reason` is non-sensitive and the
    /// other items still run.
    Failed,
}

/// Machine-readable, non-sensitive reason attached to a skipped or failed id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskBatchRetryReason {
    /// Missing or not manageable by the caller; the two are deliberately
    /// indistinguishable so existence never leaks.
    NotFound,
    /// Succeeded, active, trashed or otherwise not a failed/cancelled task.
    IneligibleStatus,
    /// Nothing was left to reopen for this task's current items.
    NothingToRetry,
    FileAlreadyActive,
    /// An unexpected internal failure while recovering this id.
    InternalError,
}

impl TaskBatchRetryReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::IneligibleStatus => "ineligible_status",
            Self::NothingToRetry => "nothing_to_retry",
            Self::FileAlreadyActive => "file_already_active",
            Self::InternalError => "internal_error",
        }
    }
}

/// One ordered outcome of a batch recovery call.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchRetryItem {
    pub task_id: Uuid,
    pub outcome: TaskBatchRetryOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<TaskBatchRetryReason>,
    /// The recovered task's own id. Recovery never forks, so it equals
    /// `task_id`, and it is absent when the id was skipped or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retried_task_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchRetryResponse {
    pub results: Vec<TaskBatchRetryItem>,
}

/// Maximum number of task ids one `POST /v1/tasks/batch/rerun` call accepts.
pub const TASK_BATCH_RERUN_MAX: usize = 100;

/// One bounded batch source-rerun request (issue 1138 P28).
///
/// Only a succeeded file, url, or text parent is rerun: the request creates a
/// fresh child task that reads the current source again. Every other id is
/// reported with a reason instead of being forked, and the list is ordered so
/// every requested id keeps its position in the response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchRerunRequest {
    pub task_ids: Vec<Uuid>,
}

/// The per-id result vocabulary of a batch source-rerun call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskBatchRerunOutcome {
    /// A fresh child task was created for the succeeded parent.
    Accepted,
    /// The task was readable but not rerun; `reason` says why.
    Skipped,
    /// The rerun could not be processed; `reason` is non-sensitive and the
    /// other items still run.
    Failed,
}

/// Machine-readable, non-sensitive reason attached to a skipped or failed id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskBatchRerunReason {
    /// Missing or not manageable by the caller; the two are deliberately
    /// indistinguishable so existence never leaks.
    NotFound,
    /// Not a succeeded file, url, or text task. Failed and cancelled parents
    /// belong to the recovery action, not to a source rerun.
    IneligibleStatus,
    /// The task holds no succeeded item that still owns a rerunnable source.
    NothingToRerun,
    /// The source is already covered by an active processing task.
    ActiveSourceBusy,
    /// An unexpected internal failure while rerunning this id.
    InternalError,
}

impl TaskBatchRerunReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::IneligibleStatus => "ineligible_status",
            Self::NothingToRerun => "nothing_to_rerun",
            Self::ActiveSourceBusy => "active_source_busy",
            Self::InternalError => "internal_error",
        }
    }
}

/// One ordered outcome of a batch source-rerun call.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchRerunItem {
    pub task_id: Uuid,
    pub outcome: TaskBatchRerunOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<TaskBatchRerunReason>,
    /// The created child task's own id. A source rerun forks a child, so it
    /// differs from `task_id`, and it is absent unless the id was accepted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rerun_task_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchRerunResponse {
    pub results: Vec<TaskBatchRerunItem>,
}

/// Maximum number of task ids one `POST /v1/tasks/batch/*` lifecycle call
/// accepts.
pub const TASK_BATCH_LIFECYCLE_MAX: usize = 100;

/// One bounded batch lifecycle request (cancel, trash, restore, or purge).
///
/// Every requested id is handled independently and keeps its position in the
/// response. Missing and unmanageable ids are both reported as `not_found`, so
/// a batch never reveals whether an unreadable id exists.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchLifecycleRequest {
    pub task_ids: Vec<Uuid>,
}

/// One bounded batch trash request.
///
/// `cancel_active` defaults to `false`, so a caller that does not opt in gets
/// the terminal-only trash contract: an active task is refused with an
/// ineligible outcome and its work keeps running. The queue's bulk and row
/// actions explicitly opt in, which cancels the active rows in the same
/// transaction before they are recycled.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchTrashRequest {
    pub task_ids: Vec<Uuid>,
    #[serde(default)]
    pub cancel_active: bool,
}

/// The per-id result vocabulary of a batch lifecycle call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskBatchLifecycleOutcome {
    /// The action applied to this id, or was already a no-op in that state.
    Accepted,
    /// The task was readable but the action does not apply to its state.
    Skipped,
    /// The action could not be processed for this id; the other ids still run.
    Failed,
}

/// Machine-readable, non-sensitive reason attached to a skipped or failed id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskBatchLifecycleReason {
    /// Missing or not manageable by the caller; the two are deliberately
    /// indistinguishable so existence never leaks.
    NotFound,
    /// The task's current state does not accept this lifecycle action.
    IneligibleStatus,
    /// An unexpected internal failure while applying this id.
    InternalError,
}

impl TaskBatchLifecycleReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::IneligibleStatus => "ineligible_status",
            Self::InternalError => "internal_error",
        }
    }
}

/// One ordered outcome of a batch lifecycle call.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchLifecycleItem {
    pub task_id: Uuid,
    pub outcome: TaskBatchLifecycleOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<TaskBatchLifecycleReason>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskBatchLifecycleResponse {
    pub results: Vec<TaskBatchLifecycleItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct CancelActiveTasksResponse {
    pub cancelled_tasks: i64,
}

/// The durable global admission state of the task queue.
///
/// A pause stops new claims across every replica; already claimed work keeps
/// running. `updated_at` is the last committed write of the state, so an
/// idempotent update still advances it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskQueueStateResponse {
    pub paused: bool,
    pub updated_at: DateTime<Utc>,
}

/// The requested durable global admission state of the task queue.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct UpdateTaskQueueStateRequest {
    pub paused: bool,
}

/// Query for `GET /v1/tasks/stream` (issue 405 Task E2).
///
/// `task_ids` is a comma-separated list of task UUIDs to watch. Absent or
/// blank watches all of the caller's own tasks (the snapshot covers the
/// `processing` view, first 100; deltas cover every own task). Explicit IDs
/// are filtered to the caller's own tasks; foreign or missing IDs are
/// silently skipped so existence never leaks across users.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams, ToSchema, JsonSchema)]
#[into_params(parameter_in = Query)]
pub struct TaskStreamQuery {
    #[serde(default)]
    pub task_ids: Option<String>,
}

/// First SSE frame on every `GET /v1/tasks/stream` connection: the full
/// states at subscribe time. Clients render this snapshot, then apply
/// `update` deltas. Reconnects get a fresh snapshot; there is no server
/// replay via `Last-Event-ID` (the client re-syncs with `GET /v1/tasks`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskStreamSnapshot {
    pub tasks: Vec<TaskResponse>,
}

/// Incremental SSE frame: one watched task's current full state. The task
/// is always owned by the subscriber (`CurrentUser` filter); foreign tasks
/// never appear.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskStreamUpdate {
    pub task: TaskResponse,
}

/// Terminal SSE frame: every explicitly watched `task_ids` entry has reached
/// a terminal status (`succeeded`/`failed`/`cancelled`). The stream closes
/// after this frame. Unfiltered subscriptions (watch-all) never emit `done`
/// and stay open until the client disconnects.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TaskStreamDone {
    pub tasks: Vec<TaskResponse>,
}

/// Union of `GET /v1/tasks/stream` SSE frames. The transport maps each
/// variant to an SSE `event:` frame (`snapshot`, `update`, `done`, `error`);
/// `error` carries `{ "message": ... }` like the search stream.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TaskStreamEvent {
    Snapshot(TaskStreamSnapshot),
    Update(Box<TaskStreamUpdate>),
    Done(TaskStreamDone),
    Error { message: String },
}

/// Maximum task IDs accepted on `GET /v1/tasks/stream?task_ids=`.
pub const TASK_STREAM_IDS_MAX: usize = 100;

fn default_page() -> u32 {
    context69_contracts_core::pagination::default_page()
}

fn default_page_size() -> u32 {
    context69_contracts_core::pagination::default_page_size()
}

fn default_item_limit() -> u32 {
    100
}

impl FileBatchItem {
    /// Canonical [`context69_contracts_library::IngestOptions`] view.
    pub fn ingest_options(&self) -> context69_contracts_library::IngestOptions {
        self.options.clone()
    }
}

#[cfg(test)]
mod task_submit_image_batch_tests {
    use super::TaskSubmitRequest;

    #[test]
    fn generic_task_submission_carries_typed_image_items() {
        let request: TaskSubmitRequest = serde_json::from_value(serde_json::json!({
            "kind": "image_batch",
            "group_path": "team/library",
            "items": [{
                "filename": "cover.png",
                "media_type": "image/png",
                "content_base64": "iVBORw0KGgo=",
                "parent": { "source_key": "file_library", "external_id": "doc-1" },
                "role": "cover",
                "ordinal": 0,
                "options": {}
            }]
        }))
        .expect("image batch task request");
        match request {
            TaskSubmitRequest::ImageBatch { group_path, items } => {
                assert_eq!(group_path.as_deref(), Some("team/library"));
                assert_eq!(items.len(), 1);
                assert_eq!(
                    items[0].role,
                    Some(context69_contracts_search::ImageOccurrenceRole::Cover)
                );
            }
            other => panic!("unexpected task request: {other:?}"),
        }
    }
}
