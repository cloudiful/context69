//! Request paging for the Git repository manifest listing (issue #681 phase
//! 5A).
//!
//! The manifest read is offset-paged, so this module owns both ends of the
//! continuation contract: it validates the shared cursor query, decodes the
//! offset this service issued, and re-encodes that offset as the next page's
//! token. Keeping the pair together is what makes the token unguessable-by-
//! accident rather than a caller-chosen position — a value that is not a
//! bounded decimal offset is a malformed request, not something to coerce.
//!
//! Nothing here knows what a manifest is; the caller decides what one page of
//! rows means, and asks only for the extra row that proves another page exists.

use crate::contracts::CursorPageQuery;
use crate::db::MAX_GIT_MANIFEST_FILES;
use crate::domain_errors::DomainError;

/// Longest accepted continuation cursor. The cursor is a decimal row offset, so
/// a bounded width keeps a hostile value from becoming a long parse or an
/// unbounded `OFFSET` in the database.
const MAX_CURSOR_CHARS: usize = 20;

/// The page one request asks for, already validated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ManifestPage {
    pub(super) offset: i64,
    limit: i64,
}

impl ManifestPage {
    /// Entries this page returns at most.
    pub(super) fn limit(&self) -> i64 {
        self.limit
    }

    /// Rows to read: one more than the page holds, so an extra entry proves
    /// another page exists.
    pub(super) fn fetch_limit(&self) -> i64 {
        self.limit + 1
    }

    /// Offset the next page starts at, issued only when one exists.
    fn next_offset(&self) -> i64 {
        self.offset + self.limit
    }

    /// The continuation token for the page after this one, or `None` when this
    /// page reached the end of the set.
    pub(super) fn next_cursor(&self, has_more: bool) -> Option<String> {
        has_more.then(|| self.next_offset().to_string())
    }
}

/// Validate the shared cursor query shape and decode the continuation this
/// service issued. Both failures are bounded invalid-argument errors, decided
/// before any repository lookup.
pub(super) fn requested_page(query: &CursorPageQuery) -> anyhow::Result<ManifestPage> {
    context69_http_support::validate_cursor_limit(query.limit)?;
    let offset = match query.cursor.as_deref() {
        Some(cursor) => decode_offset(cursor)?,
        None => 0,
    };
    Ok(ManifestPage {
        offset,
        limit: i64::from(query.limit),
    })
}

/// Decode the server-issued offset cursor.
///
/// A continuation carries no signed or caller-chosen state, only the row offset
/// the previous page ended at, so it is accepted only as a bounded decimal
/// offset. Anything else is a malformed request rather than a value to coerce,
/// and the offset is capped at the largest manifest this storage layer writes.
fn decode_offset(cursor: &str) -> anyhow::Result<i64> {
    if cursor.is_empty()
        || cursor.len() > MAX_CURSOR_CHARS
        || !cursor.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(DomainError::invalid_argument("git_manifest_cursor_invalid").into());
    }
    let max_offset = MAX_GIT_MANIFEST_FILES as i64;
    match cursor
        .parse::<i64>()
        .ok()
        .filter(|offset| (0..=max_offset).contains(offset))
    {
        Some(offset) => Ok(offset),
        None => Err(DomainError::invalid_argument("git_manifest_cursor_out_of_bounds").into()),
    }
}
