use crate::{
    config::{EmbeddingConfig, ImageEmbeddingConfig},
    contracts::settings::{RuntimeImageEmbeddingSettings, UpdateImageEmbeddingSettings},
    contracts::{
        RuntimeChunkingSettings, RuntimeCodeEmbeddingSettings, RuntimeEmbeddingSettings,
        RuntimeFileLibrarySettings, RuntimeQdrantSettings, RuntimeSchedulerSettings,
        RuntimeSettingsResponse, SecretPatch, UpdateCodeEmbeddingSettings, UpdateRuntimeS3Settings,
        UpdateRuntimeSettingsRequest,
    },
    db::{
        StoredRuntimeChunkingSettings, StoredRuntimeCodeEmbeddingSettings,
        StoredRuntimeEmbeddingSettings, StoredRuntimeFileLibrarySettings,
        StoredRuntimeImageEmbeddingSettings, StoredRuntimeQdrantSettings,
        StoredRuntimeSchedulerSettings, StoredRuntimeSettings,
    },
    support::normalize::normalize_optional_string,
};

use super::inheritance::{
    DEFAULT_IMAGE_COLLECTION_NAME, EffectiveCodeSettings, EffectiveImageSettings,
};

use context69_contracts::settings::{
    CHUNKING_MAX_TOKENS_DEFAULT, CHUNKING_OVERLAP_TOKENS_DEFAULT, ChunkingTokenizer, ChunkingUnit,
};

use crate::chunking::chunking_token::TokenizerRef;
use crate::chunking::{ChunkBudget, ChunkBudgetMode, ChunkingConfig, TokenBudget};

use super::secrets::optional_key_patch;

/// The chunking budget of the runtime settings.
///
/// Both budgets are carried, so switching the unit never discards the values
/// of the other one.
pub(crate) fn chunk_budget(settings: &RuntimeChunkingSettings) -> ChunkBudget {
    ChunkBudget {
        mode: chunk_budget_mode(&settings.unit),
        chars: ChunkingConfig {
            max_chars: settings.max_chars,
            overlap_chars: settings.overlap_chars,
        },
        tokens: Some(TokenBudget {
            tokenizer: chunking_tokenizer(settings),
            max_tokens: settings.max_tokens,
            overlap_tokens: settings.overlap_tokens,
        }),
    }
}

/// The runtime settings of a chunking budget.
pub(crate) fn chunking_settings(budget: &ChunkBudget) -> RuntimeChunkingSettings {
    let tokens = budget.tokens.clone().unwrap_or(TokenBudget {
        tokenizer: TokenizerRef::Cl100kBase,
        max_tokens: CHUNKING_MAX_TOKENS_DEFAULT,
        overlap_tokens: CHUNKING_OVERLAP_TOKENS_DEFAULT,
    });
    let (tokenizer, tokenizer_sha256) = stored_chunking_tokenizer(&tokens.tokenizer);
    RuntimeChunkingSettings {
        max_chars: budget.chars.max_chars,
        overlap_chars: budget.chars.overlap_chars,
        unit: chunking_unit(budget.mode),
        tokenizer,
        tokenizer_sha256,
        max_tokens: tokens.max_tokens,
        overlap_tokens: tokens.overlap_tokens,
    }
}

/// The chunking budget of the stored settings.
pub(crate) fn stored_chunk_budget(settings: &StoredRuntimeChunkingSettings) -> ChunkBudget {
    settings.chunk_budget()
}

/// The stored chunking settings of a chunking budget.
fn stored_chunking_settings(budget: &ChunkBudget) -> StoredRuntimeChunkingSettings {
    let tokens = budget.tokens.clone().unwrap_or(TokenBudget {
        tokenizer: TokenizerRef::Cl100kBase,
        max_tokens: CHUNKING_MAX_TOKENS_DEFAULT,
        overlap_tokens: CHUNKING_OVERLAP_TOKENS_DEFAULT,
    });
    StoredRuntimeChunkingSettings {
        max_chars: budget.chars.max_chars,
        overlap_chars: budget.chars.overlap_chars,
        unit: budget.mode,
        tokenizer: tokens.tokenizer,
        max_tokens: tokens.max_tokens,
        overlap_tokens: tokens.overlap_tokens,
    }
}

/// The chunking unit of the request settings.
fn chunk_budget_mode(unit: &ChunkingUnit) -> ChunkBudgetMode {
    match unit {
        ChunkingUnit::Chars => ChunkBudgetMode::Chars,
        ChunkingUnit::Tokens => ChunkBudgetMode::Tokens.fresh(),
    }
}

