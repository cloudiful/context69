use super::{FILE_LIBRARY_SOURCE_KEY, IngestFailure, IngestResult, LibraryRuntime, LibraryService};
use std::time::Instant;

use crate::{
    chunk_payload::{ChunkRef, PayloadDocument, PayloadGroup, original_chunk},
    chunking::{ChunkingError, chunk_document_iter_resolved},
    contracts::LibraryIngestFailureStage,
    domain::{DocumentChunk, LibraryFileRecord, NormalizedDocument},
};
use tracing::info;

pub(crate) const MAX_BATCH_CHUNKS: usize = 32;
pub(crate) const MAX_BATCH_CHARS: usize = 64_000;

/// Streaming batcher over a chunk iterator.
///
/// Yields batches in source order with at most [`MAX_BATCH_CHUNKS`] chunks and
/// at most [`MAX_BATCH_CHARS`] characters (Unicode scalar values) each. A chunk
/// that would push a non-empty batch past the character budget is carried over
/// and starts the next batch, so a single oversized chunk still forms its own
/// batch. Only one batch is materialized at a time.
///
/// A chunking failure ends the stream with that error instead of truncating the
/// batches silently, so a token budget that cannot describe the document fails
/// the ingest rather than storing a partial one.
pub(crate) struct ChunkBatchIter<I> {
    chunks: I,
    pending: Option<Result<DocumentChunk, ChunkingError>>,
}

impl<I: Iterator<Item = Result<DocumentChunk, ChunkingError>>> ChunkBatchIter<I> {
    pub(crate) fn new(chunks: I) -> Self {
        Self {
            chunks,
            pending: None,
        }
    }
}

impl<I: Iterator<Item = Result<DocumentChunk, ChunkingError>>> Iterator for ChunkBatchIter<I> {
    type Item = Result<Vec<DocumentChunk>, ChunkingError>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut batch = Vec::with_capacity(MAX_BATCH_CHUNKS);
        let mut batch_chars = 0;
        while batch.len() < MAX_BATCH_CHUNKS {
            let next = self.pending.take().or_else(|| self.chunks.next());
            let Some(chunk) = next else {
                break;
            };
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(error) => return Some(Err(error)),
            };
            let chunk_chars = chunk.text.chars().count();
            if !batch.is_empty() && batch_chars + chunk_chars > MAX_BATCH_CHARS {
                self.pending = Some(Ok(chunk));
                break;
            }
            batch_chars += chunk_chars;
            batch.push(chunk);
        }
        (!batch.is_empty()).then_some(Ok(batch))
    }
}

impl LibraryService {
    pub(super) async fn persist_document_chunks(
        &self,
        file: &LibraryFileRecord,
        normalized: &NormalizedDocument,
        document_id: i64,
        runtime: &LibraryRuntime,
        identity: Option<crate::db::RegistryVectorIdentity>,
    ) -> IngestResult<(usize, usize)> {
        // Acquire the provider once for the whole document so a settings save
        // mid-ingest cannot switch the provider between batches, and refuse
        // while an identity-changing rebuild is in progress so the writer does
        // not add vectors to a collection being re-embedded.
        let embedding = runtime
            .embedding
            .require_ready()
            .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Embedding, error))?;

        // The captured identity and the barrier are checked under the epoch
        // lock of the very transaction that writes the rows, so a rebuild that
        // committed first refuses this write instead of leaving stale points.
        let mut tx = self
            .db
            .pool()
            .begin()
            .await
            .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
        self.db
            .require_idle_admissible_vector_identity_in(&mut tx, identity.as_ref())
            .await
            .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
        self.db
            .delete_document_chunks_in(&mut tx, document_id)
            .await
            .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
        tx.commit()
            .await
            .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;

        let budget = self
            .chunking_runtime
            .resolve_snapshot()
            .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
        let chunks = chunk_document_iter_resolved(
            document_id,
            FILE_LIBRARY_SOURCE_KEY,
            normalized,
            &budget,
            None,
        )
        .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
        let mut chunk_count = 0;
        let mut embedding_batch_count = 0;

        for batch in ChunkBatchIter::new(chunks) {
            let batch = batch
                .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
            let texts = batch
                .iter()
                .map(|chunk| chunk.text.clone())
                .collect::<Vec<_>>();
            let batch_started = Instant::now();
            let embeddings = embedding
                .embed_texts(&texts)
                .await
                .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Embedding, error))?;
            drop(texts);

            let group = PayloadGroup {
                group_id: file.group_id,
                group_key: &file.group_key,
                group_path: &file.group_path,
                visibility: file.visibility,
            };
            let document = PayloadDocument {
                source_key: FILE_LIBRARY_SOURCE_KEY,
                external_id: &normalized.external_id,
                title: &normalized.title,
                summary: normalized.summary.as_deref(),
                source_uri: &normalized.source_uri,
                published_at: normalized.published_at,
                updated_at_source: normalized.updated_at,
                record_hash: &normalized.record_hash,
                metadata_json: &normalized.metadata_json,
            };
            let payloads = batch
                .iter()
                .map(|chunk| {
                    original_chunk(
                        &group,
                        &document,
                        ChunkRef {
                            chunk_id: chunk.id,
                            document_id,
                            chunk_index: chunk.chunk_index,
                            chunk_text: &chunk.text,
                        },
                    )
                })
                .collect::<Vec<_>>();

            let mut tx =
                self.db.pool().begin().await.map_err(|error| {
                    IngestFailure::new(LibraryIngestFailureStage::Indexing, error)
                })?;
            self.db
                .require_idle_admissible_vector_identity_in(&mut tx, identity.as_ref())
                .await
                .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
            self.db
                .insert_document_chunks_in(&mut tx, document_id, &normalized.record_hash, &batch)
                .await
                .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
            tx.commit()
                .await
                .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
            // The points go to the collection the runtime captured, after the
            // guarded rows committed, so no database lock is held across the
            // Qdrant write.
            runtime
                .index
                .upsert_document_chunks(&payloads, &embeddings)
                .await
                .map_err(|error| IngestFailure::new(LibraryIngestFailureStage::Indexing, error))?;
            info!(
                document_id,
                batch_size = batch.len(),
                embedding_batch = embedding_batch_count + 1,
                elapsed_ms = batch_started.elapsed().as_millis() as u64,
                "library ingest chunk batch persisted"
            );

            chunk_count += batch.len();
            embedding_batch_count += 1;
        }

        Ok((chunk_count, embedding_batch_count))
    }
}
