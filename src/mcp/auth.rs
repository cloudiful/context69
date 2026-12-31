use super::{Context69McpServer, internal_error, library};
use crate::{
    api::AuthKind,
    authorization::McpPermission,
    contracts::{PersonalAccessTokenScope, TokenGroupScope},
    domain::AccessScope,
    services::app::Context69App,
};
use anyhow::Result;
use rmcp::{
    ErrorData as McpError,
    service::{RequestContext, RoleServer},
};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone)]
struct Permissions {
    names: Vec<String>,
    scopes: BTreeSet<PersonalAccessTokenScope>,
}

impl Permissions {
    fn new(names: Vec<String>) -> Self {
        let scopes = names
            .iter()
            .filter_map(|s| McpPermission::named(s).map(|p| p.scope))
            .collect();
        Self { names, scopes }
    }

    fn allows(&self, name: &str) -> bool {
        self.names.iter().any(|s| s == name)
    }
}

#[derive(Clone)]
pub(super) struct McpAuthContext {
    pub(super) user_id: Option<i64>,
    kind: Option<AuthKind>,
    telemetry_due: bool,
    pub(super) group_scope: Option<TokenGroupScope>,
    oauth: Option<Permissions>,
}

impl McpAuthContext {
    pub(super) fn from_oauth(user: i64, names: Vec<String>, groups: Option<Vec<i64>>) -> Self {
        Self {
            user_id: Some(user),
            kind: None,
            telemetry_due: false,
            group_scope: Some(match groups {
                Some(group_ids) => TokenGroupScope::Groups { group_ids },
                None => TokenGroupScope::All,
            }),
            oauth: Some(Permissions::new(names)),
        }
    }

    pub(super) async fn from_pat(app: &Context69App, token: &str) -> Result<Self> {
        anyhow::ensure!(
            crate::services::personal_access_tokens::is_personal_access_token(token),
            "personal access token required"
        );
        let verified = app.personal_access_tokens.verify(token).await?;
        Ok(Self {
            user_id: Some(verified.session.user.id),
            kind: Some(AuthKind::PersonalAccessToken {
                token_id: verified.token_id,
                scopes: verified.scopes,
            }),
            telemetry_due: verified.telemetry_due,
            group_scope: Some(verified.group_scope),
            oauth: None,
        })
    }

    pub(super) fn is_group_restricted(&self) -> bool {
        crate::authorization::group_restricted(self.group_scope.as_ref())
    }
}

fn successful_use_token_id(auth: &McpAuthContext) -> Option<Uuid> {
    if !auth.telemetry_due {
        return None;
    }
    match &auth.kind {
        Some(AuthKind::PersonalAccessToken { token_id, .. }) => Some(*token_id),
        _ => None,
    }
}

impl Context69McpServer {
    pub(super) async fn auth_from_context(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<McpAuthContext, McpError> {
        let required = || McpError::invalid_request("authentication required", None);
        if let Some(token) = &self.stdio_token {
            return McpAuthContext::from_pat(&self.app, token)
                .await
                .map_err(|_| required());
        }
        context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<McpAuthContext>())
            .cloned()
            .ok_or_else(required)
    }

    pub(super) fn tool_visible(&self, auth: &McpAuthContext, tool: &str) -> bool {
        let Some(permission) = McpPermission::for_tool(tool) else {
            return false;
        };
        if permission.memory() {
            return self.memory_user(auth, tool).is_ok();
        }
        if let Some(oauth) = &auth.oauth {
            return oauth.allows(permission.name);
        }
        match permission.scope {
            PersonalAccessTokenScope::Library | PersonalAccessTokenScope::Workspace => {
                self.management_user(auth, tool).is_ok()
            }
            _ => true,
        }
    }