/// The chunking unit of the stored settings.
fn chunking_unit(unit: ChunkBudgetMode) -> ChunkingUnit {
    match unit {
        ChunkBudgetMode::Chars => ChunkingUnit::Chars,
        ChunkBudgetMode::Tokens | ChunkBudgetMode::TokensV2 => ChunkingUnit::Tokens,
    }
}

/// The tokenizer of the request settings.
fn chunking_tokenizer(settings: &RuntimeChunkingSettings) -> TokenizerRef {
    match &settings.tokenizer {
        ChunkingTokenizer::Cl100kBase => TokenizerRef::Cl100kBase,
        ChunkingTokenizer::O200kBase => TokenizerRef::O200kBase,
        ChunkingTokenizer::HfLocal => TokenizerRef::HfLocal {
            sha256: settings.tokenizer_sha256.clone().unwrap_or_default(),
        },
    }
}

/// The tokenizer of the stored settings.
fn stored_chunking_tokenizer(tokenizer: &TokenizerRef) -> (ChunkingTokenizer, Option<String>) {
    match tokenizer {
        TokenizerRef::Cl100kBase => (ChunkingTokenizer::Cl100kBase, None),
        TokenizerRef::O200kBase => (ChunkingTokenizer::O200kBase, None),
        TokenizerRef::HfLocal { sha256 } => (ChunkingTokenizer::HfLocal, Some(sha256.clone())),
    }
}

/// The patch a runtime S3 update maps to.
///
/// A submitted secret key replaces the stored one and an absent or blank one
/// keeps it — a blank key has never been a clear. Dropping the S3 block drops the
/// credential with it, the same rule the Docling base URL follows, so a later
/// re-add cannot silently resurrect a credential the operator removed.
pub(super) fn s3_secret_patch(requested: Option<&UpdateRuntimeS3Settings>) -> SecretPatch {
    match requested {
        Some(s3) => optional_key_patch(s3.secret_key.clone()),
        None => SecretPatch::Clear,
    }
}

pub(super) fn runtime_settings_from_request(
    request: &UpdateRuntimeSettingsRequest,
) -> StoredRuntimeSettings {
    StoredRuntimeSettings {
        qdrant: StoredRuntimeQdrantSettings {
            url: request.qdrant.url.trim().to_string(),
            collection_name: request.qdrant.collection_name.trim().to_string(),
            recreate_on_dimension_mismatch: request.qdrant.recreate_on_dimension_mismatch,
        },
        embedding: StoredRuntimeEmbeddingSettings {
            base_url: request.embedding.base_url.trim().to_string(),
            // The provider API key is not a runtime setting: the shared store owns
            // it, so the row never carries a plaintext copy of it.
            api_key: None,
            model: request.embedding.model.trim().to_string(),
            // A blank query model is the document model, so it is stored as no
            // query model at all.
            query_model: normalize_optional_string(request.embedding.query_model.clone()),
            dimensions: request.embedding.dimensions,
            timeout_secs: request.embedding.timeout_secs,
        },
        scheduler: StoredRuntimeSchedulerSettings {
            interval_secs: request.scheduler.interval_secs,
            run_on_start: request.scheduler.run_on_start,
            max_concurrency: request.scheduler.max_concurrency,
            job_id: request.scheduler.job_id.trim().to_string(),
            valkey_url: normalize_optional_string(request.scheduler.valkey_url.clone()),
        },
        chunking: stored_chunking_settings(&chunk_budget(&request.chunking)),
        file_library: StoredRuntimeFileLibrarySettings {
            storage_root: request.file_library.storage_root.trim().to_string(),
            max_upload_size_mb: request.file_library.max_upload_size_mb,
            trusted_proxy_enabled: request.file_library.trusted_proxy_enabled,
            // An absent cap keeps the stored one: a client that does not know
            // the setting never resets the policy.
            registry_max_ids_per_file: request.file_library.registry_max_ids_per_file,
            registry_max_ids_per_run: request.file_library.registry_max_ids_per_run,
            s3: request
                .file_library
                .s3
                .as_ref()
                .map(|s3| crate::db::StoredRuntimeS3Settings {
                    endpoint: s3.endpoint.trim().to_string(),
                    region: s3.region.trim().to_string(),
                    bucket: s3.bucket.trim().to_string(),
                    prefix: s3.prefix.trim_matches('/').to_string(),
                    path_style: s3.path_style,
                    access_key: s3.access_key.trim().to_string(),
                    // The secret key is not a runtime setting either: the shared
                    // store owns it, so the row keeps only the identifiers and
                    // whoever needs a usable configuration resolves the key.
                    secret_key: None,
                }),
        },
    }
}

