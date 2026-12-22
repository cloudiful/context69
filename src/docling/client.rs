//! The one typed HTTP client for Docling Serve.
//!
//! Every remote operation of the backend goes through this client: the
//! conversion submit, the long poll, the result fetch, and the bounded
//! management reads. It performs exactly one network attempt per operation —
//! the durable task policy owns retries, backoff, and deadlines — and it
//! never echoes an endpoint, a credential, a document byte, or a raw response
//! body into an error, a log, or a debug rendering.

use std::fmt;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures::StreamExt;
use reqwest::Url;
use reqwest::multipart;

use crate::docling::DoclingConfig;
use crate::docling::error::{DoclingError, DoclingLimitKind};
use crate::docling::models::{
    ConvertedDocument, InputFormat, OutputFormat, PDF_BACKEND, ParsedResult, RemoteTaskSummary,
    SubmitRequest, TaskStatusObservation, enrichment_form_fields, parse_cancel_response,
    parse_result, parse_status_response, parse_task_list, parse_task_post, parse_task_status,
};
use crate::docling::task_id::{encode_task_id_segment, validate_task_id};

/// Maximum accepted body of one submit, status, list, or cancel answer.
const MAX_CONTROL_BODY_BYTES: usize = 1024 * 1024;

/// Maximum accepted body of one conflict answer that may name a cancelled
/// task.
///
/// The structured detail of a cancelled task is a small envelope, so a bound
/// far below the control-body limit keeps a hostile answer unreadable.
const MAX_CANCELLATION_BODY_BYTES: usize = 8192;

/// The fixed message of a task the remote reports as cancelled.
///
/// The message names the outcome and nothing else: no remote body, no remote
/// identifier, and no detail the service sent.
const CANCELLED_RESULT_MESSAGE: &str = "the remote task was cancelled";

/// Total ceiling for one remote list, cancel, or immediate-status call.
///
/// A listing either answers immediately or not at all; the conversion timeout
/// must not turn an admin refresh into a multi-second wait, and the cleanup
/// poll must not inherit the blocking client's 30s long-poll.
pub(crate) const REMOTE_OP_TIMEOUT: Duration = Duration::from_secs(5);

/// The terminal remote statuses observed via cancel and status.
///
/// Exactly the five strings the remote reports: `success`, `partial_success`,
/// `failure`, `skipped`, `cancelled`. Anything else — including `pending`,
/// `started`, and any unknown future value — is non-terminal and stays text.
fn is_terminal_status(status: &str) -> bool {
    matches!(
        status,
        "success" | "partial_success" | "failure" | "skipped" | "cancelled"
    )
}

/// One page of remote task identities.
#[derive(Debug, Clone)]
pub(crate) struct RemoteTaskPage {
    pub items: Vec<RemoteTaskSummary>,
    pub has_more: bool,
}

/// The outcome of one queued-cancel attempt.
///
/// A `200` that carries a recognized terminal status records that observed
/// terminal (not every terminal is literally `cancelled`). A `200` with a
/// non-terminal status and a `409` both mean the remote still holds the task:
/// await a terminal via status polling. `404` is a disappearance observation
/// only, never proof the route supports cancellation. `401`/`403` mean the
/// endpoint needs auth this deployment does not configure, while a `501` means
/// the endpoint does not support queued cancellation at all. Transport, `429`,
/// and every other `5xx` are retryable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteCancelOutcome {
    Terminal {
        observed_status: String,
    },
    AwaitingTerminal,
    NotFound,
    /// The endpoint requires an authentication this deployment does not
    /// configure.
    Unsupported,
    /// The endpoint does not support queued cancellation at all.
    UnsupportedCapability,
    Retryable,
    Failed,
}

/// The outcome of one immediate status read (`?wait=0`).
///
/// `200` carries the observed status text plus whether it is terminal.
/// `404` is disappearance only; `401`/`403` are unsupported; transport,
/// `429`, and `5xx` are retryable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteStatusOutcome {
    Observed {
        task_id: String,
        task_status: String,
        is_terminal: bool,
    },
    NotFound,
    Unsupported,
    Retryable,
    Failed,
}

