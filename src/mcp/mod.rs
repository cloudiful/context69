mod auth;
mod handler;
mod memory;
mod tools;
mod transport;

use crate::{contracts::mcp::memory as mem, services::memory as memory_service};
use anyhow::Result;
use rmcp::{
    ErrorData as McpError, Json,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    service::{RequestContext, RoleServer},
    tool, tool_router,
};
use std::sync::Arc;
pub use transport::{router, run_http, run_stdio};

use crate::{
    contracts::{
        McpBatchDocumentArgs, McpBatchDocumentItem, McpBatchDocumentResponse, McpCodeSearchRequest,
        McpCodeSearchResponse, McpDocumentArgs, McpDocumentKeyArgs, McpDocumentQueryArgs,
        McpDocumentQueryResponse, McpGetCodeRequest, McpGetCodeResponse, McpSearchRequest,
        McpSearchResponse, McpSourceListArgs, McpSourceListResponse,
    },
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

impl Context69McpServer {
    pub fn new(app: Arc<Context69App>) -> Self {
        Self {
            app,
            stdio_token: None,
            tool_router: Self::tool_router(),
        }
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
        self.require_tool(&auth, "search_documents")?;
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
        self.require_tool(&auth, "get_document")?;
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
        self.require_tool(&auth, "query_documents")?;
        let (_, group) = self.query_group(&auth, &request.group_path).await?;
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
        self.require_tool(&auth, "get_document_by_external_id")?;
        let (_, group) = self.query_group(&auth, &request.group_path).await?;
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
        self.require_tool(&auth, "get_documents")?;
        let (_, group) = self.query_group(&auth, &args.group_path).await?;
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
        self.require_tool(&auth, "search_code")?;
        let (user_id, group) = self.query_group(&auth, &request.group_path).await?;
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
        self.require_tool(&auth, "get_code")?;
        let (_, group) = self.query_group(&auth, &request.group_path).await?;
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
        let user = self.management_user(&auth, "query_library_files")?;
        if request.has_image_placeholder.is_some() {
            self.require_tool(&auth, "get_document")?;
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
        let user = self.management_user(&auth, "reprocess_library_files")?;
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
        let user = self.management_user(&auth, "get_task")?;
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
        let user = self.memory_user(&auth, "remember")?;
        let value = memory_service::remember(
            &self.app.db,
            user,
            args.project.as_deref(),
            args.items.into_iter().map(Into::into).collect(),
        )
        .await
        .map_err(memory::error)?;
        let result = mem::Memories {
            items: memory::items(value),
        };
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
        let user = self.memory_user(&auth, "recall")?;
        let value = memory_service::recall(
            &self.app,
            user,
            args.project.as_deref(),
            &args.query,
            args.limit,
        )
        .await
        .map_err(memory::error)?;
        let result = mem::RecallResult {
            items: memory::items(value.items),
            semantic_used: value.semantic_used,
            keyword_fallback: value.keyword_fallback,
        };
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
        let user = self.memory_user(&auth, "get_memory")?;
        let value = memory_service::get(&self.app.db, user, args.project.as_deref(), args.id)
            .await
            .map_err(memory::error)?;
        let result = memory::project(value);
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
        let user = self.memory_user(&auth, "update_memory")?;
        let value = memory_service::update(
            &self.app.db,
            user,
            args.project.as_deref(),
            args.items.into_iter().map(Into::into).collect(),
        )
        .await
        .map_err(memory::error)?;
        let result = mem::Memories {
            items: memory::items(value),
        };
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
        let user = self.memory_user(&auth, "forget")?;
        let value = memory_service::forget(
            &self.app.db,
            user,
            args.project.as_deref(),
            args.items.into_iter().map(Into::into).collect(),
        )
        .await
        .map_err(memory::error)?;
        let result = mem::Forgotten { deleted: value };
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
        let user = self.memory_user(&auth, "list_memories")?;
        let value = memory_service::list(
            &self.app.db,
            user,
            args.project.as_deref(),
            args.offset.unwrap_or_default(),
            args.limit,
        )
        .await
        .map_err(memory::error)?;
        let result = mem::Memories {
            items: memory::items(value),
        };
        self.observe_success(&auth);
        Ok(Json(result))
    }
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
