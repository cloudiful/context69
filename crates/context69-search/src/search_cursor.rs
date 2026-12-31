//! Opaque search pagination cursor encoding and ordering-epoch validation.
//!
//! Context69 issues compact `cp1.` tokens through the shared
//! `cloudiful-pagination` codec: the prefix `cp1.` followed by unpadded
//! URL-safe Base64 of `[kind: u8][binding: 32 bytes][payload]`. The token
//! stays opaque for clients; the binding is a full SHA-256 fingerprint of
//! the request context the cursor was issued for, and the payload carries
//! the business state the pipeline needs to resume.
//!
//! Two cursor families exist and never accept each other:
//!
//! - relevance (`kind = 1`): the candidate-window offset, the page size and
//!   the ordering epoch (local or rerank).
//! - date (`kind = 2`): the keyset walk state over `published_ts DESC`
//!   (`before`, `boundary_ts`, the Qdrant-side resume offset and the
//!   snapshot `upper` ceiling).
//!
//! The binding is domain-separated per family and covers the query, filter,
//! settings, generation and page-size context, so a cursor is only valid
//! inside the context that issued it. A mismatch aborts the request with a
//! generic context-mismatch diagnostic: the combined digest cannot name the
//! field that changed, so the client is told to restart from the first page.
//!
//! The former `c1:` / `c2:` / `c3:` / `c4:` formats are gone. They are
//! rejected with an explicit restart-first-page error so a client holding an
//! old cursor never replays a stale window shape.

use anyhow::Result;
use cloudiful_pagination::Binding;
use context69_contracts_core::errors::DomainError;
use context69_contracts_search::SearchHit;
use context69_contracts_search::search::SearchPagination;

use super::{
    MAX_SEARCH_CANDIDATE_WINDOW, derive_match_reason, is_meaningful_text, resolve_search_window,
};
use crate::SearchCache;

/// Prefix of the current cursor family. The shared codec owns the framing;
/// this prefix is the only part of the wire format Context69 decides.
const CURSOR_PREFIX: &str = "cp1.";
/// Retired cursor prefixes. They are recognised only to fail with an
/// explicit restart-first-page error.
const LEGACY_CURSOR_PREFIXES: [&str; 4] = ["c1:", "c2:", "c3:", "c4:"];
/// Cursor kind for the relevance family.
const CURSOR_KIND_RELEVANCE: u8 = 1;
/// Cursor kind for the date family.
const CURSOR_KIND_DATE: u8 = 2;
/// Binding domain of the relevance family.
const RELEVANCE_BINDING_DOMAIN: &str = "context69/search/relevance";
/// Binding domain of the date family.
const DATE_BINDING_DOMAIN: &str = "context69/search/date";
/// Fixed relevance payload: `[mode: u8][offset: u64][limit: u64]`.
const RELEVANCE_PAYLOAD_LEN: usize = 17;
/// Fixed date payload: `[flags: u8][limit: u64][before: i64][boundary_ts:
/// i64][upper: i64][offset: 16 bytes]`.
const DATE_PAYLOAD_LEN: usize = 49;
/// Date payload flag: the `before` bound is present.
const DATE_FLAG_BEFORE: u8 = 0b0001;
/// Date payload flag: the `boundary_ts` is present.
const DATE_FLAG_BOUNDARY_TS: u8 = 0b0010;
/// Date payload flag: the snapshot `upper` ceiling is present.
const DATE_FLAG_UPPER: u8 = 0b0100;
/// Date payload flag: the Qdrant-side resume offset is present.
const DATE_FLAG_OFFSET: u8 = 0b1000;
/// Every date payload flag this version knows.
const DATE_FLAGS_KNOWN: u8 =
    DATE_FLAG_BEFORE | DATE_FLAG_BOUNDARY_TS | DATE_FLAG_UPPER | DATE_FLAG_OFFSET;
