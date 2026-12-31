//! The effective configuration of the optional embedding channels.
//!
//! The code and image channels store sparse overrides: an absent field means
//! "inherit the document embedding value". This module is the one place that
//! turns those overrides plus the document configuration into the values a
//! provider actually runs with, so the save, the startup hydration, the
//! deferred refresh, and the probe can never drift apart.
//!
//! Two rules shape the resolution:
//!
//! * a field inherits independently, and the query model has its own order —
//!   an explicit channel query model wins, then the document query model, and
//!   finally the effective channel model;
//! * a credential never leaves its origin — the channel's own credential is
//!   used first, and the document credential is used only when the effective
//!   endpoint is the document origin.

use crate::contracts::settings::{SecretPatch, UpdateRuntimeEmbeddingSettings};
use crate::db::{
    StoredRuntimeCodeEmbeddingSettings, StoredRuntimeEmbeddingSettings,
    StoredRuntimeImageEmbeddingSettings,
};
use crate::support::normalize::normalize_optional_string;

/// The default physical collection image vectors live in.
///
/// An image channel that inherits its collection name resolves to this
/// collection, so an enabled image channel always has a usable destination that
/// is neither the document nor the code collection.
pub const DEFAULT_IMAGE_COLLECTION_NAME: &str =
    crate::contracts::settings::DEFAULT_IMAGE_COLLECTION_NAME;

/// The document embedding configuration an optional channel inherits from.
#[derive(Debug, Clone, Default)]
pub struct DocumentEmbeddingSource {
    pub base_url: String,
    pub model: String,
    /// The model queries are embedded with. Absent means the document model
    /// embeds queries too.
    pub query_model: Option<String>,
    pub dimensions: u64,
    pub timeout_secs: u64,
    /// The document credential resolved for this process. It is an in-memory
    /// value, never a persisted one.
    pub api_key: Option<String>,
}

impl DocumentEmbeddingSource {
    /// The source the stored document settings describe.
    pub fn from_stored(stored: &StoredRuntimeEmbeddingSettings) -> Self {
        Self {
            base_url: stored.base_url.trim().to_string(),
            model: stored.model.trim().to_string(),
            query_model: stored
                .query_model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(str::to_string),
            dimensions: stored.dimensions as u64,
            timeout_secs: stored.timeout_secs,
            api_key: stored.api_key.clone(),
        }
    }

    /// The source the document block of the request describes.
    ///
    /// A save resolves against the candidate of the same request, never against
    /// the stale persisted row, so the channel and the document it inherits
    /// from are always the ones the save installs together.
    pub fn from_update(request: &UpdateRuntimeEmbeddingSettings, api_key: Option<String>) -> Self {
        Self {
            base_url: request.base_url.trim().to_string(),
            model: request.model.trim().to_string(),
            query_model: request
                .query_model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(str::to_string),
            dimensions: request.dimensions as u64,
            timeout_secs: request.timeout_secs,
            api_key,
        }
    }
}

/// The values one optional channel actually runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveCodeSettings {
    pub base_url: String,
    pub model: String,
    /// The model queries are embedded with.
    pub query_model: Option<String>,
    pub dimensions: u64,
    pub timeout_secs: u64,
}

/// The values the image channel actually runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveImageSettings {
    pub base_url: String,
    pub model: String,
    /// The model queries are embedded with.
    pub query_model: Option<String>,
    pub dimensions: u64,
    pub timeout_secs: u64,
    /// The independent physical collection image vectors live in.
    pub collection_name: String,
}

/// The credential one optional channel runs with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChannelCredential {
    /// The credential in effect.
    pub api_key: Option<String>,
    /// Whether that credential is the inherited document one.
    pub inherits_document: bool,
}

/// The origin of one endpoint: scheme, host, and effective port.
///
/// Only these three parts decide whether a credential may travel between two
/// endpoints, so a path prefix, a query, or a trailing slash never changes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

/// The canonical origin of one endpoint.
///
/// The URL is parsed with the established URL parser, so the scheme and the
/// host are normalized the way a provider sees them and the default port of a
/// scheme is the effective one.
pub fn origin_of(base_url: &str) -> Option<Origin> {
    let parsed = reqwest::Url::parse(base_url.trim()).ok()?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some(Origin { scheme, host, port })
}

