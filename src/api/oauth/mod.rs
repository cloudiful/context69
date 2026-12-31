mod clients;
mod grants;
mod tokens;

use super::{ApiState, auth::CurrentUser};
use axum::{
    Form, Json, Router,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
pub(crate) use grants::*;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub(crate) const SCOPES: [&str; 9] = [
    "memory:read",
    "memory:write",
    "memory:delete",
    "documents:read",
    "code:read",
    "sources:read",
    "library:read",
    "library:reprocess",
    "tasks:read",
];

pub(crate) struct Error(&'static str);
type Result<T> = std::result::Result<T, Error>;
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self.0 {
            "server_error" => StatusCode::INTERNAL_SERVER_ERROR,
            "disabled" => StatusCode::NOT_FOUND,
            "forbidden" => StatusCode::FORBIDDEN,
            "temporarily_unavailable" => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::BAD_REQUEST,
        };
        (status, Json(json!({"error":self.0}))).into_response()
    }
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(kind=?std::mem::discriminant(&e),"OAuth database operation failed");
        Self("server_error")
    }
}

pub(crate) fn issuer() -> Option<String> {
    let value = std::env::var("CONTEXT69_OAUTH_ISSUER").ok()?;
    let url = clients::callback(&value).ok()?;
    (url.path() == "/" && url.query().is_none()).then(|| url.origin().ascii_serialization())
}

fn configured() -> Result<String> {
    issuer().ok_or(Error("disabled"))
}
fn valid_resource(base: &str, resource: &str) -> bool {
    matches!(resource.strip_prefix(base), Some("/mcp" | "/mcp/oauth"))
}
fn digest(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(value.as_bytes()))
}
fn secret(prefix: &str, id: Uuid) -> String {
    format!(
        "{prefix}{id}.{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}
fn scopes(raw: &str) -> Result<Vec<String>> {
    let mut list = raw.split(' ').map(str::to_owned).collect::<Vec<_>>();
    if list.iter().any(|s| !SCOPES.contains(&s.as_str())) {
        return Err(Error("invalid_scope"));
    }
    list.sort();
    list.dedup();
    Ok(list)
}

pub(super) fn public_routes() -> Router<ApiState> {
    Router::new()
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/.well-known/oauth-protected-resource", get(resource))
        .route("/.well-known/oauth-protected-resource/mcp", get(resource))
        .route(
            "/.well-known/oauth-protected-resource/mcp/oauth",
            get(resource),
        )
        .route("/oauth/register", post(clients::register))
        .route("/oauth/authorize", get(authorize))
        .route("/oauth/token", post(tokens::exchange))
        .route("/oauth/revoke", post(tokens::revoke))
        .layer(DefaultBodyLimit::max(16384))
        .layer(axum::middleware::from_fn(no_store))
}
pub(super) fn browser_routes() -> Router<ApiState> {
    Router::new()
        .route(
            "/v1/auth/oauth/grants",
            get(list_oauth_grants).post(manage_oauth_grant),
        )
        .layer(DefaultBodyLimit::max(32768))
        .layer(axum::middleware::from_fn(no_store))
}
async fn no_store(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut res = next.run(req).await;
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    res
}
async fn metadata() -> Result<Json<Value>> {
    let base = configured()?;
    Ok(Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": SCOPES,
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true
    })))
}
async fn resource(uri: axum::http::Uri) -> Result<Json<Value>> {
    let base = configured()?;
    let path = if uri.path().ends_with("/mcp/oauth") {
        "/mcp/oauth"
    } else {
        "/mcp"
    };
    Ok(Json(
        json!({"resource":format!("{base}{path}"),"authorization_servers":[base],"scopes_supported":SCOPES,"bearer_methods_supported":["header"]}),
    ))
}

#[derive(Deserialize)]
struct Request {
    client_id: String,
    redirect_uri: String,
    response_type: String,
    scope: Option<String>,
    state: Option<String>,
    resource: String,
    code_challenge: String,
    code_challenge_method: String,
}

async fn authorize(State(state): State<ApiState>, Query(req): Query<Request>) -> Result<Redirect> {
    let base = configured()?;
    let client = clients::resolve(&state, &req.client_id).await?;
    clients::validate_redirect(&req.redirect_uri, &client.redirect_uris)?;
    if !valid_resource(&base, &req.resource) {
        return Err(Error("invalid_target"));
    }
    if req.response_type != "code"
        || req.code_challenge_method != "S256"
        || req.code_challenge.len() != 43
        || URL_SAFE_NO_PAD.decode(&req.code_challenge).is_err()
        || req.state.as_ref().is_some_and(|s| s.len() > 2048)
    {
        return Err(Error("invalid_request"));
    }
    let allowed = match req.scope {
        Some(raw) => scopes(&raw)?,
        None => SCOPES
            .into_iter()
            .filter(|name| !name.starts_with("memory:"))
            .map(str::to_owned)
            .collect(),
    };
    let id = Uuid::new_v4();
    let result = sqlx::query_file!(
        "src/sql/oauth/request.sql",
        id,
        req.client_id,
        client.client_name,
        req.redirect_uri,
        req.resource,
        req.code_challenge,
        req.state,
        &allowed
    )
    .execute(state.app.db.pool())
    .await?;
    if result.rows_affected() == 0 {
        return Err(Error("temporarily_unavailable"));
    }
    Ok(Redirect::to(&format!("{base}/authorize?request_id={id}")))
}

pub(crate) async fn authenticate(
    state: &ApiState,
    token: &str,
    resource: &str,
) -> Option<(i64, Vec<String>, Option<Vec<i64>>)> {
    let row = sqlx::query_file!("src/sql/oauth/access.sql", digest(token), resource)
        .fetch_optional(state.app.db.pool())
        .await
        .ok()??;
    Some((row.user_id, row.scopes, row.group_ids))
}