/// Upper bound on the number of date-mode windows one request can walk. The
/// request-level cap is per-request: the cursor does not accumulate the
/// window counter across requests, so a replayed request always starts with a
/// fresh budget. When the cap fires mid-walk the pipeline emits a resumable
/// cursor + `has_more = true` so the next request can continue the walk.
pub(crate) const MAX_DATE_WINDOWS: usize = 64;
/// Inclusive hard ceiling on `published_ts` snapshots we accept. Keeps the
/// cursor payload bounded and rejects adversarial cursors that try to encode a
/// near-i64::MAX timestamp.
const DATE_TIMESTAMP_CAP: i64 = 32_503_680_000; // year 3000 in seconds

/// Rerank / local mode the cursor pins. Stored separately from
/// `rerank_applied` so the wire format stays self-describing when the caller
/// knows the request mode but not yet whether rerank produced the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorMode {
    Local,
    Rerank,
}

impl CursorMode {
    fn code(self) -> u8 {
        match self {
            Self::Local => 0,
            Self::Rerank => 1,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Local),
            1 => Some(Self::Rerank),
            _ => None,
        }
    }
}

/// Build a context binding for a request. Both POST and SSE use the same
/// function so the cursor and the active request share an identical context.
pub(crate) fn cursor_context(
    request: &context69_contracts_search::SearchRequest,
    limit: usize,
    generation: i64,
    settings: &crate::SearchSettings,
) -> CursorContext {
    let query_hash = SearchCache::query_hash(&request.query);
    let filter_hash = SearchCache::filter_hash(request);
    let settings_hash = SearchCache::settings_hash(settings);
    CursorContext {
        query_hash,
        filter_hash,
        generation,
        settings_hash,
        limit,
    }
}

/// Identifies the request context a cursor must match. The hashes cover
/// anything that would change the candidate set or the rerank ordering, and
/// the `limit` blocks a page-1 cursor (limit=8) from being replayed against
/// a page-1 limit=16 request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CursorContext {
    pub query_hash: String,
    pub filter_hash: String,
    pub generation: i64,
    pub settings_hash: String,
    pub limit: usize,
}

/// The full-context binding of a relevance cursor. The parts are the ordered
/// request context, so any change to query, filters, settings, generation or
/// page size produces a different binding.
fn relevance_binding(context: &CursorContext) -> Binding {
    let generation = context.generation.to_be_bytes();
    let limit = context.limit.to_be_bytes();
    Binding::new(
        RELEVANCE_BINDING_DOMAIN,
        &[
            context.query_hash.as_bytes(),
            context.filter_hash.as_bytes(),
            context.settings_hash.as_bytes(),
            &generation,
            &limit,
        ],
    )
}

/// The full-context binding of a date cursor. The domain differs from the
/// relevance family, so a relevance cursor can never satisfy a date request
/// and the other way round.
fn date_binding(context: &CursorContext) -> Binding {
    let generation = context.generation.to_be_bytes();
    let limit = context.limit.to_be_bytes();
    Binding::new(
        DATE_BINDING_DOMAIN,
        &[
            context.query_hash.as_bytes(),
            context.filter_hash.as_bytes(),
            context.settings_hash.as_bytes(),
            &generation,
            &limit,
        ],
    )
}

/// Binding of a date cursor, exposed to the date pipeline which validates
/// its own context.
pub(crate) fn date_cursor_binding(context: &CursorContext) -> Binding {
    date_binding(context)
}

/// Decoded relevance cursor: the window offset, the page size, the ordering
/// epoch and the context binding the cursor was issued under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelevanceCursor {
    pub mode: CursorMode,
    pub rerank_applied: bool,
    pub offset: usize,
    pub limit: usize,
    pub binding: Binding,
}

