mod memory;
mod oauth;
use crate::contracts::mcp::memory as mem;
mod tools;

use std::sync::Arc;

use anyhow::{Context, Result};
use axum::{
    Router,
    http::{HeaderName, Method, header},
    middleware::from_fn_with_state,
};
use rmcp::{
    ErrorData as McpError, Json, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{
        ListResourceTemplatesResult, ListResourcesResult, PaginatedRequestParams,
        ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, ResourceContents,
        ResourceTemplate,
    },
    service::{RequestContext, RoleServer},
    tool, tool_handler, tool_router,
};
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

use crate::{
    api::AuthKind,
    contracts::{
        McpBatchDocumentArgs, McpBatchDocumentItem, McpBatchDocumentResponse, McpCodeSearchRequest,
        McpCodeSearchResponse, McpDocumentArgs, McpDocumentKeyArgs, McpDocumentQueryArgs,
        McpDocumentQueryResponse, McpGetCodeRequest, McpGetCodeResponse, McpSearchRequest,
        McpSearchResponse, McpSourceListArgs, McpSourceListResponse, PersonalAccessTokenScope,
        TokenGroupScope,
    },
    domain::AccessScope,
    services::app::Context69App,
};
use tools::library;
use tools::{
    code as code_tools, code_get as code_get_tools, documents as document_tools,
    search as search_tools, sources as source_tools,
};

#[derive(Clone)]
pub struct Context69McpServer {
    app: Arc<Context69App>,
    stdio_token: Option<Arc<str>>,
    tool_router: ToolRouter<Self>,
}

#[derive(Clone)]
struct McpAuthContext {
    user_id: Option<i64>,
    kind: Option<AuthKind>,
    telemetry_due: bool,
    group_scope: Option<TokenGroupScope>,
    oauth: Option<oauth::Permissions>,
}

impl McpAuthContext {
    async fn from_pat(app: &Context69App, token: &str) -> Result<Self> {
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

    fn is_group_restricted(&self) -> bool {
        is_group_restricted(&self.group_scope)
    }
}

fn is_group_restricted(scope: &Option<TokenGroupScope>) -> bool {
    matches!(scope, Some(TokenGroupScope::Groups { .. }))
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
    pub fn new(app: Arc<Context69App>) -> Self {
        Self {
            app,
            stdio_token: None,
            tool_router: Self::tool_router(),
        }
    }

    async fn auth_from_context(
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

    fn require_scope(
        &self,
        auth: &McpAuthContext,
        required: PersonalAccessTokenScope,
    ) -> Result<(), McpError> {
        let permission = match required {
            PersonalAccessTokenScope::Search => "documents:read",
            PersonalAccessTokenScope::Sources => "sources:read",
            PersonalAccessTokenScope::Workspace => "tasks:read",
            PersonalAccessTokenScope::Library => "library:read",
            PersonalAccessTokenScope::MemoryRead => "memory:read",
            PersonalAccessTokenScope::MemoryWrite => "memory:write",
            PersonalAccessTokenScope::MemoryDelete => "memory:delete",
            _ => "",
        };
        self.require_permission(auth, required, permission)
    }

    fn require_permission(
        &self,
        auth: &McpAuthContext,
        required: PersonalAccessTokenScope,
        permission: &str,
    ) -> Result<(), McpError> {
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
                        scope_name(required)
                    ),
                    None,
                ));
            }
        }
        Ok(())
    }

    /// Source enumeration is global, so a group-restricted token is rejected
    /// exactly like the HTTP source surface instead of filtering after the fact.
    fn require_source_access(&self, auth: &McpAuthContext) -> Result<(), McpError> {
        self.require_scope(auth, PersonalAccessTokenScope::Sources)?;
        if auth.is_group_restricted() {
            return Err(McpError::invalid_request(
                "forbidden: source enumeration is not available to a group-restricted personal access token"
                    .to_string(),
                None,
            ));
        }
        Ok(())
    }

    fn observe_success(&self, auth: &McpAuthContext) {
        if let Some(token_id) = successful_use_token_id(auth) {
            self.app.personal_access_tokens.record_last_used(token_id);
        }
    }

    async fn scope_from_context(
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
}

