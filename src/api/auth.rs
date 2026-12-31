use std::collections::BTreeSet;

use axum::{
    Json,
    extract::{FromRequestParts, State},
    http::{StatusCode, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use axum_login::AuthSession as AxumAuthSession;
use context69_http_support::AuthenticatedUser;
use uuid::Uuid;

use crate::{
    contracts::{ApiErrorResponse, PersonalAccessTokenScope},
    services::auth::{AuthService, AuthSession},
    services::personal_access_tokens::is_personal_access_token,
};

use super::ApiState;
pub(crate) mod handlers;
mod scopes;

pub(crate) use handlers::{login, logout, me};
pub(crate) use scopes::{
    require_admin_scope_middleware, require_library_scope_middleware,
    require_search_scope_middleware, require_settings_scope_middleware,
    require_sources_scope_middleware, require_workspace_scope_middleware,
};

#[derive(Clone)]
pub(crate) enum AuthKind {
    BrowserSession,
    PersonalAccessToken {
        token_id: Uuid,
        scopes: BTreeSet<PersonalAccessTokenScope>,
    },
}

pub(crate) type BrowserAuthSession = AxumAuthSession<AuthService>;

#[derive(Clone)]
pub(crate) struct AuthenticatedRequest {
    pub session: AuthSession,
    pub telemetry_due: bool,
    pub kind: AuthKind,
}

#[derive(Clone)]
pub(crate) struct RequestAuth(pub Option<AuthenticatedRequest>);

#[derive(Clone)]
pub(crate) struct CurrentUser(pub AuthSession);

impl<S> FromRequestParts<S> for CurrentUser
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let auth = parts
            .extensions
            .get::<RequestAuth>()
            .cloned()
            .unwrap_or(RequestAuth(None));
        match auth.0 {
            Some(authenticated) => Ok(Self(authenticated.session)),
            None => Err((
                StatusCode::UNAUTHORIZED,
                Json(ApiErrorResponse::new(
                    "unauthorized",
                    "missing authenticated session or personal access token".to_string(),
                )),
            )
                .into_response()),
        }
    }
}

pub(crate) async fn auth_middleware(
    State(state): State<ApiState>,
    mut request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    match resolve_request_auth(&state, request.headers(), request.extensions()).await {
        Ok(Some(authenticated)) => {
            apply_authenticated_auth(&mut request, authenticated);
            next.run(request).await
        }
        Ok(None) => unauthorized_response(
            "missing authenticated session or personal access token".to_string(),
        ),
        Err(message) => unauthorized_response(message),
    }
}

async fn resolve_request_auth(
    state: &ApiState,
    headers: &axum::http::HeaderMap,
    extensions: &axum::http::Extensions,
) -> Result<Option<AuthenticatedRequest>, String> {
    let bearer = extract_bearer_token(headers).map(|token| token.map(str::to_owned));
    let browser_session = match extensions.get::<BrowserAuthSession>() {
        Some(auth) => auth
            .user()
            .await
            .as_ref()
            .map(|principal| principal.0.clone()),
        None => None,
    };
    authenticate_request(state, bearer, browser_session).await
}

fn apply_authenticated_auth(
    request: &mut axum::http::Request<axum::body::Body>,
    authenticated: AuthenticatedRequest,
) {
    request
        .extensions_mut()
        .insert(authenticated_user(&authenticated.session));
    request
        .extensions_mut()
        .insert(RequestAuth(Some(authenticated)));
}

fn unauthorized_response(message: String) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(ApiErrorResponse::new("unauthorized", message)),
    )
        .into_response()
}

fn authenticated_user(session: &AuthSession) -> AuthenticatedUser {
    AuthenticatedUser {
        user_id: session.user.id,
        login_name: session.user.login_name.clone(),
        display_name: session.user.display_name.clone(),
        is_admin: session.user.is_admin,
        token_group_scope: session.token_group_scope.clone(),
    }
}

pub(crate) async fn forbid_personal_access_token_middleware(
    State(_state): State<ApiState>,
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    if let Some(RequestAuth(Some(AuthenticatedRequest {
        kind: AuthKind::PersonalAccessToken { .. },
        ..
    }))) = request.extensions().get::<RequestAuth>()
    {
        return (
            StatusCode::FORBIDDEN,
            Json(ApiErrorResponse::new(
                "forbidden",
                "personal access tokens cannot manage personal access tokens".to_string(),
            )),
        )
            .into_response();
    }

    next.run(request).await
}

pub(crate) async fn touch_personal_access_token_middleware(
    State(state): State<ApiState>,
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    let token_id = request
        .extensions()
        .get::<RequestAuth>()
        .and_then(|auth| match &auth.0 {
            Some(authenticated) => {
                usage_observation(&authenticated.kind, authenticated.telemetry_due)
            }
            None => None,
        });
    let response = next.run(request).await;
    if let Some(token_id) = token_id
        && records_successful_use(response.status())
    {
        state.app.personal_access_tokens.record_last_used(token_id);
    }
    response
}

/// Whether a completed request is evidence of a successful authorized use.
///
/// The observation is admitted only after the downstream handler finished, so
/// authentication, scope, and group/resource denials never advance last-used.
pub(crate) fn records_successful_use(status: StatusCode) -> bool {
    status.is_success()
}

/// The token whose usage an authenticated request observed.
///
/// Only a personal access token has one; a browser session records nothing.
fn personal_access_token_id(kind: &AuthKind) -> Option<Uuid> {
    match kind {
        AuthKind::PersonalAccessToken { token_id, .. } => Some(*token_id),
        AuthKind::BrowserSession => None,
    }
}

/// The token whose usage this request should record, when telemetry is due.
fn usage_observation(kind: &AuthKind, telemetry_due: bool) -> Option<Uuid> {
    if telemetry_due {
        personal_access_token_id(kind)
    } else {
        None
    }
}

pub(crate) fn extract_bearer_token(
    headers: &axum::http::HeaderMap,
) -> Result<Option<&str>, String> {
    let Some(value) = headers.get(header::AUTHORIZATION) else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| "invalid authorization header".to_string())?;
    let Some(token) = value.strip_prefix("Bearer ") else {
        return Err("authorization header must use Bearer".to_string());
    };
    let token = token.trim();
    if token.is_empty() {
        return Err("bearer token must not be empty".to_string());
    }
    Ok(Some(token))
}

async fn authenticate_request(
    state: &ApiState,
    bearer: Result<Option<String>, String>,
    browser_session: Option<AuthSession>,
) -> Result<Option<AuthenticatedRequest>, String> {
    if let Some(token) = bearer? {
        if !is_personal_access_token(&token) {
            return Err("bearer token must be a personal access token".to_string());
        }
        let verified = state
            .app
            .personal_access_tokens
            .verify(&token)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(Some(AuthenticatedRequest {
            session: verified.session,
            telemetry_due: verified.telemetry_due,
            kind: AuthKind::PersonalAccessToken {
                token_id: verified.token_id,
                scopes: verified.scopes,
            },
        }));
    }
    Ok(browser_session.map(|session| AuthenticatedRequest {
        session,
        telemetry_due: false,
        kind: AuthKind::BrowserSession,
    }))
}
