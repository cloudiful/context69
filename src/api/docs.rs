use axum::{
    http::{StatusCode, header},
    response::IntoResponse,
};
use utoipa::OpenApi;

use crate::api::{
    admin_users::{
        __path_create_admin_user, __path_disable_admin_user, __path_enable_admin_user,
        __path_list_admin_users, __path_reset_admin_user_password, __path_update_admin_user,
    },
    auth::handlers::{__path_login, __path_logout, __path_me},
    document_results::{__path_create_document_result, __path_list_document_results},
    documents::{
        __path_batch_get_group_documents, __path_create_metadata_index,
        __path_delete_group_document_by_key, __path_delete_metadata_index,
        __path_get_group_document_by_key, __path_list_metadata_indexes,
        __path_query_group_documents, __path_retry_metadata_index, __path_update_metadata_index,
    },
    errors::internal_error_response,
    git_connection_lifecycle::{__path_disable_git_connection, __path_enable_git_connection},
    git_connection_mutations::__path_create_git_connection,
    git_connection_readiness::__path_get_git_connection_readiness,
    git_connections::{__path_get_git_repository_webhook, __path_list_git_provider_connections},
    git_repositories::{
        __path_delete_git_repository, __path_get_git_repository, __path_index_git_repository,
        __path_list_git_repositories, __path_register_git_repository,
        __path_update_git_repository_settings,
    },
    git_repository_code_search::__path_search_git_repository_code,
    git_repository_connections::{
        __path_delete_git_repository_connection, __path_set_git_repository_connection,
    },
    git_repository_file::__path_get_git_repository_file,
    git_repository_file_content::__path_get_git_repository_file_content,
    git_repository_file_diff::__path_diff_git_repository_files,
    git_repository_files::__path_list_git_repository_files,
    git_webhook_ingress::__path_receive_git_webhook,
    git_webhook_registration::__path_create_git_webhook_registration,
    group_library::{
        __path_create_group_library_folder, __path_create_group_library_text,
        __path_delete_group_library_file, __path_delete_group_library_folder,
        __path_get_group_library_file, __path_get_group_library_resources,
        __path_get_group_library_tree, __path_import_group_library_file_url,
        __path_move_group_library_file, __path_move_group_library_folder,
        __path_prepare_group_library_upload, __path_release_group_library_file_source,
        __path_reprocess_group_library_files, __path_upload_group_library_files,
        __path_upsert_group_library_text,
    },
    group_library_settings::{
        __path_get_group_library_settings, __path_update_group_library_settings,
    },
    group_source_folders::{
        __path_create_group_source_folder, __path_sync_group_source_folder,
        __path_update_group_source_folder_config,
    },
    health::{__path_healthz, __path_livez, __path_readyz},
    images::{
        __path_list_document_images, __path_search_images, __path_submit_image_batch,
        __path_unlink_document_images,
    },
    library::{
        __path_create_library_folder, __path_create_library_text, __path_delete_library_file,
        __path_delete_library_folder, __path_get_library_file, __path_get_library_resources,
        __path_get_library_tree, __path_move_library_file, __path_move_library_folder,
        __path_upload_library_files,
    },
    oauth::{
        __path_list_oauth_grants, __path_manage_oauth_grant, OAuthAction, OAuthGrant, OAuthGrants,
        OAuthResult,
    },
    personal_access_tokens::{
        __path_create_personal_access_token, __path_list_personal_access_token_group_catalog,
        __path_list_personal_access_tokens, __path_revoke_personal_access_token,
        __path_rotate_personal_access_token, __path_update_personal_access_token,
    },
    rebuild_control::{
        __path_cancel_vector_index_rebuild, __path_get_vector_index_rebuild_status,
        __path_pause_vector_index_rebuild, __path_resume_vector_index_rebuild,
    },
    sources::{
        __path_create_source, __path_create_source_connection, __path_delete_source,
        __path_delete_source_connection, __path_list_source_connections, __path_list_sources,
        __path_sync_source, __path_update_source, __path_update_source_connection,
    },
    task_maintenance::{
        __path_cancel_active_tasks, __path_get_task_queue_state, __path_list_docling_cleanup,
        __path_list_docling_remote_tasks, __path_update_task_queue_state,
        __path_wake_docling_cleanup,
    },
    tasks::{
        __path_batch_cancel_tasks, __path_batch_purge_tasks, __path_batch_rerun_tasks,
        __path_batch_restore_tasks, __path_batch_retry_tasks, __path_batch_trash_tasks,
        __path_cancel_task, __path_clear_task_history, __path_delete_task, __path_diagnose_task,
        __path_ensure_scope, __path_get_task, __path_list_task_items, __path_list_task_selection,
        __path_list_tasks, __path_pause_task, __path_rerun_task, __path_restore_task,
        __path_resume_task, __path_retry_task, __path_stream_tasks, __path_submit_delete_batch,
        __path_submit_file_batch, __path_submit_task, __path_submit_text_batch,
        __path_submit_url_batch, __path_submit_vector_index_rebuild, __path_trash_task,
    },
    translations::{
        __path_get_group_translation_settings, __path_get_translation_settings,
        __path_list_document_translation_jobs, __path_list_translation_providers,
        __path_rebuild_document_translations, __path_update_group_translation_settings,
        __path_update_translation_settings,
    },
};
use crate::contracts::{
    AdminUserPageQuery, AdminUserPageResponse, AdminUserResponse, AdminUserSortBy, ApiErrorCode,
    ApiErrorResponse, AuthLoginRequest, AuthMeResponse, AuthUserResponse, BatchDocumentItem,
    BatchGetDocumentsRequest, BatchGetDocumentsResponse, CancelActiveTasksResponse,
    CanonicalApiErrorResponse, CanonicalSearchRequest, CanonicalTaskListQuery,
    CanonicalUpdateSearchSettingsRequest, CanonicalUploadMetadata, ClearTaskHistoryRequest,
    ClearTaskHistoryResponse, ClearTaskHistoryView, CreateAdminUserRequest,
    CreateDocumentResultRequest, CreateFolderRequest, CreateMetadataIndexRequest,
    CreatePersonalAccessTokenRequest, CreatePersonalAccessTokenResponse, CreateSourceFolderRequest,
    CreateTextRequest, CursorPageQuery, CursorPagination, DeeplPlan, DeleteBatchRequest,
    DoclingCleanupOutcome, DoclingCleanupPageResponse, DoclingCleanupQuery,
    DoclingCleanupReasonCode, DoclingCleanupStatus, DoclingRemoteTask, DoclingRemoteTasksQuery,
    DoclingRemoteTasksResponse, DocumentImageListResponse, DocumentImageOccurrence,
    DocumentImageOccurrenceWithParent, DocumentKey, DocumentLookupQuery, DocumentQueryRequest,
    DocumentQueryResponse, DocumentResultProvenance, DocumentResultResponse, DocumentSort,
    DocumentSortField, EnsureScopeResponse, FileBatchItem, FileBatchRequest,
    GroupLibrarySettingsResponse, GroupSortBy, GroupTranslationSettingsResponse, HealthResponse,
    HealthStatus, ImageBatchItem, ImageBatchRequest, ImageOccurrenceRole, ImageSearchHit,
    ImageSearchRequest, ImageSearchResponse, ImageUnlinkOutcome, ImportLibraryFileFromUrlRequest,
    IngestOptions, LibraryFileDetailResponse, LibraryFileReprocessOutcome,
    LibraryFileReprocessReason, LibraryFileReprocessResult, LibraryFolderResponse,
    LibraryIngestFailureStage, LibraryResourceItem, LibraryResourceKind,
    LibraryResourcePageResponse, LibraryResourceSortBy, LibraryTreeResponse,
    ListDocumentResultsQuery, ListDocumentResultsResponse, MemberPageQuery, MemberSortBy,
    MetadataDataType, MetadataFilter, MetadataFilterOperator, MetadataIndexPageQuery,
    MetadataIndexPageResponse, MetadataIndexResponse, MetadataIndexStatus, MetadataValueKind,
    MoveFileRequest, MoveFolderRequest, OffsetPageQuery, PersonalAccessTokenLastUsedPrecision,
    PersonalAccessTokenPageQuery, PersonalAccessTokenPageResponse, PersonalAccessTokenResponse,
    PersonalAccessTokenScope, PrepareLibraryUploadRequest, PrepareLibraryUploadResponse,
    RebuildControlRequest, RebuildDocumentTranslationsRequest, ReprocessLibraryFilesRequest,
    ReprocessLibraryFilesResponse, RerunTaskResponse, ResetAdminUserPasswordRequest,
    RotatePersonalAccessTokenRequest, ScopeMetadataIndex, ScopeSpec, SearchMode, SecretPatch,
    SortDirection, SortOrder, SourceConfigInput, SourceConnectionResponse, SourceFolderResponse,
    SourcePageQuery, SourcePageResponse, SourcePolicy, SourceStatus, SyncOutcome, TaskAttemptView,
    TaskBatchLifecycleItem, TaskBatchLifecycleOutcome, TaskBatchLifecycleReason,
    TaskBatchLifecycleRequest, TaskBatchLifecycleResponse, TaskBatchRerunItem,
    TaskBatchRerunOutcome, TaskBatchRerunReason, TaskBatchRerunRequest, TaskBatchRerunResponse,
    TaskBatchRetryItem, TaskBatchRetryOutcome, TaskBatchRetryReason, TaskBatchRetryRequest,
    TaskBatchRetryResponse, TaskBatchTrashRequest, TaskConsistencyReport, TaskDiagnoseItem,
    TaskDiagnoseParent, TaskDiagnoseResponse, TaskItemResponse, TaskItemStatus, TaskItemsQuery,
    TaskItemsResponse, TaskKind, TaskListQuery, TaskListView, TaskPageResponse, TaskProgress,
    TaskQueueStateResponse, TaskRef, TaskResponse, TaskRetryResponse, TaskSortBy,
    TaskStageCompletion, TaskStatus, TaskStreamDone, TaskStreamEvent, TaskStreamQuery,
    TaskStreamSnapshot, TaskStreamUpdate, TaskSubmitRequest, TextBatchRequest, TokenGroupScope,
    TranslationDirective, TranslationGlossaryEntry, TranslationJobResponse,
    TranslationJobsResponse, TranslationLlmApiKind, TranslationProviderInput,
    TranslationProviderKind, TranslationProviderPageQuery, TranslationProviderPageResponse,
    TranslationProviderResponse, TranslationSettingsResponse, TranslationStatus,
    UnlinkDocumentImageItem, UnlinkDocumentImageResult, UnlinkDocumentImagesRequest,
    UnlinkDocumentImagesResponse, UpdateAdminUserRequest, UpdateGroupLibrarySettingsRequest,
    UpdateGroupTranslationSettingsRequest, UpdateMetadataIndexRequest,
    UpdatePersonalAccessTokenRequest, UpdateTaskQueueStateRequest,
    UpdateTranslationSettingsRequest, UpsertLibraryTextRequest, UpsertSourceConnectionRequest,
    UrlBatchRequest, VectorIndexRebuildPhase, VectorIndexRebuildState, VectorIndexRebuildStatus,
};