fn scope_name(scope: PersonalAccessTokenScope) -> &'static str {
    match scope {
        PersonalAccessTokenScope::Search => "search",
        PersonalAccessTokenScope::Workspace => "workspace",
        PersonalAccessTokenScope::Library => "library",
        PersonalAccessTokenScope::Sources => "sources",
        PersonalAccessTokenScope::Settings => "settings",
        PersonalAccessTokenScope::Admin => "admin",
        PersonalAccessTokenScope::MemoryRead => "memory_read",
        PersonalAccessTokenScope::MemoryWrite => "memory_write",
        PersonalAccessTokenScope::MemoryDelete => "memory_delete",
    }
}

#[tool_router(router = tool_router)]
impl Context69McpServer {
    #[tool(
        name = "search_documents",
        description = "Search indexed documents with vector and hybrid retrieval. Returns compact hits with a next_cursor when more results exist."
    )]
    async fn search_documents(
        &self,
        Parameters(request): Parameters<McpSearchRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<McpSearchResponse>, McpError> {
        search_tools::checked_request(&request)?;
        let auth = self.auth_from_context(&context).await?;
        self.require_scope(&auth, PersonalAccessTokenScope::Search)?;
        let internal = request.to_search_request();
        let response = self
            .app
            .query
            .search(auth.user_id, internal, auth.group_scope.as_ref())
            .await
            .map_err(service_error)?;
        let response = search_tools::search_response(response);
        self.observe_success(&auth);
        Ok(Json(response))
    }

    #[tool(
        name = "get_document",
        description = "Fetch one document's bounded metadata and chunk window. Pass next_chunk_cursor to fetch the next chunk page."
    )]
    async fn get_document(
        &self,
        Parameters(args): Parameters<McpDocumentArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<crate::contracts::McpDocumentDetailResponse>, McpError> {
        let start = document_tools::checked_document_args(&args)?;
        let auth = self.auth_from_context(&context).await?;
        self.require_scope(&auth, PersonalAccessTokenScope::Search)?;
        let scope = self.scope_from_context(&auth, None).await?;
        let response = self
            .app
            .query
            .get_document(args.document_id, args.locale.as_deref(), &scope)
            .await
            .map_err(|error| {
                if error.to_string().contains("not found") {
                    McpError::resource_not_found(error.to_string(), None)
                } else {
                    internal_error(error)
                }
            })?;
        let detail = document_tools::detail_window(&response, start, args.chunk_limit)?;
        self.observe_success(&auth);
        Ok(Json(detail))
    }

    #[tool(
        name = "query_documents",
        description = "List and filter structured documents in one group. Returns bounded summaries with a next_cursor when more results exist."
    )]
    async fn query_documents(
        &self,
        Parameters(request): Parameters<McpDocumentQueryArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<McpDocumentQueryResponse>, McpError> {
        document_tools::checked_query_args(&request)?;
        let auth = self.auth_from_context(&context).await?;
        self.require_scope(&auth, PersonalAccessTokenScope::Search)?;
        let user_id = auth
            .user_id
            .ok_or_else(|| McpError::invalid_request("authentication required", None))?;
        let group = self
            .app
            .namespace
            .get_group_for_user(user_id, &request.group_path, None)
            .await
            .map_err(internal_error)?
            .ok_or_else(|| McpError::resource_not_found("group not found", None))?;
        crate::authorization::require_group_allowed(auth.group_scope.as_ref(), group.id)
            .map_err(internal_error)?;
        let scope = self
            .scope_from_context(&auth, Some(request.group_path.clone()))
            .await?;
        let internal = request.query.to_document_query_request();
        let response = self
            .app
            .document_store
            .query(group.id, &internal, &scope)
            .await
            .map_err(service_error)?;
        let documents = response
            .documents
            .iter()
            .map(document_tools::summary)
            .collect();
        let response = McpDocumentQueryResponse::new(documents, response.next_cursor);
        self.observe_success(&auth);
        Ok(Json(response))
    }

    #[tool(
        name = "get_document_by_external_id",
        description = "Fetch a structured document by group, source key and external id. Returns the first bounded chunk window."
    )]
    async fn get_document_by_external_id(
        &self,
        Parameters(request): Parameters<McpDocumentKeyArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<crate::contracts::McpDocumentDetailResponse>, McpError> {
        document_tools::checked_key_args(&request)?;
        let auth = self.auth_from_context(&context).await?;
        self.require_scope(&auth, PersonalAccessTokenScope::Search)?;
        let user_id = auth
            .user_id
            .ok_or_else(|| McpError::invalid_request("authentication required", None))?;
        let group = self
            .app
            .namespace
            .get_group_for_user(user_id, &request.group_path, None)
            .await
            .map_err(internal_error)?
            .ok_or_else(|| McpError::resource_not_found("group not found", None))?;
        crate::authorization::require_group_allowed(auth.group_scope.as_ref(), group.id)
            .map_err(internal_error)?;
        let scope = self
            .scope_from_context(&auth, Some(request.group_path.clone()))
            .await?;
        let document = self
            .app
            .document_store
            .get_by_key(group.id, &request.key, request.locale.as_deref(), &scope)
            .await
            .map_err(internal_error)?;
        let detail = document_tools::first_page_detail(&document)?;
        self.observe_success(&auth);
        Ok(Json(detail))
    }

    #[tool(
        name = "get_documents",
        description = "Fetch a bounded batch of document details. Use after search_documents or query_documents."
    )]
    async fn get_documents(
        &self,
        Parameters(args): Parameters<McpBatchDocumentArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<McpBatchDocumentResponse>, McpError> {
        document_tools::checked_batch_args(&args)?;
        let auth = self.auth_from_context(&context).await?;
        self.require_scope(&auth, PersonalAccessTokenScope::Search)?;
        let user_id = auth.user_id.ok_or_else(|| {
            McpError::invalid_request("authentication required".to_string(), None)
        })?;
        let group = self
            .app
            .namespace
            .get_group_for_user(user_id, &args.group_path, None)
            .await
            .map_err(internal_error)?
            .ok_or_else(|| McpError::resource_not_found("group not found", None))?;
        crate::authorization::require_group_allowed(auth.group_scope.as_ref(), group.id)
            .map_err(internal_error)?;
        let scope = self
            .scope_from_context(&auth, Some(args.group_path.clone()))
            .await?;
        let response = self
            .app
            .document_store
            .batch_get(
                group.id,
                &args.request.keys,
                args.request.locale.as_deref(),
                &scope,
            )
            .await
            .map_err(service_error)?;
        let items = response
            .items
            .into_iter()
            .map(|item| {
                let document = item
                    .document
                    .as_ref()
                    .and_then(|document| document_tools::batch_item_detail(document).ok());
                McpBatchDocumentItem {
                    key: item.key,
                    document,
                }
            })
            .collect();
        self.observe_success(&auth);
        Ok(Json(McpBatchDocumentResponse {
            items,
            has_more: false,
        }))
    }

    #[tool(
        name = "list_sources",
        description = "List configured sources as safe summaries with cursor pagination. Operational source configuration is never disclosed."
    )]
    async fn list_sources(
        &self,
        Parameters(args): Parameters<McpSourceListArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<McpSourceListResponse>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        self.require_source_access(&auth)?;
        let sources = self
            .visible_sources(auth.user_id)
            .await
            .map_err(internal_error)?;
        let summaries = source_tools::summarize_all(&sources);
        let response = source_tools::paged_response(&summaries, &args)?;
        self.observe_success(&auth);
        Ok(Json(response))
    }

    #[tool(
        name = "search_code",
        description = "Search one Git repository's active index generation with the repository's configured profile (lexical, hybrid, or full_semantic). Accepts group_path, repository_key, a bounded query, optional path_prefix/language filters, and limit; returns code hits with commit/ref/path/line provenance, requested/effective profile and explicit vector_unavailable fallback reason, generation coverage, and a truthful truncated flag."
    )]
    async fn search_code(
        &self,
        Parameters(request): Parameters<McpCodeSearchRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<McpCodeSearchResponse>, McpError> {
        code_tools::checked_search_args(&request)?;
        let auth = self.auth_from_context(&context).await?;
        self.require_permission(&auth, PersonalAccessTokenScope::Search, "code:read")?;
        let user_id = auth
            .user_id
            .ok_or_else(|| McpError::invalid_request("authentication required", None))?;
        let group = self
            .app
            .namespace
            .get_group_for_user(user_id, &request.group_path, None)
            .await
            .map_err(internal_error)?
            .ok_or_else(|| McpError::resource_not_found("group not found", None))?;
        crate::authorization::require_group_allowed(auth.group_scope.as_ref(), group.id)
            .map_err(internal_error)?;
        // The shared engine is the single admission authority. The minted value
        // is the only input the retrieval path accepts, so there is no parallel
        // unchecked search entrypoint.
        let admission = crate::services::git_repository::code_search::CodeSearchAdmission::admit(
            &self.app.authorizer,
            user_id,
            auth.group_scope.as_ref(),
            &group,
        )
        .map_err(|_| McpError::invalid_request("insufficient permissions for group", None))?;
        let scope = self
            .scope_from_context(&auth, Some(request.group_path.clone()))
            .await?;
        let response = code_tools::search(
            &self.app.db,
            &self.app.settings,
            &admission,
            &scope,
            &request,
        )
        .await?;
        self.observe_success(&auth);
        Ok(Json(response))
    }

    #[tool(
        name = "get_code",
        description = "Read one bounded, commit-pinned line window of a file in one Git repository's active index generation. Accepts group_path, repository_key, a safe repository-relative path, inclusive start_line/end_line, and an optional chunk_limit; returns the verbatim stored UTF-8 text with generation provenance, coverage, the exact byte count, and a truthful truncated flag."
    )]
    async fn get_code(
        &self,
        Parameters(request): Parameters<McpGetCodeRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<McpGetCodeResponse>, McpError> {
        code_get_tools::checked_get_args(&request)?;
        let auth = self.auth_from_context(&context).await?;
        self.require_permission(&auth, PersonalAccessTokenScope::Search, "code:read")?;
        let user_id = auth
            .user_id
            .ok_or_else(|| McpError::invalid_request("authentication required", None))?;
        let group = self
            .app
            .namespace
            .get_group_for_user(user_id, &request.group_path, None)
            .await
            .map_err(internal_error)?
            .ok_or_else(|| McpError::resource_not_found("group not found", None))?;
        crate::authorization::require_group_allowed(auth.group_scope.as_ref(), group.id)
            .map_err(internal_error)?;
        let scope = self
            .scope_from_context(&auth, Some(request.group_path.clone()))
            .await?;
        let response = code_get_tools::get(&self.app.db, group.id, &scope, &request).await?;
        self.observe_success(&auth);
        Ok(Json(response))
    }

    #[tool(
        name = "query_library_files",
        description = "List files in one group or look up file_ids. Filter by filename, MIME type, ingest status or UTC cutoff. Follow next_cursor. has_image_placeholder checks indexed text (requires search); a placeholder alone does not prove missing text. Requires library access.",
        annotations(read_only_hint = true)
    )]
    async fn query_library_files(
        &self,
        Parameters(request): Parameters<library::QueryFiles>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<library::FilePage>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.management_user(&auth, PersonalAccessTokenScope::Library)?;
        if request.has_image_placeholder.is_some() {
            self.require_scope(&auth, PersonalAccessTokenScope::Search)?;
        }
        let group = self
            .management_group(&auth, user, &request.group_path)
            .await?;
        let page = library::query(&self.app.db, group.id, request).await?;
        self.observe_success(&auth);
        Ok(Json(page))
    }

    #[tool(
        name = "reprocess_library_files",
        description = "Preview reprocessing 1–100 explicit file_ids in a group (dry_run defaults to true). Only set dry_run=false with user approval: this queues conversion and replaces indexed content. Requires library scope and maintainer access. Track accepted work with get_task.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false
        )
    )]
    async fn reprocess_library_files(
        &self,
        Parameters(request): Parameters<library::ReprocessFiles>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<library::ReprocessResult>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.management_identity(&auth)?;
        self.require_permission(
            &auth,
            PersonalAccessTokenScope::Library,
            "library:reprocess",
        )?;
        let group = self
            .management_group(&auth, user, &request.group_path)
            .await?;
        crate::api::group_action_allowed(
            &self.app.authorizer,
            user,
            &group,
            crate::contracts::MembershipRole::Maintainer,
            auth.group_scope.as_ref(),
        )
        .map_err(library::error)?;
        let response = library::reprocess(&self.app.tasks, user, &group, request).await?;
        self.observe_success(&auth);
        Ok(Json(response))
    }

    #[tool(
        name = "get_task",
        description = "Get status, stage and progress counts for one visible task_id. Requires workspace scope. Queued or running tasks are not completed.",
        annotations(read_only_hint = true)
    )]
    async fn get_task(
        &self,
        Parameters(request): Parameters<library::GetTask>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<library::TaskSummary>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.management_user(&auth, PersonalAccessTokenScope::Workspace)?;
        let task = self
            .app
            .tasks
            .get(request.task_id, user)
            .await
            .map_err(library::error)?;
        if auth.is_group_restricted() {
            let path = task.group_path.as_deref().ok_or_else(library::not_found)?;
            self.management_group(&auth, user, path).await?;
        }
        self.observe_success(&auth);
        Ok(Json(task.into()))
    }

    #[tool(
        description = "Save 1–20 private memories. Omit project for global or use an exact project name (1–128 characters). Text may go to the embedding provider; do not store secrets.",
        annotations(destructive_hint = false)
    )]
    async fn remember(
        &self,
        Parameters(args): Parameters<mem::Batch<mem::Entry>>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<mem::Memories>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.memory_user(&auth, PersonalAccessTokenScope::MemoryWrite)?;
        let result = memory::remember(&self.app, user, args).await?;
        self.observe_success(&auth);
        Ok(Json(result))
    }

    #[tool(
        description = "Recall private memories from the latest 256 in the exact project (omit for global). Uses keywords and configured semantic provider; keyword_fallback indicates partial or unavailable vectors.",
        annotations(read_only_hint = true)
    )]
    async fn recall(
        &self,
        Parameters(args): Parameters<mem::Recall>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<mem::RecallResult>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.memory_user(&auth, PersonalAccessTokenScope::MemoryRead)?;
        let result = memory::recall(&self.app, user, args).await?;
        self.observe_success(&auth);
        Ok(Json(result))
    }

    #[tool(
        description = "Read one private memory by ID in the exact project (omit for global).",
        annotations(read_only_hint = true)
    )]
    async fn get_memory(
        &self,
        Parameters(args): Parameters<mem::Get>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<mem::Memory>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.memory_user(&auth, PersonalAccessTokenScope::MemoryRead)?;
        let result = memory::get(&self.app, user, args).await?;
        self.observe_success(&auth);
        Ok(Json(result))
    }

    #[tool(
        description = "Atomically replace 1–20 private entries by ID and current version in the exact project (omit for global). Omitted tags and expiry are cleared. Text may go to the embedding provider.",
        annotations(destructive_hint = true)
    )]
    async fn update_memory(
        &self,
        Parameters(args): Parameters<mem::Batch<mem::Replacement>>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<mem::Memories>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.memory_user(&auth, PersonalAccessTokenScope::MemoryWrite)?;
        let result = memory::update(&self.app, user, args).await?;
        self.observe_success(&auth);
        Ok(Json(result))
    }

    #[tool(
        description = "Permanently delete 1–20 private memories atomically by explicit ID and current version in the exact project (omit for global).",
        annotations(destructive_hint = true)
    )]
    async fn forget(
        &self,
        Parameters(args): Parameters<mem::Batch<mem::Revision>>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<mem::Forgotten>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.memory_user(&auth, PersonalAccessTokenScope::MemoryDelete)?;
        let result = memory::forget(&self.app, user, args).await?;
        self.observe_success(&auth);
        Ok(Json(result))
    }

    #[tool(
        description = "List private memories newest first in the exact project (omit for global). Use offset and limit for paging.",
        annotations(read_only_hint = true)
    )]
    async fn list_memories(
        &self,
        Parameters(args): Parameters<mem::List>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<mem::Memories>, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let user = self.memory_user(&auth, PersonalAccessTokenScope::MemoryRead)?;
        let result = memory::list(&self.app, user, args).await?;
        self.observe_success(&auth);
        Ok(Json(result))
    }

    fn memory_user(
        &self,
        auth: &McpAuthContext,
        scope: PersonalAccessTokenScope,
    ) -> Result<i64, McpError> {
        if auth.is_group_restricted() {
            return Err(McpError::invalid_request(
                "memory requires unrestricted group range",
                None,
            ));
        }
        self.management_user(auth, scope)
    }

    fn management_user(
        &self,
        auth: &McpAuthContext,
        scope: PersonalAccessTokenScope,
    ) -> Result<i64, McpError> {
        let id = self.management_identity(auth)?;
        self.require_scope(auth, scope)?;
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

    async fn management_group(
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

    async fn visible_sources(
        &self,
        user_id: Option<i64>,
    ) -> Result<Vec<crate::contracts::SourceStatus>> {
        let mut sources = self.app.sync.list_sources().await?;
        if user_id.is_none() {
            sources.retain(|source| source.visibility == crate::contracts::Visibility::Public);
        }
        Ok(sources)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Context69McpServer {
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, McpError> {
        let auth = self.auth_from_context(&context).await?;
        let mut tools = self.tool_router.list_all();
        tools.retain(|tool| {
            if let Some(required) = oauth::memory_scope(tool.name.as_ref()) {
                return self.memory_user(&auth, required).is_ok();
            }
            if let Some(p) = &auth.oauth {
                p.allows_tool(tool.name.as_ref())
            } else {
                match tool.name.as_ref() {
                    "query_library_files" | "reprocess_library_files" => self
                        .management_user(&auth, PersonalAccessTokenScope::Library)
                        .is_ok(),
                    "get_task" => self
                        .management_user(&auth, PersonalAccessTokenScope::Workspace)
                        .is_ok(),
                    _ => true,
                }
            }
        });
        let mut result = rmcp::model::ListToolsResult::with_all_items(tools);
        if context
            .protocol_version()
            .is_some_and(|version| version >= rmcp::model::ProtocolVersion::V_2026_07_28)
        {
            result.ttl_ms = Some(0);
            result.cache_scope = Some(rmcp::model::CacheScope::Private);
        }
        Ok(result)
    }

    async fn list_resources(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let start = source_tools::resource_offset(
            request.as_ref().and_then(|params| params.cursor.as_deref()),
        )?;
        let auth = self.auth_from_context(&context).await?;
        self.require_source_access(&auth)?;
        let sources = self
            .visible_sources(auth.user_id)
            .await
            .map_err(internal_error)?;
        let summaries = source_tools::summarize_all(&sources);
        let (resources, next_cursor) = source_tools::resource_page(&summaries, start);
        let mut result = ListResourcesResult::with_all_items(resources);
        result.next_cursor = next_cursor;
        self.observe_success(&auth);
        Ok(result)
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        // A static template reveals no data and grants no execution right, so
        // it neither needs a functional scope nor counts as successful use.
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new("context69://documents/{document_id}", "context69-document")
                .with_description("Fetch a single indexed document")
                .with_mime_type("application/json"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let uri = request.uri;
        let auth = self.auth_from_context(&context).await?;
        if let Some(source_key) = uri.strip_prefix("context69://sources/") {
            self.require_source_access(&auth)?;
            let sources = self
                .visible_sources(auth.user_id)
                .await
                .map_err(internal_error)?;
            let summaries = source_tools::summarize_all(&sources);
            let summary = summaries
                .into_iter()
                .find(|summary| summary.source_key == source_key)
                .context("source not found")
                .map_err(|error| McpError::resource_not_found(error.to_string(), None))?;
            let content = source_tools::resource_content(&uri, &summary)?;
            let result = ReadResourceResult::new(vec![content]).into();
            self.observe_success(&auth);
            return Ok(result);
        }

        if let Some(document_id) = uri.strip_prefix("context69://documents/") {
            self.require_scope(&auth, PersonalAccessTokenScope::Search)?;
            let document_id = document_id.parse::<i64>().map_err(|error| {
                McpError::invalid_params(format!("invalid document id: {error}"), None)
            })?;
            let scope = self.scope_from_context(&auth, None).await?;
            let document = self
                .app
                .query
                .get_document(document_id, None, &scope)
                .await
                .map_err(|error| {
                    if error.to_string().contains("not found") {
                        McpError::resource_not_found(error.to_string(), None)
                    } else {
                        internal_error(error)
                    }
                })?;
            let detail = document_tools::first_page_detail(&document)?;
            let content = serde_json::to_string_pretty(&detail)
                .map_err(|error| internal_error(anyhow::Error::new(error)))?;
            let result = ReadResourceResult::new(vec![
                ResourceContents::text(content, uri).with_mime_type("application/json"),
            ])
            .into();
            self.observe_success(&auth);
            return Ok(result);
        }

        Err(McpError::resource_not_found(
            format!("unknown resource uri: {uri}"),
            None,
        ))
    }
}

pub async fn run_stdio(app: Arc<Context69App>) -> Result<()> {
    let token =
        std::env::var("CONTEXT69_MCP_TOKEN").context("mcp-stdio requires CONTEXT69_MCP_TOKEN")?;
    McpAuthContext::from_pat(&app, &token).await?;
    memory::start(&app);
    let mut server = Context69McpServer::new(app);
    server.stdio_token = Some(token.into());
    let running = server::mcp::serve_stdio(server).await?;
    running.waiting().await?;
    Ok(())
}

pub async fn run_http(app: Arc<Context69App>) -> Result<()> {
    let bind_addr = app.config.mcp.bind_addr.clone();
    let router = router(app)?;
    let server_config = server::ServerConfig::new()
        .with_listen_addr(bind_addr)
        .build()?;
    let bound = server::axum::Server::new(server_config, router).bind()?;
    tracing::info!(addrs = ?bound.addrs(), "mcp http listening");
    bound.run().await?;
    Ok(())
}

pub fn router(app: Arc<Context69App>) -> Result<Router> {
    memory::start(&app);
    let api_state = crate::api::build_api_state(app.clone());
    let router = server::mcp::router(streamable_http_config(), move || {
        Context69McpServer::new(app.clone())
    })?;
    Ok(Router::new()
        .fallback_service(router)
        .layer(from_fn_with_state(api_state, oauth::authenticate))
        .layer(cors_layer()))
}

fn streamable_http_config() -> server::mcp::ServerConfig {
    server::mcp::ServerConfig::new()
        .disable_allowed_hosts()
        .disable_allowed_origins()
}

fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([
            header::ACCEPT,
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            HeaderName::from_static("last-event-id"),
            HeaderName::from_static("mcp-protocol-version"),
            HeaderName::from_static("mcp-session-id"),
        ])
        .expose_headers([
            header::WWW_AUTHENTICATE,
            HeaderName::from_static("mcp-protocol-version"),
            HeaderName::from_static("mcp-session-id"),
        ])
}

pub(crate) fn internal_error<E>(error: E) -> McpError
where
    E: Into<anyhow::Error>,
{
    let message = error.into().to_string();
    let retryable = message.contains("timeout")
        || message.contains("temporarily")
        || message.contains("connection")
        || message.contains("unavailable");
    McpError::internal_error(
        message,
        Some(serde_json::json!({
            "retryable": retryable,
            "fix": if retryable { "retry the request" } else { "check the request and service logs" }
        })),
    )
}

fn service_error<E>(error: E) -> McpError
where
    E: Into<anyhow::Error>,
{
    let message = error.into().to_string();
    let lower = message.to_ascii_lowercase();
    if [
        "invalid",
        "filter",
        "metadata index",
        "sort",
        "cursor",
        "limit",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return McpError::invalid_params(
            message,
            Some(serde_json::json!({"fix": "check the filter, sort, cursor, and limit values"})),
        );
    }
    internal_error(anyhow::anyhow!(message))
}