/// The business state of a date cursor: the keyset walk position over
/// `published_ts DESC`.
///
/// `before` is the inclusive upper edge of the next cross-timestamp fetch
/// (`published_ts <= before`); the boundary timestamp, when set, is drained
/// by repeated `published_ts == boundary_ts` calls using the Qdrant-side
/// `next_page_offset` (the `offset` field). `upper` is the snapshot
/// `published_ts` ceiling from the first page and bounds wall-clock drift on
/// replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DateCursorState {
    pub limit: usize,
    /// Inclusive upper edge of the next cross-timestamp fetch.
    /// `None` means the next cross-ts fetch is unbounded above.
    pub before: Option<i64>,
    /// Timestamp currently being drained (in-flight same-second walk).
    /// `None` means no boundary in flight: the next request must start a
    /// fresh cross-timestamp fetch bounded by `before`.
    pub boundary_ts: Option<i64>,
    /// Qdrant-side keyset resume key for the per-timestamp drain. `None`
    /// means the Qdrant side reported no further records at `boundary_ts`
    /// in the previous window. The next request passes the offset straight
    /// back to Qdrant as the `offset` argument so the same ordering epoch
    /// returns the records after the last consumed one.
    pub offset: Option<uuid::Uuid>,
    /// Wall-clock bound on `published_ts` captured on the first request.
    /// All cross-timestamp fetches must keep `published_ts <= upper` so a
    /// replayed request does not pick up records indexed after the first
    /// page. `None` means the index reported no visible upper bound.
    pub upper: Option<i64>,
}

/// Decoded date cursor: the keyset walk state plus the context binding the
/// cursor was issued under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DateCursor {
    pub state: DateCursorState,
    pub binding: Binding,
}

/// Encode `(offset, rerank_applied, context)` into the opaque relevance
/// cursor string.
pub(crate) fn encode_cursor(
    offset: usize,
    rerank_applied: bool,
    limit: usize,
    context: &CursorContext,
) -> String {
    let mode = if rerank_applied {
        CursorMode::Rerank
    } else {
        CursorMode::Local
    };
    let mut payload = Vec::with_capacity(RELEVANCE_PAYLOAD_LEN);
    payload.push(mode.code());
    payload.extend_from_slice(&u64::try_from(offset).unwrap_or(u64::MAX).to_be_bytes());
    payload.extend_from_slice(&u64::try_from(limit).unwrap_or(u64::MAX).to_be_bytes());
    encode_payload(CURSOR_KIND_RELEVANCE, &relevance_binding(context), &payload)
}

/// Encode the date cursor state into the opaque date form. The `before` and
/// `upper` timestamps are bounded by `DATE_TIMESTAMP_CAP`; `before == None`
/// means "open above" (the search runs without an upper `published_ts`
/// ceiling).
pub(crate) fn encode_date_cursor(context: &CursorContext, state: &DateCursorState) -> String {
    let mut payload = Vec::with_capacity(DATE_PAYLOAD_LEN);
    let mut flags = 0u8;
    if state.before.is_some() {
        flags |= DATE_FLAG_BEFORE;
    }
    if state.boundary_ts.is_some() {
        flags |= DATE_FLAG_BOUNDARY_TS;
    }
    if state.upper.is_some() {
        flags |= DATE_FLAG_UPPER;
    }
    if state.offset.is_some() {
        flags |= DATE_FLAG_OFFSET;
    }
    payload.push(flags);
    payload.extend_from_slice(&u64::try_from(state.limit).unwrap_or(u64::MAX).to_be_bytes());
    payload.extend_from_slice(&bound_ts(state.before).to_be_bytes());
    payload.extend_from_slice(&bound_ts(state.boundary_ts).to_be_bytes());
    payload.extend_from_slice(&bound_ts(state.upper).to_be_bytes());
    let offset = state.offset.unwrap_or(uuid::Uuid::nil());
    payload.extend_from_slice(offset.as_bytes());
    encode_payload(CURSOR_KIND_DATE, &date_binding(context), &payload)
}

/// Encode one cursor family. The payload layouts are fixed width, so the
/// encoded token always fits the shared cursor limit.
fn encode_payload(kind: u8, binding: &Binding, payload: &[u8]) -> String {
    cloudiful_pagination::encode(kind, binding, payload)
        .expect("fixed-width cursor payload fits the shared cursor limit")
}

