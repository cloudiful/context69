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
pub(super) fn memory_scope(tool: &str) -> Option<PersonalAccessTokenScope> {
    Some(match tool {
        "get_memory" | "list_memories" | "recall" => PersonalAccessTokenScope::MemoryRead,
        "remember" | "update_memory" => PersonalAccessTokenScope::MemoryWrite,
        "forget" => PersonalAccessTokenScope::MemoryDelete,
        _ => return None,
    })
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
                    "memory:read" => PersonalAccessTokenScope::MemoryRead,
                    "memory:write" => PersonalAccessTokenScope::MemoryWrite,
                    "memory:delete" => PersonalAccessTokenScope::MemoryDelete,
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
    let path = match req.uri().path() {
        "/mcp" => "/mcp",
        "/mcp/oauth" => "/mcp/oauth",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let base = oauth::issuer();
    if path == "/mcp/oauth" && base.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, t)| t.trim())
        .filter(|t| !t.is_empty());
    let presented = req.headers().contains_key(header::AUTHORIZATION);
    let challenge = || {
        let error = if presented {
            ", error=\"invalid_token\""
        } else {
            ""
        };
        let value = match &base {
            Some(base) => format!(
                "Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource{path}\"{error}"
            ),
            None => format!("Bearer realm=\"context69\"{error}"),
        };
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, value)],
        )
            .into_response()
    };
    let Some(token) = token else {
        return challenge();
    };
    if token.starts_with("c69oa_") {
        let Some(base) = &base else {
            return challenge();
        };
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
        if path == "/mcp/oauth" {
            *req.uri_mut() = axum::http::Uri::from_static("/mcp");
        }
        return next.run(req).await;
    }
    if path == "/mcp/oauth" {
        return challenge();
    }
    let Ok(auth) = McpAuthContext::from_pat(&state.app, token).await else {
        return challenge();
    };
    req.extensions_mut().insert(auth);
    next.run(req).await
}
