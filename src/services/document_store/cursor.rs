use anyhow::Result;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use context69_contracts::DocumentQueryRequest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::domain_errors::DomainError;

use super::sorting::SortValue;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Cursor {
    pub(super) version: u8,
    pub(super) query_hash: String,
    pub(super) values: Vec<SortValue>,
    pub(super) document_id: i64,
}

pub(super) fn query_hash(request: &DocumentQueryRequest) -> Result<String> {
    let mut normalized = request.clone();
    normalized.cursor = None;
    let digest = Sha256::digest(serde_json::to_vec(&normalized)?);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(super) fn encode_cursor(cursor: &Cursor) -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(serde_json::to_vec(cursor)?))
}

pub(super) fn decode_cursor(value: Option<&str>, hash: &str) -> Result<Option<Cursor>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let cursor: Cursor = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| DomainError::invalid_argument("invalid cursor"))?,
    )?;
    if cursor.version != 2 || cursor.query_hash != hash {
        return Err(DomainError::invalid_argument("cursor does not match query").into());
    }
    Ok(Some(cursor))
}