use crate::contracts::sources::{
    GitCodeSearchHit, GitCodeSearchQuery, GitCodeSearchResponse, GitCodeVectorUnavailableReason,
    GitCommitCheckpoint, GitConnectionMode, GitConnectionReadiness, GitConnectionReadinessResponse,
    GitFileChangeKind, GitIndexProfile, GitIndexStatus, GitPinnedCommitPatch,
    GitProviderConnection, GitProviderConnectionRequest, GitProviderKind, GitReadCredentialPatch,
    GitRepositoryConnectionRequest, GitRepositoryFile, GitRepositoryFileContentQuery,
    GitRepositoryFileContentResponse, GitRepositoryFileDetailResponse, GitRepositoryFileDiff,
    GitRepositoryFileDiffFile, GitRepositoryFileDiffQuery, GitRepositoryFileDiffResponse,
    GitRepositoryFileListResponse, GitRepositoryFileQuery, GitRepositoryRegistrationRequest,
    GitRepositorySettingsRequest, GitRepositorySettingsUpdateRequest, GitRepositorySkipSummary,
    GitRepositorySource, GitVersionPolicy, GitWebhookOwnership, GitWebhookRegistration,
    GitWebhookRegistrationRequest,
};

use crate::contracts::tasks::{TaskSelectionItem, TaskSelectionQuery, TaskSelectionResponse};

