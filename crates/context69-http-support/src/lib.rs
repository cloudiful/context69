use anyhow::Error;
use axum::{
    Json,
    extract::FromRequestParts,
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use context69_contracts_core::common::ApiErrorResponse;
use context69_contracts_core::errors::ApiErrorCode;

pub use context69_contracts_core::errors::DomainError;

#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    pub user_id: i64,
    pub login_name: String,
    pub display_name: String,
    pub is_admin: bool,
    /// Set only while the request authenticated with a restricted token.
    pub token_group_scope: Option<context69_contracts_core::TokenGroupScope>,
}

#[derive(Debug, Clone)]
pub struct CurrentUser(pub AuthenticatedUser);

impl<S> FromRequestParts<S> for CurrentUser
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<AuthenticatedUser>()
            .cloned()
            .map(Self)
            .ok_or_else(|| json_error_response(StatusCode::UNAUTHORIZED, "missing bearer token"))
    }
}

/// Canonical typed domain error taxonomy shared by HTTP mappers and service
/// producers. The enum itself lives in `context69-contracts` so the
/// independent `context69-search` and `context69-translation` crates can
/// construct it without depending on HTTP types; this crate re-exports it
/// and owns the HTTP status mapping. Mappers must classify via
/// [`find_domain_error`] downcast through `anyhow` chains and never via
/// message substrings. Failures without a typed category map to `internal`.
///
/// HTTP status for one typed [`DomainError`].
pub fn domain_status(error: &DomainError) -> StatusCode {
    status_for_code(error.code())
}

/// Find the first typed [`DomainError`] in an `anyhow` error, including when
/// the typed variant is used as an outer `context()` layer.
///
/// `anyhow`'s `chain()` does not surface a `DomainError` supplied as outer
/// context (e.g. `Err(plain).context(DomainError)` or
/// `None::<()>.context(DomainError)`), while `Error::downcast_ref` does.
/// Check the outer value first, then fall back to the chain so custom source
/// wrappers (e.g. retry-budget errors carrying a typed source) stay visible.
pub fn find_domain_error(error: &Error) -> Option<&DomainError> {
    if let Some(typed) = error.downcast_ref::<DomainError>() {
        return Some(typed);
    }
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<DomainError>())
}

/// Typed status for an error: the inner [`DomainError`] status when present,
/// otherwise 500 internal. Never inspects message text.
pub fn status_for_error(error: &Error) -> StatusCode {
    find_domain_error(error)
        .map(domain_status)
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

/// Typed code for an error: the inner [`DomainError`] code when present,
/// otherwise `internal`.
pub fn code_for_error(error: &Error) -> ApiErrorCode {
    find_domain_error(error)
        .map(DomainError::code)
        .unwrap_or(ApiErrorCode::Internal)
}

pub fn json_error_response(status: StatusCode, error: impl Into<String>) -> Response {
    let code = ApiErrorCode::code_for_status(status.as_u16());
    let body = context69_contracts_core::errors::CanonicalApiErrorResponse::new(code, error.into());
    let legacy: ApiErrorResponse = body.into();
    (status, Json(legacy)).into_response()
}

fn typed_response(error: Error) -> Response {
    let message = error.to_string();
    let code = code_for_error(&error);
    json_error_for_code(code, message)
}

pub fn internal_error_response(error: Error) -> Response {
    typed_response(error)
}

pub fn map_settings_error(error: Error) -> Response {
    typed_response(error)
}

pub fn map_search_service_error(error: Error) -> Response {
    typed_response(error)
}

pub fn map_document_lookup_error(error: Error) -> Response {
    typed_response(error)
}

/// Typed status for an error that already carries a [`DomainError`].
/// Returns the typed status when a [`DomainError`] is present, otherwise
/// `None` so callers fall back to internal. Takes the full error to support
/// nested `anyhow` contexts.
pub fn typed_status_for_error(error: &Error) -> Option<StatusCode> {
    find_domain_error(error).map(domain_status)
}

/// True when the error chain carries a typed not-found error.
pub fn is_not_found_error(error: &Error) -> bool {
    matches!(find_domain_error(error), Some(DomainError::NotFound(_)))
}

/// True when the error chain carries a typed invalid-argument error.
pub fn is_invalid_argument_error(error: &Error) -> bool {
    matches!(
        find_domain_error(error),
        Some(DomainError::InvalidArgument(_))
    )
}

pub fn error_code_for_status(status: StatusCode) -> context69_contracts_core::errors::ApiErrorCode {
    context69_contracts_core::errors::ApiErrorCode::code_for_status(status.as_u16())
}

pub fn status_for_code(code: context69_contracts_core::errors::ApiErrorCode) -> StatusCode {
    StatusCode::from_u16(code.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

pub fn json_error_for_code(
    code: context69_contracts_core::errors::ApiErrorCode,
    message: impl Into<String>,
) -> Response {
    let status = status_for_code(code);
    let body =
        context69_contracts_core::errors::CanonicalApiErrorResponse::new(code, message.into());
    let legacy: ApiErrorResponse = body.into();
    (status, Json(legacy)).into_response()
}

/// Canonical offset validation that preserves the shared-kernel message while
/// returning a typed [`DomainError::InvalidArgument`] for mapper classification.
pub fn validate_canonical_offset(page: u32, page_size: u32) -> anyhow::Result<()> {
    context69_contracts_core::pagination::OffsetPageQuery { page, page_size }
        .validate()
        .map_err(|error| DomainError::invalid_argument(error.to_string()))?;
    Ok(())
}

/// Canonical cursor-limit validation returning typed invalid-argument errors.
pub fn validate_cursor_limit(limit: u32) -> anyhow::Result<()> {
    context69_contracts_core::pagination::CursorPageQuery {
        limit,
        cursor: None,
    }
    .validate()
    .map_err(|error| DomainError::invalid_argument(error.to_string()))?;
    Ok(())
}
