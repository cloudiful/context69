//! Generic short-lived cache used by the library dependency gates.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Short-lived process-wide cache for read-mostly dependency state.
///
/// The application process targets a single database, and every reader accepts
/// the value being stale for at most the configured TTL.
pub(super) struct TtlCache<T> {
    ttl: Duration,
    state: Mutex<Option<(Instant, T)>>,
}

impl<T: Clone> TtlCache<T> {
    pub(super) const fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            state: Mutex::new(None),
        }
    }

    pub(super) fn get(&self) -> Option<T> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let (fetched_at, value) = state.as_ref()?;
        (fetched_at.elapsed() < self.ttl).then(|| value.clone())
    }

    pub(super) fn put(&self, value: T) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *state = Some((Instant::now(), value));
    }

    /// Drop the cached value so the next reader fetches a fresh one, e.g. after
    /// the underlying row changed in a way the cached value cannot represent.
    pub(super) fn invalidate(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *state = None;
    }

    /// Return the cached value, or run `fetch`, cache the result and return it.
    /// A failed fetch is never cached, so the next reader retries.
    pub(super) async fn get_or_fetch<F, Fut, E>(&self, fetch: F) -> std::result::Result<T, E>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = std::result::Result<T, E>>,
    {
        if let Some(value) = self.get() {
            return Ok(value);
        }
        let value = fetch().await?;
        self.put(value.clone());
        Ok(value)
    }
}
