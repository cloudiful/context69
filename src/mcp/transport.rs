use super::{Context69McpServer, auth::McpAuthContext};
use crate::{
    api::{ApiState, oauth},
    services::{app::Context69App, memory},
};
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderName, Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
};
use tower_http::cors::{Any, CorsLayer};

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
        .layer(from_fn_with_state(api_state, authenticate))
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

async fn authenticate(State(state): State<ApiState>, mut req: Request, next: Next) -> Response {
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
        req.extensions_mut()
            .insert(McpAuthContext::from_oauth(user, names, groups));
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