/// The pure code stored-settings projection shared by settings apply, update,
/// and app hydration. The caller supplies the credential it resolved.
///
/// The block is sparse: an absent field is an override that inherits the
/// document embedding configuration, so the stored row never materializes an
/// inherited value.
pub(super) fn stored_code_embedding_from_request(
    request: &UpdateCodeEmbeddingSettings,
) -> StoredRuntimeCodeEmbeddingSettings {
    StoredRuntimeCodeEmbeddingSettings {
        enabled: request.enabled,
        base_url: optional_override(request.base_url.as_deref()),
        model: optional_override(request.model.as_deref()),
        query_model: optional_override(request.query_model.as_deref()),
        // An explicitly supplied number is stored as it was validated; only an
        // absent field is an inheritance. The request validation refuses a zero
        // before this projection, so a zero never reaches the stored row.
        dimensions: request.dimensions.map(|dimensions| dimensions as u64),
        timeout_secs: request.timeout_secs,
        // The provider API key is not a runtime setting: the shared store owns
        // it under its own purpose.
        api_key: None,
    }
}

/// The pure image stored-settings projection shared by settings apply, update,
/// and app hydration. The caller supplies the credential it resolved.
///
/// The block is sparse, exactly like the code block.
pub(super) fn stored_image_embedding_from_request(
    request: &UpdateImageEmbeddingSettings,
) -> StoredRuntimeImageEmbeddingSettings {
    StoredRuntimeImageEmbeddingSettings {
        enabled: request.enabled,
        base_url: optional_override(request.base_url.as_deref()),
        collection_name: optional_override(request.collection_name.as_deref()),
        model: optional_override(request.model.as_deref()),
        query_model: optional_override(request.query_model.as_deref()),
        dimensions: request.dimensions.map(|dimensions| dimensions as u64),
        timeout_secs: request.timeout_secs,
        // The provider API key is not a runtime setting: the shared store owns
        // it under its own purpose.
        api_key: None,
    }
}

