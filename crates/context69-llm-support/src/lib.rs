//! Shared transport primitives for LLM-backed providers.
//!
//! Translation keeps its own request payloads, tool names,
//! prompts, schemas, token policies, result validation, and domain error
//! types. This crate only owns the duplicated wire mechanics: endpoint
//! normalization, non-empty model/key/kind validation, provider HTTP request
//! execution, successful JSON decoding, structured HTTP/JSON errors, and the
//! common OpenAI Chat/Responses plus Anthropic tool-call payload extraction.

pub mod structured;

pub use structured::{LlmSchemaError, StructuredToolCall, structured_tool_call, validate_schema};

use anyhow::{Context, Result};
use serde_json::Value;

/// Structured error for non-2xx provider HTTP responses.
#[derive(Debug)]
pub struct LlmHttpError {
    pub status: u16,
    pub body: String,
}

impl std::fmt::Display for LlmHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LLM provider returned {}: {}", self.status, self.body)
    }
}

impl std::error::Error for LlmHttpError {}

/// Structured error for provider responses that are not usable JSON.
#[derive(Debug)]
pub struct LlmPayloadError(pub String);

impl std::fmt::Display for LlmPayloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for LlmPayloadError {}

/// Append `suffix` to a configured base endpoint, tolerating a trailing `/`.
///
/// Returns the endpoint unchanged when it already ends with `suffix`, so a
/// fully qualified endpoint keeps working without producing a doubled path.
pub fn normalize_endpoint(endpoint: Option<&str>, suffix: &str) -> Result<String> {
    let endpoint = endpoint.context("LLM endpoint is not configured")?;
    if endpoint.ends_with(suffix) {
        Ok(endpoint.to_string())
    } else {
        Ok(format!("{}{}", endpoint.trim_end_matches('/'), suffix))
    }
}

/// Require a configured, non-empty provider model name.
pub fn require_model(model: Option<&str>) -> Result<&str> {
    model
        .filter(|value| !value.is_empty())
        .context("LLM model is not configured")
}

/// Require a configured, non-empty provider API key.
pub fn require_api_key(api_key: Option<&str>) -> Result<&str> {
    api_key
        .filter(|value| !value.is_empty())
        .context("LLM api_key is not configured")
}

/// Require a configured, non-empty provider API kind.
pub fn require_api_kind(api_kind: Option<&str>) -> Result<&str> {
    api_kind
        .filter(|value| !value.is_empty())
        .context("LLM api kind is not configured")
}

/// Decode a provider HTTP response into JSON, mapping non-2xx statuses to
/// [`LlmHttpError`] and undecodable bodies to [`LlmPayloadError`].
pub async fn decode_successful_json(response: reqwest::Response) -> Result<Value> {
    let status = response.status();
    let text = response.text().await?;
    if !status.is_success() {
        return Err(anyhow::Error::new(LlmHttpError {
            status: status.as_u16(),
            body: text,
        }));
    }
    serde_json::from_str(&text).map_err(|err| {
        anyhow::Error::new(LlmPayloadError(format!("LLM response is not JSON: {err}")))
    })
}

/// Send an already-built provider request and decode the successful JSON body.
pub async fn send_and_decode(builder: reqwest::RequestBuilder) -> Result<Value> {
    let response = builder.send().await?;
    decode_successful_json(response).await
}

/// Extract the tool-call payload for a provider API kind.
///
/// Chat Completions nests stringified JSON under the first tool call,
/// Responses nests stringified JSON under the first `function_call` output,
/// and Anthropic Messages carries the parsed `input` of the first `tool_use`
/// block. Returns `None` for unknown kinds or missing payloads.
pub fn extract_tool_payload(api_kind: &str, value: &Value) -> Option<Value> {
    match api_kind {
        "openai_chat_completions" => value
            .pointer("/choices/0/message/tool_calls/0/function/arguments")
            .and_then(Value::as_str)
            .and_then(|text| serde_json::from_str(text).ok()),
        "openai_responses" => value
            .get("output")?
            .as_array()?
            .iter()
            .find(|item| item.get("type").and_then(Value::as_str) == Some("function_call"))?
            .get("arguments")
            .and_then(Value::as_str)
            .and_then(|text| serde_json::from_str(text).ok()),
        "anthropic_messages" => value
            .get("content")?
            .as_array()?
            .iter()
            .find(|item| item.get("type").and_then(Value::as_str) == Some("tool_use"))?
            .get("input")
            .cloned(),
        _ => None,
    }
}
