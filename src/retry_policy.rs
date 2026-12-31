//! One typed retry policy for every task-facing failure.
//!
//! The worker used to decide whether a failure may be retried by scanning the
//! failure message for words such as "invalid" or "not found". That both missed
//! the failures that matter most — a body that is too large, a permission
//! error, a rejected upload — and hid transient failures whose message merely
//! mentioned one of those words.
//!
//! This module classifies a failure from its typed error chain instead, so the
//! decision never depends on the text a provider happened to use. Every
//! task-facing failure path shares the decision: a deterministic failure stops
//! after its first attempt, an unknown failure keeps the existing transient
//! behaviour and backoff.

use std::io;

use anyhow::Error;

use crate::domain_errors::DomainError;

/// How the task worker treats one failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureClass {
    /// The same request fails the same way again, so the item fails without an
    /// automatic retry. A manual retry stays available once the cause is fixed.
    Deterministic,
    /// The failure may succeed on a later attempt, so the existing backoff
    /// applies.
    Transient,
}

/// A failure whose producer proved it deterministic.
///
/// The marker exists for the few failures whose wire identity must not change:
/// a deterministic upstream failure keeps its own error code and message, and
/// only the retry decision differs.
#[derive(Debug)]
pub(crate) struct DeterministicFailure {
    source: Error,
}

impl std::fmt::Display for DeterministicFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.source.fmt(formatter)
    }
}

impl std::error::Error for DeterministicFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// Mark one failure as deterministic without changing its message or its typed
/// cause.
pub(crate) fn mark_deterministic(error: impl Into<Error>) -> Error {
    Error::new(DeterministicFailure {
        source: error.into(),
    })
}

/// Classify one failure.
///
/// The order of the rules is the policy: an explicit marker wins over every
/// typed default, a hard domain variant wins over an HTTP status, and an
/// unknown failure stays transient.
pub(crate) fn classify(error: &Error) -> FailureClass {
    let causes: Vec<&(dyn std::error::Error + 'static)> = error.chain().collect();

    // An explicit retry marker keeps its existing meaning: the caller proved
    // the failure is worth another attempt.
    if causes.iter().any(|cause| {
        cause
            .downcast_ref::<crate::retry::RetryableError>()
            .is_some()
    }) {
        return FailureClass::Transient;
    }

    // A deterministic marker wins over the typed defaults.
    if causes
        .iter()
        .any(|cause| cause.downcast_ref::<DeterministicFailure>().is_some())
    {
        return FailureClass::Deterministic;
    }

    // A hard domain variant is deterministic: the request itself is wrong.
    for domain in domain_errors(error) {
        match domain {
            DomainError::InvalidArgument(_)
            | DomainError::Unauthorized(_)
            | DomainError::Forbidden(_)
            | DomainError::NotFound(_)
            | DomainError::PayloadTooLarge(_)
            | DomainError::UnprocessableEntity(_) => return FailureClass::Deterministic,
            _ => {}
        }
    }

    // An explicit HTTP status refines a broad upstream failure. It never
    // overrides a hard domain variant, which was decided above.
    if let Some(status) = http_status(&causes) {
        return status_class(status);
    }

    // A request that could not even be built fails the same way again.
    for cause in &causes {
        if let Some(error) = cause.downcast_ref::<reqwest::Error>()
            && error.is_builder()
        {
            return FailureClass::Deterministic;
        }
    }

    // Typed Docling failures: a rejected parameter, a missing configuration
    // value, an oversized answer, and a terminal remote failure never become
    // valid on their own. A parse failure keeps its provenance erased — the
    // client maps every unreadable response body to it, so an interrupted
    // body collection and an invalid answer are indistinguishable — and an
    // unknown transport failure says nothing about the next attempt. Both
    // stay transient.
    for cause in &causes {
        if let Some(provider) = cause.downcast_ref::<crate::docling::DoclingError>() {
            return match provider {
                crate::docling::DoclingError::Configuration { .. }
                | crate::docling::DoclingError::Validation { .. }
                | crate::docling::DoclingError::ResultTooLarge { .. }
                | crate::docling::DoclingError::TaskFailed { .. }
                | crate::docling::DoclingError::IdentityMismatch => FailureClass::Deterministic,
                crate::docling::DoclingError::Http { status } => status_class(*status),
                crate::docling::DoclingError::Transport { .. }
                | crate::docling::DoclingError::Timeout
                | crate::docling::DoclingError::Parse { .. } => FailureClass::Transient,
            };
        }
    }

    // Filesystem failures: a missing, unreadable or malformed input does not
    // become valid on its own. A reset, refused or aborted connection and an
    // unknown kind stay transient.
    for cause in &causes {
        if let Some(error) = cause.downcast_ref::<io::Error>() {
            return io_class(error.kind());
        }
    }

    FailureClass::Transient
}

/// Whether the worker may retry the failure automatically.
pub(crate) fn is_transient(error: &Error) -> bool {
    classify(error) == FailureClass::Transient
}

/// Every [`DomainError`] in the chain, including one attached as an anyhow
/// context.
fn domain_errors(error: &Error) -> Vec<&DomainError> {
    let mut found = Vec::new();
    if let Some(domain) = error.downcast_ref::<DomainError>() {
        found.push(domain);
    }
    found.extend(
        error
            .chain()
            .filter_map(|cause| cause.downcast_ref::<DomainError>()),
    );
    found
}

/// The first explicit HTTP status carried by the chain.
fn http_status(causes: &[&(dyn std::error::Error + 'static)]) -> Option<u16> {
    for cause in causes {
        if let Some(error) = cause.downcast_ref::<reqwest::Error>()
            && let Some(status) = error.status()
        {
            return Some(status.as_u16());
        }
    }
    None
}

/// How one HTTP status is treated.
///
/// A request timeout, a too-early request, a rate limit, a conflict and every
/// server error may succeed later. Every other client error is a request the
/// server refused and stays refused.
fn status_class(status: u16) -> FailureClass {
    match status {
        408 | 425 | 429 | 409 => FailureClass::Transient,
        400..=499 => FailureClass::Deterministic,
        _ => FailureClass::Transient,
    }
}

/// How one filesystem failure is treated.
fn io_class(kind: io::ErrorKind) -> FailureClass {
    match kind {
        io::ErrorKind::NotFound
        | io::ErrorKind::PermissionDenied
        | io::ErrorKind::InvalidInput
        | io::ErrorKind::InvalidData => FailureClass::Deterministic,
        _ => FailureClass::Transient,
    }
}
