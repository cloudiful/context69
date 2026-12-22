use super::*;
use crate::api::{ApiState, oauth};
use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::collections::BTreeSet;

#[derive(Clone)]
pub(super) struct Permissions {
    names: Vec<String>,
    pub scopes: BTreeSet<PersonalAccessTokenScope>,
}
impl Permissions {
    fn new(names: Vec<String>) -> Self {
        let scopes = names
            .iter()
            .filter_map(|s| {
                Some(match s.as_str() {
                    "documents:read" | "code:read" => PersonalAccessTokenScope::Search,
                    "library:read" | "library:reprocess" => PersonalAccessTokenScope::Library,
                    "tasks:read" => PersonalAccessTokenScope::Workspace,
                    "sources:read" => PersonalAccessTokenScope::Sources,
                    _ => return None,
                })
            })
            .collect();
        Self { names, scopes }
    }
    pub fn allows(&self, name: &str) -> bool {
        self.names.iter().any(|s| s == name)
    }
    pub fn allows_tool(&self, tool: &str) -> bool {
        self.allows(match tool {
            "search_documents"
            | "get_document"
            | "get_documents"
            | "query_documents"
            | "get_document_by_external_id" => "documents:read",
            "get_code" | "search_code" => "code:read",
            "list_sources" => "sources:read",
            "query_library_files" => "library:read",
            "reprocess_library_files" => "library:reprocess",
            "get_task" => "tasks:read",
            _ => return false,
        })
    }
}

pub(super) async fn authenticate(
    State(state): State<ApiState>,
    mut req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_owned();
    let required = path == "/mcp/oauth";
    let Some(base) = oauth::issuer() else {
        if required {
            return StatusCode::NOT_FOUND.into_response();
        }
        return optional_auth_middleware(State(state), req, next).await;
    };
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, t)| t.trim());
    let presented = req.headers().contains_key(header::AUTHORIZATION);
    let challenge = || {
        let error = if presented {
            ", error=\"invalid_token\""
        } else {
            ""
        };
        let suffix = if required { "/mcp/oauth" } else { "/mcp" };
        (StatusCode::UNAUTHORIZED,[(header::WWW_AUTHENTICATE,format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource{suffix}\", scope=\"documents:read\"{error}"))]).into_response()
    };
    if let Some(token) = token.filter(|t| t.starts_with("c69oa_")) {
        let Some((user, names, groups)) =
            oauth::authenticate(&state, token, &format!("{base}{path}")).await
        else {
            return challenge();
        };
        req.extensions_mut().insert(McpAuthContext {
            user_id: Some(user),
            kind: None,
            telemetry_due: false,
            group_scope: Some(match groups {
                Some(group_ids) => TokenGroupScope::Groups { group_ids },
                None => TokenGroupScope::All,
            }),
            oauth: Some(Permissions::new(names)),
        });
        if required {
            *req.uri_mut() = axum::http::Uri::from_static("/mcp");
        }
        return next.run(req).await;
    }
    if required || (token.is_none() && !state.app.auth.anonymous_mcp_enabled()) {
        return challenge();
    }
    let unauthorized = challenge();
    let response = optional_auth_middleware(State(state), req, next).await;
    if response.status() == StatusCode::UNAUTHORIZED {
        unauthorized
    } else {
        response
    }
}
