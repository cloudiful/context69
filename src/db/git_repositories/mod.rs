//! Persistence for provider-neutral Git repository sources (issue #681 work
//! unit 3B1).
//!
//! Provider connections and repository sources are group-owned: every operation
//! takes the owning group, repository identity is per group, and a group's
//! current visibility is read from `context69.groups` on every query instead of
//! being snapshotted at write time. There is no shared/synthetic owner and no
//! owner-less row.
//!
//! Secret material stays in `context69.internal_secrets`: the stored structs
//! expose `*_secret_key` references and the contract conversions only report
//! whether a credential or webhook secret is configured. Webhook deliveries
//! are keyed by the provider delivery id so a redelivery is recognised rather
//! than enqueued twice.
//!
//! Index generations are metadata only (pinned commit plus coverage counters),
//! and completing a generation and making it active is one atomic database
//! operation.
//!
//! Exact code content of one snapshot lives alongside them (issue #681 work unit
//! 3B2): raw bytes stored once per (generation, provider blob id), a manifest
//! mapping safe repository paths to those bytes, and chunks holding verbatim
//! UTF-8 text with inclusive line ranges. Content is writable only while a
//! generation is building, every content row is confined to one generation by
//! composite foreign keys, and the lexical code query answers from the activated
//! generation only.

mod chunks;
mod connections;
mod enums;
mod file_diff;
mod file_rows;
mod file_types;
mod files;
mod generation_types;
mod generations;
mod repositories;
mod rows;
mod types;
mod webhooks;

pub use chunks::StoredGitCodeChunkHydration;
pub use file_diff::{GitFileDiffSide, StoredGitFileDiff};
pub use file_types::{
    GitChunkReplacement, GitLexicalCodeSearch, GitManifestReplacement, MAX_GIT_CHUNKS_PER_FILE,
    MAX_GIT_FILE_BYTES, MAX_GIT_GENERATION_BYTES, MAX_GIT_LEXICAL_LIMIT, MAX_GIT_LIST_PAGE,
    MAX_GIT_MANIFEST_FILES, MAX_GIT_SEARCH_TERM_LENGTH, NewGitGenerationChunk,
    NewGitGenerationFile, StoredGitGenerationChunk, StoredGitGenerationFile,
};
pub use files::{GitChunkEmbeddingRow, GitChunkReuseRow, GitSeedOutcome};
pub use generation_types::{
    GitGenerationCleanupTarget, GitGenerationCoverage, GitGenerationPublication,
    NewGitGenerationCodeVectors, NewGitRepositoryGeneration, StoredGitActiveGeneration,
    StoredGitGenerationCodeVectors, StoredGitRepositoryGeneration,
};
pub(crate) use repositories::GitIndexLifetimeGuard;
pub use types::{
    GitCheckpointUpdate, GitGroupOwnership, GitRepositorySettingsUpdate, NewGitProviderConnection,
    NewGitRepositorySource, NewGitWebhookDelivery, NewGitWebhookRegistration,
    StoredGitProviderConnection, StoredGitRepositorySource, StoredGitWebhookDelivery,
    StoredGitWebhookRegistration,
};
