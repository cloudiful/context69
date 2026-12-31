//! Image vector destination and point identity.
//!
//! Image vectors live in their own physical collection. A point is keyed by the
//! file content revision and the runtime fingerprint, never by a parent
//! document: a replaced or re-embedded image gets a new point, an older point
//! is deleted by exact id, and parent associations are resolved from the
//! current database links at read time. Deleting a parent therefore removes
//! links, not shared vectors.
//!
//! The configured collection name is a namespace for image collections, not an
//! existing collection this channel may adopt. The physical name always adds
//! the image shape and the runtime fingerprint, so an image writer can never
//! mix vectors of another runtime or reuse a document or code collection.

use anyhow::{Result, anyhow};
use uuid::Uuid;

use crate::config::ImageEmbeddingConfig;
use crate::image_embedding::image_embedding_fingerprint;
use crate::qdrant_index::code_vectors::CODE_COLLECTION_PREFIX;

/// The physical collection name of one image runtime and shape.
///
/// The configured collection is only a namespace/prefix, so two deployments
/// that pick the same namespace still get distinct physical collections per
/// fingerprint, and the image shape marker keeps them apart from document and
/// code collections.
pub fn image_collection_name(namespace: &str, runtime_fingerprint: &str) -> String {
    format!("{namespace}_image_v1_{runtime_fingerprint}")
}

/// The revision-aware identity of one image point.
///
/// A changed content revision or a changed runtime produces a new point, so a
/// stale response can never overwrite a newer revision and an older point can
/// be deleted by exact id.
pub fn image_point_id(
    file_id: Uuid,
    sha256: &str,
    runtime_fingerprint: &str,
    publish_attempt_id: Uuid,
) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("context69:image:{file_id}:{sha256}:{runtime_fingerprint}:{publish_attempt_id}")
            .as_bytes(),
    )
}

/// The logical target of one image vector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageVectorTarget {
    pub endpoint: String,
    pub collection: String,
    pub runtime_fingerprint: String,
}

impl ImageVectorTarget {
    /// Derive the target from the configured Qdrant endpoint, the image
    /// settings, and the document collection the image channel must not reuse.
    pub fn from_config(
        qdrant_url: &str,
        image: &ImageEmbeddingConfig,
        document_collection: &str,
    ) -> Result<Self> {
        let endpoint = qdrant_url.trim().trim_end_matches('/').to_string();
        let namespace = image.collection_name.trim();
        let document_collection = document_collection.trim();
        if endpoint.is_empty() {
            return Err(anyhow!("the qdrant endpoint must not be empty"));
        }
        if namespace.is_empty() {
            return Err(anyhow!("the image collection namespace must not be empty"));
        }
        if namespace == document_collection {
            return Err(anyhow!(
                "the image collection namespace must not reuse the document collection"
            ));
        }
        if namespace.starts_with(CODE_COLLECTION_PREFIX) {
            return Err(anyhow!(
                "the image collection namespace must not reuse a code collection"
            ));
        }
        let runtime_fingerprint = image_embedding_fingerprint(image);
        let collection = image_collection_name(namespace, &runtime_fingerprint);
        if collection == document_collection || collection.starts_with(CODE_COLLECTION_PREFIX) {
            return Err(anyhow!(
                "the image collection {} aliases a document or code collection",
                collection
            ));
        }
        Ok(Self {
            endpoint,
            collection,
            runtime_fingerprint,
        })
    }
}

/// One image vector point before it becomes a Qdrant `PointStruct`.
#[derive(Debug, Clone)]
pub struct ImageVectorPoint {
    pub point_id: Uuid,
    pub publish_attempt_id: Uuid,
    pub file_id: Uuid,
    pub group_id: i64,
    pub sha256: String,
    pub runtime_fingerprint: String,
    pub media_type: String,
    pub external_id: Option<String>,
    pub vector: Vec<f32>,
}

/// The payload written with one image point.
///
/// Parent links are deliberately absent: the payload is derived from the file
/// content revision and runtime identity only, so relinking or unlinking cannot
/// leave stale parent metadata inside Qdrant.
pub fn image_vector_payload(point: &ImageVectorPoint) -> serde_json::Value {
    serde_json::json!({
        "image_file_id": point.file_id.to_string(),
        "image_point_id": point.point_id.to_string(),
        "publish_attempt_id": point.publish_attempt_id.to_string(),
        "group_id": point.group_id,
        "image_sha256": point.sha256,
        "runtime_fingerprint": point.runtime_fingerprint,
        "record_type": "image",
        "media_type": point.media_type,
        "external_id": point.external_id,
    })
}
