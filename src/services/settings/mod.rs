use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use tokio::sync::Mutex;

use crate::{
    code_embedding_runtime::{
        CodeEmbeddingRuntime, build_code_provider, code_embedding_fingerprint,
    },
    db::{
        StoredRuntimeCodeEmbeddingSettings, StoredRuntimeImageEmbeddingSettings,
        StoredRuntimeSettings,
    },
    domain_errors::DomainError,
    embedding::{
        EmbeddingIdentity, EmbeddingProvider, build_provider,
        embedding_runtime::vector_identity_fingerprint,
    },
    image_embedding::build_image_provider,
    image_embedding_runtime::{ImageEmbeddingRuntime, image_fingerprint},
    vector_runtime::VectorIdentityAck,
};

mod docling_probe;
mod embedding_probe;
pub mod inheritance;
pub mod llm_probe;
mod mappers;
pub mod qdrant_probe;
mod runtime_mappers;
pub(crate) mod secrets;
pub mod tokenizer_provisioning;
mod validate;

pub(crate) use runtime_mappers::{
    code_embedding_config, image_embedding_config, stored_chunk_budget,
};

use self::{
    inheritance::{
        DocumentEmbeddingSource, channel_credential, inherits_document_credential,
        resolve_code_settings, resolve_image_settings,
    },
    mappers::{
        canonical_search_settings_from_request, config_from_stored, docling_needs_vlm_credential,
        docling_settings_from_request, effective_do_code_enrichment,
        effective_do_formula_enrichment, effective_do_ocr, preserve_omitted_hidden_docling_vlm,
        resolved_ocr_preset, response_from_stored, search_response_from_stored,
        search_settings_from_request, unconfigured_docling_response,
        validate_docling_vlm_shape_if_enabled,
    },
    runtime_mappers::{
        code_embedding_response, default_runtime_settings_response, image_embedding_response,
        runtime_settings_from_request, runtime_settings_response_with_code, s3_secret_patch,
        stored_code_embedding_from_request, stored_image_embedding_from_request,
        with_image_embedding,
    },
    secrets::{
        SettingsSecrets, docling_hidden_vlm_patch, docling_mode_vlm_patch, docling_vlm_patch,
        optional_key_patch,
    },
    validate as settings_validate,
};

use crate::{
    contracts::{
        CanonicalUpdateSearchSettingsRequest, DoclingSettingsResponse, DoclingSettingsSource,
        RuntimeSettingsResponse, SearchSettingsResponse, SecretPatch, TokenizerProvisionRequest,
        TokenizerProvisionResponse, UpdateDoclingSettingsRequest, UpdateRuntimeEmbeddingSettings,
        UpdateRuntimeSettingsRequest, UpdateSearchSettingsRequest,
    },
    db::{Database, default_search_settings},
    docling::DoclingConfig,
    services::secret_store::{self, SecretStore},
    support::normalize::normalize_optional_string,
};

/// Rejects an embedding update the live runtime cannot apply, before it is
/// persisted.
type RuntimeEmbeddingGuard =
    Arc<dyn Fn(&UpdateRuntimeEmbeddingSettings) -> Result<()> + Send + Sync>;

/// Applies a committed, confirmed same-space identity transition to the live
/// runtime before the save reports success. The provider is already built, so a
/// failure here is a runtime reconciliation failure, not a settings validation
/// failure.
pub type RuntimeEmbeddingApplier = Arc<
    dyn Fn(
            Arc<dyn EmbeddingProvider>,
            EmbeddingIdentity,
            StoredRuntimeSettings,
            Option<String>,
        ) -> Pin<Box<dyn Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;

/// The outcome of one authoritative runtime-configuration refresh.
///
/// A deferred refresh is distinguishable from an applied one, so a caller never
/// reports "not now" as "done".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfigRefreshOutcome {
    /// Applied and the vector-relevant configuration advanced the generation.
    Applied,
    /// Applied without changing the vector-relevant configuration.
    AppliedUnchanged,
    /// A rebuild or another transition owns the runtime; retry later.
    Deferred,
    /// The authoritative configuration itself cannot be built; retrying cannot
    /// help until it is saved again.
    Rejected,
}

/// Loads the authoritative persisted configuration and applies it to the live
/// runtime. It runs while the settings save lock and the shared runtime
/// transition are held, so it always observes and installs one committed state.
pub(crate) type RuntimeConfigRefresher = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<ConfigRefreshOutcome>> + Send>> + Send + Sync,
>;

/// The shared identity-transition exclusion. Beginning it returns `false` when
/// a reload, rebuild, or another identity save already owns it, so the save is
/// rejected before any secret or settings write.
#[derive(Clone)]
pub struct RuntimeEmbeddingTransition {
    begin: Arc<dyn Fn() -> bool + Send + Sync>,
    end: Arc<dyn Fn() + Send + Sync>,
}

impl RuntimeEmbeddingTransition {
    pub fn new(
        begin: impl Fn() -> bool + Send + Sync + 'static,
        end: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            begin: Arc::new(begin),
            end: Arc::new(end),
        }
    }

    fn begin(&self) -> bool {
        (self.begin)()
    }

    fn end(&self) {
        (self.end)()
    }
}

struct TransitionHold(RuntimeEmbeddingTransition);

impl Drop for TransitionHold {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// The persisted identity a confirmed same-space save would acknowledge.
struct PlannedAck {
    collection_name: String,
    expected_fingerprint: String,
    expected_dimensions: usize,
    candidate_fingerprint: String,
    embedding_base_url: String,
    embedding_model: String,
}

impl PlannedAck {
    fn as_ack(&self) -> VectorIdentityAck<'_> {
        VectorIdentityAck {
            collection_name: &self.collection_name,
            expected_fingerprint: &self.expected_fingerprint,
            expected_dimensions: self.expected_dimensions,
            candidate_fingerprint: &self.candidate_fingerprint,
            embedding_base_url: &self.embedding_base_url,
            embedding_model: &self.embedding_model,
        }
    }
}

/// The destination part of a Qdrant URL that must stay fixed while existing
/// vectors are acknowledged. Trailing slashes are not a different destination.
fn normalize_endpoint(value: &str) -> &str {
    value.trim().trim_end_matches('/')
}

