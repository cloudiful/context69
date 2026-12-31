//! The process-wide handle to the optional Git code embedding provider.
//!
//! Code embedding keeps its own purpose: its own configuration, its own
//! purpose-owned credential, its own immutable snapshot, and its own vector
//! space. A field the code block does not override inherits the document
//! embedding value, and a code block without a stored credential uses the
//! document credential when the effective endpoint is the document origin — the
//! code vectors themselves are never the document vectors. The handle
//! publishes one complete snapshot at a time, so a reader clones either the
//! previous or the next provider/config/fingerprint triple and can never mix
//! fields from two installations.
//!
//! A generation that starts after an install keeps the snapshot it captured;
//! changing code settings never relabels vectors that a running generation is
//! already producing.

use std::sync::{Arc, RwLock};

use anyhow::Result;

use crate::{
    config::EmbeddingConfig,
    embedding::{EmbeddingProvider, build_provider},
};

/// The versioned code-specific input policy identity.
///
/// Code inputs are sent exactly as chunked, with no token cap, server prefix,
/// or special-token switch. This explicit marker keeps that fixed decision
/// inside the vector identity so code and document spaces never collide.
pub const CODE_INPUT_POLICY_IDENTITY: &str =
    "code-input-policy-v1:no-token-cap:no-server-prefix:no-special-tokens";

/// One immutable code embedding provider, its configuration, and its identity.
#[derive(Clone)]
pub struct CodeEmbeddingSnapshot {
    pub provider: Arc<dyn EmbeddingProvider>,
    pub config: EmbeddingConfig,
    pub fingerprint: String,
}

/// A shared handle to the code embedding snapshot currently in effect.
#[derive(Clone, Default)]
pub struct CodeEmbeddingRuntime {
    snapshot: Arc<RwLock<Option<Arc<CodeEmbeddingSnapshot>>>>,
}

impl CodeEmbeddingRuntime {
    /// An unconfigured handle. Code embedding is disabled by default.
    pub fn new() -> Self {
        Self::default()
    }

    /// The provider currently in effect, or `None` when code embedding is not
    /// configured.
    pub fn snapshot(&self) -> Option<Arc<CodeEmbeddingSnapshot>> {
        self.read().clone()
    }

    /// Atomically installs a new provider, configuration, and identity.
    pub fn install(
        &self,
        provider: Arc<dyn EmbeddingProvider>,
        config: EmbeddingConfig,
        fingerprint: String,
    ) {
        let snapshot = Arc::new(CodeEmbeddingSnapshot {
            provider,
            config,
            fingerprint,
        });
        *self.write() = Some(snapshot);
    }

    /// Atomically removes the current snapshot, leaving code embedding
    /// unconfigured. A generation that already captured its snapshot keeps it.
    pub fn disable(&self) {
        *self.write() = None;
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Option<Arc<CodeEmbeddingSnapshot>>> {
        self.snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Option<Arc<CodeEmbeddingSnapshot>>> {
        self.snapshot
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Thin alias of the shared provider builder.
pub fn build_code_provider(config: &EmbeddingConfig) -> Result<Arc<dyn EmbeddingProvider>> {
    build_provider(config)
}

/// The deterministic identity of one code vector space.
///
/// It includes the endpoint, the code document model, the effective query
/// model, the dimensions, and the fixed code input-policy identity. The API
/// key, timeout, and batching limits are deliberately excluded: they do not
/// change the vectors a provider produces.
pub fn code_embedding_fingerprint(config: &EmbeddingConfig) -> String {
    use sha2::{Digest, Sha256};

    let query_model = config
        .query_model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .unwrap_or_else(|| config.model.trim());
    let parts = [
        config.base_url.trim().trim_end_matches('/').to_string(),
        config.model.trim().to_string(),
        query_model.to_string(),
        config.dimensions.to_string(),
        CODE_INPUT_POLICY_IDENTITY.to_string(),
    ];
    let mut digest = Sha256::new();
    for part in parts {
        digest.update((part.len() as u64).to_le_bytes());
        digest.update(part.as_bytes());
        digest.update([0]);
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