    pub(super) fn require_tool(&self, auth: &McpAuthContext, tool: &str) -> Result<(), McpError> {
        let McpPermission {
            name: permission,
            scope: required,
            ..
        } = McpPermission::for_tool(tool)
            .ok_or_else(|| McpError::invalid_request("unknown tool", None))?;
        if auth.oauth.as_ref().is_some_and(|p| !p.allows(permission)) {
            return Err(McpError::invalid_request(
                format!("insufficient_scope: {permission}"),
                None,
            ));
        }
        // The shared engine is the single scope authority. Anonymous callers
        // stay on the existing optional-auth path, which has no principal.
        if let Some(user_id) = auth.user_id {
            let token_scopes = match &auth.kind {
                Some(AuthKind::PersonalAccessToken { scopes, .. }) => Some(scopes),
                _ => auth.oauth.as_ref().map(|p| &p.scopes),
            };
            if !self.app.authorizer.check(
                user_id,
                context69_authz::Operation::Scope {
                    required,
                    token_scopes,
                },
            ) {
                return Err(McpError::invalid_request(
                    format!(
                        "forbidden: personal access token missing {} scope",
                        required.as_str()
                    ),
                    None,
                ));
            }
        }
        Ok(())
    }

    /// Source enumeration is global, so a group-restricted token is rejected
    /// exactly like the HTTP source surface instead of filtering after the fact.
    pub(super) fn require_source_access(&self, auth: &McpAuthContext) -> Result<(), McpError> {
        self.require_tool(auth, "list_sources")?;
        if auth.is_group_restricted() {
            return Err(McpError::invalid_request(
                "forbidden: source enumeration is not available to a group-restricted personal access token"
                    .to_string(),
                None,
            ));
        }
        Ok(())
    }

    pub(super) fn observe_success(&self, auth: &McpAuthContext) {
        if let Some(token_id) = successful_use_token_id(auth) {
            self.app.personal_access_tokens.record_last_used(token_id);
        }
    }

    pub(super) async fn scope_from_context(
        &self,
        auth: &McpAuthContext,
        group_path: Option<String>,
    ) -> Result<AccessScope, McpError> {
        self.app
            .auth
            .access_scope(auth.user_id, group_path, auth.group_scope.as_ref())
            .await
            .map_err(internal_error)
    }

    pub(super) fn memory_user(&self, auth: &McpAuthContext, tool: &str) -> Result<i64, McpError> {
        if auth.is_group_restricted() {
            return Err(McpError::invalid_request(
                "memory requires unrestricted group range",
                None,
            ));
        }
        self.management_user(auth, tool)
    }

    pub(super) fn management_user(
        &self,
        auth: &McpAuthContext,
        tool: &str,
    ) -> Result<i64, McpError> {
        let id = self.management_identity(auth)?;
        self.require_tool(auth, tool)?;
        Ok(id)
    }

    fn management_identity(&self, auth: &McpAuthContext) -> Result<i64, McpError> {
        let Some(id) = auth.user_id.filter(|_| {
            auth.oauth.is_some() || matches!(auth.kind, Some(AuthKind::PersonalAccessToken { .. }))
        }) else {
            return Err(McpError::invalid_request(
                "personal access token required",
                None,
            ));
        };
        Ok(id)
    }

    pub(super) async fn management_group(
        &self,
        auth: &McpAuthContext,
        user: i64,
        path: &str,
    ) -> Result<crate::domain::GroupRecord, McpError> {
        if path.trim().is_empty()
            || path.chars().count() > crate::contracts::MCP_GROUP_PATH_MAX_CHARS
        {
            return Err(McpError::invalid_params("invalid group_path", None));
        }
        self.app
            .namespace
            .get_group_for_user(user, path, auth.group_scope.as_ref())
            .await
            .map_err(library::error)?
            .ok_or_else(library::not_found)
    }

    pub(super) async fn query_group(
        &self,
        auth: &McpAuthContext,
        path: &str,
    ) -> Result<(i64, crate::domain::GroupRecord), McpError> {
        let user_id = auth
            .user_id
            .ok_or_else(|| McpError::invalid_request("authentication required", None))?;
        let group = self
            .app
            .namespace
            .get_group_for_user(user_id, path, None)
            .await
            .map_err(internal_error)?
            .ok_or_else(|| McpError::resource_not_found("group not found", None))?;
        crate::authorization::require_group_allowed(auth.group_scope.as_ref(), group.id)
            .map_err(internal_error)?;

        Ok((user_id, group))
    }
}
