use anyhow::Result;
use bytes::Bytes;
use rate_limiter::RateLimiter;
use reqwest::{StatusCode, Url, header};
use tokio::net::lookup_host;

use super::remote_proxy::{
    RemoteBody, RemoteHttpTransport, RemoteTransport, is_public_ip, validate_peer_address,
};
use crate::domain_errors::DomainError;

const MAX_REDIRECTS: usize = 3;

/// The bounded size error for a remote body that is larger than the configured
/// download limit.
///
/// The message keeps the `remote_file_too_large` identity the API and the UI
/// already show and adds the numbers an operator needs: the configured limit
/// and what was observed. It carries no URL, filename or credential.
pub(crate) fn content_length_limit_error(limit_bytes: usize, observed_bytes: u64) -> anyhow::Error {
    DomainError::payload_too_large(format!(
        "remote_file_too_large: limit_bytes={limit_bytes} observed_bytes={observed_bytes} source=content_length"
    ))
    .into()
}

/// The bounded size error for a streamed remote body that grew past the
/// configured download limit.
///
/// The observed size is a lower bound: the transfer stops at the first chunk
/// that crossed the limit, so the real body may be larger.
pub(crate) fn streamed_limit_error(
    limit_bytes: usize,
    observed_bytes_at_least: u64,
) -> anyhow::Error {
    DomainError::payload_too_large(format!(
        "remote_file_too_large: limit_bytes={limit_bytes} observed_bytes_at_least={observed_bytes_at_least} source=stream"
    ))
    .into()
}

/// The typed failure for a remote response that is not a success.
///
/// The upstream error code and message stay exactly as they were, so the API
/// answer and its status do not change. The owned `reqwest` status error is
/// kept in the chain without its URL, so the retry policy can read the status
/// without leaking the requested address.
fn remote_status_error(status: StatusCode, typed: reqwest::Error) -> anyhow::Error {
    anyhow::Error::new(typed.without_url()).context(DomainError::upstream_error(format!(
        "remote_http_status_{}",
        status.as_u16()
    )))
}

/// An opened remote response whose body has not been consumed yet.
///
/// Opening performs every URL/SSRF/size/type check the buffered download used
/// to run up front; the caller then consumes the body chunk by chunk, which is
/// what lets source materialization stream the bytes straight into the
/// object store instead of buffering them.
pub(crate) struct RemoteSource {
    pub url: Url,
    pub filename: String,
    pub media_type: String,
    body: Box<dyn RemoteBody>,
}

impl RemoteSource {
    /// Read the next body chunk; `None` marks a complete body.
    pub(crate) async fn read_chunk(&mut self) -> Result<Option<Bytes>> {
        self.body.next_chunk().await
    }
}

#[async_trait::async_trait]
impl super::streaming::ChunkSource for RemoteSource {
    async fn next_chunk(&mut self) -> Result<Option<Bytes>> {
        self.read_chunk().await
    }
}

/// Open one remote source and answer with the response the caller streams.
///
/// `transport` is the HTTP transport the request goes through. `None` is the
/// production path: the real transport, the real peer policy, and the
/// configured trusted proxy. An injected transport only replaces the HTTP
/// call itself — the URL normalization, the public-address check, the
/// redirect check, the peer check, and the size and type guards stay in
/// production code.
pub(crate) async fn open(
    source: &str,
    filename: Option<&str>,
    media_type: Option<&str>,
    max_bytes: usize,
    trusted_proxy_enabled: bool,
    limiter: &dyn RateLimiter,
    transport: Option<&dyn RemoteHttpTransport>,
) -> Result<RemoteSource> {
    open_with_type(
        source,
        (filename, media_type, false),
        max_bytes,
        trusted_proxy_enabled,
        limiter,
        transport,
    )
    .await
}

pub(crate) async fn open_image(
    source: &str,
    max_bytes: usize,
    trusted_proxy_enabled: bool,
    limiter: &dyn RateLimiter,
    transport: Option<&dyn RemoteHttpTransport>,
) -> Result<RemoteSource> {
    open_with_type(
        source,
        (None, None, true),
        max_bytes,
        trusted_proxy_enabled,
        limiter,
        transport,
    )
    .await
}

