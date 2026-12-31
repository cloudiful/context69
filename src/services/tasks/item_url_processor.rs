use crate::domain_errors::DomainError;

use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use context69_contracts::{ImportLibraryFileFromUrlRequest, LibraryIngestStatus};
use serde_json::Value;
use uuid::Uuid;

use super::TaskService;
use super::item_processors::{ProcessResult, process_error, save_payload, set_file};
use super::pipeline_progress::record_stage_completion;
use crate::db::{ClaimedItem, TaskItemArtifactKind};
use crate::services::library::{
    MAX_TASK_ITEM_ARTIFACT_BYTES, PipelineProgressStage, UploadedLibraryFile,
};

pub(super) async fn process_url(
    service: &TaskService,
    group: Option<&crate::domain::GroupRecord>,
    task: &crate::db::StoredTask,
    item: &mut ClaimedItem,
    stage: &str,
) -> Result<ProcessResult> {
    let group = group.context(DomainError::invalid_argument("URL tasks require group_id"))?;
    if let Some(run) = service.db().read_library_ingest_run(item.id).await? {
        return super::item_replacement_processor::process_atomic_ingest(
            service,
            Some(group),
            task,
            item,
            run.mode,
        )
        .await;
    }
    if stage == "download" {
        if item.file_id.is_some() || downloaded_artifact(&item.payload).is_some() {
            return Ok(ProcessResult::Progressed { next: "storage" });
        }
        let request: ImportLibraryFileFromUrlRequest =
            match super::pipeline_progress_input::deserialize_worker_input(&item.payload) {
                Ok(request) => request,
                Err(error) => return Ok(process_error("download", error.into())),
            };
        let materialized = match service
            .library()
            .materialize_url_source_for_task(group.id, &request, item.lease_token)
            .await
        {
            Ok(materialized) => materialized,
            Err(error) => return Ok(process_error("download", error)),
        };
        // Source identity only: the bytes live in the staged object. The
        // payload and the object reference are committed by one guarded
        // statement, so a re-claim resumes from the same recovery unit.
        let mut payload = item.payload.clone();
        payload["download_artifact"] = serde_json::json!({
            "source_url": materialized.source_url,
            "filename": materialized.filename,
            "media_type": materialized.media_type,
            "sha256": materialized.sha256,
        });
        let execution = item.execution_context().ok_or_else(|| {
            anyhow::Error::from(DomainError::conflict("task item has no captured execution"))
        })?;
        if !service
            .db()
            .set_task_item_input_storage_object(
                item.id,
                &execution,
                materialized.object_id,
                &payload,
            )
            .await?
        {
            // Nothing references the staged object yet, so release it instead
            // of leaving an orphaned lease behind.
            service
                .library()
                .release_task_input_staging(materialized.object_id, None)
                .await?;
            return Err(DomainError::conflict(
                "task item lease was lost while saving staged input",
            )
            .into());
        }
        item.input_storage_object_id = Some(materialized.object_id);
        item.payload = payload;
        return Ok(ProcessResult::Progressed { next: "storage" });
    }
    if stage == "storage" {
        let stored_now = item.file_id.is_none();
        let file = if let Some(file_id) = item.file_id {
            match service
                .library()
                .file_summary_for_task(group.id, file_id)
                .await
            {
                Ok(file) => file,
                Err(error) => return Ok(process_error(stage, error)),
            }
        } else {
            let request: ImportLibraryFileFromUrlRequest = match url_storage_request(&item.payload)
            {
                Ok(request) => request,
                Err(error) => return Ok(process_error(stage, error)),
            };
            let artifact = match downloaded_artifact(&item.payload) {
                Some(artifact) => artifact,
                None => {
                    return Ok(process_error(
                        stage,
                        DomainError::not_found(
                            "URL task storage is missing its downloaded artifact",
                        )
                        .into(),
                    ));
                }
            };
            let (bytes, staged_storage_object_id) =
                match url_source_bytes(service, group.id, item, &artifact).await {
                    Ok(source) => source,
                    Err(error) => return Ok(process_error(stage, error)),
                };
            let mut ingest = request.options.clone();
            if ingest.metadata.source_uri.is_none() {
                ingest.metadata.source_uri = Some(artifact.source_url.clone());
            }
            let upload = UploadedLibraryFile {
                folder_id: request.folder_id,
                filename: artifact.filename,
                media_type: artifact.media_type,
                bytes,
                declared_sha256: Some(artifact.sha256),
                options: ingest,
                staged_storage_object_id,
            };
            if service.replacement_caps().is_some() {
                match service
                    .library()
                    .upload_replacement_candidate(group.id, &upload)
                    .await
                {
                    Ok(crate::services::library::UploadCandidate::Replace {
                        existing,
                        attributes,
                    }) => {
                        if crate::services::library::is_managed_source_file(
                            &existing.filename,
                            existing.external_id.as_deref(),
                        ) {
                            return Ok(ProcessResult::Failed {
                                stage: "storage".to_string(),
                                message: "managed source-folder files cannot be replaced by an ordinary URL update"
                                    .to_string(),
                                retryable: false,
                            });
                        }
                        if item.input_storage_object_id.is_none() {
                            let staged = match service
                                .library()
                                .stage_file_for_task_input(
                                    group.id,
                                    crate::services::library::TaskInputMedia::Document,
                                    upload.clone(),
                                )
                                .await
                            {
                                Ok(object_id) => object_id,
                                Err(error) => return Ok(process_error(stage, error)),
                            };
                            let execution = match item.execution_context() {
                                Some(execution) => execution,
                                None => {
                                    return Ok(process_error(
                                        stage,
                                        DomainError::conflict(
                                            "task item has no captured execution",
                                        )
                                        .into(),
                                    ));
                                }
                            };
                            if !service
                                .db()
                                .set_task_item_input_storage_object(
                                    item.id,
                                    &execution,
                                    staged,
                                    &item.payload,
                                )
                                .await?
                            {
                                let _ = service
                                    .library()
                                    .release_task_input_staging(staged, None)
                                    .await;
                                return Ok(process_error(
                                    stage,
                                    DomainError::conflict(
                                        "task item lease was lost while saving staged URL input",
                                    )
                                    .into(),
                                ));
                            }
                            item.input_storage_object_id = Some(staged);
                        }
                        match crate::services::library::begin_ordinary_replacement(
                            service.db(),
                            task.id,
                            item,
                            existing.id,
                            crate::db::IngestRunSource::Url,
                        )
                        .await
                        {
                            Ok(true) => {
                                let next = match service
                                    .library()
                                    .file_ingest_stage(&attributes.filename, &attributes.media_type)
                                {
                                    Ok(next) => next,
                                    Err(error) => return Ok(process_error(stage, error)),
                                };
                                return Ok(ProcessResult::Progressed { next });
                            }
                            Ok(false) => {
                                return Ok(super::item_processors::waiting_for_error(
                                    item,
                                    crate::services::library::UnifiedIngestError {
                                        stage: "storage".to_string(),
                                        dependency_key: None,
                                        retryable: true,
                                        message:
                                            "another task item is already replacing this library file"
                                                .to_string(),
                                    },
                                ));
                            }
                            Err(error) => return Ok(process_error(stage, error)),
                        }
                    }
                    Ok(crate::services::library::UploadCandidate::Reuse { file_id, sha256 }) => {
                        match service
                            .library()
                            .reuse_file_for_task(task.id, item, group.id, file_id, &sha256, &upload)
                            .await
                        {
                            Ok(Some(file)) => file,
                            Ok(None) => return Ok(super::item_processors::waiting_for_error(
                                item,
                                crate::services::library::UnifiedIngestError {
                                    stage: "storage".to_string(),
                                    dependency_key: None,
                                    retryable: true,
                                    message:
                                        "the library file changed while this item was adopting it"
                                            .to_string(),
                                },
                            )),
                            Err(error) => return Ok(process_error(stage, error)),
                        }
                    }
                    Ok(crate::services::library::UploadCandidate::FirstInsert) => {
                        // No committed file owns this identity: the atomic
                        // first insert creates the file, binds it to the item
                        // and claims its durable run in one transaction.
                        let staged =
                            match super::item_replacement_processor::stage_first_insert_source(
                                service, group.id, item, &upload,
                            )
                            .await
                            {
                                Ok(object_id) => object_id,
                                Err(error) => return Ok(process_error(stage, error)),
                            };
                        let file = crate::services::library::AtomicFirstInsertFile {
                            folder_id: upload.folder_id,
                            external_id: upload.options.metadata.external_id.clone(),
                            filename: upload.filename.clone(),
                            media_type: upload.media_type.clone(),
                            delete_source_after_processing: upload.options.as_delete_flag(),
                        };
                        let metadata = (!upload.options.metadata.is_empty())
                            .then_some(&upload.options.metadata);
                        return super::item_replacement_processor::claim_atomic_first_insert(
                            service,
                            super::item_replacement_processor::AtomicFirstInsertClaim {
                                group_id: group.id,
                                task,
                                item,
                                file: &file,
                                staged_object: staged,
                                metadata,
                                translation: upload.options.translation.as_ref(),
                                source: crate::db::IngestRunSource::Url,
                            },
                        )
                        .await;
                    }
                    Err(error) => return Ok(process_error(stage, error)),
                }
            } else {
                match service
                    .library()
                    .prepare_file_for_task(group.id, upload, item.lease_token)
                    .await
                {
                    Ok(file) => file,
                    Err(error) => return Ok(process_error(stage, error)),
                }
            }
        };
        let file_id = file.file_id;
        if item.file_id.is_none() {
            let mut payload = item.payload.clone();
            payload
                .as_object_mut()
                .map(|object| object.remove("download_artifact"));
            save_payload(service.db(), item, payload).await?;
        }
        set_file(service.db(), task.id, item, file_id).await?;
        if stored_now {
            record_stage_completion(service.db(), item, PipelineProgressStage::Storage).await?;
        }
        if let Some(object_id) = item.input_storage_object_id {
            // `set_file` cleared the reference, so the guarded release can now
            // bind the staged object to the file it backs.
            service
                .library()
                .release_task_input_staging(object_id, Some(file_id))
                .await?;
        }
        let next = if file.ingest_status == LibraryIngestStatus::Succeeded {
            // A reused, already-ingested file only needs translation.
            "translation"
        } else {
            service
                .library()
                .file_ingest_stage(&file.filename, &file.media_type)?
        };
        return Ok(ProcessResult::Progressed { next });
    }
    super::item_file_processors::process_file_stage(service, group.id, item, stage).await
}