/// The typed client for one Docling Serve endpoint.
pub(crate) struct DoclingClient {
    http: reqwest::Client,
    api_base: Url,
    timeout: Duration,
}

impl fmt::Debug for DoclingClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DoclingClient")
            .field("api_base", &"<redacted>")
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Validates one saved endpoint and returns its API root.
///
/// The endpoint must be an `http`/`https` URL without credentials. The path is
/// normalized to the `.../v1` API root exactly like the saved setting is, and
/// a query or fragment never becomes part of the request path.
pub(crate) fn api_base(base_url: &str) -> Result<Url, DoclingError> {
    let trimmed = base_url.trim();
    if trimmed.is_empty() {
        return Err(DoclingError::Validation {
            parameter: "base_url".to_string(),
            reason: "the docling endpoint must not be empty".to_string(),
        });
    }
    let parsed = Url::parse(trimmed).map_err(|_| DoclingError::Validation {
        parameter: "base_url".to_string(),
        reason: "the docling endpoint must be a valid URL".to_string(),
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(DoclingError::Validation {
            parameter: "base_url".to_string(),
            reason: "the docling endpoint must use the http or https scheme".to_string(),
        });
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DoclingError::Validation {
            parameter: "base_url".to_string(),
            reason: "the docling endpoint must not carry credentials; enter the Docling endpoint without a username or password".to_string(),
        });
    }
    let mut sanitized = parsed.clone();
    sanitized.set_query(None);
    sanitized.set_fragment(None);
    let normalized = crate::docling::api_base_url(sanitized.as_str());
    Url::parse(&normalized).map_err(|_| DoclingError::Validation {
        parameter: "base_url".to_string(),
        reason: "the docling endpoint must be a valid URL".to_string(),
    })
}

impl DoclingClient {
    /// Builds the client for the saved Docling settings.
    ///
    /// The configured connection timeout bounds one HTTP request (the async
    /// submit and every long poll), so it is clamped to the documented
    /// ceiling. The whole-document budget is `task_timeout`, which the
    /// durable task policy owns.
    pub(crate) fn new(config: &DoclingConfig) -> Result<Self, DoclingError> {
        Self::with_timeout(
            &config.connection.base_url,
            crate::docling::request_timeout(config),
        )
    }