fn bound_ts(value: Option<i64>) -> i64 {
    match value {
        None => 0,
        Some(value) if value < 0 => 0,
        Some(value) if value > DATE_TIMESTAMP_CAP => DATE_TIMESTAMP_CAP,
        Some(value) => value,
    }
}

/// Decode any cursor (relevance or date) into its typed form.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DecodedCursor {
    Relevance(RelevanceCursor),
    Date(DateCursor),
}

pub(crate) fn decode_cursor(raw: &str) -> Result<DecodedCursor> {
    // The retired prefixes are recognised before the shared decoder so an
    // old cursor — which is longer than the shared limit — still fails with
    // the restart-first-page instruction instead of a length error.
    if let Some(prefix) = LEGACY_CURSOR_PREFIXES
        .iter()
        .find(|prefix| raw.starts_with(**prefix))
    {
        return Err(DomainError::invalid_argument(format!(
            "cursor format '{prefix}' is no longer supported; restart the search from the first page"
        ))
        .into());
    }
    if !raw.starts_with(CURSOR_PREFIX) {
        return Err(DomainError::invalid_argument("unknown cursor prefix or version").into());
    }
    let decoded = cloudiful_pagination::decode(raw).map_err(|error| match error {
        cloudiful_pagination::CursorError::Malformed => {
            DomainError::invalid_argument("cursor payload is malformed")
        }
        cloudiful_pagination::CursorError::TooLong => DomainError::invalid_argument(
            "cursor exceeds the maximum supported length; restart the search from the first page",
        ),
        cloudiful_pagination::CursorError::UnsupportedVersion => {
            DomainError::invalid_argument("unknown cursor prefix or version")
        }
        cloudiful_pagination::CursorError::WrongKind => {
            DomainError::invalid_argument("cursor kind does not match the expected ordering")
        }
        cloudiful_pagination::CursorError::BindingMismatch => DomainError::invalid_argument(
            "cursor context mismatch: the cursor belongs to a different search context; start again from the first page",
        ),
    })?;
    match decoded.kind {
        CURSOR_KIND_RELEVANCE => Ok(DecodedCursor::Relevance(decode_relevance_payload(
            &decoded,
        )?)),
        CURSOR_KIND_DATE => Ok(DecodedCursor::Date(decode_date_payload(&decoded)?)),
        other => Err(DomainError::invalid_argument(format!(
            "cursor kind {other} is not a supported search cursor"
        ))
        .into()),
    }
}

fn decode_relevance_payload(
    decoded: &cloudiful_pagination::DecodedCursor,
) -> Result<RelevanceCursor> {
    if decoded.payload.len() != RELEVANCE_PAYLOAD_LEN {
        return Err(DomainError::invalid_argument("cursor payload is malformed").into());
    }
    let payload = &decoded.payload;
    let mode = CursorMode::from_code(payload[0]).ok_or_else(|| {
        DomainError::invalid_argument("cursor payload has an unknown ordering mode")
    })?;
    let offset = u64::from_be_bytes(payload[1..9].try_into().expect("fixed width"));
    let limit = u64::from_be_bytes(payload[9..17].try_into().expect("fixed width"));
    let offset = usize::try_from(offset)
        .map_err(|_| DomainError::invalid_argument("cursor offset is out of range"))?;
    let limit = usize::try_from(limit)
        .map_err(|_| DomainError::invalid_argument("cursor page size is out of range"))?;
    if !(1..=100).contains(&limit) {
        return Err(DomainError::invalid_argument(format!(
            "cursor page size {limit} is outside the allowed 1..=100 range"
        ))
        .into());
    }
    if offset > MAX_SEARCH_CANDIDATE_WINDOW {
        return Err(DomainError::invalid_argument(format!(
            "cursor offset {offset} exceeds the searchable candidate window"
        ))
        .into());
    }
    Ok(RelevanceCursor {
        mode,
        rerank_applied: matches!(mode, CursorMode::Rerank),
        offset,
        limit,
        binding: decoded.binding,
    })
}

