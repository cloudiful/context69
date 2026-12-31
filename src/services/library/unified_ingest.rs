use super::dependency_runtime::is_s3_error;
use super::*;

#[derive(Debug, Clone)]
pub struct UnifiedIngestError {
    pub stage: String,
    pub dependency_key: Option<String>,
    pub retryable: bool,
    pub message: String,
}

impl std::fmt::Display for UnifiedIngestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for UnifiedIngestError {}

impl UnifiedIngestError {
    pub(super) fn from_failure(failure: IngestFailure) -> Self {
        Self {
            stage: failure.stage.as_str().to_string(),
            dependency_key: failure
                .dependency
                .map(|dependency| dependency.as_str().to_string()),
            retryable: failure.retryable,
            message: failure.to_string(),
        }
    }

    /// Normalizes the shared vector runtime's own unavailability into the
    /// existing dependency-wait shape, so a task item waits with the correct
    /// dependency key instead of burning an attempt as a generic failure.
    ///
    /// Only the runtime's fixed messages qualify; any other error returns
    /// `None` and keeps its original classification.
    pub fn vector_runtime_unavailable(stage: &str, error: &anyhow::Error) -> Option<Self> {
        if !super::dependency_errors::is_vector_runtime_unavailable(error)
            && !is_unpublished_runtime_message(error)
        {
            return None;
        }
        Some(Self {
            stage: stage.to_string(),
            dependency_key: Some(LibraryDependency::Qdrant.canonical_str().to_string()),
            retryable: true,
            message: error.to_string(),
        })
    }
}

/// The shared runtime's second fixed sentence for its own unavailability: a
/// configured deployment whose pair has not been published yet. Matched as the
/// whole message (not a substring), so an unrelated failure that merely
/// mentions the runtime keeps its classification.
const UNPUBLISHED_VECTOR_RUNTIME_MESSAGE: &str = "embedding/vector runtime is unavailable";

fn is_unpublished_runtime_message(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| cause.to_string() == UNPUBLISHED_VECTOR_RUNTIME_MESSAGE)
}

impl LibraryService {
    pub(crate) fn file_ingest_stage(
        &self,
        filename: &str,
        media_type: &str,
    ) -> anyhow::Result<&'static str> {
        Ok(storage::detect_file_kind(filename, media_type)?.conversion_stage())
    }
}

pub(super) fn infer_unified_dependency(failure: &IngestFailure) -> Option<LibraryDependency> {
    if is_s3_error(&failure.error) {
        return Some(LibraryDependency::S3);
    }
    let message = failure.error.to_string().to_ascii_lowercase();
    if failure.stage == LibraryIngestFailureStage::Docling
        || message.contains("docling")
        || message.contains("conversion")
    {
        return Some(LibraryDependency::Docling);
    }
    // Qdrant is checked first: its error messages always contain "qdrant",
    // and after phase 1 they must not be collapsed into embedding.
    if message.contains("qdrant") {
        return Some(LibraryDependency::Qdrant);
    }
    if matches!(
        failure.stage,
        LibraryIngestFailureStage::Embedding | LibraryIngestFailureStage::Indexing
    ) || message.contains("embedding")
    {
        return Some(LibraryDependency::Embedding);
    }
    // Stage Storage can also be qdrant cleanup; already handled via qdrant
    // substring above. If storage error without qdrant/embedding signal, leave
    // unrouted so caller can decide not to trip a gate.
    None
}