    /// Builds the client for one explicit service root.
    ///
    /// The management operations use a short total budget so an admin refresh
    /// never waits for the conversion timeout, and a persisted job always
    /// talks to the endpoint that was captured at submit time.
    pub(crate) fn with_timeout(base_url: &str, timeout: Duration) -> Result<Self, DoclingError> {
        let api_base = api_base(base_url)?;
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .tcp_keepalive(Duration::from_secs(60))
            .pool_idle_timeout(Duration::from_secs(30))
            // One operation is one HTTP attempt: the client never retries a
            // request on its own, and it never follows a redirect to another
            // endpoint. The durable task policy owns every retry.
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| DoclingError::Configuration {
                message: "the docling http client could not be built".to_string(),
            })?;
        Ok(Self {
            http,
            api_base,
            timeout,
        })
    }

    fn url(&self, path: &str) -> Result<Url, DoclingError> {
        let joined = format!(
            "{}/{}",
            self.api_base.as_str().trim_end_matches('/'),
            path.trim_start_matches('/')
        );
        Url::parse(&joined).map_err(|_| DoclingError::Validation {
            parameter: "endpoint".to_string(),
            reason: "the docling endpoint must be a valid URL".to_string(),
        })
    }

    pub(crate) async fn pdf_defaults(&self) -> Option<(String, Option<String>)> {
        let response = self
            .http
            .get(self.url("capabilities").ok()?)
            .timeout(Duration::from_secs(1))
            .send()
            .await
            .ok()?;
        let body = read_body(
            expect_success(response).ok()?,
            MAX_CONTROL_BODY_BYTES,
            DoclingLimitKind::Control,
        )
        .await
        .ok()?;
        let value: serde_json::Value = serde_json::from_slice(&body).ok()?;
        let pipeline = value.pointer("/pipelines/default")?.as_str()?;
        match pipeline {
            "standard" => Some((pipeline.to_owned(), None)),
            "vlm" => {
                let preset = value
                    .pointer("/stages/vlm_pipeline/default")
                    .and_then(serde_json::Value::as_str)
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 96
                            && s.bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"-_./".contains(&c))
                    })
                    .map(str::to_owned);
                Some((pipeline.to_owned(), preset))
            }
            _ => None,
        }
    }

    /// Submits one document as a whole-document asynchronous conversion.
    ///
    /// The returned id is the resumable remote handle; it is validated before
    /// it is persisted so a malformed identity never reaches the task row.
    pub(crate) async fn submit(&self, request: &SubmitRequest<'_>) -> Result<String, DoclingError> {
        let form = build_form(request)?;
        let url = self.url("convert/file/async")?;
        let response = self
            .http
            .post(url)
            .multipart(form)
            .send()
            .await
            .map_err(map_transport)?;
        let response = expect_success(response)?;
        let body = read_body(response, MAX_CONTROL_BODY_BYTES, DoclingLimitKind::Control).await?;
        let task_id = parse_task_post(&body)?;
        validate_task_id(&task_id)?;
        Ok(task_id)
    }

    /// Polls one remote task through the long-poll endpoint.
    ///
    /// The long poll waits server-side for a bounded period; it is never the
    /// immediate `?wait=0` read.
    pub(crate) async fn poll_status(
        &self,
        task_id: &str,
    ) -> Result<TaskStatusObservation, DoclingError> {
        validate_task_id(task_id)?;
        let url = self.url(&format!("status/poll/{}", encode_task_id_segment(task_id)))?;
        let url = with_query(url, &[("wait", "30")]);
        let response = self.http.get(url).send().await.map_err(map_transport)?;
        let response = expect_success(response)?;
        let body = read_body(response, MAX_CONTROL_BODY_BYTES, DoclingLimitKind::Control).await?;
        let status = parse_task_status(&body)?;
        if status.task_id != task_id {
            return Err(DoclingError::IdentityMismatch);
        }
        Ok(status)
    }

    pub(crate) async fn convert_image(
        &self,
        bytes: Bytes,
        media: &'static str,
        seconds: u64,
    ) -> Result<ConvertedDocument, DoclingError> {
        let extension = media.strip_prefix("image/").unwrap_or("img");
        let part = multipart::Part::stream(bytes)
            .file_name(format!("picture.{extension}"))
            .mime_str(media)
            .map_err(|_| DoclingError::Validation {
                parameter: "file".into(),
                reason: "invalid image media type".into(),
            })?;
        let form = multipart::Form::new()
            .part("files", part)
            .text("target_type", "inbody")
            .text("from_formats", "image")
            .text("to_formats", "md")
            .text("image_export_mode", "placeholder")
            .text("document_timeout", seconds.to_string());
        let response = self
            .http
            .post(self.url("convert/file")?)
            .multipart(form)
            .send()
            .await
            .map_err(map_transport)?;
        Self::read_document(response).await
    }

    /// Fetches the converted document of one remote task.
    pub(crate) async fn fetch_result(
        &self,
        task_id: &str,
    ) -> Result<ConvertedDocument, DoclingError> {
        validate_task_id(task_id)?;
        let url = self.url(&format!("result/{}", encode_task_id_segment(task_id)))?;
        let response = self.http.get(url).send().await.map_err(map_transport)?;
        // The remote reports an explicitly cancelled task as a conflict. That
        // one answer is a terminal cancellation; every other conflict keeps
        // the plain HTTP conflict.
        if response.status().as_u16() == 409 {
            return Err(cancelled_result(response).await);
        }
        Self::read_document(response).await
    }

    async fn read_document(response: reqwest::Response) -> Result<ConvertedDocument, DoclingError> {
        let response = expect_success(response)?;
        let is_archive = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().contains("application/zip"));
        let body = read_body(
            response,
            crate::docling::MAX_DOCLING_RESPONSE_BYTES,
            DoclingLimitKind::Response,
        )
        .await?;
        if is_archive || body.starts_with(b"PK\x03\x04") {
            return Err(DoclingError::Validation {
                parameter: "result".to_string(),
                reason: "the docling result was an archive, which this client does not consume"
                    .to_string(),
            });
        }
        match parse_result(&body)? {
            ParsedResult::Failed { status, message } => {
                Err(DoclingError::TaskFailed { status, message })
            }
            ParsedResult::Document {
                processing_ms,
                markdown,
                text,
                json,
            } => Ok(ConvertedDocument {
                processing_ms,
                markdown,
                text,
                json,
            }),
        }
    }

    /// Reads one bounded page of remote task identities.
    pub(crate) async fn list_tasks(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<RemoteTaskPage, DoclingError> {
        let url = self.url("tasks")?;
        let url = with_query(
            url,
            &[
                ("limit", &limit.to_string()),
                ("offset", &offset.to_string()),
            ],
        );
        let response = self.http.get(url).send().await.map_err(map_transport)?;
        let response = expect_success(response)?;
        let body = read_body(response, MAX_CONTROL_BODY_BYTES, DoclingLimitKind::Control).await?;
        let (items, has_more) = parse_task_list(&body)?;
        Ok(RemoteTaskPage { items, has_more })
    }

    /// Cancels one queued remote task.
    pub(crate) async fn cancel_task(
        &self,
        task_id: &str,
    ) -> Result<RemoteCancelOutcome, DoclingError> {
        validate_task_id(task_id)?;
        let url = self.url(&format!("tasks/{}/cancel", encode_task_id_segment(task_id)))?;
        let response = self.http.post(url).send().await.map_err(map_transport)?;
        let status = response.status().as_u16();
        match status {
            200..=299 => {}
            401 | 403 => return Ok(RemoteCancelOutcome::Unsupported),
            404 => return Ok(RemoteCancelOutcome::NotFound),
            409 => return Ok(RemoteCancelOutcome::AwaitingTerminal),
            429 => return Ok(RemoteCancelOutcome::Retryable),
            // The remote defines this answer as a permanent capability gap:
            // it will never cancel a queued task, so it never becomes a
            // retry.
            501 => return Ok(RemoteCancelOutcome::UnsupportedCapability),
            500..=599 => return Ok(RemoteCancelOutcome::Retryable),
            _ => return Ok(RemoteCancelOutcome::Failed),
        }
        let body = read_body(response, MAX_CONTROL_BODY_BYTES, DoclingLimitKind::Control).await?;
        let (answered_task_id, task_type, task_status) = parse_cancel_response(&body)?;
        if answered_task_id != task_id || task_type.as_deref().is_some_and(str::is_empty) {
            return Err(DoclingError::IdentityMismatch);
        }
        Ok(match task_status.as_deref() {
            Some("") => RemoteCancelOutcome::Failed,
            Some(status) if is_terminal_status(status) => RemoteCancelOutcome::Terminal {
                observed_status: status.to_string(),
            },
            Some(_) => RemoteCancelOutcome::AwaitingTerminal,
            None => RemoteCancelOutcome::Failed,
        })
    }

    /// Reads the immediate status of one remote task (`?wait=0`).
    pub(crate) async fn immediate_status(
        &self,
        task_id: &str,
    ) -> Result<RemoteStatusOutcome, DoclingError> {
        validate_task_id(task_id)?;
        let url = self.url(&format!("status/poll/{}", encode_task_id_segment(task_id)))?;
        let url = with_query(url, &[("wait", "0")]);
        let response = self.http.get(url).send().await.map_err(map_transport)?;
        let status = response.status().as_u16();
        match status {
            200..=299 => {}
            401 | 403 => return Ok(RemoteStatusOutcome::Unsupported),
            404 => return Ok(RemoteStatusOutcome::NotFound),
            429 => return Ok(RemoteStatusOutcome::Retryable),
            500..=599 => return Ok(RemoteStatusOutcome::Retryable),
            _ => return Ok(RemoteStatusOutcome::Failed),
        }
        let body = read_body(response, MAX_CONTROL_BODY_BYTES, DoclingLimitKind::Control).await?;
        let (answered_task_id, task_status, task_type) = parse_status_response(&body)?;
        if answered_task_id != task_id || task_type.as_deref().is_some_and(str::is_empty) {
            return Err(DoclingError::IdentityMismatch);
        }
        let Some(task_status) = task_status else {
            return Ok(RemoteStatusOutcome::Failed);
        };
        if task_status.is_empty() {
            return Ok(RemoteStatusOutcome::Failed);
        }
        Ok(RemoteStatusOutcome::Observed {
            task_id: answered_task_id,
            is_terminal: is_terminal_status(&task_status),
            task_status,
        })
    }
}

