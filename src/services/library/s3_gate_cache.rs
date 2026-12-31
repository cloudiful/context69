//! Process-wide cache for the S3 dependency gate record.

use std::time::Duration;

use anyhow::Result;

use super::LibraryDependency;
use super::ttl_cache::TtlCache;
use crate::library_store::{DependencyGateRecord, DependencyGateTransition, LibraryStore};

/// Every S3 read/write re-checks the S3 gate before touching the backend, so the
/// `ORDER BY dependency_key` scan behind `list_dependency_gates` belongs off the
/// hot path. The cached record is dropped as soon as this process records a gate
/// transition, so a local state change is observed by the next operation; the TTL
/// only bounds how long a steady-state record is reused, which is how long
/// another instance's transition can take to be observed.
const S3_GATE_CACHE_TTL: Duration = Duration::from_secs(2);

static S3_GATE_CACHE: TtlCache<DependencyGateRecord> = TtlCache::new(S3_GATE_CACHE_TTL);

/// Drop the cached S3 gate record when the gate actually changed state. Serving a
/// stale `closed` record would defeat a gate that just opened, and serving a stale
/// `open` record would reject operations for up to the TTL after the gate healed.
pub(super) fn observe_s3_gate_transition(
    dependency: LibraryDependency,
    transition: Option<&DependencyGateTransition>,
) {
    if dependency.canonical() == LibraryDependency::S3
        && transition.is_some_and(|transition| transition.transitioned)
    {
        S3_GATE_CACHE.invalidate();
    }
}

/// Read the S3 gate through [`S3_GATE_CACHE`]: a fresh record is cached and a
/// missing row is not, so a startup race cannot pin an unavailable dependency.
pub(super) async fn cached_s3_gate(store: &LibraryStore) -> Result<Option<DependencyGateRecord>> {
    if let Some(gate) = S3_GATE_CACHE.get() {
        return Ok(Some(gate));
    }
    let gate = store
        .list_dependency_gates()
        .await?
        .into_iter()
        .find(|gate| gate.dependency_key == LibraryDependency::S3.as_str());
    if let Some(gate) = &gate {
        S3_GATE_CACHE.put(gate.clone());
    }
    Ok(gate)
}
