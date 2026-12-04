use anyhow::Result;
use bytes::Bytes;
use uuid::Uuid;

use super::task_ingest::task_failure;
use super::{
    LibraryFileKind, LibraryService, ReplacementFileAttributes, TaskSourceRef, UnifiedIngestError,
    html_images, storage,
};
use crate::db::{ClaimedItem, TaskItemArtifactKind};
use crate::domain_errors::DomainError;

impl LibraryService {
    pub(crate) async fn prepare_html_conversion_input(
        &self,
        item: &ClaimedItem,
        file_id: Uuid,
        view: Option<&ReplacementFileAttributes>,
    ) -> Result<Option<Bytes>, UnifiedIngestError> {
        let file = self.task_file(file_id).await?;
        let file = view.map(|view| view.project(&file)).unwrap_or(file);
        let kind = storage::detect_file_kind(&file.filename, &file.media_type)
            .map_err(|error| task_failure("parsing", error, false))?;
        if kind != LibraryFileKind::Html {
            return Ok(None);
        }
        self.prepare_html_conversion(item, &file)
            .await
            .map(Some)
            .map_err(|error| {
                let retryable = crate::retry_policy::is_transient(&error);
                task_failure("html_images", error, retryable)
            })
    }

    async fn prepare_html_conversion(
        &self,
        item: &ClaimedItem,
        file: &crate::domain::LibraryFileRecord,
    ) -> Result<Bytes> {
        if let Some(bytes) = self
            .read_task_item_artifact(
                item.id,
                TaskItemArtifactKind::HtmlConversion,
                self.max_upload_size_bytes,
            )
            .await?
        {
            std::str::from_utf8(&bytes).map_err(|_| {
                DomainError::invalid_argument("HTML conversion artifact is not UTF-8")
            })?;
            return Ok(bytes);
        }
        let original = self
            .read_task_source_bytes(
                file,
                TaskSourceRef::from_input(item.input_storage_object_id),
                item.lease_token,
            )
            .await
            .map_err(|error| {
                if error.retryable {
                    DomainError::unavailable(error.message)
                } else {
                    DomainError::invalid_argument(error.message)
                }
            })?;
        let trusted_proxy = self.settings.trusted_proxy_enabled().await?;
        let limiter = self.url_import_runtime.limiter();
        let bytes = html_images::prepare(
            original,
            file.source_uri.as_deref(),
            self.max_upload_size_bytes,
            trusted_proxy,
            limiter.as_deref(),
            self.remote_transport.as_deref(),
        )
        .await?;
        self.externalize_task_item_html_conversion(item, bytes.clone())
            .await?;
        Ok(bytes)
    }
}
