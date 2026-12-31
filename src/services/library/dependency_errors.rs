use super::LibraryDependency;
use crate::domain_errors::{DomainError, find_domain_error};

pub(super) fn dependency_is_transient(
    dependency: LibraryDependency,
    error: &anyhow::Error,
) -> bool {
    if let Some(typed) = find_domain_error(error)
        && let Some(decision) = typed_transient_for_dependency(dependency, typed, error)
    {
        return decision;
    }
    let message = error_chain_message(error);
    if message.contains("dimension mismatch")
        || message.contains("embedding count does not match")
        || message.contains("validation")
        || message.contains("unsupported")
    {
        return false;
    }

    match dependency.canonical() {
        LibraryDependency::S3 => is_s3_transient_error(error),
        LibraryDependency::Docling => {
            message.contains("timeout")
                || message.contains("timed out")
                || message.contains("connect")
                || message.contains("connection")
                || message.contains("transport")
                || message.contains("http 429")
                || message.contains("http 5")
                || message.contains("status 429")
                || message.contains("status 5")
                || status_is_too_many_requests(&message)
                || status_is_server_error(&message)
                || message.contains("temporar")
                // DNS / name-resolution failures must stay transient with
                // backoff (issue #176). They carry no HTTP status and must
                // never be mistaken for `configuration:` auth errors.
                || message.contains("dns")
                || message.contains("resolve")
                || message.contains("getaddrinfo")
                || message.contains("name or service")
                || message.contains("no such host")
                || message.contains("network")
                || message.contains("unreachable")
                || message.contains("eai_")
        }
        LibraryDependency::Embedding => is_embedding_transient(&message),
        LibraryDependency::Qdrant => is_qdrant_transient(&message),
        LibraryDependency::EmbeddingVector => is_embedding_transient(&message),
    }
}

/// Typed fast-path for `dependency_is_transient`.
///
/// Permanent [`DomainError`] variants are never transient, regardless of
/// message text. Transient variants (`RateLimited`, `Unavailable`,
/// `UpstreamError`, `UpstreamTimeout`) still require gate attribution via the
/// dependency substring so qdrant failures do not trip the embedding gate
/// and vice versa; the SQL `ILIKE` classifiers on persisted `last_error`
/// strings are intentionally untouched. Returns `None` when the error
/// carries no typed variant or when attribution needs the legacy substring
/// fallback.
fn typed_transient_for_dependency(
    dependency: LibraryDependency,
    typed: &DomainError,
    error: &anyhow::Error,
) -> Option<bool> {
    match typed {
        DomainError::InvalidArgument(_)
        | DomainError::Unauthorized(_)
        | DomainError::Forbidden(_)
        | DomainError::NotFound(_)
        | DomainError::Conflict(_)
        | DomainError::PayloadTooLarge(_)
        | DomainError::UnprocessableEntity(_)
        | DomainError::Internal(_) => Some(false),
        DomainError::RateLimited(_)
        | DomainError::Unavailable(_)
        | DomainError::UpstreamError(_)
        | DomainError::UpstreamTimeout(_) => {
            let message = error_chain_message(error);
            let attributed = match dependency.canonical() {
                LibraryDependency::S3 => {
                    message.contains("s3")
                        || message.contains("runtime is unavailable")
                        || message.contains("runtime unavailable")
                }
                LibraryDependency::Docling => {
                    message.contains("docling")
                        || message.contains("dns")
                        || message.contains("resolve")
                        || message.contains("timeout")
                        || message.contains("transport")
                        || message.contains("connect")
                }
                LibraryDependency::Embedding | LibraryDependency::EmbeddingVector => {
                    message.contains("embedding")
                        || message.contains("runtime is unavailable")
                        || message.contains("runtime unavailable")
                }
                LibraryDependency::Qdrant => {
                    message.contains("qdrant")
                        || message.contains("runtime is unavailable")
                        || message.contains("runtime unavailable")
                }
            };
            if attributed { Some(true) } else { None }
        }
    }
}

fn is_embedding_transient(message: &str) -> bool {
    message.contains("embedding upstream transport error")
        || message.contains("runtime is unavailable")
        || message.contains("runtime unavailable")
        || (message.contains("embedding request failed")
            && (status_is_too_many_requests(message) || status_is_server_error(message)))
}

fn is_qdrant_transient(message: &str) -> bool {
    // Runtime unavailable is a shared degraded state that should trip both
    // gates when the vector runtime cannot be built, even if the message
    // does not yet carry a qdrant substring.
    if message.contains("runtime is unavailable") || message.contains("runtime unavailable") {
        return true;
    }
    if !message.contains("qdrant") {
        return false;
    }
    message.contains("connect")
        || message.contains("connection")
        || message.contains("timeout")
        || message.contains("timed out")
        || message.contains("transport")
        || status_is_too_many_requests(message)
        || status_is_server_error(message)
}

/// The exact messages the shared vector runtime uses for its own
/// unavailability. Only these fixed sentences qualify: a generic failure that
/// merely mentions vectors or a runtime must keep its original classification.
const VECTOR_RUNTIME_UNAVAILABLE_SIGNALS: &[&str] = &[
    "vector index is rebuilding or unavailable",
    "vector index is unavailable",
];

/// Whether `error` is the shared vector runtime reporting that it cannot serve
/// vector work yet (a rebuild fence or no published runtime pair).
pub(super) fn is_vector_runtime_unavailable(error: &anyhow::Error) -> bool {
    let message = error_chain_message(error);
    VECTOR_RUNTIME_UNAVAILABLE_SIGNALS
        .iter()
        .any(|signal| message.contains(signal))
}