/// A stored override value.
///
/// A blank value is absent: it inherits the document value instead of
/// overriding it with nothing.
fn optional_override(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// The stored overrides of a disabled code block.
///
/// Turning a channel off must not remove the configuration it keeps for the
/// next enable, so the overrides the block carries replace the stored ones and
/// the ones it omits are retained. Only an enabled block describes the
/// complete desired override set.
pub(super) fn disabled_code_embedding_overrides(
    requested: &StoredRuntimeCodeEmbeddingSettings,
    existing: Option<&StoredRuntimeCodeEmbeddingSettings>,
) -> StoredRuntimeCodeEmbeddingSettings {
    let Some(existing) = existing else {
        return requested.clone();
    };
    StoredRuntimeCodeEmbeddingSettings {
        enabled: false,
        base_url: requested
            .base_url
            .clone()
            .or_else(|| existing.base_url.clone()),
        model: requested.model.clone().or_else(|| existing.model.clone()),
        query_model: requested
            .query_model
            .clone()
            .or_else(|| existing.query_model.clone()),
        dimensions: requested.dimensions.or(existing.dimensions),
        timeout_secs: requested.timeout_secs.or(existing.timeout_secs),
        api_key: None,
    }
}

/// The stored overrides of a disabled image block, exactly like the code block.
pub(super) fn disabled_image_embedding_overrides(
    requested: &StoredRuntimeImageEmbeddingSettings,
    existing: Option<&StoredRuntimeImageEmbeddingSettings>,
) -> StoredRuntimeImageEmbeddingSettings {
    let Some(existing) = existing else {
        return requested.clone();
    };
    StoredRuntimeImageEmbeddingSettings {
        enabled: false,
        base_url: requested
            .base_url
            .clone()
            .or_else(|| existing.base_url.clone()),
        collection_name: requested
            .collection_name
            .clone()
            .or_else(|| existing.collection_name.clone()),
        model: requested.model.clone().or_else(|| existing.model.clone()),
        query_model: requested
            .query_model
            .clone()
            .or_else(|| existing.query_model.clone()),
        dimensions: requested.dimensions.or(existing.dimensions),
        timeout_secs: requested.timeout_secs.or(existing.timeout_secs),
        api_key: None,
    }
}

/// The effective code provider configuration. The caller supplies the
/// credential it resolved.
pub(crate) fn code_embedding_config(
    effective: &EffectiveCodeSettings,
    api_key: Option<String>,
) -> EmbeddingConfig {
    EmbeddingConfig {
        base_url: effective.base_url.trim().to_string(),
        api_key,
        model: effective.model.trim().to_string(),
        query_model: effective.query_model.clone(),
        dimensions: effective.dimensions as usize,
        timeout: std::time::Duration::from_secs(effective.timeout_secs),
    }
}

/// The effective image provider configuration. The caller supplies the
/// credential it resolved.
pub(crate) fn image_embedding_config(
    effective: &EffectiveImageSettings,
    api_key: Option<String>,
) -> ImageEmbeddingConfig {
    ImageEmbeddingConfig {
        base_url: effective.base_url.trim().to_string(),
        api_key,
        model: effective.model.trim().to_string(),
        query_model: effective.query_model.clone(),
        dimensions: effective.dimensions as usize,
        timeout: std::time::Duration::from_secs(effective.timeout_secs),
        collection_name: effective.collection_name.trim().to_string(),
    }
}

pub(super) fn runtime_settings_response_with_code(
    settings: StoredRuntimeSettings,
    has_embedding_api_key: bool,
    has_s3_secret_key: bool,
    requires_rebuild: bool,
    code: Option<RuntimeCodeEmbeddingSettings>,
) -> RuntimeSettingsResponse {
    let quota = settings.file_library.registry_quota();
    RuntimeSettingsResponse {
        qdrant: RuntimeQdrantSettings {
            url: settings.qdrant.url,
            collection_name: settings.qdrant.collection_name,
            recreate_on_dimension_mismatch: settings.qdrant.recreate_on_dimension_mismatch,
        },
        embedding: RuntimeEmbeddingSettings {
            base_url: settings.embedding.base_url,
            model: settings.embedding.model,
            query_model: settings.embedding.query_model,
            dimensions: settings.embedding.dimensions,
            timeout_secs: settings.embedding.timeout_secs,
            has_api_key: has_embedding_api_key,
        },
        code_embedding: code,
        image_embedding: None,
        scheduler: RuntimeSchedulerSettings {
            interval_secs: settings.scheduler.interval_secs,
            run_on_start: settings.scheduler.run_on_start,
            max_concurrency: settings.scheduler.max_concurrency,
            job_id: settings.scheduler.job_id,
            valkey_url: settings.scheduler.valkey_url,
        },
        chunking: chunking_settings(&stored_chunk_budget(&settings.chunking)),
        file_library: RuntimeFileLibrarySettings {
            storage_root: settings.file_library.storage_root,
            max_upload_size_mb: settings.file_library.max_upload_size_mb,
            trusted_proxy_enabled: settings.file_library.trusted_proxy_enabled,
            // The response reports the policy that is in effect, not the one
            // the request asked for.
            registry_max_ids_per_file: quota.max_ids_per_file,
            registry_max_ids_per_run: quota.max_ids_per_run,
            s3: settings
                .file_library
                .s3
                .map(|s3| crate::contracts::RuntimeS3SettingsResponse {
                    endpoint: s3.endpoint,
                    region: s3.region,
                    bucket: s3.bucket,
                    prefix: s3.prefix,
                    path_style: s3.path_style,
                    access_key: s3.access_key,
                    has_secret_key: has_s3_secret_key,
                }),
        },
        tokenizer_artifacts:
            crate::chunking::chunking_token_artifact::TokenizerCatalog::installed_or_empty()
                .descriptors()
                .to_vec(),
        tokenizer_presets: crate::services::settings::tokenizer_provisioning::preset_descriptors(),
        requires_rebuild,
    }
}

/// The stored code block as the response reports it.
///
/// The stored fields are the sparse overrides, and the `effective_*` fields are
/// the values in effect after the inheritance resolution. The credential is
/// never part of the projection: only its presence and its source are.
pub(super) fn code_embedding_response(
    code: &StoredRuntimeCodeEmbeddingSettings,
    effective: Option<&EffectiveCodeSettings>,
    has_api_key: bool,
    inherits_document_api_key: bool,
) -> RuntimeCodeEmbeddingSettings {
    RuntimeCodeEmbeddingSettings {
        enabled: code.enabled,
        base_url: code.base_url.clone(),
        model: code.model.clone(),
        query_model: code.query_model.clone(),
        dimensions: code.dimensions.map(|dimensions| dimensions as usize),
        timeout_secs: code.timeout_secs,
        effective_base_url: effective
            .map(|effective| effective.base_url.clone())
            .unwrap_or_default(),
        effective_model: effective
            .map(|effective| effective.model.clone())
            .unwrap_or_default(),
        effective_query_model: effective.and_then(|effective| effective.query_model.clone()),
        effective_dimensions: effective
            .map(|effective| effective.dimensions as usize)
            .unwrap_or_default(),
        effective_timeout_secs: effective
            .map(|effective| effective.timeout_secs)
            .unwrap_or_default(),
        has_api_key,
        inherits_document_api_key,
    }
}

/// The stored image block as the response reports it.
pub(super) fn image_embedding_response(
    image: &StoredRuntimeImageEmbeddingSettings,
    effective: Option<&EffectiveImageSettings>,
    has_api_key: bool,
    inherits_document_api_key: bool,
) -> RuntimeImageEmbeddingSettings {
    RuntimeImageEmbeddingSettings {
        enabled: image.enabled,
        base_url: image.base_url.clone(),
        model: image.model.clone(),
        query_model: image.query_model.clone(),
        dimensions: image.dimensions.map(|dimensions| dimensions as usize),
        timeout_secs: image.timeout_secs,
        collection_name: image.collection_name.clone(),
        effective_base_url: effective
            .map(|effective| effective.base_url.clone())
            .unwrap_or_default(),
        effective_model: effective
            .map(|effective| effective.model.clone())
            .unwrap_or_default(),
        effective_query_model: effective.and_then(|effective| effective.query_model.clone()),
        effective_dimensions: effective
            .map(|effective| effective.dimensions as usize)
            .unwrap_or_default(),
        effective_timeout_secs: effective
            .map(|effective| effective.timeout_secs)
            .unwrap_or_default(),
        // An inherited collection name resolves to the default image
        // collection, so the response always names a usable destination.
        effective_collection_name: effective
            .map(|effective| effective.collection_name.clone())
            .unwrap_or_else(|| DEFAULT_IMAGE_COLLECTION_NAME.to_string()),
        has_api_key,
        inherits_document_api_key,
    }
}

/// Attaches the optional image block to a response.
///
/// The image block is projected separately so the shared response builder keeps
/// its existing argument list; presence is still metadata-only.
pub(super) fn with_image_embedding(
    mut response: RuntimeSettingsResponse,
    image: Option<RuntimeImageEmbeddingSettings>,
) -> RuntimeSettingsResponse {
    response.image_embedding = image;
    response
}

pub(super) fn default_runtime_settings_response() -> RuntimeSettingsResponse {
    let defaults = crate::config::Config::default();
    RuntimeSettingsResponse {
        qdrant: RuntimeQdrantSettings {
            url: defaults.qdrant.url,
            collection_name: defaults.qdrant.collection_name,
            recreate_on_dimension_mismatch: defaults.qdrant.recreate_on_dimension_mismatch,
        },
        embedding: RuntimeEmbeddingSettings {
            base_url: defaults.embedding.base_url,
            model: defaults.embedding.model,
            query_model: defaults.embedding.query_model,
            dimensions: defaults.embedding.dimensions,
            timeout_secs: defaults.embedding.timeout.as_secs(),
            has_api_key: defaults
                .embedding
                .api_key
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty()),
        },
        code_embedding: None,
        image_embedding: None,
        scheduler: RuntimeSchedulerSettings {
            interval_secs: defaults.scheduler.interval.as_secs(),
            run_on_start: defaults.scheduler.run_on_start,
            max_concurrency: defaults.scheduler.max_concurrency,
            job_id: defaults.scheduler.job_id,
            valkey_url: defaults.scheduler.valkey_url,
        },
        chunking: chunking_settings(&defaults.chunking.chunk_budget()),
        file_library: RuntimeFileLibrarySettings {
            storage_root: defaults.file_library.storage_root.display().to_string(),
            max_upload_size_mb: defaults.file_library.max_upload_size_mb,
            trusted_proxy_enabled: defaults.file_library.trusted_proxy_enabled,
            registry_max_ids_per_file: defaults.registry_quota.registry_max_ids_per_file,
            registry_max_ids_per_run: defaults.registry_quota.registry_max_ids_per_run,
            s3: defaults
                .file_library
                .s3
                .map(|s3| crate::contracts::RuntimeS3SettingsResponse {
                    endpoint: s3.endpoint,
                    region: s3.region,
                    bucket: s3.bucket,
                    prefix: s3.prefix,
                    path_style: s3.path_style,
                    access_key: s3.access_key,
                    // No runtime settings row means no store row: the S3 secret
                    // key is only ever written together with that row, so the
                    // deployment default is the whole truth here.
                    has_secret_key: !s3.secret_key.is_empty(),
                }),
        },
        tokenizer_artifacts:
            crate::chunking::chunking_token_artifact::TokenizerCatalog::installed_or_empty()
                .descriptors()
                .to_vec(),
        tokenizer_presets: crate::services::settings::tokenizer_provisioning::preset_descriptors(),
        requires_rebuild: false,
    }
}
