//! Request-scoped group authorization for personal access tokens.
//!
//! A restricted token may use only the exact group ids it names, intersected
//! with the owner's current access. Unrestricted tokens and browser sessions
//! keep the historical behavior.

use anyhow::Result;

use crate::contracts::{PersonalAccessTokenScope as Scope, TokenGroupScope};
use crate::domain_errors::DomainError;

#[derive(Clone, Copy)]
pub(crate) struct McpPermission {
    pub name: &'static str,
    pub scope: Scope,
    tools: &'static [&'static str],
}

impl McpPermission {
    const fn new(name: &'static str, scope: Scope, tools: &'static [&'static str]) -> Self {
        Self { name, scope, tools }
    }

    pub fn for_tool(tool: &str) -> Option<Self> {
        MCP_PERMISSIONS
            .into_iter()
            .find(|p| p.tools.contains(&tool))
    }

    pub fn named(name: &str) -> Option<Self> {
        MCP_PERMISSIONS.into_iter().find(|p| p.name == name)
    }

    pub fn memory(self) -> bool {
        memory_scope(self.scope)
    }
}

pub(crate) const MCP_PERMISSIONS: [McpPermission; 9] = [
    McpPermission::new(
        "memory:read",
        Scope::MemoryRead,
        &["get_memory", "list_memories", "recall"],
    ),
    McpPermission::new(
        "memory:write",
        Scope::MemoryWrite,
        &["remember", "update_memory"],
    ),
    McpPermission::new("memory:delete", Scope::MemoryDelete, &["forget"]),
    McpPermission::new(
        "documents:read",
        Scope::Search,
        &[
            "search_documents",
            "get_document",
            "get_documents",
            "query_documents",
            "get_document_by_external_id",
        ],
    ),
    McpPermission::new("code:read", Scope::Search, &["get_code", "search_code"]),
    McpPermission::new("sources:read", Scope::Sources, &["list_sources"]),
    McpPermission::new("library:read", Scope::Library, &["query_library_files"]),
    McpPermission::new(
        "library:reprocess",
        Scope::Library,
        &["reprocess_library_files"],
    ),
    McpPermission::new("tasks:read", Scope::Workspace, &["get_task"]),
];

fn memory_scope(scope: Scope) -> bool {
    matches!(
        scope,
        Scope::MemoryRead | Scope::MemoryWrite | Scope::MemoryDelete
    )
}

pub(crate) fn pat_requires_unrestricted(scope: Scope) -> bool {
    matches!(scope, Scope::Settings | Scope::Admin) || memory_scope(scope)
}

pub(crate) fn oauth_requires_unrestricted(name: &str) -> bool {
    name.starts_with("memory:")
        || McpPermission::named(name).is_some_and(|p| p.scope == Scope::Sources)
}

pub(crate) fn group_restricted(scope: Option<&TokenGroupScope>) -> bool {
    matches!(scope, Some(TokenGroupScope::Groups { .. }))
}

/// Whether a request carrying `scope` may use `group_id`.
pub fn group_allowed(scope: Option<&TokenGroupScope>, group_id: i64) -> bool {
    scope.is_none_or(|scope| scope.allows(group_id))
}

/// Refuse a group that the token's group range does not name.
pub fn require_group_allowed(scope: Option<&TokenGroupScope>, group_id: i64) -> Result<()> {
    if group_allowed(scope, group_id) {
        Ok(())
    } else {
        Err(DomainError::forbidden("insufficient permissions for group").into())
    }
}

/// Refuse a global operation that cannot be constrained to a group range.
///
/// A group-restricted token is never allowed to fall back to a global listing,
/// directory, or configuration surface.
pub fn require_unrestricted(scope: Option<&TokenGroupScope>) -> Result<()> {
    if group_restricted(scope) {
        return Err(DomainError::forbidden(
            "this endpoint is not available to a group-restricted personal access token",
        )
        .into());
    }
    Ok(())
}
