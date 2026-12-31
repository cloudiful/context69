use crate::domain_errors::DomainError;

use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::STANDARD};
use context69_contracts::{LibraryIngestStatus, UpsertLibraryTextRequest};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::TaskService;
use super::item_processors::{
    ProcessResult, process_error, resolved_section_payload, save_sections, set_file,
    waiting_for_error,
};
use super::pipeline_progress::{record_stage, record_stage_completion};
use super::pipeline_progress_input::deserialize_worker_input;
use crate::services::library::storage;
use crate::services::library::{PipelineProgressStage, UnifiedIngestError, UploadedLibraryFile};

pub(super) async fn process_text(
    service: &TaskService,
    group: Option<&crate::domain::GroupRecord>,
    task: &crate::db::StoredTask,
    item: &mut crate::db::ClaimedItem,
    stage: &str,
) -> Result<ProcessResult> {
    let group = group.context(DomainError::invalid_argument("text tasks require group_id"))?;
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
    if stage == "storage" {
        // Recovery: `save_sections` stores the parsed sections back into the
        // item payload as `section_payload`, which `UpsertLibraryTextRequest`
        // rejects as an unknown field. A resumed item whose storage already
        // persisted sections therefore cannot be re-parsed as the initial
        // request; skip the duplicate upsert and index what is already stored.
        let sections = match resolved_section_payload(service, item).await {
            Ok(sections) => sections,
            Err(error) => return Ok(process_error(stage, error)),
        };
        if let Some(next) = text_storage_resume_stage(sections.as_ref()) {
            if service.replacement_caps().is_none() {
                return Ok(ProcessResult::Progressed { next });
            }
            // The atomic mode reads its own current source, so the parse of a
            // previous attempt is dropped before the item is claimed. The
            // stored request parses again once the cached sections are gone.
            crate::services::library::clear_ingest_cache(service.db(), item).await?;
        }
        let request: UpsertLibraryTextRequest = match deserialize_worker_input(&item.payload) {
            Ok(request) => request,
            Err(error) => return Ok(process_error(stage, error.into())),
        };
        if service.replacement_caps().is_some() {
            match service
                .library()
                .text_replacement_candidate(group, &request)
                .await
            {
                Ok(Some((existing, attributes, bytes))) => {
                    if crate::services::library::is_managed_source_file(
                        &existing.filename,
                        existing.external_id.as_deref(),
                    ) {
                        return Ok(ProcessResult::Failed {
                            stage: "storage".to_string(),
                            message: "managed source-folder files cannot be replaced by an ordinary text update"
                                .to_string(),
                            retryable: false,
                        });
                    }
                    let staged = match service
                        .library()
                        .stage_file_for_task_input(
                            group.id,
                            crate::services::library::TaskInputMedia::Document,
                            UploadedLibraryFile {
                                folder_id: attributes.folder_id,
                                filename: attributes.filename.clone(),
                                media_type: attributes.media_type.clone(),
                                bytes,
                                declared_sha256: None,
                                options: context69_contracts::IngestOptions::retain(),
                                staged_storage_object_id: None,
                            },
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
                                DomainError::conflict("task item has no captured execution").into(),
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
                                "task item lease was lost while saving staged text input",
                            )
                            .into(),
                        ));
                    }
                    item.input_storage_object_id = Some(staged);
                    match crate::services::library::begin_ordinary_replacement(
                        service.db(),
                        task.id,
                        item,
                        existing.id,
                        crate::db::IngestRunSource::Stored,
                    )
                    .await
                    {
                        Ok(true) => {
                            return Ok(ProcessResult::Progressed { next: "embedding" });
                        }
                        Ok(false) => {
                            return Ok(super::item_processors::waiting_for_error(
                                item,
                                UnifiedIngestError {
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
                Ok(None) => {
                    // No committed file owns this external id: the atomic first
                    // insert creates the file, binds it to the item and claims
                    // its durable run in one transaction.
                    let (file, bytes, metadata) = match service
                        .library()
                        .text_first_insert_candidate(group, &request)
                        .await
                    {
                        Ok(plan) => plan,
                        Err(error) => return Ok(process_error(stage, error)),
                    };
                    let staged = match super::item_replacement_processor::stage_first_insert_source(
                        service,
                        group.id,
                        item,
                        &UploadedLibraryFile {
                            folder_id: file.folder_id,
                            filename: file.filename.clone(),
                            media_type: file.media_type.clone(),
                            bytes,
                            declared_sha256: None,
                            options: context69_contracts::IngestOptions::retain(),
                            staged_storage_object_id: None,
                        },
                    )
                    .await
                    {
                        Ok(object_id) => object_id,
                        Err(error) => return Ok(process_error(stage, error)),
                    };
                    return super::item_replacement_processor::claim_atomic_first_insert(
                        service,
                        super::item_replacement_processor::AtomicFirstInsertClaim {
                            group_id: group.id,
                            task,
                            item,
                            file: &file,
                            staged_object: staged,
                            metadata: Some(&metadata),
                            translation: request.translation.as_ref(),
                            source: crate::db::IngestRunSource::Stored,
                        },
                    )
                    .await;
                }
                Err(error) => return Ok(process_error(stage, error)),
            }
        }
        // Text ingestion has no storage upload and no remote conversion: the
        // work this stage performs is parsing the submitted body.
        record_stage(service.db(), item, PipelineProgressStage::Parsing).await?;
        let (file, section_payload) = match service
            .library()
            .upsert_text_file_for_task(
                group,
                &request,
                crate::library_store::TaskWriteFence::from_claimed_item(item)?,
            )
            .await
        {
            Ok(result) => result,
            Err(error) => return Ok(process_error(stage, error)),
        };
        set_file(service.db(), task.id, item, file.file_id).await?;
        // The storage stage saved the sections; the shared snapshot carries
        // them so the indexing stage does not re-derive them.
        save_sections(service, item, section_payload).await?;
        return Ok(ProcessResult::Progressed { next: "indexing" });
    }
    process_file_stage(service, group.id, item, stage).await
}

/// Where a TextBatch item resumes when its storage stage already persisted the
/// sections. `save_sections` stores them in the item payload (or an attached
/// artifact), which is not part of the canonical `UpsertLibraryTextRequest`
/// (`deny_unknown_fields`), so re-parsing the stored request would fail with
/// `unknown field section_payload` and loop retries. Only a non-null resolved
/// section payload counts as completed storage.
fn text_storage_resume_stage(sections: Option<&Value>) -> Option<&'static str> {
    sections.map(|_| "indexing")
}

pub(super) async fn process_file(
    service: &TaskService,
    group: Option<&crate::domain::GroupRecord>,
    task: &crate::db::StoredTask,
    item: &mut crate::db::ClaimedItem,
    stage: &str,
) -> Result<ProcessResult> {
    let group = group.context(DomainError::invalid_argument("file tasks require group_id"))?;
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
            let request: StoredFileBatchItem = match deserialize_worker_input(&item.payload) {
                Ok(request) => request,
                Err(error) => return Ok(process_error(stage, error.into())),
            };
            let bytes = if let Some(object_id) = item.input_storage_object_id {
                match service
                    .library()
                    .read_task_input_for_task(group.id, object_id, item.lease_token)
                    .await
                {
                    Ok(bytes) => bytes,
                    Err(error) => return Ok(process_error(stage, error)),
                }
            } else {
                match STANDARD.decode(request.content_base64.as_deref().unwrap_or_default().trim())
                {
                    Ok(bytes) => bytes.into(),
                    Err(error) => return Ok(process_error(stage, anyhow!(error))),
                }
            };
            let ingest = &request.options;
            let upload = UploadedLibraryFile {
                folder_id: request.folder_id,
                filename: request.filename,
                media_type: request.media_type,
                bytes,
                declared_sha256: request.declared_sha256,
                options: ingest.clone(),
                staged_storage_object_id: item.input_storage_object_id,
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
                                message: "managed source-folder files cannot be replaced by an ordinary file update"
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
                                        "task item lease was lost while saving staged file input",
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
                            crate::db::IngestRunSource::Stored,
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
                                    UnifiedIngestError {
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
                                UnifiedIngestError {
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
                                source: crate::db::IngestRunSource::Stored,
                            },
                        )
                        .await;
                    }
                    Err(error) => return Ok(process_error(stage, error)),
                }
            } else {
                record_stage(service.db(), item, PipelineProgressStage::Storage).await?;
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
        set_file(service.db(), task.id, item, file.file_id).await?;
        if stored_now {
            record_stage_completion(service.db(), item, PipelineProgressStage::Storage).await?;
        }
        if let Some(object_id) = item.input_storage_object_id {
            service
                .library()
                .release_task_input_staging(object_id, Some(file.file_id))
                .await?;
        }
        let next = if file.ingest_status == LibraryIngestStatus::Succeeded {
            detach_unused_remote(service, item).await?;
            // The file is already ingested (URL task reusing an existing
            // file, or a resumed item): only translation is left.
            "translation"
        } else {
            service
                .library()
                .file_ingest_stage(&file.filename, &file.media_type)?
        };
        return Ok(ProcessResult::Progressed { next });
    }
    process_file_stage(service, group.id, item, stage).await
}