async fn open_with_type(
    source: &str,
    declared: (Option<&str>, Option<&str>, bool),
    max_bytes: usize,
    trusted_proxy_enabled: bool,
    limiter: &dyn RateLimiter,
    transport: Option<&dyn RemoteHttpTransport>,
) -> Result<RemoteSource> {
    let (filename, media_type, image) = declared;
    let production_transport;
    let transport: &dyn RemoteHttpTransport = match transport {
        Some(transport) => transport,
        None => {
            production_transport = RemoteTransport::new(trusted_proxy_enabled).await?;
            &production_transport
        }
    };
    let mut url = validate_url(source).await?;
    for redirect_count in 0..=MAX_REDIRECTS {
        limiter.acquire(&origin_key(&url)?).await.map_err(|error| {
            DomainError::rate_limited(format!("remote_rate_limit_failed: {error}"))
        })?;
        let fetched = transport.get(url.clone()).await;
        let mut response = if image {
            fetched.map_err(|error| {
                if crate::retry_policy::is_transient(&error) {
                    anyhow::Error::from(DomainError::upstream_timeout("HTML image download failed"))
                } else {
                    anyhow::Error::from(DomainError::invalid_argument("HTML image download failed"))
                }
            })?
        } else {
            fetched?
        };
        validate_peer_address(response.remote_address, transport.trusted_proxy_addresses())?;
        if response.status.is_redirection() {
            if redirect_count == MAX_REDIRECTS {
                // A redirect chain that never ends is deterministic, but its
                // upstream error code and message stay the ones the API
                // already returns.
                return Err(crate::retry_policy::mark_deterministic(
                    DomainError::upstream_error("remote_redirect_limit"),
                ));
            }
            let location = response
                .headers
                .get(header::LOCATION)
                .ok_or_else(|| {
                    crate::retry_policy::mark_deterministic(DomainError::upstream_error(
                        "remote_redirect_missing_location",
                    ))
                })?
                .to_str()
                .map_err(|error| {
                    crate::retry_policy::mark_deterministic(DomainError::upstream_error(format!(
                        "remote_redirect_missing_location: {error}"
                    )))
                })?;
            url = validate_url(url.join(location)?.as_str()).await?;
            continue;
        }
        if response.status != StatusCode::OK {
            let status = response.status;
            return Err(match response.take_status_error() {
                Some(typed) => remote_status_error(status, typed),
                None => {
                    DomainError::upstream_error(format!("remote_http_status_{}", status.as_u16()))
                        .into()
                }
            });
        }
        if let Some(length) = response.content_length
            && length > max_bytes as u64
        {
            return Err(content_length_limit_error(max_bytes, length));
        }
        let filename = if image {
            "html-image".to_string()
        } else {
            resolve_filename(filename, &url, &response.headers)?
        };
        let media_type = media_type
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                response
                    .headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.split(';').next())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(ToOwned::to_owned)
            })
            .or_else(|| media_type_for_filename(&filename).map(ToOwned::to_owned))
            .or_else(|| image.then(String::new))
            .ok_or_else(|| DomainError::invalid_argument("remote_media_type_required"))?;
        if !image {
            validate_type_match(&filename, &media_type)?;
        }
        return Ok(RemoteSource {
            url,
            filename,
            media_type,
            body: response.into_body(),
        });
    }
    unreachable!()
}

fn origin_key(url: &Url) -> Result<String> {
    let host = url
        .host_str()
        .ok_or_else(|| DomainError::invalid_argument("invalid_remote_url"))?;
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let port = url
        .port_or_known_default()
        .ok_or_else(|| DomainError::invalid_argument("invalid_remote_url"))?;
    Ok(format!("{}://{host}:{port}", url.scheme()))
}

pub(crate) async fn validate_url(source: &str) -> Result<Url> {
    let url = normalize_url(source)?;
    let host = url
        .host_str()
        .ok_or_else(|| DomainError::invalid_argument("invalid_remote_url"))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| DomainError::invalid_argument("invalid_remote_url"))?;
    let mut found = false;
    for address in lookup_host((host, port))
        .await
        .map_err(|error| DomainError::upstream_error(format!("remote_dns_failed: {error}")))?
    {
        found = true;
        if !is_public_ip(address.ip()) {
            return Err(DomainError::invalid_argument("remote_url_blocked").into());
        }
    }
    if !found {
        return Err(DomainError::upstream_error("remote_dns_failed").into());
    }
    Ok(url)
}

pub(crate) fn normalize_url(source: &str) -> Result<Url> {
    let url = Url::parse(source.trim())
        .map_err(|error| DomainError::invalid_argument(format!("invalid_remote_url: {error}")))?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(DomainError::invalid_argument("remote_url_blocked").into());
    }
    url.host_str()
        .ok_or_else(|| DomainError::invalid_argument("invalid_remote_url"))?;
    url.port_or_known_default()
        .ok_or_else(|| DomainError::invalid_argument("invalid_remote_url"))?;
    Ok(url)
}

fn resolve_filename(
    requested: Option<&str>,
    url: &Url,
    headers: &header::HeaderMap,
) -> Result<String> {
    let candidate = requested
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| content_disposition_filename(headers))
        .or_else(|| {
            url.path_segments()
                .and_then(|mut parts| parts.rfind(|part| !part.is_empty()))
                .map(ToOwned::to_owned)
        })
        .ok_or_else(|| DomainError::invalid_argument("remote_filename_required"))?;
    let sanitized = candidate
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return Err(DomainError::invalid_argument("remote_filename_required").into());
    }
    Ok(sanitized.to_string())
}

fn content_disposition_filename(headers: &header::HeaderMap) -> Option<String> {
    headers
        .get(header::CONTENT_DISPOSITION)?
        .to_str()
        .ok()?
        .split(';')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("filename="))
        .map(|value| value.trim_matches(['"', '\'']).to_string())
}

fn media_type_for_filename(filename: &str) -> Option<&'static str> {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        Some("application/pdf")
    } else if lower.ends_with(".docx") {
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
    } else if lower.ends_with(".xlsx") {
        Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    } else if lower.ends_with(".html") || lower.ends_with(".htm") {
        Some("text/html")
    } else if lower.ends_with(".md") {
        Some("text/markdown")
    } else if lower.ends_with(".json") {
        Some("application/json")
    } else if lower.ends_with(".txt") {
        Some("text/plain")
    } else {
        None
    }
}

fn validate_type_match(filename: &str, media_type: &str) -> Result<()> {
    let compatible = match media_type_for_filename(filename) {
        None if filename.rsplit_once('.').is_some() => false,
        None => {
            matches!(
                media_type,
                "application/pdf"
                    | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                    | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                    | "application/json"
            ) || media_type.starts_with("text/")
        }
        Some("application/pdf") => media_type == "application/pdf",
        Some(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ) => media_type == media_type_for_filename(filename).unwrap(),
        Some("text/html") => media_type == "text/html",
        Some("text/markdown" | "text/plain") => media_type.starts_with("text/"),
        Some("application/json") => {
            media_type == "application/json" || media_type.starts_with("text/")
        }
        _ => false,
    };
    if !compatible {
        return Err(DomainError::invalid_argument("remote_media_type_mismatch").into());
    }
    Ok(())
}
