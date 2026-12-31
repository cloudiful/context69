//! The store key one source connection's database URL is sealed under.
//!
//! This is the one place that mapping exists. Every writer *and* the
//! reversible-secret backfill resolve a connection's key through it, so a backfilled
//! connection can only ever land on the key the application would have written.

use anyhow::Result;
use uuid::Uuid;

use crate::services::{
    secret_store::{SecretKeyName, SecretPurpose, key_names},
    settings::secrets::secret_error,
};

/// The store key one source connection's database URL is sealed under.
///
/// The connection name never forms a key: it is user-chosen, renameable, and reusable
/// after a delete, so a value written under one could later be served to a different
/// connection. The stable `connection_key` is the identity the store row belongs to,
/// so the same connection always resolves the same key.
///
/// # Errors
///
/// [`SecretStoreError::InvalidKeyName`], reported with its owning purpose, when the
/// identity cannot form a key name. A caller-supplied record that could not be
/// embedded is refused here, before any storage is touched.
pub(crate) fn source_connection_database_url_key(connection_key: Uuid) -> Result<SecretKeyName> {
    SecretKeyName::with_prefix(
        key_names::SOURCE_CONNECTION_DATABASE_URL_PREFIX,
        &connection_key.to_string(),
    )
    .map_err(|error| secret_error(SecretPurpose::SourceConnectionDatabaseUrl, error))
}