/// Whether two endpoints share one origin.
pub fn same_origin(left: &str, right: &str) -> bool {
    match (origin_of(left), origin_of(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// The effective code configuration of one stored override set.
///
/// The fields inherit independently. The query model has its own order: an
/// explicit channel query model wins, then the document query model, and
/// finally the effective channel model — so an explicit channel model without
/// an explicit document query model embeds queries with that model.
///
/// `None` means the configuration cannot be completed: an enabled channel
/// needs a document configuration to inherit from, or overrides of its own.
pub fn resolve_code_settings(
    overrides: &StoredRuntimeCodeEmbeddingSettings,
    document: Option<&DocumentEmbeddingSource>,
) -> Option<EffectiveCodeSettings> {
    let base_url = resolve_text(
        overrides.base_url.as_deref(),
        document.map(|document| document.base_url.as_str()),
    )?;
    let model = resolve_text(
        overrides.model.as_deref(),
        document.map(|document| document.model.as_str()),
    )?;
    let dimensions = overrides
        .dimensions
        .filter(|dimensions| *dimensions > 0)
        .or_else(|| document.map(|document| document.dimensions))?;
    let timeout_secs = overrides
        .timeout_secs
        .filter(|timeout| *timeout > 0)
        .or_else(|| document.map(|document| document.timeout_secs))?;
    let query_model = resolve_text(
        overrides.query_model.as_deref(),
        document.and_then(|document| document.query_model.as_deref()),
    )
    .unwrap_or_else(|| model.clone());
    Some(EffectiveCodeSettings {
        base_url,
        model,
        query_model: Some(query_model),
        dimensions,
        timeout_secs,
    })
}

/// The effective image configuration of one stored override set.
///
/// The image channel inherits exactly like the code channel, and its collection
/// name resolves to the default image collection when it is absent.
pub fn resolve_image_settings(
    overrides: &StoredRuntimeImageEmbeddingSettings,
    document: Option<&DocumentEmbeddingSource>,
) -> Option<EffectiveImageSettings> {
    let base_url = resolve_text(
        overrides.base_url.as_deref(),
        document.map(|document| document.base_url.as_str()),
    )?;
    let model = resolve_text(
        overrides.model.as_deref(),
        document.map(|document| document.model.as_str()),
    )?;
    let dimensions = overrides
        .dimensions
        .filter(|dimensions| *dimensions > 0)
        .or_else(|| document.map(|document| document.dimensions))?;
    let timeout_secs = overrides
        .timeout_secs
        .filter(|timeout| *timeout > 0)
        .or_else(|| document.map(|document| document.timeout_secs))?;
    let query_model = resolve_text(
        overrides.query_model.as_deref(),
        document.and_then(|document| document.query_model.as_deref()),
    )
    .unwrap_or_else(|| model.clone());
    let collection_name = override_text(overrides.collection_name.as_deref())
        .map(str::to_string)
        .unwrap_or_else(|| DEFAULT_IMAGE_COLLECTION_NAME.to_string());
    Some(EffectiveImageSettings {
        base_url,
        model,
        query_model: Some(query_model),
        dimensions,
        timeout_secs,
        collection_name,
    })
}

/// The values one document probe actually exercises.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveDocumentSettings {
    pub base_url: String,
    pub model: String,
    /// The model queries are embedded with. Absent means the document model
    /// embeds queries too, exactly like the stored row after a blank clear.
    pub query_model: Option<String>,
    pub dimensions: u64,
    pub timeout_secs: u64,
}

/// The effective configuration of the unsaved document draft a probe submits.
///
/// The document block is complete on its own, so the submitted request is the
/// whole candidate a save would persist: nothing inherits, and in particular a
/// cleared query model stays absent instead of resolving a stale persisted
/// alias. The persisted row contributes only the credential origin of the
/// probe, never a value under test.
///
/// `None` means the draft is not a complete document configuration; a save of
/// the same draft could not run with it either.
pub fn resolve_document_probe(
    request: &crate::contracts::settings::TestRuntimeEmbeddingRequest,
) -> Option<EffectiveDocumentSettings> {
    Some(EffectiveDocumentSettings {
        base_url: probe_text(request.base_url.as_deref())?,
        model: probe_text(request.model.as_deref())?,
        dimensions: request
            .dimensions
            .filter(|dimensions| *dimensions > 0)
            .map(|dimensions| dimensions as u64)?,
        timeout_secs: request.timeout_secs.filter(|timeout| *timeout > 0)?,
        query_model: probe_text(request.query_model.as_deref()),
    })
}

/// The key a probe may use for its own purpose.
///
/// The key intent owns the decision, exactly as it owns the save: a pending
/// clear (`Inherited`) tests the credential that is in effect after the clear,
/// so a replacement key the same draft still carries is discarded. Only the
/// `Stored` intent uses a supplied key, and a blank one is absent.
pub fn submitted_probe_key(
    intent: crate::contracts::settings::TestRuntimeEmbeddingKeyIntent,
    supplied: Option<&str>,
) -> Option<String> {
    if intent != crate::contracts::settings::TestRuntimeEmbeddingKeyIntent::Stored {
        return None;
    }
    normalize_optional_string(supplied.map(str::to_string))
}

/// The credential one optional channel runs with.
///
/// The channel's own credential wins. The document credential is used only when
/// the effective endpoint is the document origin, so a stored credential never
/// travels to an endpoint it was not issued for. An endpoint without a
/// credential stays usable: anonymous providers are supported.
pub fn channel_credential(
    own_key: Option<String>,
    effective_base_url: &str,
    document: Option<&DocumentEmbeddingSource>,
) -> ChannelCredential {
    if let Some(own_key) = own_key {
        return ChannelCredential {
            api_key: Some(own_key),
            inherits_document: false,
        };
    }
    let Some(document) = document else {
        return ChannelCredential::default();
    };
    if !same_origin(effective_base_url, &document.base_url) {
        return ChannelCredential::default();
    }
    match document.api_key.clone() {
        Some(api_key) => ChannelCredential {
            api_key: Some(api_key),
            inherits_document: true,
        },
        None => ChannelCredential::default(),
    }
}

/// Whether the credential in effect is the inherited document credential.
///
/// The channel's own credential wins, so an own credential never reports an
/// inheritance. Without one, the document credential is in effect exactly when
/// the effective endpoint is the document origin and the document credential
/// exists.
pub fn inherits_document_credential(
    has_own_key: bool,
    has_document_key: bool,
    effective_base_url: &str,
    document_base_url: &str,
) -> bool {
    !has_own_key && has_document_key && same_origin(effective_base_url, document_base_url)
}

/// Whether a probe may use the stored own-purpose credential at its target.
///
/// A stored secret only travels to the endpoint it was configured for. A
/// channel that stores its own endpoint has that endpoint as its origin; a
/// channel that inherits its endpoint was configured for the persisted document
/// endpoint, so that is the only origin the stored credential may reach. A
/// caller-supplied document draft never widens this boundary.
pub fn stored_purpose_credential_applies(
    stored_channel_endpoint: Option<&str>,
    stored_document_origin: Option<&Origin>,
    target: Option<&Origin>,
) -> bool {
    let Some(target) = target else {
        return false;
    };
    let origin = match stored_channel_endpoint {
        Some(base_url) => origin_of(base_url),
        None => stored_document_origin.cloned(),
    };
    origin.as_ref() == Some(target)
}

/// The document credential a probe inherits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InheritedCredential {
    /// The credential the operator entered in the unsaved document draft.
    Draft(String),
    /// The stored document credential, used at its persisted origin.
    Stored,
    /// No credential applies.
    None,
}

/// Resolve the document credential a probe inherits.
///
/// Only the persisted document origin can authorize the stored document
/// credential: a caller-supplied document draft decides where a *submitted*
/// key travels, never where a stored secret travels. The draft endpoint is the
/// candidate a save would install, so the stored credential applies only when
/// the endpoint under test is the persisted *and* the candidate document origin
/// — otherwise a save would resolve no inherited credential for that channel. A
/// submitted draft key is used only at the document draft origin, which is
/// exactly the endpoint the same save would install it for; a cleared or blank
/// draft credential leaves no credential in effect.
pub fn inherited_credential(
    document_key: &SecretPatch,
    target: Option<&Origin>,
    draft_document_origin: Option<&Origin>,
    stored_document_origin: Option<&Origin>,
) -> InheritedCredential {
    match document_key {
        SecretPatch::Clear => InheritedCredential::None,
        SecretPatch::Set(value) => match normalize_optional_string(Some(value.clone())) {
            Some(key) if draft_document_origin.is_some() && draft_document_origin == target => {
                InheritedCredential::Draft(key)
            }
            _ => InheritedCredential::None,
        },
        SecretPatch::Keep => {
            let stored_applies =
                stored_document_origin.is_some() && stored_document_origin == target;
            let candidate_applies =
                draft_document_origin.is_some() && draft_document_origin == target;
            if !stored_applies || !candidate_applies {
                return InheritedCredential::None;
            }
            InheritedCredential::Stored
        }
    }
}

/// Where a channel probe takes its credential from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelCredentialChoice {
    /// The stored own-purpose credential, at the origin it was configured for.
    StoredPurpose,
    /// A stored own-purpose credential exists but cannot reach the endpoint
    /// under test.
    ///
    /// No other credential may stand in for it: the save keeps the own key and
    /// installs it at the candidate endpoint, so the probe reports the mismatch
    /// instead of succeeding with a credential that save never installs.
    UnreachableOwnCredential,
    /// The inherited document credential.
    Document(InheritedCredential),
}

