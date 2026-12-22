use anyhow::Result;
use bytes::Bytes;

use super::task_ingest::task_failure;
use super::{LibraryService, TaskSourceRef, UnifiedIngestError, html_images};
use crate::db::{ClaimedItem, TaskItemArtifactKind};
use crate::domain_errors::DomainError;

impl LibraryService {
    pub(crate) async fn prepare_html_conversion_input(
        &self,
        item: &ClaimedItem,
        file: &crate::domain::LibraryFileRecord,
        config: &crate::docling::DoclingConfig,
    ) -> Result<(Bytes, Option<u64>), UnifiedIngestError> {
        self.prepare_html_conversion(item, file, config)
            .await
            .map_err(|error| {
                let retryable = crate::retry_policy::is_transient(&error);
                task_failure("html_images", error, retryable)
            })
    }

    async fn prepare_html_conversion(
        &self,
        item: &ClaimedItem,
        file: &crate::domain::LibraryFileRecord,
        config: &crate::docling::DoclingConfig,
    ) -> Result<(Bytes, Option<u64>)> {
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
            return Ok((bytes, Some(0)));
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
        let (bytes, processing) =
            html_images::prepare(original, file.source_uri.as_deref(), self, item, config).await?;
        self.externalize_task_item_html_conversion(item, bytes.clone())
            .await?;
        Ok((bytes, processing))
    }
}
