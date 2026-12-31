use anyhow::Result;
use qdrant_client::qdrant::{Condition, DeletePointsBuilder, Filter};
use tokio::time::timeout;
use uuid::Uuid;

use super::{
    QDRANT_OPERATION_TIMEOUT, QdrantIndex, format_qdrant_error, is_qdrant_idempotent_not_found,
    qdrant_timeout_error,
};

impl QdrantIndex {
    pub(crate) async fn delete_points_for_library_file(&self, file_id: Uuid) -> Result<()> {
        let filter = Filter::must([Condition::matches("library_file_id", file_id.to_string())]);
        let operation = "delete_points_for_library_file";
        let collection = self.collection_name.clone();
        let extra = format!("file_id={file_id}");
        let result = timeout(
            QDRANT_OPERATION_TIMEOUT,
            self.client.delete_points(
                DeletePointsBuilder::new(&self.collection_name)
                    .points(filter)
                    .wait(true),
            ),
        )
        .await
        .map_err(|_| qdrant_timeout_error(operation, &collection, &extra));

        let result = match result {
            Err(err) => Err(err),
            Ok(Ok(value)) => Ok(value),
            Ok(Err(err)) => {
                let err_anyhow: anyhow::Error = err.into();
                if is_qdrant_idempotent_not_found(&err_anyhow) {
                    // Orphan point cleanup is idempotent: missing filter match is success.
                    return Ok(());
                }
                Err(format_qdrant_error(
                    operation,
                    &collection,
                    &extra,
                    err_anyhow,
                ))
            }
        };
        result?;
        Ok(())
    }

    /// Delete every point of one Git code generation in its recorded collection.
    ///
    /// The caller attaches to the exact recorded collection; this method only
    /// filters by the generation provenance, so it can never reach another
    /// repository or generation. A missing match is success.
    pub(crate) async fn delete_points_for_code_generation(
        &self,
        group_id: i64,
        repository_key: Uuid,
        generation_key: Uuid,
    ) -> Result<()> {
        let filter = Filter::must([
            Condition::matches("group_id", group_id),
            Condition::matches("repository_key", repository_key.to_string()),
            Condition::matches("generation_key", generation_key.to_string()),
        ]);
        let operation = "delete_points_for_code_generation";
        let collection = self.collection_name.clone();
        let extra = format!("generation_key={generation_key}");
        let result = timeout(
            QDRANT_OPERATION_TIMEOUT,
            self.client.delete_points(
                DeletePointsBuilder::new(&self.collection_name)
                    .points(filter)
                    .wait(true),
            ),
        )
        .await
        .map_err(|_| qdrant_timeout_error(operation, &collection, &extra));

        let result = match result {
            Err(err) => Err(err),
            Ok(Ok(value)) => Ok(value),
            Ok(Err(err)) => {
                let err_anyhow: anyhow::Error = err.into();
                if is_qdrant_idempotent_not_found(&err_anyhow) {
                    return Ok(());
                }
                Err(format_qdrant_error(
                    operation,
                    &collection,
                    &extra,
                    err_anyhow,
                ))
            }
        };
        result?;
        Ok(())
    }

    /// Delete every point of one document by its indexed payload filter.
    ///
    /// The filter targets the indexed `document_id` field, so the delete never
    /// needs the point ids of the document. No production caller uses it yet:
    /// a deleted document is excluded from the search snapshot through its
    /// entity tombstone, and the physical removal of its points belongs to the
    /// delete-route refactor that follows this phase.
    pub async fn delete_points_for_document(&self, document_id: i64) -> Result<()> {
        let filter = Filter::must([Condition::matches("document_id", document_id)]);
        let operation = "delete_points_for_document";
        let collection = self.collection_name.clone();
        let extra = format!("document_id={document_id}");
        let result = timeout(
            QDRANT_OPERATION_TIMEOUT,
            self.client.delete_points(
                DeletePointsBuilder::new(&self.collection_name)
                    .points(filter)
                    .wait(true),
            ),
        )
        .await
        .map_err(|_| qdrant_timeout_error(operation, &collection, &extra));

        let result = match result {
            Err(err) => Err(err),
            Ok(Ok(value)) => Ok(value),
            Ok(Err(err)) => {
                let err_anyhow: anyhow::Error = err.into();
                if is_qdrant_idempotent_not_found(&err_anyhow) {
                    return Ok(());
                }
                Err(format_qdrant_error(
                    operation,
                    &collection,
                    &extra,
                    err_anyhow,
                ))
            }
        };
        result?;
        Ok(())
    }
}
