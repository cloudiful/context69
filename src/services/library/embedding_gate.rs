//! The embedding/qdrant dependency gate state.
//!
//! Kept apart from the gate call sites so the rule that decides whether the
//! gates open is one small, directly testable unit: a deployment that has the
//! runtime configured but is mid-rebuild is held closed on purpose.

/// Resolves the embedding/qdrant gate state.
///
/// `configured` is the deployment's runtime configuration; `ready` is the live
/// vector-index readiness. A configured runtime that is mid-rebuild is held
/// closed, so writers wait instead of adding vectors with one identity to a
/// collection being re-embedded with another.
pub(super) fn embedding_gate_configuration(
    configured: bool,
    ready: bool,
) -> (bool, Option<&'static str>) {
    if !configured {
        return (
            false,
            Some("configuration: embedding/vector runtime is not configured"),
        );
    }
    if !ready {
        return (false, Some("configuration: vector index is rebuilding"));
    }
    (true, None)
}