fn decode_date_payload(decoded: &cloudiful_pagination::DecodedCursor) -> Result<DateCursor> {
    if decoded.payload.len() != DATE_PAYLOAD_LEN {
        return Err(DomainError::invalid_argument("date cursor payload is malformed").into());
    }
    let payload = &decoded.payload;
    let flags = payload[0];
    if flags & !DATE_FLAGS_KNOWN != 0 {
        return Err(DomainError::invalid_argument(
            "date cursor payload carries unknown state flags",
        )
        .into());
    }
    let limit = u64::from_be_bytes(payload[1..9].try_into().expect("fixed width"));
    let limit = usize::try_from(limit)
        .map_err(|_| DomainError::invalid_argument("date cursor page size is too large"))?;
    if !(1..=100).contains(&limit) {
        return Err(DomainError::invalid_argument(format!(
            "date cursor page size {limit} is outside the allowed 1..=100 range"
        ))
        .into());
    }
    let before = decode_ts(payload, 9, flags & DATE_FLAG_BEFORE != 0, "before")?;
    let boundary_ts = decode_ts(
        payload,
        17,
        flags & DATE_FLAG_BOUNDARY_TS != 0,
        "boundary_ts",
    )?;
    let upper = decode_ts(payload, 25, flags & DATE_FLAG_UPPER != 0, "upper")?;
    let offset = if flags & DATE_FLAG_OFFSET != 0 {
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&payload[33..49]);
        Some(uuid::Uuid::from_bytes(bytes))
    } else {
        None
    };
    Ok(DateCursor {
        state: DateCursorState {
            limit,
            before,
            boundary_ts,
            offset,
            upper,
        },
        binding: decoded.binding,
    })
}

/// Read one optional timestamp from the fixed date payload.
fn decode_ts(payload: &[u8], start: usize, present: bool, field: &str) -> Result<Option<i64>> {
    if !present {
        return Ok(None);
    }
    let value = i64::from_be_bytes(payload[start..start + 8].try_into().expect("fixed width"));
    if !(0..=DATE_TIMESTAMP_CAP).contains(&value) {
        return Err(
            DomainError::invalid_argument(format!("date cursor {field} is out of range")).into(),
        );
    }
    Ok(Some(value))
}

/// Reject a relevance cursor whose ordering epoch disagrees with the
/// ordering the current pipeline actually produced. A missing cursor is
/// always accepted. Date cursors are rejected outright (the date pipeline
/// uses `validate_date_cursor` instead) and relevance cursors are rejected
/// when the date pipeline runs.
pub(crate) fn ensure_cursor_ordering(raw_cursor: Option<&str>, rerank_applied: bool) -> Result<()> {
    let Some(raw) = raw_cursor else {
        return Ok(());
    };
    let cursor = decode_cursor(raw)?;
    match cursor {
        DecodedCursor::Date(_) => Err(DomainError::invalid_argument(
            "cursor ordering mismatch: the cursor belongs to the date ordering; date cursors are only valid against `sort=date` requests"
        ).into()),
        DecodedCursor::Relevance(rel) => {
            if rel.rerank_applied == rerank_applied {
                return Ok(());
            }
            let epoch = |reranked: bool| if reranked { "reranked" } else { "local" };
            Err(DomainError::invalid_argument(format!(
                "cursor ordering mismatch: the cursor belongs to the {} ordering but the current search resolves to the {} ordering; start again from the first page",
                epoch(rel.rerank_applied),
                epoch(rerank_applied)
            ))
            .into())
        }
    }
}

/// The one generic context-mismatch diagnostic. The combined binding cannot
/// name the changed context field, and an edited payload page size is the
/// same kind of context disagreement, so both failures share this text.
pub(crate) fn cursor_context_mismatch_error() -> anyhow::Error {
    DomainError::invalid_argument(
        "cursor context mismatch: the cursor belongs to a different search context; start again from the first page",
    )
    .into()
}