/// The inputs one channel credential decision depends on.
pub struct ChannelCredentialInput<'a> {
    /// Whether the selected purpose stores a credential of its own.
    pub own_key_present: bool,
    /// The stored channel endpoint override, if the channel stores one.
    pub stored_channel_endpoint: Option<&'a str>,
    /// The origin of the persisted document endpoint.
    pub stored_document_origin: Option<&'a Origin>,
    /// The origin the probe actually exercises.
    pub target: Option<&'a Origin>,
    /// The document credential intent of the unsaved document draft.
    pub document_key: &'a SecretPatch,
    /// The origin of the unsaved document draft.
    pub draft_document_origin: Option<&'a Origin>,
}

/// Resolve which credential a channel probe uses.
///
/// The stored own-purpose credential has precedence, exactly as it does on
/// save. When it exists but its configured origin is not the endpoint under
/// test, the probe reports the mismatch: falling back to the document credential
/// would report success for a credential the save never installs.
pub fn channel_credential_choice(input: ChannelCredentialInput<'_>) -> ChannelCredentialChoice {
    if input.own_key_present {
        if stored_purpose_credential_applies(
            input.stored_channel_endpoint,
            input.stored_document_origin,
            input.target,
        ) {
            return ChannelCredentialChoice::StoredPurpose;
        }
        return ChannelCredentialChoice::UnreachableOwnCredential;
    }
    ChannelCredentialChoice::Document(inherited_credential(
        input.document_key,
        input.target,
        input.draft_document_origin,
        input.stored_document_origin,
    ))
}