fn with_query(mut url: Url, pairs: &[(&str, &str)]) -> Url {
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in pairs {
            query.append_pair(key, value);
        }
    }
    url
}

/// The output formats the remote protocol names, in the order it names them.
///
/// The vocabulary is complete even though a conversion asks for one output
/// today: the text and JSON exports stay part of the protocol, and the result
/// of an older submission still carries them.
const PROTOCOL_OUTPUT_FORMATS: [OutputFormat; 3] =
    [OutputFormat::Md, OutputFormat::Text, OutputFormat::Json];

/// Builds the multipart body of one conversion submission.
fn build_form(request: &SubmitRequest<'_>) -> Result<multipart::Form, DoclingError> {
    let part = multipart::Part::stream(Bytes::clone(request.bytes))
        .file_name(request.filename.to_string())
        .mime_str(request.media_type)
        .map_err(|_| DoclingError::Validation {
            parameter: "file".to_string(),
            reason: "the document media type is not a valid multipart value".to_string(),
        })?;

    let mut form = multipart::Form::new()
        .part("files", part)
        .text("target_type", "inbody")
        .text("from_formats", request.input_format.as_from_formats())
        // Every conversion names the image export mode explicitly, with or
        // without a VLM bundle: the remote then exports placeholders instead
        // of inline images.
        .text("image_export_mode", "placeholder");
    // The requested outputs are sent in the order the remote protocol names
    // them, so the wire form of one document does not depend on the order the
    // caller listed them in.
    for format in PROTOCOL_OUTPUT_FORMATS
        .iter()
        .copied()
        .filter(|format| request.output_formats.contains(format))
    {
        form = form.text("to_formats", format.as_api_value());
    }
    if request.input_format == InputFormat::Pdf {
        form = form.text("pdf_backend", PDF_BACKEND);
    }
    if request.input_format == InputFormat::Html {
        form = form.text("include_images", "true");
    }
    if let Some(fields) = enrichment_form_fields(request)? {
        if request.input_format != InputFormat::Html {
            form = form.text("do_ocr", bool_value(fields.do_ocr));
            if fields.do_ocr {
                form = form.text("ocr_preset", fields.ocr_preset);
            }
        }
        form = form
            .text(
                "do_picture_description",
                bool_value(fields.do_picture_description),
            )
            .text("do_code_enrichment", bool_value(fields.do_code_enrichment))
            .text(
                "do_formula_enrichment",
                bool_value(fields.do_formula_enrichment),
            );
        if let Some(preset) = fields.picture_description_preset {
            form = form.text("picture_description_preset", preset);
        }
        if let Some(config) = fields.vlm_pipeline_custom_config {
            form = form.text("vlm_pipeline_custom_config", config);
        }
        if let Some(config) = fields.picture_description_custom_config {
            form = form.text("picture_description_custom_config", config);
        }
        if let Some(config) = fields.code_formula_custom_config {
            form = form.text("code_formula_custom_config", config);
        }
    }
    Ok(form)
}