#[derive(Clone)]
pub struct SettingsService {
    db: Database,
    search_secrets: SettingsSecrets,
    embedding_secrets: SettingsSecrets,
    code_embedding_secrets: SettingsSecrets,
    image_embedding_secrets: SettingsSecrets,
    docling_secrets: SettingsSecrets,
    s3_secrets: SettingsSecrets,
    llm_provider_secrets: SettingsSecrets,
    /// The optional Git code embedding runtime. It is independent of the
    /// document embedding runtime and is read only by code consumers.
    code_embedding: CodeEmbeddingRuntime,
    /// The optional image embedding runtime. It has its own configuration,
    /// credential, fingerprint, and physical collection.
    image_embedding: ImageEmbeddingRuntime,
    docling_settings_observer: Option<Arc<dyn Fn() + Send + Sync>>,
    runtime_settings_observer: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Rejects an embedding update that cannot be applied to the live runtime
    /// (a dimension change against a fixed-dimension vector index). Installed
    /// only by the running application, so an unconfigured service keeps the
    /// contract its callers already exercise.
    runtime_embedding_guard: Option<RuntimeEmbeddingGuard>,
    /// Applies a confirmed same-space identity transition to the live runtime.
    runtime_embedding_applier: Option<RuntimeEmbeddingApplier>,
    /// The shared exclusion an identity transition takes for the whole save.
    runtime_embedding_transition: Option<RuntimeEmbeddingTransition>,
    /// Reports a runtime-side rebuild requirement (populated vectors with no
    /// recorded identity) that the persisted row alone cannot express.
    runtime_requires_rebuild: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Reports an active explicit rebuild, so a destination change is refused
    /// while it owns a collection.
    runtime_rebuild_in_progress: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Serializes runtime settings saves across clones, so two saves cannot
    /// interleave their secret, settings, and runtime application steps. A
    /// deferred observer refresh takes the same lock, so it can never cross a
    /// save or acknowledgement.
    runtime_save_lock: Arc<Mutex<()>>,
    /// Applies a committed runtime chunking budget to the shared handle before
    /// the save reports success, so the next submission observes it.
    runtime_chunking_applier: Option<Arc<dyn Fn(crate::chunking::ChunkBudget) + Send + Sync>>,
    /// Loads and applies the authoritative runtime configuration for an observer
    /// notification. Installed only by the running application.
    runtime_config_refresher: Option<RuntimeConfigRefresher>,
    /// Set when a notification needs an authoritative refresh; cleared when the
    /// refresh runs. A request that lands mid-refresh keeps it pending.
    runtime_refresh_requested: Arc<AtomicBool>,
}

impl SettingsService {
    /// Builds the service on a store with no master key.
    ///
    /// Every API key then round-trips through the shared store in its legacy
    /// plaintext representation and is read back from the legacy column, which is
    /// exactly the behaviour of a deployment that has not configured a master
    /// key. The application path is [`Self::with_secrets`], which wires the
    /// configured store; this constructor exists for callers that have no
    /// deployment configuration to hand, and it uses one code path rather than a
    /// bypass.
    pub fn new(db: Database) -> Self {
        Self::with_secrets(db.clone(), secret_store::build_unkeyed(&db))
    }