#[derive(OpenApi)]
#[openapi(
    paths(
        healthz,
        readyz,
        livez,
        login,
        logout,
        me,
        list_personal_access_tokens,
        list_oauth_grants,
        manage_oauth_grant,
        create_personal_access_token,
        update_personal_access_token,
        rotate_personal_access_token,
        list_personal_access_token_group_catalog,
        revoke_personal_access_token,
        list_admin_users,
        create_admin_user,
        update_admin_user,
        reset_admin_user_password,
        disable_admin_user,
        enable_admin_user,
        list_sources,
        list_source_connections,
        create_source_connection,
        update_source_connection,
        delete_source_connection,
        create_source,
        sync_source,
        update_source,
        delete_source,
        get_library_tree,
        get_library_resources,
        create_library_folder,
        create_library_text,
        move_library_folder,
        delete_library_folder,
        upload_library_files,
        get_library_file,
        move_library_file,
        delete_library_file,
        get_group_library_tree,
        get_group_library_resources,
        create_group_library_folder,
        create_group_library_text,
        upsert_group_library_text,
        move_group_library_folder,
        delete_group_library_folder,
        upload_group_library_files,
        import_group_library_file_url,
        prepare_group_library_upload,
        get_group_library_file,
        move_group_library_file,
        release_group_library_file_source,
        reprocess_group_library_files,
        delete_group_library_file,
        get_group_library_settings,
        update_group_library_settings,
        create_group_source_folder,
        update_group_source_folder_config,
        sync_group_source_folder,
        register_git_repository,
        update_git_repository_settings,
        delete_git_repository,
        list_git_repositories,
        get_git_repository,
        index_git_repository,
        list_git_repository_files,
        get_git_repository_file,
        get_git_repository_file_content,
        search_git_repository_code,
        diff_git_repository_files,
        list_git_provider_connections,
        create_git_connection,
        get_git_connection_readiness,
        disable_git_connection,
        enable_git_connection,
        get_git_repository_webhook,
        create_git_webhook_registration,
        set_git_repository_connection,
        delete_git_repository_connection,
        receive_git_webhook,
        query_group_documents,
        get_group_document_by_key,
        batch_get_group_documents,
        delete_group_document_by_key,
        create_document_result,
        list_document_results,
        list_metadata_indexes,
        create_metadata_index,
        update_metadata_index,
        retry_metadata_index,
        delete_metadata_index,
        get_translation_settings,
        list_translation_providers,
        update_translation_settings,
        get_group_translation_settings,
        update_group_translation_settings,
        list_document_translation_jobs,
        rebuild_document_translations,
        ensure_scope,
        submit_text_batch,
        submit_url_batch,
        submit_file_batch,
        submit_image_batch,
        search_images,
        list_document_images,
        unlink_document_images,
        submit_delete_batch,
        submit_task,
        submit_vector_index_rebuild,
        get_vector_index_rebuild_status,
        pause_vector_index_rebuild,
        resume_vector_index_rebuild,
        cancel_vector_index_rebuild,
        get_task,
        list_tasks,
        list_task_selection,
        stream_tasks,
        list_task_items,
        diagnose_task,
        retry_task,
        batch_retry_tasks,
        batch_rerun_tasks,
        batch_cancel_tasks,
        batch_trash_tasks,
        batch_restore_tasks,
        batch_purge_tasks,
        rerun_task,
        cancel_task,
        pause_task,
        resume_task,
        trash_task,
        restore_task,
        delete_task,
        clear_task_history,
        cancel_active_tasks,
        get_task_queue_state,
        update_task_queue_state,
        list_docling_remote_tasks,
        list_docling_cleanup,
        wake_docling_cleanup
    ),
    components(schemas(
        HealthStatus,
        HealthResponse,
        ApiErrorResponse,
        AuthLoginRequest,
        AuthMeResponse,
        AuthUserResponse,
        PersonalAccessTokenScope,
        PersonalAccessTokenLastUsedPrecision,
        TokenGroupScope,
        PersonalAccessTokenPageQuery,
        PersonalAccessTokenPageResponse,
        OAuthGrant,
        OAuthGrants,
        OAuthAction,
        OAuthResult,
        CreatePersonalAccessTokenRequest,
        UpdatePersonalAccessTokenRequest,
        RotatePersonalAccessTokenRequest,
        PersonalAccessTokenResponse,
        CreatePersonalAccessTokenResponse,
        AdminUserResponse,
        AdminUserPageResponse,
        AdminUserPageQuery,
        AdminUserSortBy,
        CreateAdminUserRequest,
        UpdateAdminUserRequest,
        ResetAdminUserPasswordRequest,
        SearchMode,
        SourceStatus,
        SourcePageQuery,
        SourcePageResponse,
        SourceConfigInput,
        SourceConnectionResponse,
        UpsertSourceConnectionRequest,
        SyncOutcome,
        CreateSourceFolderRequest,
        SourceFolderResponse,
        GitProviderKind,
        GitVersionPolicy,
        GitIndexProfile,
        GitIndexStatus,
        GitCommitCheckpoint,
        GitRepositorySource,
        GitRepositoryRegistrationRequest,
        GitRepositorySettingsUpdateRequest,
        GitPinnedCommitPatch,
        GitRepositorySettingsRequest,
        GitRepositorySkipSummary,
        GitRepositoryFile,
        GitRepositoryFileListResponse,
        GitRepositoryFileQuery,
        GitRepositoryFileDetailResponse,
        GitRepositoryFileContentQuery,
        GitRepositoryFileContentResponse,
        GitCodeSearchQuery,
        GitCodeSearchHit,
        GitCodeSearchResponse,
        GitCodeVectorUnavailableReason,
        GitFileChangeKind,
        GitRepositoryFileDiff,
        GitRepositoryFileDiffFile,
        GitRepositoryFileDiffQuery,
        GitRepositoryFileDiffResponse,
        GitConnectionMode,
        GitConnectionReadiness,
        GitConnectionReadinessResponse,
        GitProviderConnection,
        GitProviderConnectionRequest,
        GitReadCredentialPatch,
        GitWebhookOwnership,
        GitWebhookRegistration,
        GitWebhookRegistrationRequest,
        GitRepositoryConnectionRequest,
        CreateFolderRequest,
        CreateTextRequest,
        UpsertLibraryTextRequest,
        MoveFolderRequest,
        MoveFileRequest,
        LibraryFolderResponse,
        LibraryTreeResponse,
        LibraryResourceKind,
        LibraryResourceSortBy,
        SortDirection,
        LibraryResourceItem,
        LibraryResourcePageResponse,
        LibraryIngestFailureStage,
        LibraryFileDetailResponse,
        LibraryFileReprocessOutcome,
        LibraryFileReprocessReason,
        LibraryFileReprocessResult,
        ReprocessLibraryFilesRequest,
        ReprocessLibraryFilesResponse,
        ImportLibraryFileFromUrlRequest,
        PrepareLibraryUploadRequest,
        PrepareLibraryUploadResponse,
        BatchGetDocumentsRequest,
        BatchGetDocumentsResponse,
        BatchDocumentItem,
        CreateMetadataIndexRequest,
        CreateDocumentResultRequest,
        DocumentKey,
        DocumentLookupQuery,
        DocumentQueryRequest,
        DocumentQueryResponse,
        DocumentResultProvenance,
        DocumentResultResponse,
        DocumentSort,
        DocumentSortField,
        ListDocumentResultsQuery,
        ListDocumentResultsResponse,
        MetadataDataType,
        MetadataFilter,
        MetadataFilterOperator,
        MetadataIndexResponse,
        MetadataIndexPageQuery,
        MetadataIndexPageResponse,
        MetadataIndexStatus,
        MetadataValueKind,
        SortOrder,
        UpdateMetadataIndexRequest,
        TranslationDirective,
        TranslationStatus,
        TranslationProviderKind,
        TranslationLlmApiKind,
        DeeplPlan,
        TranslationProviderInput,
        TranslationProviderResponse,
        TranslationProviderPageQuery,
        TranslationProviderPageResponse,
        TranslationSettingsResponse,
        TranslationGlossaryEntry,
        UpdateTranslationSettingsRequest,
        UpdateGroupTranslationSettingsRequest,
        GroupTranslationSettingsResponse,
        GroupLibrarySettingsResponse,
        UpdateGroupLibrarySettingsRequest,
        TranslationJobResponse,
        TranslationJobsResponse,
        RebuildDocumentTranslationsRequest,
        IngestOptions,
        CanonicalUploadMetadata,
        SourcePolicy,
        ApiErrorCode,
        CanonicalApiErrorResponse,
        OffsetPageQuery,
        CursorPageQuery,
        CursorPagination,
        CanonicalSearchRequest,
        CanonicalTaskListQuery,
        CanonicalUpdateSearchSettingsRequest,
        SecretPatch,
        EnsureScopeResponse,
        FileBatchItem,
        FileBatchRequest,
        ImageBatchItem,
        ImageBatchRequest,
        ImageOccurrenceRole,
        ImageSearchHit,
        ImageSearchRequest,
        ImageSearchResponse,
        ImageUnlinkOutcome,
        DocumentImageListResponse,
        DocumentImageOccurrence,
        DocumentImageOccurrenceWithParent,
        TaskSubmitRequest,
        ScopeMetadataIndex,
        ScopeSpec,
        TaskItemResponse,
        TaskItemStatus,
        TaskItemsQuery,
        TaskItemsResponse,
        TaskStageCompletion,
        TaskAttemptView,
        TaskDiagnoseParent,
        TaskDiagnoseItem,
        TaskDiagnoseResponse,
        TaskConsistencyReport,
        TaskKind,
        TaskListQuery,
        TaskListView,
        ClearTaskHistoryView,
        ClearTaskHistoryRequest,
        ClearTaskHistoryResponse,
        TaskPageResponse,
        TaskProgress,
        TaskRef,
        TaskResponse,
        TaskRetryResponse,
        TaskBatchRetryRequest,
        TaskBatchRetryResponse,
        TaskBatchRetryItem,
        TaskBatchRetryOutcome,
        TaskBatchRetryReason,
        TaskBatchRerunRequest,
        TaskBatchRerunResponse,
        TaskBatchRerunItem,
        TaskBatchRerunOutcome,
        TaskBatchRerunReason,
        TaskBatchLifecycleRequest,
        TaskBatchLifecycleResponse,
        TaskBatchTrashRequest,
        TaskBatchLifecycleItem,
        TaskBatchLifecycleOutcome,
        TaskBatchLifecycleReason,
        TaskSelectionItem,
        TaskSelectionQuery,
        TaskSelectionResponse,
        RerunTaskResponse,
        TaskStatus,
        TaskStreamDone,
        TaskStreamEvent,
        TaskStreamQuery,
        TaskStreamSnapshot,
        TaskStreamUpdate,
        TaskSortBy,
        CancelActiveTasksResponse,
        TaskQueueStateResponse,
        UpdateTaskQueueStateRequest,
        VectorIndexRebuildPhase,
        VectorIndexRebuildState,
        VectorIndexRebuildStatus,
        RebuildControlRequest,
        DoclingCleanupReasonCode,
        DoclingCleanupOutcome,
        DoclingCleanupStatus,
        DoclingCleanupQuery,
        DoclingCleanupPageResponse,
        DoclingRemoteTask,
        DoclingRemoteTasksQuery,
        DoclingRemoteTasksResponse,
        context69_contracts::DoclingCleanupTask,
        context69_contracts::DoclingCleanupResponse,
        TextBatchRequest,
        UrlBatchRequest,
        DeleteBatchRequest,
        UnlinkDocumentImageItem,
        UnlinkDocumentImageResult,
        UnlinkDocumentImagesRequest,
        UnlinkDocumentImagesResponse,
        GroupSortBy,
        MemberSortBy,
        MemberPageQuery
    ))
)]
pub struct ApiDoc;

