use super::{Context69McpServer, document_tools, internal_error, source_tools};
use anyhow::{Context, Result};
use rmcp::{
    ErrorData as McpError, ServerHandler,
    model::{
        ListResourceTemplatesResult, ListResourcesResult, PaginatedRequestParams,
        ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, ResourceContents,
        ResourceTemplate,
    },
    service::{RequestContext, RoleServer},
    tool_handler,
};

impl Context69McpServer {
    pub(super) async fn visible_sources(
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

        tools.retain(|tool| self.tool_visible(&auth, tool.name.as_ref()));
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
            self.require_tool(&auth, "get_document")?;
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
