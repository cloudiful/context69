use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use rmcp::ErrorData as McpError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::contracts::{
    LibraryFileReprocessOutcome, LibraryFileReprocessReason, LibraryIngestStatus,
    MAX_REPROCESS_FILE_IDS, TaskKind, TaskProgress, TaskResponse, TaskStatus, truncate_chars,
};
use crate::db::Database;
use crate::domain::GroupRecord;
use crate::domain_errors::DomainError;
use crate::library_store::file_query::{FileQuery, FileRow};
use crate::services::tasks::{FileReprocessRequest, TaskService};

pub(in crate::mcp) fn not_found() -> McpError {
    McpError::resource_not_found("resource not found", None)
}

pub(in crate::mcp) fn error(error: anyhow::Error) -> McpError {
    match error.downcast_ref::<DomainError>() {
        Some(DomainError::InvalidArgument(message)) => {
            McpError::invalid_params(message.clone(), None)
        }
        Some(DomainError::Forbidden(_)) => {
            McpError::invalid_request("insufficient group permissions", None)
        }
        Some(DomainError::NotFound(_)) => not_found(),
        _ => McpError::internal_error("operation failed; check service logs", None),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::mcp) struct QueryFiles {
    pub group_path: String,
    #[schemars(length(min = 1, max = 100))]
    file_ids: Option<Vec<Uuid>>,
    filename_contains: Option<String>,
    media_type: Option<String>,
    ingest_status: Option<LibraryIngestStatus>,
    ingested_before: Option<DateTime<Utc>>,
    pub has_image_placeholder: Option<bool>,
    #[schemars(range(min = 1, max = 50))]
    limit: Option<u8>,
    cursor: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub(in crate::mcp) struct FilePage {
    files: Vec<FileSummary>,
    has_more: bool,
    next_cursor: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct FileSummary {
    file_id: Uuid,
    filename: String,
    media_type: String,
    size_bytes: i64,
    ingest_status: String,
    created_at: DateTime<Utc>,
    ingested_at: Option<DateTime<Utc>>,
    first_document_id: Option<i64>,
    source_released: bool,
    delete_source_after_processing: bool,
    can_reprocess: bool,
}

impl From<FileRow> for FileSummary {
    fn from(file: FileRow) -> Self {
        let source_released = file.source_released_at.is_some();
        let can_reprocess = crate::services::library::can_reprocess_source(
            &file.ingest_status,
            &file.filename,
            file.external_id.as_deref(),
            source_released,
            file.source_uri.as_deref(),
        );
        Self {
            file_id: file.id,
            filename: truncate_chars(&file.filename, 512),
            media_type: truncate_chars(&file.media_type, 128),
            size_bytes: file.size_bytes,
            ingest_status: file.ingest_status,
            created_at: file.created_at,
            ingested_at: file.ingested_at,
            first_document_id: file.first_document_id,
            source_released,
            delete_source_after_processing: file.delete_source_after_processing,
            can_reprocess,
        }
    }
}

pub(in crate::mcp) async fn query(
    db: &Database,
    group_id: i64,
    request: QueryFiles,
) -> Result<FilePage, McpError> {
    let limit = request.limit.unwrap_or(20);
    if !(1..=50).contains(&limit)
        || request
            .file_ids
            .as_ref()
            .is_some_and(|ids| ids.is_empty() || ids.len() > MAX_REPROCESS_FILE_IDS)
    {
        return Err(McpError::invalid_params(
            "limit must be 1..50 and file_ids must contain 1..100 IDs when provided",
            None,
        ));
    }
    for filter in [
        request.filename_contains.as_deref(),
        request.media_type.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if filter.trim().is_empty() || filter.len() > 512 || filter.contains('\0') {
            return Err(McpError::invalid_params("invalid file filter", None));
        }
    }
    let cursor = request
        .cursor
        .as_deref()
        .map(|value| {
            let invalid = || McpError::invalid_params("invalid file cursor", None);
            if value.len() > 192 {
                return Err(invalid());
            }
            let bytes = URL_SAFE_NO_PAD.decode(value).map_err(|_| invalid())?;
            let (group, created, id): (i64, DateTime<Utc>, Uuid) =
                serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            if group != group_id {
                return Err(invalid());
            }
            Ok((created, id))
        })
        .transpose()?;
    let mut rows = db
        .query_group_files(FileQuery {
            group_id,
            file_ids: request.file_ids.as_deref(),
            status: request.ingest_status,
            media_type: request.media_type.as_deref(),
            ingested_before: request.ingested_before,
            filename_contains: request.filename_contains.as_deref(),
            cursor,
            has_image_placeholder: request.has_image_placeholder,
            limit: i64::from(limit) + 1,
        })
        .await
        .map_err(error)?;
    let next_cursor = if rows.len() > usize::from(limit) {
        rows.pop();
        let last = rows.last().expect("positive page limit");
        let data = serde_json::to_vec(&(group_id, last.created_at, last.id))
            .map_err(super::super::internal_error)?;
        Some(URL_SAFE_NO_PAD.encode(data))
    } else {
        None
    };
    Ok(FilePage {
        files: rows.into_iter().map(Into::into).collect(),
        has_more: next_cursor.is_some(),
        next_cursor,
    })
}

fn preview() -> bool {
    true
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::mcp) struct ReprocessFiles {
    pub group_path: String,
    #[schemars(length(min = 1, max = 100))]
    file_ids: Vec<Uuid>,
    #[serde(default = "preview")]
    dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub(in crate::mcp) struct ReprocessResult {
    dry_run: bool,
    task_ids: Vec<Uuid>,
    results: Vec<FileDecision>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Eligible,
    Accepted,
    Skipped,
    Failed,
}

#[derive(Serialize, JsonSchema)]
struct FileDecision {
    file_id: Uuid,
    outcome: Outcome,
    reason: Option<LibraryFileReprocessReason>,
    task_id: Option<Uuid>,
}

pub(in crate::mcp) async fn reprocess(
    tasks: &TaskService,
    user_id: i64,
    group: &GroupRecord,
    request: ReprocessFiles,
) -> Result<ReprocessResult, McpError> {
    let input = FileReprocessRequest {
        user_id,
        group_id: group.id,
        group_path: &group.group_path,
        file_ids: &request.file_ids,
    };
    let dry_run = request.dry_run;
    let response = if dry_run {
        tasks.preview_library_reprocessing(input).await
    } else {
        tasks.reprocess_library_files(input).await
    }
    .map_err(error)?;
    let results = response
        .results
        .into_iter()
        .map(|result| FileDecision {
            file_id: result.file_id,
            task_id: result.task_id,
            reason: result.reason,
            outcome: match result.outcome {
                LibraryFileReprocessOutcome::Accepted if dry_run => Outcome::Eligible,
                LibraryFileReprocessOutcome::Accepted => Outcome::Accepted,
                LibraryFileReprocessOutcome::Skipped => Outcome::Skipped,
                LibraryFileReprocessOutcome::Failed => Outcome::Failed,
            },
        })
        .collect();
    Ok(ReprocessResult {
        dry_run,
        task_ids: response.task_ids,
        results,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::mcp) struct GetTask {
    pub task_id: Uuid,
}

#[derive(Serialize, JsonSchema)]
pub(in crate::mcp) struct TaskSummary {
    task_id: Uuid,
    kind: TaskKind,
    status: TaskStatus,
    progress: TaskProgress,
    stage: Option<String>,
    waiting_reason: Option<String>,
    failure_stage: Option<String>,
    updated_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

impl From<TaskResponse> for TaskSummary {
    fn from(task: TaskResponse) -> Self {
        Self {
            task_id: task.task_id,
            kind: task.kind,
            status: task.status,
            progress: task.progress,
            stage: task.stage,
            waiting_reason: task.waiting_reason,
            failure_stage: task.failure_stage,
            updated_at: task.updated_at,
            finished_at: task.finished_at,
        }
    }
}