/// Reject a payload page size that disagrees with the effective request page
/// size.
///
/// The binding covers the request context page size, but the payload page
/// size is plain bytes inside the unkeyed payload: the binding is a
/// fingerprint, not a MAC, so an edited payload limit keeps matching it.
/// Accepting such a cursor would let the payload choose the page geometry
/// (and, for relevance, the alignment divisor) independently of the request.
/// Both cursor families and both context validators must call this.
pub(crate) fn validate_cursor_payload_limit(
    payload_limit: usize,
    context: &CursorContext,
) -> Result<()> {
    if payload_limit != context.limit {
        return Err(cursor_context_mismatch_error());
    }
    Ok(())
}

/// Reject an offset that is not aligned to `limit`. The relevance pagination
/// contract only ever emits multiples of the page size, so a misaligned
/// offset means a malformed client or a cursor that no longer fits the
/// current page-size geometry.
fn validate_offset_alignment(offset: usize, limit: usize) -> Result<()> {
    if !offset.is_multiple_of(limit) {
        return Err(DomainError::invalid_argument(format!(
            "cursor offset {offset} is not aligned to the page size {limit}; start again from the first page"
        ))
        .into());
    }
    Ok(())
}

/// Reject a cursor whose context (query / filter / page size / generation /
/// settings) disagrees with the request.
///
/// Every context field is covered by one combined binding and the diagnostic
/// is generic: the changed field cannot be recovered from the digest and is
/// not guessed. The payload page size is compared with the effective request
/// page size first, because the binding does not cover the payload copy, and
/// the relevance alignment divisor is then the effective request page size
/// rather than an independently accepted payload value.
pub(crate) fn validate_cursor_context(
    raw_cursor: Option<&str>,
    context: &CursorContext,
) -> Result<()> {
    let Some(raw) = raw_cursor else {
        return Ok(());
    };
    let cursor = decode_cursor(raw)?;
    match &cursor {
        DecodedCursor::Relevance(rel) => {
            validate_cursor_payload_limit(rel.limit, context)?;
            if rel.binding != relevance_binding(context) {
                return Err(cursor_context_mismatch_error());
            }
            validate_offset_alignment(rel.offset, context.limit)?;
        }
        DecodedCursor::Date(date) => {
            validate_cursor_payload_limit(date.state.limit, context)?;
            if date.binding != date_binding(context) {
                return Err(cursor_context_mismatch_error());
            }
        }
    }
    Ok(())
}

/// Reject a relevance cursor whose offset is not aligned to its payload page
/// size. This is the pre-context geometry gate: once a cursor's context is
/// accepted, its payload page size equals the effective request page size
/// (`validate_cursor_context`), so the same divisor applies to both. Date
/// cursors are ignored (alignment is governed by the windowing logic).
pub(crate) fn validate_cursor_alignment(raw_cursor: Option<&str>) -> Result<()> {
    let Some(raw) = raw_cursor else {
        return Ok(());
    };
    let cursor = decode_cursor(raw)?;
    match cursor {
        DecodedCursor::Date(_) => Ok(()),
        DecodedCursor::Relevance(rel) => validate_offset_alignment(rel.offset, rel.limit),
    }
}

/// Reject a cursor that is incompatible with the date pipeline: only date
/// cursors are accepted; relevance cursors are rejected with a clean error
/// so the client can restart from the first page.
pub(crate) fn validate_date_cursor(raw_cursor: Option<&str>) -> Result<DateCursor> {
    let Some(raw) = raw_cursor else {
        return Err(DomainError::invalid_argument(
            "date cursor missing: date-mode requests must carry a cursor or be a fresh first page",
        )
        .into());
    };
    match decode_cursor(raw)? {
        DecodedCursor::Date(date) => Ok(date),
        DecodedCursor::Relevance(_) => Err(DomainError::invalid_argument(
            "cursor ordering mismatch: the cursor belongs to the relevance ordering; relevance cursors are not valid for `sort=date` requests"
        ).into()),
    }
}