/// The resolved source metadata a URL item persists while its bytes are staged.
///
/// `content_base64` is absent for items materialized by streaming and present
/// only for in-flight legacy payloads, which stay readable until they finish.
#[derive(Debug, serde::Deserialize)]
pub(super) struct DownloadArtifact {
    pub(super) source_url: String,
    pub(super) filename: String,
    pub(super) media_type: String,
    pub(super) sha256: String,
    #[serde(default)]
    content_base64: Option<String>,
}

/// Where a URL storage stage reads the item's bytes from.
#[derive(Debug)]
enum UrlByteSource {
    /// Streamed bytes, already recorded as the item's staged object.
    Staged(Uuid),
    /// Verified `download` artifact, externalized by an earlier phase.
    Artifact,
    /// Legacy payload bytes, still inlined in the task item.
    Legacy(String),
}

fn url_byte_source(
    item: &ClaimedItem,
    artifact: &DownloadArtifact,
    artifact_available: bool,
) -> Result<UrlByteSource> {
    if let Some(object_id) = item.input_storage_object_id {
        return Ok(UrlByteSource::Staged(object_id));
    }
    if artifact_available {
        return Ok(UrlByteSource::Artifact);
    }
    match artifact.content_base64.as_deref().map(str::trim) {
        Some(encoded) if !encoded.is_empty() => Ok(UrlByteSource::Legacy(encoded.to_string())),
        _ => Err(DomainError::not_found("URL task storage is missing its downloaded bytes").into()),
    }
}

