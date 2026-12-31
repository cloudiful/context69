use axum::{Json, http::StatusCode, response::IntoResponse};
use context69_contracts::ApiErrorCode;

use crate::contracts::ApiErrorResponse;
use crate::domain_errors::status_for_error;

pub(crate) fn error_response(status: StatusCode, message: String) -> ApiErrorResponse {
    let code = ApiErrorCode::code_for_status(status.as_u16());
    let canonical = context69_contracts::CanonicalApiErrorResponse::new(code, message);
    canonical.into()
}

fn json_response(status: StatusCode, message: String) -> axum::response::Response {
    (status, Json(error_response(status, message))).into_response()
}

fn typed_response(error: anyhow::Error) -> axum::response::Response {
    let message = error.to_string();
    let status = status_for_error(&error);
    json_response(status, message)
}

pub(crate) fn internal_error_response(error: anyhow::Error) -> axum::response::Response {
    typed_response(error)
}

pub(crate) fn source_management_error_response(error: anyhow::Error) -> axum::response::Response {
    typed_response(error)
}

pub(crate) fn library_management_error_response(error: anyhow::Error) -> axum::response::Response {
    typed_response(error)
}

pub(crate) fn admin_user_error_response(error: anyhow::Error) -> axum::response::Response {
    typed_response(error)
}

pub(crate) fn task_error(error: anyhow::Error) -> axum::response::Response {
    typed_response(error)
}

pub(crate) fn group_access_error_response(error: anyhow::Error) -> axum::response::Response {
    typed_response(error)
}

pub(crate) fn task_maintenance_error_response(error: anyhow::Error) -> axum::response::Response {
    typed_response(error)
}

#[derive(Debug, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct SourceKeyQuery {
    pub(crate) source_key: String,
}