/// The Docling form spelling of one boolean toggle.
fn bool_value(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

/// Turns a non-success answer into a typed failure without reading its body.
fn expect_success(response: reqwest::Response) -> Result<reqwest::Response, DoclingError> {
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(response);
    }
    Err(DoclingError::Http { status })
}

/// Classifies one conflict answer of the result endpoint.
///
/// Only the structured cancellation detail is a cancellation. An unrelated
/// conflict, a body that is not valid JSON, and a body above the bound stay
/// the plain HTTP conflict, so no conflict is ever mistaken for a cancelled
/// task and no part of the body ever reaches the error.
async fn cancelled_result(response: reqwest::Response) -> DoclingError {
    let cancelled = match read_body(
        response,
        MAX_CANCELLATION_BODY_BYTES,
        DoclingLimitKind::Cancellation,
    )
    .await
    {
        Ok(body) => crate::docling::models::is_cancelled_conflict(&body),
        Err(_) => false,
    };
    if cancelled {
        return DoclingError::TaskFailed {
            status: "cancelled".to_string(),
            message: CANCELLED_RESULT_MESSAGE.to_string(),
        };
    }
    DoclingError::Http { status: 409 }
}

/// Reads one answer body within its bound.
///
/// Both a declared length above the bound and a streamed body that grows past
/// it are rejected, so a missing length never turns into an unbounded read.
///
/// The two rejections report different numbers on purpose: a declared length
/// is what the answer announced, and a streamed body reports the bytes that
/// had arrived when the bound was crossed. Neither number is a measured
/// total, and the body itself never reaches the error.
async fn read_body(
    response: reqwest::Response,
    limit: usize,
    kind: DoclingLimitKind,
) -> Result<Bytes, DoclingError> {
    if let Some(length) = response.content_length()
        && length > limit as u64
    {
        return Err(DoclingError::ResultTooLarge {
            limit,
            kind,
            declared: Some(length),
            observed_at_least: None,
        });
    }
    let mut body = BytesMut::with_capacity(0);
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| DoclingError::Transport {
            message: "the docling response could not be read".to_string(),
        })?;
        let observed = body.len().saturating_add(chunk.len());
        if observed > limit {
            return Err(DoclingError::ResultTooLarge {
                limit,
                kind,
                declared: None,
                observed_at_least: Some(u64::try_from(observed).unwrap_or(u64::MAX)),
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body.freeze())
}

/// Classifies one transport failure without echoing its message.
fn map_transport(error: reqwest::Error) -> DoclingError {
    if error.is_timeout() {
        return DoclingError::Timeout;
    }
    if error.is_builder() {
        return DoclingError::Validation {
            parameter: "request".to_string(),
            reason: "the docling request could not be built".to_string(),
        };
    }
    if error.is_connect() {
        return DoclingError::Transport {
            message: "the docling endpoint could not be reached".to_string(),
        };
    }
    if error.is_body() || error.is_decode() {
        return DoclingError::Transport {
            message: "the docling response could not be read".to_string(),
        };
    }
    DoclingError::Transport {
        message: "the docling request failed".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::*;
    use crate::docling::models::VlmSettings;

    async fn form_body(request: &SubmitRequest<'_>) -> Vec<u8> {
        let form = build_form(request).expect("the submission form should build");
        let mut stream = form.into_stream();
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            body.extend_from_slice(&chunk.expect("the multipart body should stream"));
        }
        body
    }

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn field_value(body: &[u8], name: &str) -> Option<Vec<u8>> {
        let needle = format!("name=\"{name}\"");
        let position = find(body, needle.as_bytes())?;
        let start = position + needle.len();
        let separator = find(&body[start..], b"\r\n\r\n")? + start + 4;
        let end = find(&body[separator..], b"\r\n")? + separator;
        Some(body[separator..end].to_vec())
    }

    fn assert_field(body: &[u8], name: &str, value: &str) {
        assert_eq!(
            field_value(body, name).as_deref(),
            Some(value.as_bytes()),
            "the wire body should carry {name}={value}"
        );
    }

    fn assert_no_field(body: &[u8], name: &str) {
        assert!(
            field_value(body, name).is_none(),
            "the wire body should not carry {name}"
        );
    }

    fn field_json(body: &[u8], name: &str) -> Option<serde_json::Value> {
        let value = field_value(body, name)?;
        serde_json::from_slice(&value).ok()
    }

    #[tokio::test]
    async fn the_enabled_pdf_submission_omits_the_pipeline_field() {
        let bytes = Bytes::from_static(b"%PDF-1.7\n");
        let outputs = [OutputFormat::Md];
        let submission = SubmitRequest {
            filename: "a.pdf",
            media_type: "application/pdf",
            bytes: &bytes,
            input_format: InputFormat::Pdf,
            output_formats: &outputs,
            vlm: None,
            picture_description_preset: Some("minimax"),
            ocr_preset: "rapidocr",
            do_ocr: true,
            do_picture_description: true,
            do_code_enrichment: false,
            do_formula_enrichment: true,
        };

        let body = form_body(&submission).await;

        assert_no_field(&body, "pipeline");
        assert_field(&body, "target_type", "inbody");
        assert_field(&body, "from_formats", "pdf");
        assert_field(&body, "to_formats", "md");
        assert_field(&body, "image_export_mode", "placeholder");
        assert_field(&body, "pdf_backend", PDF_BACKEND);
        assert_field(&body, "ocr_preset", "rapidocr");
        assert_field(&body, "do_ocr", "true");
        assert_field(&body, "do_picture_description", "true");
        assert_field(&body, "do_code_enrichment", "false");
        assert_field(&body, "do_formula_enrichment", "true");
        assert_field(&body, "picture_description_preset", "minimax");
        assert_no_field(&body, "vlm_pipeline_custom_config");
        assert_no_field(&body, "picture_description_custom_config");
        assert_no_field(&body, "code_formula_custom_config");
        assert!(
            find(&body, b"name=\"pipeline\"").is_none(),
            "the wire body should not carry the pipeline field"
        );
    }

    #[tokio::test]
    async fn the_disabled_toggles_stay_explicit() {
        let bytes = Bytes::from_static(b"%PDF-1.7\n");
        let outputs = [OutputFormat::Md];
        let submission = SubmitRequest {
            filename: "a.pdf",
            media_type: "application/pdf",
            bytes: &bytes,
            input_format: InputFormat::Pdf,
            output_formats: &outputs,
            vlm: None,
            picture_description_preset: None,
            ocr_preset: "rapidocr",
            do_ocr: false,
            do_picture_description: false,
            do_code_enrichment: false,
            do_formula_enrichment: false,
        };

        let body = form_body(&submission).await;

        assert_no_field(&body, "pipeline");
        assert_field(&body, "do_ocr", "false");
        assert_field(&body, "do_picture_description", "false");
        assert_field(&body, "do_code_enrichment", "false");
        assert_field(&body, "do_formula_enrichment", "false");
        assert_no_field(&body, "picture_description_preset");
    }

    #[tokio::test]
    async fn the_docx_submission_omits_the_pipeline_field_without_a_pdf_backend() {
        let bytes = Bytes::from_static(b"docx-bytes");
        let outputs = [OutputFormat::Md];
        let submission = SubmitRequest {
            filename: "a.docx",
            media_type: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            bytes: &bytes,
            input_format: InputFormat::Docx,
            output_formats: &outputs,
            vlm: None,
            picture_description_preset: None,
            ocr_preset: "rapidocr",
            do_ocr: true,
            do_picture_description: false,
            do_code_enrichment: false,
            do_formula_enrichment: true,
        };

        let body = form_body(&submission).await;

        assert_no_field(&body, "pipeline");
        assert_field(&body, "from_formats", "docx");
        assert_field(&body, "do_ocr", "true");
        assert_no_field(&body, "pdf_backend");
    }

    #[tokio::test]
    async fn the_xlsx_submission_omits_the_pipeline_field_without_enrichment() {
        let bytes = Bytes::from_static(b"xlsx-bytes");
        let outputs = [OutputFormat::Json];
        let submission = SubmitRequest {
            filename: "a.xlsx",
            media_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            bytes: &bytes,
            input_format: InputFormat::Xlsx,
            output_formats: &outputs,
            vlm: None,
            picture_description_preset: None,
            ocr_preset: "rapidocr",
            do_ocr: true,
            do_picture_description: false,
            do_code_enrichment: false,
            do_formula_enrichment: true,
        };

        let body = form_body(&submission).await;

        assert_no_field(&body, "pipeline");
        assert_field(&body, "from_formats", "xlsx");
        assert_field(&body, "to_formats", "json");
        assert_no_field(&body, "ocr_preset");
        assert_no_field(&body, "do_ocr");
        assert_no_field(&body, "pdf_backend");
    }

    #[tokio::test]
    async fn the_vlm_submission_keeps_its_custom_configuration() {
        let bytes = Bytes::from_static(b"%PDF-1.7\n");
        let outputs = [OutputFormat::Md];
        let vlm = VlmSettings {
            openai_base_url: "https://provider.example/v1".to_string(),
            api_key: "provider-secret".to_string(),
            vlm_pipeline_model: "vision-model".to_string(),
            picture_description_model: "picture-model".to_string(),
            code_formula_model: "code-model".to_string(),
        };
        let submission = SubmitRequest {
            filename: "a.pdf",
            media_type: "application/pdf",
            bytes: &bytes,
            input_format: InputFormat::Pdf,
            output_formats: &outputs,
            vlm: Some(&vlm),
            picture_description_preset: Some("minimax"),
            ocr_preset: "rapidocr",
            do_ocr: true,
            do_picture_description: true,
            do_code_enrichment: true,
            do_formula_enrichment: true,
        };

        let body = form_body(&submission).await;

        assert_no_field(&body, "pipeline");
        assert_field(&body, "do_picture_description", "true");
        assert_field(&body, "picture_description_preset", "minimax");
        assert_no_field(&body, "picture_description_custom_config");
        let pipeline_config = field_json(&body, "vlm_pipeline_custom_config")
            .expect("the vlm custom configuration should stay on the wire");
        assert!(pipeline_config.get("batch_size").is_none());
        assert_eq!(
            pipeline_config.get("scale").and_then(|v| v.as_f64()),
            Some(1.0)
        );
        assert_eq!(
            pipeline_config
                .get("force_backend_text")
                .and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            pipeline_config
                .get("engine_options")
                .and_then(|options| options.get("engine_type"))
                .and_then(|v| v.as_str()),
            Some("api_openai")
        );
        assert_eq!(
            pipeline_config
                .get("model_spec")
                .and_then(|spec| spec.get("name"))
                .and_then(|v| v.as_str()),
            Some("vision-model")
        );
        assert_eq!(
            pipeline_config.get("max_size"),
            Some(&serde_json::Value::Null)
        );
    }

    #[tokio::test]
    async fn the_vlm_picture_description_without_a_preset_omits_the_unset_fields() {
        let bytes = Bytes::from_static(b"%PDF-1.7\n");
        let outputs = [OutputFormat::Md];
        let vlm = VlmSettings {
            openai_base_url: "https://provider.example/v1".to_string(),
            api_key: "provider-secret".to_string(),
            vlm_pipeline_model: "vision-model".to_string(),
            picture_description_model: "picture-model".to_string(),
            code_formula_model: "code-model".to_string(),
        };
        let submission = SubmitRequest {
            filename: "a.pdf",
            media_type: "application/pdf",
            bytes: &bytes,
            input_format: InputFormat::Pdf,
            output_formats: &outputs,
            vlm: Some(&vlm),
            picture_description_preset: None,
            ocr_preset: "rapidocr",
            do_ocr: true,
            do_picture_description: true,
            do_code_enrichment: false,
            do_formula_enrichment: false,
        };

        let body = form_body(&submission).await;

        assert_no_field(&body, "pipeline");
        assert_field(&body, "do_picture_description", "true");
        assert_no_field(&body, "picture_description_preset");
        let picture_config = field_json(&body, "picture_description_custom_config")
            .expect("the picture description custom configuration should be on the wire");
        assert!(picture_config.get("prompt").is_none());
        assert!(picture_config.get("generation_config").is_none());
        assert_eq!(
            picture_config.get("scale").and_then(|v| v.as_f64()),
            Some(1.0)
        );
        assert_eq!(
            picture_config
                .get("engine_options")
                .and_then(|options| options.get("engine_type"))
                .and_then(|v| v.as_str()),
            Some("api_openai")
        );
        assert_eq!(
            picture_config
                .get("model_spec")
                .and_then(|spec| spec.get("name"))
                .and_then(|v| v.as_str()),
            Some("picture-model")
        );
        assert_eq!(
            picture_config
                .get("model_spec")
                .and_then(|spec| spec.get("prompt"))
                .and_then(|v| v.as_str()),
            Some("Describe this image in a few sentences.")
        );
    }
}