/// v0.18 stored worker payload: canonical `options` is required. Legacy
/// flattened payloads (no `options`, or `metadata`/`translation`/
/// `delete_source_after_processing` keys) are rejected at
/// deserialization so in-flight v0.15 rows fail closed instead of silently
/// changing ingest semantics. `rerun`/`retry` copy the stored JSON verbatim
/// and never convert; the worker is the rejection boundary.
///
/// Rerun/unfinished audit: `rerun_task` (`rerun_items.sql`) and the
/// unfinished-slot lock (`unfinished_item_file_ids.sql`) select only
/// `payload`/`file_id` and never deserialize into this struct, so they copy
/// legacy bytes without interpreting them. Rejection happens here on the
/// next worker claim.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredFileBatchItem {
    pub(super) filename: String,
    #[serde(default)]
    pub(super) media_type: String,
    #[serde(default)]
    pub(super) content_base64: Option<String>,
    #[serde(default)]
    pub(super) declared_sha256: Option<String>,
    #[serde(default)]
    pub(super) folder_id: Option<Uuid>,
    pub(super) options: context69_contracts::IngestOptions,
}

async fn detach_unused_remote(service: &TaskService, item: &crate::db::ClaimedItem) -> Result<()> {
    if let Some(job) = service
        .db()
        .get_active_docling_remote_job_for_item(item.id)
        .await?
    {
        let execution = item.execution_context().ok_or_else(|| {
            anyhow::Error::from(DomainError::conflict("task item has no captured execution"))
        })?;
        service
            .db()
            .detach_unused_owned_docling_job(job.id, item.id, &execution)
            .await?;
    }
    Ok(())
}