async fn url_source_bytes(
    service: &TaskService,
    group_id: i64,
    item: &ClaimedItem,
    artifact: &DownloadArtifact,
) -> Result<(Bytes, Option<Uuid>)> {
    let artifact_available = service
        .library()
        .load_task_item_artifact(item.id, TaskItemArtifactKind::Download)
        .await?
        .is_some();
    match url_byte_source(item, artifact, artifact_available)? {
        UrlByteSource::Staged(object_id) => {
            let bytes = service
                .library()
                .read_task_input_for_task(group_id, object_id, item.lease_token)
                .await?;
            Ok((bytes, Some(object_id)))
        }
        UrlByteSource::Artifact => {
            // A present reference must read back verified and complete; a
            // missing or corrupt object is an error, never a silent fallback
            // to inline bytes or a new download.
            let bytes = service
                .library()
                .read_task_item_artifact(
                    item.id,
                    TaskItemArtifactKind::Download,
                    MAX_TASK_ITEM_ARTIFACT_BYTES,
                )
                .await?
                .ok_or_else(|| {
                    DomainError::conflict("URL task download artifact disappeared while storing")
                })?;
            Ok((bytes, None))
        }
        UrlByteSource::Legacy(encoded) => Ok((
            STANDARD
                .decode(encoded)
                .map_err(|error| anyhow!(error))?
                .into(),
            None,
        )),
    }
}

pub(super) fn downloaded_artifact(payload: &Value) -> Option<DownloadArtifact> {
    serde_json::from_value(payload.get("download_artifact")?.clone()).ok()
}

pub(super) fn url_storage_request(payload: &Value) -> Result<ImportLibraryFileFromUrlRequest> {
    let mut without_artifact = payload.clone();
    if let Some(object) = without_artifact.as_object_mut() {
        object.remove("download_artifact");
    }
    // The stored payload of a claimed item also carries the worker's own
    // metadata, among them the pinned chunk budget. The trusted sanitizer
    // removes those keys before the strict request is decoded, exactly as the
    // download stage does; the artifact stays this helper's own removal
    // because it belongs to the download stage alone. The stored payload and
    // its snapshot are untouched: the decode works on a copy.
    super::pipeline_progress_input::deserialize_worker_input(&without_artifact)
        .map_err(anyhow::Error::from)
}