pub fn openapi_document() -> utoipa::openapi::OpenApi {
    let mut document = ApiDoc::openapi();
    document.merge(context69_namespace_http::openapi_document());
    document.merge(context69_search_http::openapi_document());
    document.merge(context69_settings_http::openapi_document());
    mark_personal_library_operations_deprecated(&mut document);
    document
}

/// Mark the 10 personal-scope `/v1/library/*` operations as deprecated.
///
/// Issue 399 Task B3: v0.18 deprecates (OpenAPI `deprecated:true` + docs),
/// v0.19 removes. The handlers stay mounted so pinned SDK/raw callers keep
/// working until the removal. The flag is applied here instead of Rust
/// `#[deprecated]` so the in-tree router can keep serving the legacy paths
/// during the migration window without deprecated-use warnings.
fn mark_personal_library_operations_deprecated(document: &mut utoipa::openapi::OpenApi) {
    const TARGETS: &[(&str, &str)] = &[
        ("/v1/library/tree", "get"),
        ("/v1/library/resources", "get"),
        ("/v1/library/folders", "post"),
        ("/v1/library/texts", "post"),
        ("/v1/library/folders/{folder_id}/move", "post"),
        ("/v1/library/folders/{folder_id}", "delete"),
        ("/v1/library/files/upload", "post"),
        ("/v1/library/files/{file_id}", "get"),
        ("/v1/library/files/{file_id}", "delete"),
        ("/v1/library/files/{file_id}/move", "post"),
    ];
    for (path, method) in TARGETS {
        let Some(item) = document.paths.paths.get_mut(*path) else {
            continue;
        };
        let operation = match *method {
            "get" => item.get.as_mut(),
            "post" => item.post.as_mut(),
            "delete" => item.delete.as_mut(),
            "put" => item.put.as_mut(),
            "patch" => item.patch.as_mut(),
            _ => None,
        };
        if let Some(operation) = operation {
            operation.deprecated = Some(utoipa::openapi::Deprecated::True);
        }
    }
}