/// Window geometry shared by the ordering stages of one request.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PageWindow {
    pub offset: usize,
    pub limit: usize,
    pub requested_limit: usize,
    pub fetch_limit: usize,
    pub can_probe_window: bool,
    pub upstream_capped: bool,
}

/// Finalize an ordered result list (local or reranked) into its page window:
/// truncate to `fetch_limit`, retain meaningful text, derive match reasons,
/// resolve the `has_more`/total signals, slice `[offset, offset + limit)` and
/// build the ordering-epoch pagination with cursors.
pub(crate) fn finalize_window(
    mut results: Vec<SearchHit>,
    window: &PageWindow,
    context: &CursorContext,
    rerank_applied: bool,
) -> Result<(SearchPagination, Vec<SearchHit>)> {
    results.truncate(window.fetch_limit);
    results.retain(|hit| is_meaningful_text(&hit.chunk_text));

    // Derive the canonical match reason before the response is served so both
    // live and cached payloads carry the display-ready value.
    for hit in &mut results {
        hit.match_reason = Some(derive_match_reason(
            hit.vector_score,
            hit.match_reason.as_deref(),
        ));
    }

    // Compute `has_more` before slicing the current page so the probe item
    // beyond `offset + limit` is not lost to `take`.
    let collected_len = results.len();
    let (total_window, has_more) = resolve_search_window(
        collected_len,
        window.requested_limit,
        window.can_probe_window,
        window.upstream_capped,
    );
    let total = u64::try_from(total_window)?;
    let items = results
        .into_iter()
        .skip(window.offset)
        .take(window.limit)
        .collect::<Vec<_>>();
    let pagination = build_search_pagination(
        window.offset,
        window.limit,
        total,
        has_more,
        rerank_applied,
        context,
    )?;
    Ok((pagination, items))
}

/// Build search-window pagination carrying the cursors of the page's ordering
/// epoch. `page` is derived from the absolute offset so cursor and legacy page
/// navigation stay consistent (`offset == (page - 1) * page_size`).
pub(crate) fn build_search_pagination(
    offset: usize,
    limit: usize,
    total: u64,
    has_more: Option<bool>,
    rerank_applied: bool,
    context: &CursorContext,
) -> Result<SearchPagination> {
    if limit == 0 {
        return Err(DomainError::invalid_argument("page_size must be between 1 and 100").into());
    }
    let page = u32::try_from(offset / limit + 1)?;
    let page_size = u32::try_from(limit)?;
    let mut pagination = SearchPagination::try_new_search_window(page, page_size, total, has_more)?;
    pagination.next_cursor = next_cursor_of(offset, limit, has_more, rerank_applied, context);
    pagination.prev_cursor = prev_cursor_of(offset, limit, rerank_applied, context);
    Ok(pagination)
}

/// Cursor for the next window: present only when the server positively knows
/// the next page is reachable (probe observed more candidates beyond this
/// page) AND the next offset would still fit inside the candidate window.
/// An unknown `has_more` (because the window reached the cap or an upstream
/// fetch saturated its top-K) intentionally omits the cursor so the client
/// never receives one that the next request would reject.
fn next_cursor_of(
    offset: usize,
    limit: usize,
    has_more: Option<bool>,
    rerank_applied: bool,
    context: &CursorContext,
) -> Option<String> {
    if has_more != Some(true) {
        return None;
    }
    let next_offset = offset.saturating_add(limit);
    if next_offset >= MAX_SEARCH_CANDIDATE_WINDOW {
        return None;
    }
    Some(encode_cursor(next_offset, rerank_applied, limit, context))
}

/// Cursor for the previous window, present whenever the current page is not
/// the first.
fn prev_cursor_of(
    offset: usize,
    limit: usize,
    rerank_applied: bool,
    context: &CursorContext,
) -> Option<String> {
    if offset == 0 {
        return None;
    }
    Some(encode_cursor(
        offset.saturating_sub(limit),
        rerank_applied,
        limit,
        context,
    ))
}