pub(super) async fn process_file_stage(
    service: &TaskService,
    group_id: i64,
    item: &mut crate::db::ClaimedItem,
    stage: &str,
) -> Result<ProcessResult> {
    let file_id = item.file_id.context(DomainError::invalid_argument(
        "file task stage requires file_id",
    ))?;
    match stage {
        "docling" => {
            let sections = match resolved_section_payload(service, item).await {
                Ok(sections) => sections,
                Err(error) => return Ok(process_error(stage, error)),
            };
            if sections
                .as_ref()
                .is_some_and(|value| !super::item_processors::unusable_conversion(value))
            {
                detach_unused_remote(service, item).await?;
                return Ok(ProcessResult::Progressed { next: "embedding" });
            }
            let file = service
                .library()
                .file_summary_for_task(group_id, file_id)
                .await?;
            if file.ingest_status == LibraryIngestStatus::Succeeded {
                detach_unused_remote(service, item).await?;
                return Ok(ProcessResult::Progressed {
                    next: "translation",
                });
            }
            // Blocking conversion (issue 650 P3): submit, status polling, and
            // result fetching run inline inside the admitted parent slot. The
            // worker keeps its item lease for the whole remote wait; a crash
            // resumes from the persisted remote id without resubmitting.
            return super::docling_submit::submit_and_await_blocking(
                service,
                item.task_id,
                item,
                file_id,
            )
            .await;
        }
        "embedding" => {
            let sections = match resolved_section_payload(service, item).await {
                Ok(sections) => sections,
                Err(error) => return Ok(process_error(stage, error)),
            };
            if sections
                .as_ref()
                .is_some_and(super::item_processors::unusable_conversion)
            {
                let file = service
                    .library()
                    .file_summary_for_task(group_id, file_id)
                    .await?;
                if let Some(next) = storage::detect_file_kind(&file.filename, &file.media_type)
                    .ok()
                    .and_then(|kind| kind.recovery_stage_for_missing_sections())
                {
                    return Ok(ProcessResult::Progressed { next });
                }
            }
            if sections.is_some() {
                detach_unused_remote(service, item).await?;
            }
            if sections.is_none() {
                // Recovery: without a section payload the file still needs
                // conversion. Docling files advance back to the blocking
                // `docling` stage instead of converting while holding worker
                // capacity ambiguously; plain text has no remote conversion
                // and keeps preparing inline.
                let file = service
                    .library()
                    .file_summary_for_task(group_id, file_id)
                    .await?;
                // An undetectable kind falls through to the inline prepare,
                // which reports the parsing failure exactly as before.
                let recovery = storage::detect_file_kind(&file.filename, &file.media_type)
                    .ok()
                    .and_then(|kind| kind.recovery_stage_for_missing_sections());
                if let Some(stage) = recovery {
                    return Ok(ProcessResult::Progressed { next: stage });
                }
                record_stage(service.db(), item, PipelineProgressStage::Parsing).await?;
                let sections = match service
                    .library()
                    .prepare_file_sections_for_task(file_id, item.lease_token, item.task_id, None)
                    .await
                {
                    Ok(sections) => sections,
                    Err(error) => return ingest_error_result(service, item, file_id, error).await,
                };
                save_sections(service, item, sections).await?;
            }
            Ok(ProcessResult::Progressed { next: "indexing" })
        }
        "indexing" => {
            let file = service
                .library()
                .file_summary_for_task(group_id, file_id)
                .await?;
            if file.ingest_status == LibraryIngestStatus::Succeeded {
                detach_unused_remote(service, item).await?;
                return Ok(ProcessResult::Progressed {
                    next: "translation",
                });
            }
            let sections = match resolved_section_payload(service, item).await {
                Ok(Some(sections))
                    if super::item_processors::unusable_conversion(&sections)
                        && storage::detect_file_kind(&file.filename, &file.media_type)
                            .is_ok_and(|kind| {
                                kind.recovery_stage_for_missing_sections().is_some()
                            }) =>
                {
                    return Ok(ProcessResult::Progressed { next: "docling" });
                }
                Ok(Some(sections)) => sections,
                Err(error) => return Ok(process_error(stage, error)),
                Ok(None) => {
                    // Same recovery as the embedding stage: a Docling file
                    // without sections goes back to the blocking `docling`
                    // stage instead of converting inline. An undetectable
                    // kind falls through to the inline prepare, which reports
                    // the parsing failure exactly as before.
                    let recovery = storage::detect_file_kind(&file.filename, &file.media_type)
                        .ok()
                        .and_then(|kind| kind.recovery_stage_for_missing_sections());
                    if let Some(stage) = recovery {
                        return Ok(ProcessResult::Progressed { next: stage });
                    }
                    record_stage(service.db(), item, PipelineProgressStage::Parsing).await?;
                    match service
                        .library()
                        .prepare_file_sections_for_task(
                            file_id,
                            item.lease_token,
                            item.task_id,
                            None,
                        )
                        .await
                    {
                        Ok(sections) => {
                            save_sections(service, item, sections.clone()).await?;
                            sections
                        }
                        Err(error) => {
                            return ingest_error_result(service, item, file_id, error).await;
                        }
                    }
                }
            };
            let budget = match crate::chunking::resolve_chunk_budget(
                &item.payload,
                &service.chunking().legacy_chars_budget(),
            ) {
                Ok(budget) => budget,
                Err(error) => {
                    return Ok(process_error(stage, error.into()));
                }
            };
            let payload = match service
                .library()
                .persist_file_sections_for_task_with_checkpoint_fenced(
                    file_id,
                    &sections,
                    crate::library_store::TaskWriteFence::from_claimed_item(item)?,
                    &item.payload,
                    item.attempt_count,
                    &budget,
                )
                .await
            {
                Ok(payload) => payload,
                Err(error) => return ingest_error_result(service, item, file_id, error).await,
            };
            item.payload = payload;
            record_stage_completion(service.db(), item, PipelineProgressStage::Indexing).await?;
            Ok(ProcessResult::Progressed {
                next: "translation",
            })
        }
        "translation" => {
            let budget = match crate::chunking::resolve_chunk_budget(
                &item.payload,
                &service.chunking().legacy_chars_budget(),
            ) {
                Ok(budget) => budget,
                Err(error) => {
                    return Ok(process_error(stage, error.into()));
                }
            };
            let library = service.library().scoped_chunking(&budget);
            if let Err(error) = library.convert_file_translations(file_id).await {
                return Ok(process_error(stage, error));
            }
            Ok(ProcessResult::Progressed { next: "finalize" })
        }
        "finalize" => {
            record_stage(service.db(), item, PipelineProgressStage::Finalizing).await?;
            Ok(ProcessResult::Succeeded(Some(file_id.to_string())))
        }
        other => Ok(process_error(
            other,
            DomainError::invalid_argument(format!("unsupported file task stage {other}")).into(),
        )),
    }
}

async fn ingest_error_result(
    service: &TaskService,
    item: &crate::db::ClaimedItem,
    file_id: Uuid,
    error: UnifiedIngestError,
) -> Result<ProcessResult> {
    let error = service
        .library()
        .handle_task_ingest_failure_with_payload(
            file_id,
            crate::library_store::TaskWriteFence::from_claimed_item(item)?,
            error,
            Some(&item.payload),
        )
        .await;
    Ok(ingest_failure_result(item, error))
}

/// Maps the handled ingest failure to the item outcome. A retryable dependency
/// failure parks the item with the existing waiting shape; only a genuinely
/// terminal failure marks it failed.
fn ingest_failure_result(
    item: &crate::db::ClaimedItem,
    error: UnifiedIngestError,
) -> ProcessResult {
    if error.retryable {
        waiting_for_error(item, error)
    } else {
        ProcessResult::Failed {
            stage: error.stage,
            message: error.message,
            retryable: false,
        }
    }
}