pub(crate) async fn openapi_json() -> impl IntoResponse {
    match tokio::task::spawn_blocking(|| serde_json::to_vec(&openapi_document())).await {
        Ok(Ok(body)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        Ok(Err(error)) => internal_error_response(error.into()),
        Err(error) => internal_error_response(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::openapi_document;
    use crate::contracts::sources::{GIT_CONNECTION_KEY_MAX_CHARS, GIT_WEBHOOK_HOOK_ID_MAX_CHARS};

    #[test]
    fn openapi_contains_expected_paths_and_schemas() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let paths = json
            .get("paths")
            .and_then(Value::as_object)
            .expect("paths to exist");

        for path in [
            "/healthz",
            "/readyz",
            "/livez",
            "/v1/auth/login",
            "/v1/auth/logout",
            "/v1/auth/me",
            "/v1/sources",
            "/v1/source-connections",
            "/v1/settings/docling",
            "/v1/settings/search",
            "/v1/settings/runtime/vector-index/rebuild",
            "/v1/search",
            "/v1/documents/{document_id}",
            "/v1/sources/{source_key}",
            "/v1/sources/{source_key}/sync",
            "/v1/groups",
            "/v1/groups/by-path/{group_path}",
            "/v1/groups/by-path/{group_path}/children",
            "/v1/groups/by-path/{group_path}/members",
            "/v1/groups/by-path/{group_path}/source-folders",
            "/v1/groups/by-path/{group_path}/source-folders/{folder_id}/config",
            "/v1/groups/by-path/{group_path}/source-folders/{folder_id}/sync",
            "/v1/groups/by-path/{group_path}/git-connections",
            "/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/file",
            "/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/file/content",
            "/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/files",
            "/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/webhook",
            "/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/connection",
            "/v1/groups/by-path/{group_path}/library/tree",
            "/v1/groups/by-path/{group_path}/library/folders",
            "/v1/groups/by-path/{group_path}/library/folders/{folder_id}/move",
            "/v1/groups/by-path/{group_path}/library/folders/{folder_id}",
            "/v1/groups/by-path/{group_path}/library/files/upload",
            "/v1/groups/by-path/{group_path}/library/files/{file_id}",
            "/v1/groups/by-path/{group_path}/library/files/{file_id}/move",
            "/v1/groups/by-path/{group_path}/batch/image",
            "/v1/groups/by-path/{group_path}/images/search",
            "/v1/groups/by-path/{group_path}/documents/{document_id}/images",
            "/v1/groups/by-path/{group_path}/documents/images/unlink",
            "/v1/tasks",
            "/v1/tasks/stream",
            "/v1/tasks/batch/retry",
            "/v1/tasks/batch/rerun",
            "/v1/tasks/batch/cancel",
            "/v1/tasks/batch/trash",
            "/v1/tasks/batch/restore",
            "/v1/tasks/batch/purge",
            "/v1/tasks/{task_id}",
            "/v1/tasks/{task_id}/items",
            "/v1/tasks/{task_id}/diagnose",
            "/v1/tasks/{task_id}/retry",
            "/v1/tasks/{task_id}/cancel",
            "/v1/tasks/{task_id}/pause",
            "/v1/tasks/{task_id}/resume",
            "/v1/tasks/{task_id}/trash",
            "/v1/tasks/{task_id}/restore",
            "/v1/admin/tasks/cancel-active",
            "/v1/admin/tasks/queue",
            "/v1/admin/docling/tasks",
            "/v1/admin/docling/cleanup",
        ] {
            assert!(paths.contains_key(path), "missing path {path}");
        }
        for path in [
            "/v1/admin/tasks/maintenance",
            "/v1/admin/tasks/purge",
            "/v1/admin/tasks/{task_id}/recover",
            "/v1/admin/tasks/{task_id}/recover/queue",
            "/v1/library/processing-jobs",
            "/v1/library/processing-jobs/retry-failed",
            "/v1/library/processing-jobs/cleanup-stuck",
            "/v1/library/jobs/{job_id}",
            "/v1/library/files/{file_id}/jobs",
            "/v1/groups/by-path/{group_path}/library/jobs/{job_id}",
            "/v1/groups/by-path/{group_path}/library/files/{file_id}/jobs",
            "/v1/groups/by-path/{group_path}/library/url-import-jobs/{job_id}",
        ] {
            assert!(
                !paths.contains_key(path),
                "removed path still present {path}"
            );
        }
        assert!(!paths.contains_key("/v1/auth/refresh"));
        let vector_rebuild = paths
            .get("/v1/settings/runtime/vector-index/rebuild")
            .and_then(Value::as_object)
            .expect("vector rebuild path to exist");
        assert!(vector_rebuild.contains_key("post"));
        assert!(vector_rebuild.contains_key("get"));
        for path in [
            "/v1/settings/runtime/vector-index/rebuild/pause",
            "/v1/settings/runtime/vector-index/rebuild/resume",
            "/v1/settings/runtime/vector-index/rebuild/cancel",
        ] {
            let action = paths
                .get(path)
                .and_then(Value::as_object)
                .expect("vector rebuild control path to exist");
            assert!(action.contains_key("post"), "missing post for {path}");
        }

        let task_actions = paths
            .get("/v1/tasks/{task_id}")
            .and_then(Value::as_object)
            .expect("task path to exist");
        assert!(task_actions.contains_key("get"));
        assert!(task_actions.contains_key("delete"));
        for path in ["/v1/tasks/{task_id}/trash", "/v1/tasks/{task_id}/restore"] {
            let action = paths
                .get(path)
                .and_then(Value::as_object)
                .expect("task trash action path to exist");
            assert!(action.contains_key("post"), "missing post for {path}");
        }

        let schemas = json
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .expect("schemas to exist");
        assert!(!schemas.contains_key("AuthTokenResponse"));

        for schema in [
            "HealthResponse",
            "ApiErrorResponse",
            "SourceStatus",
            "SourceConfigInput",
            "DoclingSettingsResponse",
            "UpdateDoclingSettingsRequest",
            "SearchSettingsResponse",
            "CanonicalUpdateSearchSettingsRequest",
            "SearchRequest",
            "SearchResponse",
            "DocumentResponse",
            "ImageSearchRequest",
            "ImageSearchResponse",
            "ImageSearchHit",
            "DocumentImageListResponse",
            "UnlinkDocumentImagesRequest",
            "UnlinkDocumentImagesResponse",
            "ImageOccurrenceRole",
            "GitProviderConnection",
            "GitWebhookRegistration",
            "GroupResponse",
            "SyncOutcome",
            "TaskRef",
            "TaskResponse",
            "TaskItemResponse",
            "TaskStageCompletion",
            "TaskStreamDone",
            "TaskStreamEvent",
            "TaskStreamSnapshot",
            "TaskStreamUpdate",
            "ClearTaskHistoryRequest",
            "ClearTaskHistoryResponse",
            "VectorIndexRebuildPhase",
            "VectorIndexRebuildState",
            "VectorIndexRebuildStatus",
            "RebuildControlRequest",
        ] {
            assert!(schemas.contains_key(schema), "missing schema {schema}");
        }

        // Issue 681 4A2: the attach body declares the same key bounds the
        // runtime validator enforces, so a generated client cannot send a key
        // the API only rejects after a group-scoped lookup.
        let connection_key = schemas
            .get("GitRepositoryConnectionRequest")
            .and_then(|schema| schema.pointer("/properties/connection_key"))
            .expect("GitRepositoryConnectionRequest.connection_key to exist");
        assert_eq!(
            connection_key.get("minLength").and_then(Value::as_u64),
            Some(1)
        );
        assert_eq!(
            connection_key.get("maxLength").and_then(Value::as_u64),
            Some(GIT_CONNECTION_KEY_MAX_CHARS as u64)
        );

        // Issue 681 5H: the webhook create body declares the same hook-id bounds
        // the runtime validator and the signed ingress enforce, so a generated
        // client cannot register a hook id this API would only refuse after a
        // group-scoped lookup — or one the ingress could never resolve.
        let hook_id = schemas
            .get("GitWebhookRegistrationRequest")
            .and_then(|schema| schema.pointer("/properties/external_hook_id"))
            .expect("GitWebhookRegistrationRequest.external_hook_id to exist");
        assert_eq!(hook_id.get("minLength").and_then(Value::as_u64), Some(1));
        assert_eq!(
            hook_id.get("maxLength").and_then(Value::as_u64),
            Some(GIT_WEBHOOK_HOOK_ID_MAX_CHARS as u64)
        );
        let registration_body = schemas
            .get("GitWebhookRegistrationRequest")
            .expect("GitWebhookRegistrationRequest schema to exist");
        assert_eq!(
            registration_body
                .get("additionalProperties")
                .and_then(Value::as_bool),
            Some(false),
            "deny_unknown_fields must keep a store reference or an active flag out \
             of the documented body"
        );
        // The value to seal carries no declared length: a bound here would either
        // truncate a legitimate secret or advertise an internal store limit.
        let signing_secret = registration_body
            .pointer("/properties/signing_secret")
            .and_then(Value::as_object)
            .expect("GitWebhookRegistrationRequest.signing_secret to exist");
        assert!(
            !signing_secret.contains_key("maxLength") && !signing_secret.contains_key("minLength"),
            "the value to seal is unbounded on the wire"
        );

        // Issue 681 4B3: the create body carries bounded non-secret metadata
        // plus one tri-state read-credential patch, and nothing else. The patch
        // reuses the settings `SecretPatch` wire shape (`op`/`value`) so a
        // generated client can send `keep`/`set`/`clear` without learning a new
        // secret vocabulary.
        let create = schemas
            .get("GitProviderConnectionRequest")
            .and_then(Value::as_object)
            .expect("GitProviderConnectionRequest schema to exist");
        let create_properties = create
            .get("properties")
            .and_then(Value::as_object)
            .expect("create properties");
        let mut create_keys = create_properties
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        create_keys.sort_unstable();
        assert_eq!(
            create_keys,
            vec![
                "base_url",
                "display_name",
                "mode",
                "provider",
                "read_credential",
            ],
            "the create body exposes exactly the planned non-secret fields"
        );
        assert_eq!(
            create.get("additionalProperties").and_then(Value::as_bool),
            Some(false),
            "deny_unknown_fields must be reflected in the OpenAPI body"
        );
        let required = create
            .get("required")
            .and_then(Value::as_array)
            .expect("create required fields");
        let required: Vec<&str> = required.iter().filter_map(Value::as_str).collect();
        for field in ["provider", "mode", "display_name", "base_url"] {
            assert!(
                required.contains(&field),
                "create body must require {field}"
            );
        }
        assert!(
            !required.contains(&"read_credential"),
            "read_credential defaults to keep, so it must not be required"
        );
        let patch = schemas
            .get("GitReadCredentialPatch")
            .and_then(Value::as_object)
            .expect("GitReadCredentialPatch schema to exist");
        let variants = patch
            .get("oneOf")
            .and_then(Value::as_array)
            .expect("patch variants");
        let ops: Vec<&str> = variants
            .iter()
            .filter_map(|variant| {
                variant
                    .pointer("/properties/op/enum/0")
                    .and_then(Value::as_str)
            })
            .collect();
        assert_eq!(ops, vec!["keep", "set", "clear"], "patch op vocabulary");
        let create_schema = serde_json::to_string(create).expect("create schema string");
        for forbidden in [
            "credential_secret_key",
            "webhook_secret_key",
            "app_private_key",
            "installation_id",
        ] {
            assert!(
                !create_properties.contains_key(forbidden)
                    && !create_schema.to_ascii_lowercase().contains(forbidden),
                "create body must not expose {forbidden}"
            );
        }
        assert!(
            !json
                .pointer("/components/schemas/GitProviderConnection")
                .and_then(|schema| schema.get("properties"))
                .map(|properties| properties.to_string().contains("app_private_key"))
                .unwrap_or(false),
            "the existing connection projection must stay free of an App-key field"
        );

        // Issue 681 5A: the manifest page is the only HTTP read of generation
        // content, and it stays metadata: the documented response names the
        // page schema, whose entries point at stored bytes without carrying
        // them.
        let manifest_page = paths
            .get("/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/files")
            .and_then(|path| path.get("get"))
            .expect("manifest page GET to exist");
        assert_eq!(
            manifest_page.get("operationId").and_then(Value::as_str),
            Some("list_git_repository_files")
        );
        assert_eq!(
            manifest_page
                .pointer("/responses/200/content/application~1json/schema/$ref")
                .and_then(Value::as_str),
            Some("#/components/schemas/GitRepositoryFileListResponse")
        );
        let manifest_schema = schemas
            .get("GitRepositoryFileListResponse")
            .and_then(Value::as_object)
            .expect("GitRepositoryFileListResponse schema to exist");
        let manifest_properties = manifest_schema
            .get("properties")
            .and_then(Value::as_object)
            .expect("manifest page properties");
        for field in [
            "files",
            "pagination",
            "checkpoint",
            "commit_sha",
            "file_count",
        ] {
            assert!(
                manifest_properties.contains_key(field),
                "the manifest page must expose {field}"
            );
        }
        for forbidden in ["content", "text", "chunk", "provider_blob_sha", "secret"] {
            assert!(
                !manifest_properties.contains_key(forbidden),
                "the manifest page must not expose {forbidden}"
            );
        }

        // Issue 681 5B: the exact-file read is a metadata read, so its single
        // documented query parameter is a bounded path and its response is one
        // unchanged manifest entry beside the generation provenance.
        let file_read = paths
            .get("/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/file")
            .and_then(|path| path.get("get"))
            .expect("exact file GET to exist");
        assert_eq!(
            file_read.get("operationId").and_then(Value::as_str),
            Some("get_git_repository_file")
        );
        assert_eq!(
            file_read
                .pointer("/responses/200/content/application~1json/schema/$ref")
                .and_then(Value::as_str),
            Some("#/components/schemas/GitRepositoryFileDetailResponse")
        );
        let query_parameters: Vec<&str> = file_read
            .get("parameters")
            .and_then(Value::as_array)
            .expect("file read parameters")
            .iter()
            .filter_map(|parameter| parameter.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(
            query_parameters,
            vec!["group_path", "repository_key", "path"],
            "the read takes the two path parameters and one bounded path query"
        );
        let file_detail_schema = schemas
            .get("GitRepositoryFileDetailResponse")
            .and_then(Value::as_object)
            .expect("GitRepositoryFileDetailResponse schema to exist");
        let file_detail_properties = file_detail_schema
            .get("properties")
            .and_then(Value::as_object)
            .expect("file detail properties");
        assert!(file_detail_properties.contains_key("file"));
        for forbidden in ["content", "text", "chunks", "pagination", "start_line"] {
            assert!(
                !file_detail_properties.contains_key(forbidden),
                "the exact-file read must not expose {forbidden}"
            );
        }

        // Issue 681 5C: the content read is the one egress path, and it is
        // bounded and window-scoped: a path, a positive line window, and an
        // optional continuation, with a response that carries text and no blob.
        let content_read = paths
            .get("/v1/groups/by-path/{group_path}/git-repositories/{repository_key}/file/content")
            .and_then(|path| path.get("get"))
            .expect("file content GET to exist");
        assert_eq!(
            content_read.get("operationId").and_then(Value::as_str),
            Some("get_git_repository_file_content")
        );
        let content_parameters: Vec<(&str, &str)> = content_read
            .get("parameters")
            .and_then(Value::as_array)
            .expect("content read parameters")
            .iter()
            .filter_map(|parameter| {
                Some((
                    parameter.get("in")?.as_str()?,
                    parameter.get("name")?.as_str()?,
                ))
            })
            .collect();
        assert_eq!(
            content_parameters,
            vec![
                ("path", "group_path"),
                ("path", "repository_key"),
                ("query", "path"),
                ("query", "start_line"),
                ("query", "end_line"),
                ("query", "cursor"),
            ],
            "the read takes two path parameters and the bounded window query"
        );
        let content_schema = schemas
            .get("GitRepositoryFileContentResponse")
            .and_then(Value::as_object)
            .expect("GitRepositoryFileContentResponse schema to exist");
        let content_properties = content_schema
            .get("properties")
            .and_then(Value::as_object)
            .expect("content response properties");
        for field in ["text", "byte_count", "start_line", "end_line", "pagination"] {
            assert!(
                content_properties.contains_key(field),
                "the content response must expose {field}"
            );
        }
        for forbidden in ["blob", "content_url", "provider_blob_sha", "chunks"] {
            assert!(
                !content_properties.contains_key(forbidden),
                "the content response must not expose {forbidden}"
            );
        }

        // Issue 405 Task E2: the task SSE stream exposes snapshot-then-deltas
        // with client-side resync (no server replay), mirroring search-stream.
        let stream = paths
            .get("/v1/tasks/stream")
            .and_then(Value::as_object)
            .expect("task stream path to exist");
        let stream_get = stream.get("get").expect("stream must expose GET");
        assert_eq!(
            stream_get.get("operationId").and_then(Value::as_str),
            Some("stream_tasks"),
            "stream operationId must be stream_tasks"
        );
        assert!(
            !stream.contains_key("post"),
            "task stream must not expose POST"
        );
        for removed in [
            "TaskMaintenanceOverview",
            "TaskMaintenanceSettings",
            "TaskPurgeMode",
            "PurgeTasksRequest",
            "PurgeTasksResponse",
            "UpdateTaskMaintenanceSettingsRequest",
            "ExternalJobInfo",
            "RecoverDoclingTaskRequest",
            "RecoverDoclingTaskResponse",
            "RecoveredDoclingTask",
            "QueueDoclingRecoveryRequest",
            "QueueDoclingRecoveryResponse",
            "QueuedDoclingTask",
        ] {
            assert!(
                !schemas.contains_key(removed),
                "removed retention/purge schema still present {removed}"
            );
        }

        let source_status = schemas
            .get("SourceStatus")
            .expect("SourceStatus schema to exist");
        let source_status_properties = source_status
            .get("properties")
            .and_then(Value::as_object)
            .expect("SourceStatus properties to exist");
        assert!(source_status_properties.contains_key("display_name"));
        assert!(source_status_properties.contains_key("description"));
        assert!(source_status_properties.contains_key("example_queries"));

        // Task 1 parity: inventory, OpenAPI operation ids, and shared schemas agree.
        assert_inventory_matches_openapi(&json);
    }

    const INVENTORY: &str = include_str!("../../tests/fixtures/contracts/v0.16-inventory.md");

    fn inventory_http_section() -> String {
        let marker = "## HTTP operations";
        let start = INVENTORY
            .find(marker)
            .expect("inventory has ## HTTP operations");
        let rest = &INVENTORY[start..];
        let end = rest[marker.len()..]
            .find("\n## ")
            .map(|i| i + marker.len())
            .unwrap_or(rest.len());
        rest[..end].to_string()
    }

    fn inventory_shared_schemas() -> Vec<String> {
        let marker = "## Shared schemas";
        let start = INVENTORY
            .find(marker)
            .expect("inventory has ## Shared schemas");
        let rest = &INVENTORY[start..];
        let end = rest[marker.len()..]
            .find("\n## ")
            .map(|i| i + marker.len())
            .unwrap_or(rest.len());
        let section = &rest[..end];
        let mut out = Vec::new();
        for line in section.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with("- `") {
                continue;
            }
            let begin = trimmed.find('`').expect("backtick") + 1;
            let finish = trimmed[begin..].find('`').expect("closing") + begin;
            let name = trimmed[begin..finish].trim().to_string();
            if !name.is_empty() {
                out.push(name);
            }
        }
        out
    }

    fn assert_inventory_matches_openapi(json: &Value) {
        let section = inventory_http_section();
        let mut rows: Vec<(String, String, String)> = Vec::new();
        for line in section.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with('|') {
                continue;
            }
            let raw: Vec<&str> = trimmed.split('|').collect();
            if raw.len() < 11 {
                continue;
            }
            let inner: Vec<String> = raw[1..raw.len() - 1]
                .iter()
                .map(|s| s.trim().to_string())
                .collect();
            if inner.len() != 9 || inner[0] == "operation_id" || inner[0].starts_with("---") {
                continue;
            }
            rows.push((inner[0].clone(), inner[1].clone(), inner[2].clone()));
        }
        assert!(!rows.is_empty(), "inventory HTTP rows must not be empty");
        let mut seen = std::collections::HashSet::new();
        for (oid, _, _) in &rows {
            assert!(
                seen.insert(oid.clone()),
                "duplicate operation_id in inventory: {oid}"
            );
        }
        let paths = json
            .get("paths")
            .and_then(Value::as_object)
            .expect("paths to exist");
        let mut openapi_ops: Vec<(String, String, String)> = Vec::new();
        let mut openapi_ids = std::collections::HashSet::new();
        for (path, methods) in paths {
            let methods = methods.as_object().expect("path object");
            for method in ["get", "post", "put", "patch", "delete"] {
                if let Some(op) = methods.get(method) {
                    let oid = op
                        .get("operationId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    assert!(!oid.is_empty(), "missing operationId for {method} {path}");
                    assert!(
                        openapi_ids.insert(oid.clone()),
                        "duplicate operationId in OpenAPI: {oid}"
                    );
                    openapi_ops.push((oid, method.to_uppercase(), path.clone()));
                }
            }
        }
        let inventory_map: std::collections::HashMap<_, _> = rows
            .iter()
            .map(|(oid, m, p)| (oid.clone(), (m.clone(), p.clone())))
            .collect();
        for (oid, method, path) in &openapi_ops {
            let found = inventory_map
                .get(oid)
                .unwrap_or_else(|| panic!("unclassified OpenAPI operation: {oid} {method} {path}"));
            assert_eq!(&found.0, method, "method mismatch for {oid}");
            assert_eq!(&found.1, path, "path mismatch for {oid}");
        }
        let openapi_map: std::collections::HashMap<_, _> = openapi_ops
            .iter()
            .map(|(oid, m, p)| (oid.clone(), (m.clone(), p.clone())))
            .collect();
        for (oid, method, path) in &rows {
            let found = openapi_map
                .get(oid)
                .unwrap_or_else(|| panic!("inventory row not in OpenAPI: {oid} {method} {path}"));
            assert_eq!(method, &found.0, "method mismatch for {oid}");
            assert_eq!(path, &found.1, "path mismatch for {oid}");
        }
        assert_eq!(
            rows.len(),
            openapi_ops.len(),
            "inventory and OpenAPI operation counts must match"
        );
        let schemas = json
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .expect("schemas to exist");
        // v0.18 breaking Task B2: the flattened legacy upload schemas are
        // intentionally gone from OpenAPI while the frozen v0.16 inventory
        // still lists them.
        const B2_REMOVED_SCHEMAS: &[&str] =
            &["LibraryFileUploadMetadata", "LibraryFileIngestOptions"];
        for name in inventory_shared_schemas() {
            if B2_REMOVED_SCHEMAS.contains(&name.as_str()) {
                assert!(
                    !schemas.contains_key(&name),
                    "B2-removed schema must stay gone from OpenAPI: {name}"
                );
                continue;
            }
            assert!(
                schemas.contains_key(&name),
                "inventory shared schema missing in OpenAPI: {name}"
            );
        }
    }

    /// Every schema reference resolves to a registered schema.
    ///
    /// A nested contract type that is not registered would leave a dangling
    /// reference in the published document, so the probe intent and the
    /// optional channel blocks have to be part of the published components.
    #[test]
    fn openapi_has_no_dangling_schema_reference() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let schemas = json
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .expect("schemas to exist");
        let raw = serde_json::to_string(&json).expect("openapi string");
        for name in [
            "TestRuntimeEmbeddingRequest",
            "TestRuntimeEmbeddingKeyIntent",
            "RuntimeCodeEmbeddingSettings",
            "RuntimeImageEmbeddingSettings",
            "UpdateCodeEmbeddingSettings",
            "UpdateImageEmbeddingSettings",
        ] {
            assert!(
                schemas.contains_key(name),
                "schema must be published: {name}"
            );
        }
        // Every local reference names a published schema.
        let mut references = Vec::new();
        collect_references(&raw, &mut references);
        for reference in references {
            let name = reference
                .strip_prefix("#/components/schemas/")
                .expect("a local schema reference");
            assert!(
                schemas.contains_key(name),
                "OpenAPI references an unpublished schema: {name}"
            );
        }
    }

    fn collect_references(value: &str, references: &mut Vec<String>) {
        let mut rest = value;
        while let Some(start) = rest.find("\"#/components/schemas/") {
            rest = &rest[start + "\"#/components/schemas/".len()..];
            let Some(end) = rest.find('"') else {
                break;
            };
            references.push(format!("#/components/schemas/{}", &rest[..end]));
            rest = &rest[end..];
        }
    }

    #[test]
    fn openapi_has_no_duplicate_stream_or_source_key_schemas() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let schemas = json
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .expect("schemas to exist");
        for removed in ["SearchStreamQuery", "SourceKeyQuery"] {
            assert!(
                !schemas.contains_key(removed),
                "duplicate/private query schema must not appear in OpenAPI: {removed}"
            );
        }
        let raw = serde_json::to_string(&json).expect("openapi string");
        assert!(
            !raw.contains("SearchStreamQuery"),
            "OpenAPI must not reference removed SearchStreamQuery"
        );
        for canonical in [
            "CanonicalSearchRequest",
            "CanonicalTaskListQuery",
            "ApiErrorCode",
        ] {
            assert!(
                schemas.contains_key(canonical),
                "canonical v0.16 schema must be exposed: {canonical}"
            );
        }
    }

    #[test]
    fn openapi_canonical_task_list_has_no_trashed_and_requires_view() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let params = json
            .pointer("/paths/~1v1~1tasks/get/parameters")
            .and_then(Value::as_array)
            .expect("list_tasks params to exist");
        let names: Vec<&str> = params
            .iter()
            .filter_map(|p| p.get("name").and_then(Value::as_str))
            .collect();
        assert!(
            !names.contains(&"trashed"),
            "v0.16 list_tasks must not expose legacy trashed; got {names:?}"
        );
        assert!(
            names.contains(&"view"),
            "v0.16 list_tasks must require typed view; got {names:?}"
        );
        let page = params
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some("page"))
            .expect("page param");
        let page_schema = page.get("schema").expect("page schema");
        assert_eq!(
            page_schema.get("minimum").and_then(Value::as_u64),
            Some(1),
            "page minimum must be 1"
        );
        assert_eq!(
            page_schema.get("maximum").and_then(Value::as_u64),
            Some(10_000),
            "page maximum must be 10000"
        );
        let page_size = params
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some("page_size"))
            .expect("page_size param");
        let size_schema = page_size.get("schema").expect("page_size schema");
        assert_eq!(
            size_schema.get("minimum").and_then(Value::as_u64),
            Some(1),
            "page_size minimum must be 1"
        );
        assert_eq!(
            size_schema.get("maximum").and_then(Value::as_u64),
            Some(100),
            "page_size maximum must be 100"
        );
    }

    #[test]
    fn openapi_exposes_user_scoped_clear_history() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let paths = json
            .get("paths")
            .and_then(Value::as_object)
            .expect("paths to exist");
        let clear = paths
            .get("/v1/tasks/clear")
            .and_then(Value::as_object)
            .expect("POST /v1/tasks/clear to exist");
        let post = clear.get("post").expect("clear must expose POST");
        assert_eq!(
            post.get("operationId").and_then(Value::as_str),
            Some("clear_task_history"),
            "clear operationId must be clear_task_history"
        );
        let schemas = json
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .expect("schemas to exist");
        for schema in [
            "ClearTaskHistoryView",
            "ClearTaskHistoryRequest",
            "ClearTaskHistoryResponse",
        ] {
            assert!(
                schemas.contains_key(schema),
                "missing clear schema {schema}"
            );
        }
        let view = schemas
            .get("ClearTaskHistoryView")
            .expect("ClearTaskHistoryView schema to exist");
        let raw = serde_json::to_string(view).expect("view schema string");
        assert!(
            raw.contains("completed") && raw.contains("trash"),
            "ClearTaskHistoryView must expose completed/trash, got {raw}"
        );
    }

    #[test]
    fn openapi_canonical_stream_has_no_page_and_bounds_limit() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let params = json
            .pointer("/paths/~1v1~1search~1stream/get/parameters")
            .and_then(Value::as_array)
            .expect("search_stream params to exist");
        let names: Vec<&str> = params
            .iter()
            .filter_map(|p| p.get("name").and_then(Value::as_str))
            .collect();
        assert!(
            !names.contains(&"page"),
            "v0.16 search_stream must not expose legacy page; got {names:?}"
        );
        assert!(names.contains(&"query"), "stream must keep query");
        assert!(names.contains(&"cursor"), "stream must keep cursor");
        let limit = params
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some("limit"))
            .expect("limit param");
        let limit_schema = limit.get("schema").expect("limit schema");
        assert_eq!(
            limit_schema.get("minimum").and_then(Value::as_u64),
            Some(1),
            "stream limit minimum must be 1"
        );
        assert_eq!(
            limit_schema.get("maximum").and_then(Value::as_u64),
            Some(100),
            "stream limit maximum must be 100"
        );
    }

    #[test]
    fn openapi_exposes_caller_produced_document_results() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let paths = json
            .get("paths")
            .and_then(Value::as_object)
            .expect("paths to exist");
        let results = paths
            .get("/v1/groups/by-path/{group_path}/documents/{document_id}/results")
            .and_then(Value::as_object)
            .expect("document results path to exist");
        assert_eq!(
            results
                .get("post")
                .and_then(|op| op.get("operationId"))
                .and_then(Value::as_str),
            Some("create_document_result"),
        );
        assert_eq!(
            results
                .get("get")
                .and_then(|op| op.get("operationId"))
                .and_then(Value::as_str),
            Some("list_document_results"),
        );
        // Read-only surface: no DELETE/UPDATE operation is exposed.
        assert!(!results.contains_key("delete"));
        assert!(!results.contains_key("put"));
        assert!(!results.contains_key("patch"));

        let schemas = json
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .expect("schemas to exist");
        for schema in [
            "CreateDocumentResultRequest",
            "DocumentResultProvenance",
            "DocumentResultResponse",
            "ListDocumentResultsQuery",
            "ListDocumentResultsResponse",
        ] {
            assert!(
                schemas.contains_key(schema),
                "missing document result schema {schema}"
            );
        }
        // The request never accepts a caller-supplied author identity.
        let request_properties = schemas
            .get("CreateDocumentResultRequest")
            .and_then(|schema| schema.get("properties"))
            .and_then(Value::as_object)
            .expect("CreateDocumentResultRequest properties");
        for forbidden in ["author_user_id", "user_id", "id"] {
            assert!(
                !request_properties.contains_key(forbidden),
                "the request must not accept {forbidden}"
            );
        }
    }

    #[test]
    fn openapi_documents_repository_source_delete_and_editable_settings() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let path = json
            .pointer(
                "/paths/~1v1~1groups~1by-path~1{group_path}~1git-repositories~1{repository_key}",
            )
            .and_then(Value::as_object)
            .expect("repository source path to exist");
        assert_eq!(
            path.get("delete")
                .and_then(|op| op.get("operationId"))
                .and_then(Value::as_str),
            Some("delete_git_repository"),
        );
        assert_eq!(
            path.get("patch")
                .and_then(|op| op.get("operationId"))
                .and_then(Value::as_str),
            Some("update_git_repository_settings"),
        );
        let request_ref = path
            .get("patch")
            .and_then(|op| op.pointer("/requestBody/content/application~1json/schema/$ref"))
            .and_then(Value::as_str);
        assert_eq!(
            request_ref,
            Some("#/components/schemas/GitRepositorySettingsUpdateRequest")
        );
        let schemas = json
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .expect("schemas to exist");
        assert!(schemas.contains_key("GitPinnedCommitPatch"));
        assert!(
            !schemas.contains_key("GitRefreshPolicy"),
            "the obsolete mutually-exclusive refresh policy is gone from the contract"
        );
    }

    #[test]
    fn openapi_responses_have_nonempty_descriptions() {
        let json = serde_json::to_value(openapi_document()).expect("openapi to serialize");
        let paths = json
            .get("paths")
            .and_then(Value::as_object)
            .expect("paths to exist");
        let response_components = json
            .pointer("/components/responses")
            .and_then(Value::as_object);
        for (path, item) in paths {
            let Some(item) = item.as_object() else {
                continue;
            };
            for method in [
                "get", "put", "post", "delete", "patch", "head", "options", "trace",
            ] {
                let Some(operation) = item.get(method).and_then(Value::as_object) else {
                    continue;
                };
                let responses = operation
                    .get("responses")
                    .and_then(Value::as_object)
                    .expect("an operation must document its responses");
                for (status, response) in responses {
                    let description = match response.get("$ref").and_then(Value::as_str) {
                        Some(reference) => {
                            let name = reference
                                .rsplit('/')
                                .next()
                                .expect("a response reference must name its component");
                            response_components
                                .and_then(|components| components.get(name))
                                .and_then(|response| response.get("description"))
                        }
                        None => response.get("description"),
                    };
                    assert!(
                        description
                            .and_then(Value::as_str)
                            .is_some_and(|text| !text.trim().is_empty()),
                        "{method} {path} response {status} must have a nonempty description"
                    );
                }
            }
        }
    }
}