/// The code overrides a probe carries.
///
/// The probe resolves the same sparse fields a save stores, so the values it
/// exercises are the ones a save would install.
pub fn code_overrides_from_probe(
    request: &crate::contracts::settings::TestRuntimeEmbeddingRequest,
) -> StoredRuntimeCodeEmbeddingSettings {
    StoredRuntimeCodeEmbeddingSettings {
        enabled: true,
        base_url: probe_text(request.base_url.as_deref()),
        model: probe_text(request.model.as_deref()),
        query_model: probe_text(request.query_model.as_deref()),
        dimensions: request.dimensions.map(|dimensions| dimensions as u64),
        timeout_secs: request.timeout_secs,
        api_key: None,
    }
}

/// The image overrides a probe carries.
pub fn image_overrides_from_probe(
    request: &crate::contracts::settings::TestRuntimeEmbeddingRequest,
) -> StoredRuntimeImageEmbeddingSettings {
    StoredRuntimeImageEmbeddingSettings {
        enabled: true,
        base_url: probe_text(request.base_url.as_deref()),
        collection_name: None,
        model: probe_text(request.model.as_deref()),
        query_model: probe_text(request.query_model.as_deref()),
        dimensions: request.dimensions.map(|dimensions| dimensions as u64),
        timeout_secs: request.timeout_secs,
        api_key: None,
    }
}

/// A probe value that is present.
fn probe_text(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// A stored override value that is present.
///
/// A blank value is absent: it inherits rather than overriding with nothing.
fn override_text(value: Option<&str>) -> Option<&str> {
    let trimmed = value?.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// The value one field resolves to: the override when it is present, and the
/// document value otherwise.
fn resolve_text(override_value: Option<&str>, document_value: Option<&str>) -> Option<String> {
    override_text(override_value)
        .or_else(|| override_text(document_value))
        .map(str::to_string)
}