    /// Builds the service on the configured shared store.
    ///
    /// The API-key categories each get their own binding, so a call site never
    /// names a secret by a string literal.
    pub fn with_secrets(db: Database, store: SecretStore) -> Self {
        Self {
            db,
            search_secrets: SettingsSecrets::search(store.clone()),
            embedding_secrets: SettingsSecrets::embedding(store.clone()),
            code_embedding_secrets: SettingsSecrets::code_embedding(store.clone()),
            image_embedding_secrets: SettingsSecrets::image_embedding(store.clone()),
            docling_secrets: SettingsSecrets::docling(store.clone()),
            s3_secrets: SettingsSecrets::runtime_s3(store.clone()),
            llm_provider_secrets: SettingsSecrets::new(
                store,
                crate::services::secret_store::SecretPurpose::TranslationProviderApiKey,
                crate::services::secret_store::key_names::TRANSLATION_PROVIDER_API_KEY,
            ),
            code_embedding: CodeEmbeddingRuntime::new(),
            image_embedding: ImageEmbeddingRuntime::new(),
            docling_settings_observer: None,
            runtime_settings_observer: None,
            runtime_embedding_guard: None,
            runtime_embedding_applier: None,
            runtime_embedding_transition: None,
            runtime_requires_rebuild: None,
            runtime_rebuild_in_progress: None,
            runtime_save_lock: Arc::new(Mutex::new(())),
            runtime_chunking_applier: None,
            runtime_config_refresher: None,
            runtime_refresh_requested: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Register a hook invoked after Docling settings are saved, so dependency
    /// gates (e.g. docling readiness) refresh without a process restart.
    pub fn set_docling_settings_observer(&mut self, observer: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.docling_settings_observer = observer;
    }

    /// Register a hook invoked after runtime settings are saved, so dependency
    /// gates (the S3 gate in particular) refresh and re-probe without a process
    /// restart. Like the Docling hook it is notification only: the persisted
    /// row is already committed when it fires.
    pub fn set_runtime_settings_observer(&mut self, observer: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.runtime_settings_observer = observer;
    }

    /// The code embedding snapshot currently installed, if any.
    ///
    /// P2 reads this once per generation so a later settings save cannot
    /// relabel the vectors that generation produces.
    pub fn code_embedding_snapshot(
        &self,
    ) -> Option<Arc<crate::code_embedding_runtime::CodeEmbeddingSnapshot>> {
        self.code_embedding.snapshot()
    }

    /// The image embedding snapshot currently installed, if any.
    ///
    /// A task item reads this once when it starts embedding, so a later
    /// settings save cannot relabel the vectors that item produces.
    pub fn image_embedding_snapshot(
        &self,
    ) -> Option<Arc<crate::image_embedding_runtime::ImageEmbeddingSnapshot>> {
        self.image_embedding.snapshot()
    }

    /// The Qdrant endpoint the runtime settings currently name, if any.
    ///
    /// A Git code generation captures this once with the code snapshot; the
    /// document collection name is never part of the code destination.
    pub async fn runtime_qdrant_url(&self) -> Result<Option<String>> {
        Ok(self
            .db
            .get_runtime_settings()
            .await?
            .map(|runtime| runtime.qdrant.url))
    }

    /// The Qdrant endpoint and document collection the runtime settings name.
    ///
    /// An image writer captures both once so it can reject a collection alias
    /// and derive its own fingerprint-scoped physical collection.
    pub async fn runtime_qdrant_target(
        &self,
    ) -> Result<Option<crate::db::StoredRuntimeQdrantSettings>> {
        Ok(self
            .db
            .get_runtime_settings()
            .await?
            .map(|runtime| runtime.qdrant))
    }

    /// Installs one complete code provider snapshot, or disables the channel.
    ///
    /// A disabled or absent configuration removes the current snapshot without
    /// changing the stored settings or credential.
    ///
    /// An enabled channel is resolved against the document configuration it
    /// inherits from, and its credential is the channel's own one — or the
    /// document credential when the effective endpoint is the document origin.
    pub(crate) fn apply_code_embedding_settings(
        &self,
        code: Option<&StoredRuntimeCodeEmbeddingSettings>,
        document: Option<&DocumentEmbeddingSource>,
    ) -> Result<()> {
        let Some(code) = code.filter(|code| code.enabled) else {
            self.code_embedding.disable();
            return Ok(());
        };
        let Some(effective) = resolve_code_settings(code, document) else {
            self.code_embedding.disable();
            return Err(DomainError::invalid_argument(
                "runtime.code_embedding inherits an incomplete document embedding configuration",
            )
            .into());
        };
        let credential = channel_credential(code.api_key.clone(), &effective.base_url, document);
        self.install_code_embedding_config(&runtime_mappers::code_embedding_config(
            &effective,
            credential.api_key,
        ))
    }

    /// Builds and atomically installs one code provider configuration.
    pub(crate) fn install_code_embedding_config(
        &self,
        config: &crate::config::EmbeddingConfig,
    ) -> Result<()> {
        let provider = build_code_provider(config)?;
        self.code_embedding
            .install(provider, config.clone(), code_embedding_fingerprint(config));
        Ok(())
    }

    /// Installs one complete image provider snapshot, or disables the channel.
    ///
    /// A disabled or absent configuration removes the current snapshot without
    /// changing the stored settings or credential.
    ///
    /// An enabled channel is resolved against the document configuration it
    /// inherits from, exactly like the code channel, and its collection name
    /// resolves to the default image collection when it inherits it.
    pub(crate) async fn apply_image_embedding_settings(
        &self,
        image: Option<&StoredRuntimeImageEmbeddingSettings>,
        document: Option<&DocumentEmbeddingSource>,
        qdrant: &crate::config::QdrantConfig,
    ) -> Result<()> {
        let Some(image) = image.filter(|image| image.enabled) else {
            self.image_embedding.disable().await;
            return Ok(());
        };
        let Some(effective) = resolve_image_settings(image, document) else {
            self.image_embedding.disable().await;
            return Err(DomainError::invalid_argument(
                "runtime.image_embedding inherits an incomplete document embedding configuration",
            )
            .into());
        };
        let credential = channel_credential(image.api_key.clone(), &effective.base_url, document);
        self.install_image_embedding_config(
            &runtime_mappers::image_embedding_config(&effective, credential.api_key),
            qdrant,
        )
        .await
    }

    /// Builds and atomically installs one image provider configuration and its
    /// complete physical destination.
    pub(crate) async fn install_image_embedding_config(
        &self,
        config: &crate::config::ImageEmbeddingConfig,
        qdrant: &crate::config::QdrantConfig,
    ) -> Result<()> {
        let provider = build_image_provider(config)?;
        let destination = crate::image_embedding_vectors::ImageVectorTarget::from_config(
            &qdrant.url,
            config,
            &qdrant.collection_name,
        )?;
        self.image_embedding
            .install(
                provider,
                config.clone(),
                image_fingerprint(config),
                Some(destination),
            )
            .await;
        Ok(())
    }

    /// The read side of the image publication guard.
    ///
    /// A final image write holds it across its short Qdrant call and
    /// acknowledgement so a committed install/disable linearizes against it.
    pub async fn image_embedding_publication_read(&self) -> tokio::sync::RwLockReadGuard<'_, ()> {
        self.image_embedding.publication_read().await
    }

    /// Register a guard that rejects an embedding update the live runtime cannot
    /// apply (an identity change while a fixed index is live, or a save racing a
    /// reload/rebuild). It runs before anything is persisted, so a rejected save
    /// leaves the stored row and the running runtime unchanged.
    /// Installs the synchronous application of a committed chunking budget.
    ///
    /// The applier only replaces an in-memory value; it never awaits. It runs
    /// after the settings transaction commits and before the save returns, so a
    /// submission that starts after a successful save always sees the new
    /// budget.
    pub fn set_runtime_chunking_applier(
        &mut self,
        applier: Option<Arc<dyn Fn(crate::chunking::ChunkBudget) + Send + Sync>>,
    ) {
        self.runtime_chunking_applier = applier;
    }

    pub fn set_runtime_embedding_guard(&mut self, guard: Option<RuntimeEmbeddingGuard>) {
        self.runtime_embedding_guard = guard;
    }

    /// Installs the awaited hot-apply hook for a confirmed same-space identity
    /// transition. The settings row is already committed when it runs, so its
    /// failure is reported to the caller as a runtime reconciliation failure.
    pub fn set_runtime_embedding_applier(&mut self, applier: Option<RuntimeEmbeddingApplier>) {
        self.runtime_embedding_applier = applier;
    }

    /// Installs the shared exclusion that keeps an identity transition, a live
    /// reload, and a manual rebuild start from overlapping.
    pub fn set_runtime_embedding_transition(
        &mut self,
        transition: Option<RuntimeEmbeddingTransition>,
    ) {
        self.runtime_embedding_transition = transition;
    }

    /// Installs the authoritative-configuration refresher used when a runtime
    /// settings observer requests a reconfiguration.
    pub(crate) fn set_runtime_config_refresher(
        &mut self,
        refresher: Option<RuntimeConfigRefresher>,
    ) {
        self.runtime_config_refresher = refresher;
    }

    /// Requests an authoritative runtime-configuration refresh. It carries no
    /// captured configuration: the refresh re-reads the committed row under the
    /// shared save lock.
    pub(crate) fn request_runtime_refresh(&self) {
        self.runtime_refresh_requested
            .store(true, Ordering::Release);
    }

    /// Applies the newest committed configuration to the live runtime.
    ///
    /// The settings save lock is taken first, then the shared runtime
    /// transition, then the authoritative row is read and applied. A save and a
    /// refresh therefore cannot cross: either the refresh completes before the
    /// save obtains the lock, or it observes the newer committed state. If the
    /// runtime is busy the locks are released and the refresh defers, so a
    /// rebuild never blocks credential repair behind a long-running operation.
    pub(crate) async fn refresh_runtime_configuration(&self) -> Result<ConfigRefreshOutcome> {
        refresh_runtime_configuration_under_lock(
            &self.runtime_save_lock,
            self.runtime_embedding_transition.as_ref(),
            self.runtime_config_refresher.as_ref(),
        )
        .await
    }

    /// Runs the refresh loop for observer notifications until shutdown.
    pub(crate) async fn run_runtime_refresh_loop(
        &self,
        notify: Arc<tokio::sync::Notify>,
        shutdown: tokio_util::sync::CancellationToken,
    ) {
        let requested = self.runtime_refresh_requested.clone();
        let service = self.clone();
        reconcile_runtime_refreshes(&requested, &notify, &shutdown, move || {
            let service = service.clone();
            Box::pin(async move { service.refresh_runtime_configuration().await })
        })
        .await;
    }

    /// Installs the runtime-side rebuild requirement, so a response stays
    /// truthful when the live runtime knows about a mismatch the persisted row
    /// cannot express.
    pub fn set_runtime_requires_rebuild(
        &mut self,
        resolver: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    ) {
        self.runtime_requires_rebuild = resolver;
    }

    /// Installs the active-rebuild probe, so a vector destination change is
    /// refused while a rebuild owns the admitted collection.
    pub fn set_runtime_rebuild_in_progress(
        &mut self,
        resolver: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    ) {
        self.runtime_rebuild_in_progress = resolver;
    }

    pub async fn get_runtime_settings(&self) -> Result<RuntimeSettingsResponse> {
        let Some(stored) = self.db.get_runtime_settings().await? else {
            return Ok(default_runtime_settings_response());
        };
        // Presence only: a settings projection never opens a stored key, so it
        // stays truthful on a deployment that cannot decrypt.
        let has = self.embedding_secrets.is_present().await?;
        let has_s3_secret_key = match stored.file_library.s3.as_ref() {
            Some(_) => self.s3_secrets.is_present().await?,
            None => false,
        };
        let document = DocumentEmbeddingSource::from_stored(&stored.embedding);
        let (code, image) = self.optional_channel_responses(&document, has).await?;
        let requires_rebuild = self.requires_rebuild(&stored).await?;
        Ok(with_image_embedding(
            runtime_settings_response_with_code(
                stored,
                has,
                has_s3_secret_key,
                requires_rebuild,
                code,
            ),
            image,
        ))
    }

    /// The optional channel blocks as the response reports them.
    ///
    /// The stored fields are the sparse overrides and the effective fields are
    /// the values in effect after the inheritance resolution. The credential is
    /// never part of the projection: only its presence and its source are.
    async fn optional_channel_responses(
        &self,
        document: &DocumentEmbeddingSource,
        has_document_api_key: bool,
    ) -> Result<(
        Option<crate::contracts::RuntimeCodeEmbeddingSettings>,
        Option<crate::contracts::RuntimeImageEmbeddingSettings>,
    )> {
        let code = self.db.get_runtime_code_embedding_settings().await?;
        let has_code_api_key = match code {
            Some(_) => self.code_embedding_secrets.is_present().await?,
            None => false,
        };
        let image = self.db.get_runtime_image_embedding_settings().await?;
        let has_image_api_key = match image {
            Some(_) => self.image_embedding_secrets.is_present().await?,
            None => false,
        };
        let code = code.as_ref().map(|code| {
            let effective = resolve_code_settings(code, Some(document));
            let inherits = effective.as_ref().is_some_and(|effective| {
                inherits_document_credential(
                    has_code_api_key,
                    has_document_api_key,
                    &effective.base_url,
                    &document.base_url,
                )
            });
            code_embedding_response(code, effective.as_ref(), has_code_api_key, inherits)
        });
        let image = image.as_ref().map(|image| {
            let effective = resolve_image_settings(image, Some(document));
            let inherits = effective.as_ref().is_some_and(|effective| {
                inherits_document_credential(
                    has_image_api_key,
                    has_document_api_key,
                    &effective.base_url,
                    &document.base_url,
                )
            });
            image_embedding_response(image, effective.as_ref(), has_image_api_key, inherits)
        });
        Ok((code, image))
    }

    /// Prepares one known tokenizer preset.
    ///
    /// The action is bounded and explicit: it retrieves the one pinned file of
    /// a known preset, verifies it, and activates it in this process. It
    /// writes no setting and no secret, so a failed preparation leaves the
    /// persisted configuration exactly as it was.
    pub async fn provision_tokenizer_preset(
        &self,
        request: &TokenizerProvisionRequest,
    ) -> Result<TokenizerProvisionResponse> {
        tokenizer_provisioning::TokenizerProvisioning::for_process()?
            .provision(request)
            .await
    }

    pub async fn trusted_proxy_enabled(&self) -> Result<bool> {
        Ok(self
            .db
            .get_runtime_settings()
            .await?
            .is_some_and(|settings| settings.file_library.trusted_proxy_enabled))
    }

    pub async fn update_runtime_settings(
        &self,
        request: &UpdateRuntimeSettingsRequest,
    ) -> Result<RuntimeSettingsResponse> {
        settings_validate::runtime_settings_request(request)?;
        if request.chunking.tokenizer == context69_contracts::settings::ChunkingTokenizer::HfLocal {
            let sha256 = request
                .chunking
                .tokenizer_sha256
                .as_deref()
                .unwrap_or_default();
            crate::chunking::chunking_token_artifact::require_installed(sha256)
                .map_err(|error| DomainError::invalid_argument(error.to_string()))?;
        }

        // Saves are serialized across clones, so the identity decision, the
        // settings transaction, and the hot apply are one ordered operation.
        let _save = self.runtime_save_lock.lock().await;

        // Rejected before any write when the live runtime cannot apply it (a
        // model/dimension/endpoint identity change against a live vector index),
        // so a save never reports success while leaving the old runtime in
        // effect.
        if let Some(guard) = &self.runtime_embedding_guard {
            guard(&request.embedding)?;
        }

        let patch = optional_key_patch(request.embedding.api_key.clone());
        // Resolved before anything is written even though the value is not part
        // of the row: a save must fail closed on a sealed key this deployment
        // cannot open, exactly as a read does.
        let embedding_api_key = self.embedding_secrets.resolve_and_merge(&patch).await?;
        let candidate_identity = EmbeddingIdentity::from_update(&request.embedding);

        let existing = self.db.get_runtime_settings().await?;
        // A rebuild owns the vectors of the collection it admitted. Changing the
        // Qdrant destination or the embedding identity while it runs would make
        // its completion describe a different collection or a different vector
        // space, even when the other half is unchanged, so the save is
        // rejected before any secret or settings write.
        //
        // The persistent barrier is the authority: it is visible to every
        // node, so a rebuild that runs on another node still refuses the save
        // here. An unresolved ingestion run holds staged points of the current
        // space, so it refuses the move for the same reason. The in-process
        // flag stays a local fast path.
        let barrier_busy =
            self.db.read_rebuild_barrier().await?.state != crate::db::RebuildBarrierState::Idle;
        let staging_busy = self.db.read_staging_count().await? > 0;
        let rebuild_busy = barrier_busy
            || staging_busy
            || self
                .runtime_rebuild_in_progress
                .as_ref()
                .is_some_and(|in_progress| in_progress());
        if rebuild_busy && let Some(existing) = existing.as_ref() {
            let destination_changed = normalize_endpoint(&request.qdrant.url)
                != normalize_endpoint(&existing.qdrant.url)
                || request.qdrant.collection_name.trim() != existing.qdrant.collection_name.trim();
            let existing_identity = EmbeddingIdentity {
                base_url: existing
                    .embedding
                    .base_url
                    .trim()
                    .trim_end_matches('/')
                    .to_string(),
                model: existing.embedding.model.trim().to_string(),
                dimensions: existing.embedding.dimensions,
            };
            if destination_changed || existing_identity != candidate_identity {
                return Err(DomainError::conflict(
                    "the runtime vector identity cannot change while a vector index rebuild is in \
                     progress; retry after it completes",
                )
                .into());
            }
        }
        let planned_ack = self
            .plan_identity_acknowledgment(existing.as_ref(), &candidate_identity, request)
            .await?;
        if planned_ack.is_some() && self.runtime_embedding_applier.is_none() {
            return Err(DomainError::invalid_argument(
                "runtime.embedding identity cannot change without a running runtime to apply the \
                 acknowledged vector space",
            )
            .into());
        }
        // Build the candidate provider before the settings transaction and
        // before any secret write. Construction performs no network I/O, so a
        // confirmed transition never reaches the gateway while still deciding.
        let candidate_provider = match &planned_ack {
            Some(_) => Some(build_provider(&crate::config::EmbeddingConfig {
                base_url: request.embedding.base_url.trim().to_string(),
                api_key: embedding_api_key.clone(),
                model: request.embedding.model.trim().to_string(),
                query_model: request
                    .embedding
                    .query_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                    .map(str::to_string),
                dimensions: request.embedding.dimensions,
                timeout: std::time::Duration::from_secs(request.embedding.timeout_secs),
            })?),
            None => None,
        };

        // The S3 secret key follows the same contract as the API keys, and it is
        // the only way this request learns whether a key is in effect: a supplied
        // one replaces it, an absent or blank one keeps the stored one.
        let s3_patch = s3_secret_patch(request.file_library.s3.as_ref());
        let s3_secret_key = self.s3_secrets.resolve_and_merge(&s3_patch).await?;

        // The document block of this request is the inheritance source of both
        // optional channels. The candidate of this save is the source, never
        // the stale persisted row, so a channel and the document it inherits
        // from are always the ones this save installs together.
        let document_source =
            DocumentEmbeddingSource::from_update(&request.embedding, embedding_api_key.clone());

        // The stored rows of both optional channels. They are read here so an
        // omitted block can be re-resolved against the new document values
        // without writing its own sparse overrides or secrets.
        let existing_code = self.db.get_runtime_code_embedding_settings().await?;
        let existing_image = self.db.get_runtime_image_embedding_settings().await?;

        // An enabled image channel keeps writing its own collection even when
        // this request omits its block, so the candidate document target is
        // checked against the effective stored image destination before any
        // write.
        settings_validate::stored_channel_collections(request, existing_image.as_ref())?;

        // The code block is optional. When it is present, its own credential is
        // resolved and its own provider is built before anything is committed;
        // when it is absent, no code row is written, so an ordinary document
        // save cannot disable code embedding.
        let stored_code = request.code_embedding.as_ref().map(|code| {
            let requested = stored_code_embedding_from_request(code);
            if code.enabled {
                requested
            } else {
                runtime_mappers::disabled_code_embedding_overrides(
                    &requested,
                    existing_code.as_ref(),
                )
            }
        });
        let code_patch = request
            .code_embedding
            .as_ref()
            .map(|code| code.api_key.clone());
        // A request that disables the code block needs no provider. When it keeps
        // the retained credential, it must not open that row: an unreadable old
        // code secret may block neither the disable nor startup, while the
        // encrypted row stays in place for a later explicit Clear or repair.
        let code_disabled = stored_code.as_ref().is_some_and(|code| !code.enabled);
        let code_api_key = match &code_patch {
            Some(patch) if code_disabled && keeps_code_secret(patch) => None,
            Some(patch) => self.code_embedding_secrets.resolve_and_merge(patch).await?,
            // An omitted block keeps the stored credential: the enabled channel
            // runs with it, so the re-resolved runtime needs it as well.
            None => match existing_code.as_ref() {
                Some(code) if code.enabled => self.code_embedding_secrets.resolve().await?,
                _ => None,
            },
        };
        // The effective code configuration of this save: the request's block
        // when it is present, and the stored row when it is omitted. An omitted
        // block is never written, but an enabled channel that inherits still has
        // to be re-resolved when the document it inherits from changed.
        let code_overrides = match &stored_code {
            Some(code) => code.clone(),
            None => existing_code.clone().unwrap_or_default(),
        };
        let code_candidate = if code_overrides.enabled {
            let effective = resolve_code_settings(&code_overrides, Some(&document_source))
                .ok_or_else(|| {
                    DomainError::invalid_argument(
                        "runtime.code_embedding inherits an incomplete document embedding \
                         configuration",
                    )
                })?;
            let credential = channel_credential(
                code_api_key.clone(),
                &effective.base_url,
                Some(&document_source),
            );
            let config = runtime_mappers::code_embedding_config(&effective, credential.api_key);
            Some((build_code_provider(&config)?, config))
        } else {
            None
        };

        // The image block follows the same independent contract: an absent block
        // skips every image write, while a present block resolves its own key
        // and builds its own provider before anything commits.
        let stored_image = request.image_embedding.as_ref().map(|image| {
            let requested = stored_image_embedding_from_request(image);
            if image.enabled {
                requested
            } else {
                runtime_mappers::disabled_image_embedding_overrides(
                    &requested,
                    existing_image.as_ref(),
                )
            }
        });
        let image_patch = request
            .image_embedding
            .as_ref()
            .map(|image| image.api_key.clone());
        let image_disabled = stored_image.as_ref().is_some_and(|image| !image.enabled);
        let image_api_key = match &image_patch {
            Some(patch) if image_disabled && keeps_code_secret(patch) => None,
            Some(patch) => {
                self.image_embedding_secrets
                    .resolve_and_merge(patch)
                    .await?
            }
            // An omitted block keeps the stored credential, exactly like the
            // code channel.
            None => match existing_image.as_ref() {
                Some(image) if image.enabled => self.image_embedding_secrets.resolve().await?,
                _ => None,
            },
        };
        let image_overrides = match &stored_image {
            Some(image) => image.clone(),
            None => existing_image.clone().unwrap_or_default(),
        };
        let image_candidate = if image_overrides.enabled {
            let effective = resolve_image_settings(&image_overrides, Some(&document_source))
                .ok_or_else(|| {
                    DomainError::invalid_argument(
                        "runtime.image_embedding inherits an incomplete document embedding \
                         configuration",
                    )
                })?;
            let credential = channel_credential(
                image_api_key.clone(),
                &effective.base_url,
                Some(&document_source),
            );
            let config = runtime_mappers::image_embedding_config(&effective, credential.api_key);
            Some((build_image_provider(&config)?, config))
        } else {
            None
        };
        // A channel with a stored row is installed or disabled by this save,
        // even when its own block is omitted: an inherited channel follows the
        // document it inherits from.
        let code_row_present = request.code_embedding.is_some() || existing_code.is_some();
        let image_row_present = request.image_embedding.is_some() || existing_image.is_some();
        let qdrant_destination_changed = existing.as_ref().is_some_and(|existing| {
            normalize_endpoint(&request.qdrant.url) != normalize_endpoint(&existing.qdrant.url)
                || request.qdrant.collection_name.trim() != existing.qdrant.collection_name.trim()
        });
        // The destination is derived once from the immutable candidate (or the
        // current snapshot for an omitted image block) together with this
        // request's Qdrant target. It is installed under the publication guard;
        // a final publisher never combines a pre-guard endpoint with a
        // post-guard collection.
        let image_destination = match (&image_candidate, image_row_present) {
            (Some((_, config)), _) => Some(
                crate::image_embedding_vectors::ImageVectorTarget::from_config(
                    &request.qdrant.url,
                    config,
                    &request.qdrant.collection_name,
                )?,
            ),
            (None, false) => self
                .image_embedding
                .snapshot()
                .map(|snapshot| {
                    crate::image_embedding_vectors::ImageVectorTarget::from_config(
                        &request.qdrant.url,
                        &snapshot.config,
                        &request.qdrant.collection_name,
                    )
                })
                .transpose()?,
            (None, true) => None,
        };

        let stored = runtime_settings_from_request(request);
        if stored.file_library.s3.is_some() && s3_secret_key.is_none() {
            return Err(DomainError::invalid_argument(
                "runtime.file_library.s3.secret_key must not be empty",
            )
            .into());
        }

        // The identity transition owns the shared exclusion from here through
        // the hot apply, so a reload or manual rebuild start cannot interleave.
        let transition_hold = match (&planned_ack, &self.runtime_embedding_transition) {
            (Some(_), Some(transition)) => {
                if !transition.begin() {
                    return Err(DomainError::conflict(
                        "a runtime reload, rebuild, or identity transition is in progress; retry \
                         after it completes",
                    )
                    .into());
                }
                Some(TransitionHold(transition.clone()))
            }
            (Some(_), None) => {
                return Err(DomainError::invalid_argument(
                    "runtime.embedding identity cannot change without a running transition \
                     coordinator",
                )
                .into());
            }
            (None, _) => None,
        };

        // Committed only once the candidate is known to be valid, so a rejected
        // request leaves the stored keys as they were.
        self.embedding_secrets.commit(&patch).await?;
        self.s3_secrets.commit(&s3_patch).await?;
        if let Some(patch) = &code_patch {
            self.code_embedding_secrets.commit(patch).await?;
        }
        if let Some(patch) = &image_patch {
            self.image_embedding_secrets.commit(patch).await?;
        }
        // A committed image settings update takes the publication write side
        // before the settings transaction, so a final image write admitted
        // after the commit observes the installed or disabled snapshot. An
        // inherited image channel is reinstalled too: its effective target can
        // change with the document it inherits from.
        let mut image_publication = if image_row_present || qdrant_destination_changed {
            Some(self.image_embedding.publication_write().await)
        } else {
            None
        };
        let saved = match &planned_ack {
            Some(ack) => {
                self.db
                    .save_runtime_settings_with_code_and_image(
                        &stored,
                        stored_code.as_ref(),
                        stored_image.as_ref(),
                        Some(ack.as_ack()),
                    )
                    .await?
            }
            None => {
                self.db
                    .save_runtime_settings_with_code_and_image(
                        &stored,
                        stored_code.as_ref(),
                        stored_image.as_ref(),
                        None,
                    )
                    .await?
            }
        };

        // A committed code update becomes the live snapshot before the save
        // reports success. A channel with a stored row is installed or disabled
        // even when its own block is omitted, so an inherited channel follows
        // the document it inherits from; a present disabled row removes the
        // snapshot without touching the stored fields.
        if code_row_present {
            match code_candidate {
                Some((provider, config)) => self.code_embedding.install(
                    provider,
                    config.clone(),
                    code_embedding_fingerprint(&config),
                ),
                None => self.code_embedding.disable(),
            }
        }

        // A committed image update becomes the live snapshot before the save
        // reports success; an omitted block with a stored row follows the
        // document it inherits from.
        if let Some(_guard) = image_publication.take() {
            if image_row_present {
                match image_candidate {
                    Some((provider, config)) => self.image_embedding.install_locked(
                        provider,
                        config.clone(),
                        image_fingerprint(&config),
                        image_destination,
                    ),
                    None => self.image_embedding.disable_locked(),
                }
            } else if qdrant_destination_changed
                && let Some(snapshot) = self.image_embedding.snapshot()
            {
                // A Qdrant endpoint or document-collection change moves the
                // image destination even when the image block is omitted. The
                // provider and embedding fingerprint stay, but the complete
                // target is reinstalled so a publisher admitted after this save
                // can never succeed into the old endpoint or collection.
                self.image_embedding.install_locked(
                    snapshot.provider.clone(),
                    snapshot.config.clone(),
                    snapshot.fingerprint.clone(),
                    image_destination,
                );
            }
        }

        // The budget becomes active synchronously, before this save reports
        // success and before any later submission can read it. Existing tasks
        // keep the snapshot they pinned; only new submissions see this value.
        if let Some(applier) = &self.runtime_chunking_applier {
            let chunk_budget = runtime_mappers::chunk_budget(&request.chunking);
            applier(chunk_budget);
        }

        // A confirmed same-space transition reports success only once the live
        // pair serves the acknowledged identity. A failure here withdraws
        // readiness and blocks further identity saves until reconciliation.
        if let (Some(_), Some(provider), Some(applier)) = (
            planned_ack.as_ref(),
            candidate_provider.clone(),
            self.runtime_embedding_applier.as_ref(),
        ) {
            applier(
                provider,
                candidate_identity.clone(),
                stored.clone(),
                embedding_api_key.clone(),
            )
            .await?;
        }

        // The hot apply is complete; release the exclusion before notifying the
        // observer so its dependency refresh is not mistaken for a racing
        // transition.
        drop(transition_hold);
        if let Some(observer) = &self.runtime_settings_observer {
            observer();
        }
        let has = self.embedding_secrets.is_present().await?;
        let has_s3_secret_key = match saved.file_library.s3.as_ref() {
            Some(_) => self.s3_secrets.is_present().await?,
            None => false,
        };
        // The response reports the values that are in effect after this save, so
        // the optional channels are resolved against the document block this
        // request installed.
        let (code, image) = self
            .optional_channel_responses(&document_source, has)
            .await?;
        let requires_rebuild = self.requires_rebuild(&saved).await?;
        Ok(with_image_embedding(
            runtime_settings_response_with_code(
                saved,
                has,
                has_s3_secret_key,
                requires_rebuild,
                code,
            ),
            image,
        ))
    }

    /// Whether the persisted vector identity still matches the stored embedding
    /// configuration.
    ///
    /// The active pointer is the authority: it names the one physical
    /// collection ordinary writers may use and the logical identity it was
    /// built for. A deployment without an active collection owes an explicit
    /// rebuild, including a fresh installation that never had any vectors.
    async fn requires_rebuild(&self, stored: &StoredRuntimeSettings) -> Result<bool> {
        // A rebuild that owns the persistent barrier, or that failed and left
        // it behind, is a rebuild this deployment still owes. The barrier
        // outlives the process, so a node that never observed the rebuild
        // fails closed as well.
        if self.db.read_rebuild_barrier().await?.state != crate::db::RebuildBarrierState::Idle {
            return Ok(true);
        }
        if self
            .runtime_requires_rebuild
            .as_ref()
            .is_some_and(|resolver| resolver())
        {
            return Ok(true);
        }
        // The active row is compared with the desired configuration, never with
        // the logical collection name the settings carry: a build that landed
        // in a derived physical collection still satisfies the desired
        // identity.
        let Some(active) = self.db.read_active_vector_index_state().await? else {
            return Ok(true);
        };
        let desired = vector_identity_fingerprint(
            stored.qdrant.url.trim(),
            stored.qdrant.collection_name.trim(),
            stored.embedding.base_url.trim(),
            stored.embedding.model.trim(),
            stored.embedding.dimensions,
        );
        Ok(active.fingerprint != desired || active.dimensions != stored.embedding.dimensions)
    }

    /// Decides whether the request is a confirmed same-space identity
    /// transition, and whether the persisted identity may be acknowledged.
    ///
    /// An unconfirmed identity change is a desired change: it is saved as the
    /// desired configuration and leaves the active collection alone, so the
    /// explicit rebuild can build and activate a fresh target for it. A
    /// confirmed change is acknowledged instead, and only when the active row
    /// describes the vector space the confirmation claims.
    async fn plan_identity_acknowledgment(
        &self,
        existing: Option<&StoredRuntimeSettings>,
        candidate: &EmbeddingIdentity,
        request: &UpdateRuntimeSettingsRequest,
    ) -> Result<Option<PlannedAck>> {
        let Some(existing) = existing else {
            // First configuration: there is no persisted vector space to
            // acknowledge, so the existing bootstrap path applies.
            return Ok(None);
        };
        let existing_identity = EmbeddingIdentity {
            base_url: existing
                .embedding
                .base_url
                .trim()
                .trim_end_matches('/')
                .to_string(),
            model: existing.embedding.model.trim().to_string(),
            dimensions: existing.embedding.dimensions,
        };
        if &existing_identity == candidate {
            // Credential, timeout, or non-embedding settings only.
            return Ok(None);
        }

        if !request.embedding.confirm_vector_space_unchanged {
            // An unconfirmed change is a desired change. It is saved without
            // touching the active identity, and the deployment owes an
            // explicit rebuild for the new identity.
            return Ok(None);
        }

        // The confirmation never bypasses a dimension, a destination, or a
        // logical base change: each of them describes a different vector
        // space, which needs an explicit rebuild rather than a rekey of the
        // live one.
        if candidate.dimensions != existing_identity.dimensions {
            return Err(DomainError::invalid_argument(
                "runtime.embedding.dimensions cannot change while acknowledging existing vectors; \
                 a different vector space requires an explicit rebuild",
            )
            .into());
        }
        // The acknowledgment names the vector destination as well as the
        // provider identity: a confirmed alias may never also move the vectors
        // to another Qdrant URL or collection.
        let collection_name = request.qdrant.collection_name.trim();
        if collection_name != existing.qdrant.collection_name.trim() {
            return Err(DomainError::invalid_argument(
                "runtime.qdrant.collection_name cannot change while acknowledging existing vectors",
            )
            .into());
        }
        if normalize_endpoint(&request.qdrant.url) != normalize_endpoint(&existing.qdrant.url) {
            return Err(DomainError::invalid_argument(
                "runtime.qdrant.url cannot change while acknowledging existing vectors; the \
                 acknowledgement describes the existing collection, not a different destination",
            )
            .into());
        }

        // The active row is the authority of the acknowledged identity: it
        // names the physical collection ordinary writers use and the logical
        // identity that collection was built for. A row that was deactivated
        // by a concurrent activation can never be rekeyed.
        let active = self
            .db
            .read_active_vector_index_state()
            .await?
            .ok_or_else(|| {
                DomainError::invalid_argument(
                    "the deployment has no active vector index; a confirmed same-space transition \
                     cannot acknowledge it",
                )
            })?;
        let expected_fingerprint = vector_identity_fingerprint(
            existing.qdrant.url.trim(),
            existing.qdrant.collection_name.trim(),
            &existing_identity.base_url,
            &existing_identity.model,
            existing_identity.dimensions,
        );
        if active.fingerprint != expected_fingerprint
            || active.dimensions != existing_identity.dimensions
        {
            return Err(DomainError::invalid_argument(
                "the persisted vector identity does not match the stored embedding settings; a \
                 confirmed same-space transition cannot acknowledge it",
            )
            .into());
        }

        Ok(Some(PlannedAck {
            collection_name: active.collection_name,
            expected_fingerprint,
            expected_dimensions: existing_identity.dimensions,
            candidate_fingerprint: vector_identity_fingerprint(
                request.qdrant.url.trim(),
                collection_name,
                &candidate.base_url,
                &candidate.model,
                candidate.dimensions,
            ),
            embedding_base_url: candidate.base_url.clone(),
            embedding_model: candidate.model.clone(),
        }))
    }

    pub async fn test_s3_connection(
        &self,
        request: &crate::contracts::UpdateRuntimeS3Settings,
    ) -> Result<()> {
        // A probe never writes. A supplied key is used as given, and otherwise
        // the stored one is resolved through the store, which fails closed
        // rather than reporting no credential.
        let secret_key = match normalize_optional_string(request.secret_key.clone()) {
            Some(supplied) => supplied,
            None => self
                .s3_secrets
                .resolve()
                .await?
                .ok_or_else(|| {
                    DomainError::invalid_argument(
                        "runtime.file_library.s3.secret_key must not be empty",
                    )
                })
                .map_err(anyhow::Error::from)?,
        };
        let config = crate::config::S3StorageConfig {
            endpoint: request.endpoint.trim().to_string(),
            region: request.region.trim().to_string(),
            bucket: request.bucket.trim().to_string(),
            prefix: request.prefix.trim_matches('/').to_string(),
            path_style: request.path_style,
            access_key: request.access_key.trim().to_string(),
            secret_key,
        };
        crate::services::library::object_storage::LibraryObjectStorage::from_s3(&config)?
            .check()
            .await
    }

    pub async fn test_valkey_connection(
        &self,
        request: &crate::contracts::TestRuntimeValkeyRequest,
    ) -> Result<()> {
        let valkey_url = request.valkey_url.trim();
        if valkey_url.is_empty() {
            return Err(DomainError::invalid_argument(
                "runtime.scheduler.valkey_url must not be empty",
            )
            .into());
        }

        let client = redis::Client::open(valkey_url).map_err(|error| {
            DomainError::invalid_argument(format!("invalid runtime.scheduler.valkey_url: {error}"))
        })?;
        let mut connection = client.get_connection_manager().await.map_err(|error| {
            DomainError::internal(format!("failed to connect to Valkey: {error}"))
        })?;
        redis::cmd("PING")
            .query_async::<String>(&mut connection)
            .await
            .map_err(|error| DomainError::internal(format!("Valkey PING failed: {error}")))?;
        Ok(())
    }

    pub async fn get_docling_settings(&self) -> Result<DoclingSettingsResponse> {
        let Some(settings) = self.db.get_docling_settings().await? else {
            return Ok(unconfigured_docling_response());
        };
        let has = self.docling_secrets.is_present().await?;
        Ok(response_from_stored(
            DoclingSettingsSource::Database,
            true,
            settings,
            has,
        ))
    }

    pub async fn update_docling_settings(
        &self,
        request: &UpdateDoclingSettingsRequest,
    ) -> Result<DoclingSettingsResponse> {
        // An old client that omits the OCR preset or a toggle keeps the stored
        // selection, so the save reads the stored row before it validates and
        // rebuilds it. The effective OCR toggle decides whether a hidden blank
        // preset may pass through as an untouched field.
        let stored = self.db.get_docling_settings().await?;
        let do_ocr = effective_do_ocr(request, stored.as_ref());
        // An old API caller that omits the picture toggle keeps the stored
        // value, and a fresh installation starts disabled.
        let do_picture_description = request
            .do_picture_description
            .or_else(|| {
                stored
                    .as_ref()
                    .map(|settings| settings.do_picture_description)
            })
            .unwrap_or(false);
        let do_code_enrichment = effective_do_code_enrichment(request, stored.as_ref());
        let do_formula_enrichment = effective_do_formula_enrichment(request, stored.as_ref());
        settings_validate::docling_request(request, do_ocr, do_picture_description)?;
        let ocr_preset = resolved_ocr_preset(
            request,
            stored
                .as_ref()
                .and_then(|settings| settings.ocr_engine.as_deref()),
        );

        // A hidden section still stages an explicitly supplied key through the
        // shared secret lifecycle, but skips every VLM shape and runtime rule
        // that only an enabled configuration needs.
        let requested_vlm = request.vlm.as_ref();
        let requested_api_key = requested_vlm.and_then(|vlm| vlm.api_key.clone());
        let patch = if let Some(mode) = request.vlm_mode {
            docling_mode_vlm_patch(mode, requested_api_key)
        } else if do_picture_description {
            docling_vlm_patch(
                requested_api_key,
                requested_vlm
                    .and_then(|vlm| normalize_optional_string(vlm.openai_base_url.clone()))
                    .is_some(),
            )
        } else {
            docling_hidden_vlm_patch(requested_api_key)
        };
        let build_candidate = |api_key: Option<String>| {
            let mut candidate = docling_settings_from_request(
                request,
                api_key,
                &ocr_preset,
                do_ocr,
                do_picture_description,
                do_code_enrichment,
                do_formula_enrichment,
            );
            if !do_picture_description && let Some(stored) = stored.as_ref() {
                preserve_omitted_hidden_docling_vlm(request, &mut candidate, stored);
            }
            candidate
        };
        // The credential is opened only when the saved configuration can use
        // it. A disabled picture branch and a partial enrichment bundle fall
        // back to the remote default, so an unavailable secret must not block
        // that save; a genuine picture or complete-bundle use still reports it.
        let credential_used = docling_needs_vlm_credential(&build_candidate(None), true);
        let candidate = self
            .docling_secrets
            .stage_if_used(&patch, credential_used, build_candidate, |candidate| {
                // Picture description keeps its strict bundle validation.
                // Code and formula enrichment may fall back to the remote
                // model when a hidden legacy bundle is incomplete, so they
                // never block a save on that leftover configuration.
                validate_docling_vlm_shape_if_enabled(candidate, do_picture_description)
            })
            .await?;

        let settings = self.db.save_docling_settings(&candidate).await?;
        if let Some(observer) = &self.docling_settings_observer {
            observer();
        }
        let has = self.docling_secrets.is_present().await?;
        Ok(response_from_stored(
            DoclingSettingsSource::Database,
            true,
            settings,
            has,
        ))
    }

    /// The Docling runtime config, with the API key resolved through the store.
    ///
    /// The value is handed to the provider in memory and is never logged, put in
    /// a task payload, or returned by an API.
    pub async fn resolve_docling_config(&self) -> Result<Option<DoclingConfig>> {
        self.resolve_docling_config_for_input(true).await
    }

    /// The Docling runtime config for one input capability.
    ///
    /// An input that never carries VLM enrichment, such as XLSX, skips the
    /// provider credential entirely. Picture description keeps its existing
    /// behavior. Code and formula enrichment open the credential only when a
    /// complete legacy bundle could actually use it, so a partial leftover
    /// configuration falls back to the remote default without a secret read.
    pub async fn resolve_docling_config_for_input(
        &self,
        input_supports_vlm: bool,
    ) -> Result<Option<DoclingConfig>> {
        let Some(settings) = self.db.get_docling_settings().await? else {
            return Ok(None);
        };
        let api_key = if docling_needs_vlm_credential(&settings, input_supports_vlm) {
            self.docling_secrets.resolve().await?
        } else {
            None
        };
        Ok(Some(config_from_stored(settings, api_key)))
    }

    pub async fn get_search_settings(&self) -> Result<SearchSettingsResponse> {
        let settings = self
            .db
            .get_search_settings()
            .await?
            .unwrap_or_else(default_search_settings);
        // Presence only: a settings projection never opens the stored key.
        let has = self.search_secrets.is_present().await?;
        Ok(search_response_from_stored(settings, has))
    }

    pub async fn update_search_settings(
        &self,
        request: &CanonicalUpdateSearchSettingsRequest,
    ) -> Result<SearchSettingsResponse> {
        settings_validate::canonical_search_request(request)?;

        let candidate = self
            .search_secrets
            .stage(
                &request.api_key,
                |api_key| canonical_search_settings_from_request(request, api_key),
                settings_validate::stored_search_settings,
            )
            .await?;

        let settings = self.db.save_search_settings(&candidate).await?;
        let has = self.search_secrets.is_present().await?;
        Ok(search_response_from_stored(settings, has))
    }

    /// Legacy wire-compat entry: validates and maps through the legacy
    /// wrappers (which delegate to the canonical kernel) without behavior
    /// change.
    pub async fn update_search_settings_legacy(
        &self,
        request: &UpdateSearchSettingsRequest,
    ) -> Result<SearchSettingsResponse> {
        settings_validate::search_request(request)?;

        let canonical = CanonicalUpdateSearchSettingsRequest::from(request.clone());
        let candidate = self
            .search_secrets
            .stage(
                &canonical.api_key,
                |api_key| search_settings_from_request(request, api_key),
                settings_validate::stored_search_settings,
            )
            .await?;

        let settings = self.db.save_search_settings(&candidate).await?;
        let has = self.search_secrets.is_present().await?;
        Ok(search_response_from_stored(settings, has))
    }
}

/// Applies one authoritative refresh under the shared save lock and the shared
/// runtime transition.
async fn refresh_runtime_configuration_under_lock(
    save_lock: &Mutex<()>,
    transition: Option<&RuntimeEmbeddingTransition>,
    refresher: Option<&RuntimeConfigRefresher>,
) -> Result<ConfigRefreshOutcome> {
    let Some(transition) = transition else {
        return Ok(ConfigRefreshOutcome::Deferred);
    };
    let Some(refresher) = refresher else {
        return Ok(ConfigRefreshOutcome::Deferred);
    };
    // The same lock a settings save and a confirmed acknowledgement hold. Taking
    // it before the transition means a refresh and a save are strictly ordered,
    // and the refresh always reads the state that won that order.
    let _save = save_lock.lock().await;
    if !transition.begin() {
        return Ok(ConfigRefreshOutcome::Deferred);
    }
    let _hold = TransitionHold(transition.clone());
    refresher().await
}

/// Applies authoritative refreshes on notification until shutdown.
///
/// A deferred refresh releases both locks and retries with a bounded backoff,
/// always re-reading the committed row, so it never replays a captured older
/// configuration and never holds up a save for the lifetime of a rebuild.
async fn reconcile_runtime_refreshes(
    requested: &AtomicBool,
    notify: &tokio::sync::Notify,
    shutdown: &tokio_util::sync::CancellationToken,
    mut refresh: impl FnMut() -> Pin<Box<dyn Future<Output = Result<ConfigRefreshOutcome>> + Send>>,
) {
    let mut backoff = Duration::from_millis(25);
    loop {
        if shutdown.is_cancelled() {
            return;
        }
        if !requested.load(Ordering::Acquire) {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = notify.notified() => {}
            }
            continue;
        }
        // Cleared before the refresh, so a request that lands while it runs is
        // still pending and reloads the newer state afterwards.
        requested.store(false, Ordering::Release);
        match refresh().await {
            Ok(ConfigRefreshOutcome::Deferred) => {
                backoff = (backoff * 2).min(Duration::from_secs(2));
                tokio::select! {
                    _ = shutdown.cancelled() => return,
                    _ = tokio::time::sleep(backoff) => {}
                }
                requested.store(true, Ordering::Release);
            }
            Ok(_) | Err(_) => backoff = Duration::from_millis(25),
        }
    }
}

/// Whether a code credential patch leaves the stored value untouched.
///
/// `Keep` is the default, and a blank `Set` normalizes to `Keep` under the wire
/// contract. Neither needs the retained value, so a disabled configuration can
/// apply it without opening an unreadable row.
fn keeps_code_secret(patch: &SecretPatch) -> bool {
    match patch {
        SecretPatch::Keep => true,
        SecretPatch::Set(value) => value.trim().is_empty(),
        SecretPatch::Clear => false,
    }
}