pub(super) fn is_configuration_error(error: &anyhow::Error) -> bool {
    let message = error_chain_message(error);
    message.contains("not configured")
        || message.contains("missing configuration")
        || message.contains("configuration error")
        || message.contains("configuration:")
        || message.contains("optional vlm runtime config is incomplete")
        || message.contains("configinvalid")
        || message.contains("kind=configinvalid")
        || message.contains("permissiondenied")
        || message.contains("access denied")
        || message.contains("authentication")
        || message.contains("unauthorized")
        || message.contains("forbidden")
        || message.contains("permission denied")
        || status_is_authentication_error(&message)
}

pub(super) fn is_s3_error(error: &anyhow::Error) -> bool {
    let message = error_chain_message(error);
    message.contains("s3 dependency unavailable")
        || message.contains("s3 operation")
        || message.contains("s3 connection")
}

pub(super) fn is_s3_transient_error(error: &anyhow::Error) -> bool {
    let message = error_chain_message(error);
    if is_configuration_error(error) || s3_error_is_permanent(error) {
        return false;
    }

    s3_error_is_transport_failure(error)
        || message.contains("timeout")
        || message.contains("timed out")
        || message.contains("s3 dependency unavailable: state=")
        || message.contains("connect")
        || message.contains("connection")
        || message.contains("transport")
        || message.contains("network")
        || message.contains("kind=ratelimited")
        || status_is_too_many_requests(&message)
        || status_is_server_error(&message)
}

pub(super) fn is_s3_attempt_retryable(error: &opendal::Error) -> bool {
    if s3_opendal_error_is_permanent(error) {
        return false;
    }

    let message = error.to_string().to_ascii_lowercase();
    match error.kind() {
        opendal::ErrorKind::RateLimited => true,
        opendal::ErrorKind::Unexpected => {
            error.is_temporary()
                || contains_transport_signal(&message)
                || status_is_too_many_requests(&message)
                || status_is_server_error(&message)
        }
        _ => false,
    }
}

fn s3_error_is_permanent(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<opendal::Error>()
            .is_some_and(s3_opendal_error_is_permanent)
    }) || {
        let message = error_chain_message(error);
        message.contains("kind=notfound")
            || message.contains("kind=permissiondenied")
            || message.contains("kind=unsupported")
            || message.contains("kind=configinvalid")
            || message.contains("kind=alreadyexists")
            || message.contains("kind=conditionnotmatch")
            || message.contains("authentication")
            || message.contains("unauthorized")
            || message.contains("forbidden")
            || message.contains("permission denied")
            || message.contains("not found")
            || status_is_client_error(&message)
    }
}

fn s3_opendal_error_is_permanent(error: &opendal::Error) -> bool {
    matches!(
        error.kind(),
        opendal::ErrorKind::NotFound
            | opendal::ErrorKind::PermissionDenied
            | opendal::ErrorKind::Unsupported
            | opendal::ErrorKind::ConfigInvalid
            | opendal::ErrorKind::AlreadyExists
            | opendal::ErrorKind::ConditionNotMatch
            | opendal::ErrorKind::IsADirectory
            | opendal::ErrorKind::NotADirectory
            | opendal::ErrorKind::IsSameFile
            | opendal::ErrorKind::RangeNotSatisfied
    )
}

fn error_chain_message(error: &anyhow::Error) -> String {
    error
        .chain()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" | ")
        .to_ascii_lowercase()
}

fn s3_error_is_transport_failure(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        if let Some(opendal_error) = cause.downcast_ref::<opendal::Error>() {
            return is_s3_attempt_retryable(opendal_error);
        }
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io_error| {
                matches!(
                    io_error.kind(),
                    std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::ConnectionRefused
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::NotConnected
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                )
            })
    })
}

fn contains_transport_signal(message: &str) -> bool {
    message.contains("timeout")
        || message.contains("timed out")
        || message.contains("connect")
        || message.contains("connection")
        || message.contains("transport")
        || message.contains("network")
}

/// Split on non-alphanumeric boundaries so hex UUID fragments such as
/// `401de82e` stay a single token and never match a standalone `401`/`403`.
/// The previous `!is_ascii_digit` split treated the `d` in `401de82e` as a
/// delimiter and misclassified DNS errors carrying a UUID as auth failures
/// (issue #176). Ports such as `:5001` stay a single 4-digit token and are
/// excluded by the length checks below.
fn split_status_tokens(message: &str) -> impl Iterator<Item = &str> {
    message.split(|character: char| !character.is_ascii_alphanumeric())
}

fn is_three_digit_code(part: &str) -> bool {
    part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit())
}

fn status_is_too_many_requests(message: &str) -> bool {
    split_status_tokens(message).any(|part| part == "429")
}

fn status_is_authentication_error(message: &str) -> bool {
    split_status_tokens(message).any(|part| part == "401" || part == "403")
}

fn status_is_client_error(message: &str) -> bool {
    split_status_tokens(message)
        .filter(|part| is_three_digit_code(part) && *part != "429")
        .any(|part| part.starts_with('4'))
}

fn status_is_server_error(message: &str) -> bool {
    split_status_tokens(message)
        .filter(|part| is_three_digit_code(part))
        .any(|part| part.starts_with('5'))
}

pub(super) fn redact_dependency_error(error: &anyhow::Error) -> String {
    let message = error.to_string();
    if message.chars().count() <= 1000 {
        message
    } else {
        format!("{}...", message.chars().take(1000).collect::<String>())
    }
}
