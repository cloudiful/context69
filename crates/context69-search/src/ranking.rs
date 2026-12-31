use std::collections::HashMap;

use context69_contracts_search::SearchHit;
use uuid::Uuid;

use crate::{CachedRerankItemScore, RerankHit};

#[derive(Debug)]
struct Candidate {
    hit: SearchHit,
}

/// Normalized hybrid fusion weights: `vector` and `keyword` come from
/// `SearchSettings`, and `boost` closes the unit budget so that
/// `vector + keyword + boost = 1`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FusionWeights {
    pub vector: f32,
    pub keyword: f32,
    pub boost: f32,
}

impl FusionWeights {
    pub(crate) fn new(vector: f32, keyword: f32) -> Self {
        let vector = vector.clamp(0.0, 1.0);
        // The keyword share may not exceed the budget the vector share leaves
        // behind. Settings validation enforces this already; the clamp only
        // keeps the unit-budget invariant for defensive callers.
        let keyword = keyword.clamp(0.0, (1.0 - vector).max(0.0));
        Self {
            vector,
            keyword,
            boost: (1.0 - vector - keyword).max(0.0),
        }
    }
}

pub(crate) fn merge_candidates(
    vector_results: Vec<SearchHit>,
    keyword_results: Vec<SearchHit>,
    query: &str,
    weights: FusionWeights,
) -> Vec<SearchHit> {
    let mut candidates: HashMap<(i64, i32), Candidate> = HashMap::new();

    for hit in vector_results {
        let key = (hit.document_id, hit.chunk_index);
        candidates
            .entry(key)
            .and_modify(|candidate| merge_hit(&mut candidate.hit, &hit))
            .or_insert(Candidate { hit });
    }

    for keyword_hit in keyword_results {
        candidates
            .entry((keyword_hit.document_id, keyword_hit.chunk_index))
            .and_modify(|candidate| {
                merge_hit(&mut candidate.hit, &keyword_hit);
            })
            .or_insert(Candidate { hit: keyword_hit });
    }

    candidates
        .into_values()
        .map(|mut candidate| {
            candidate.hit.score = local_score(&candidate.hit, query, weights);
            candidate.hit
        })
        .collect()
}

fn merge_hit(current: &mut SearchHit, incoming: &SearchHit) {
    let vector_score = max_score(current.vector_score, incoming.vector_score);
    let keyword_score = max_score(current.keyword_score, incoming.keyword_score);
    let rerank_score = max_score(current.rerank_score, incoming.rerank_score);
    let match_reason = current
        .match_reason
        .clone()
        .or_else(|| incoming.match_reason.clone());
    if current.is_fallback && !incoming.is_fallback {
        *current = incoming.clone();
    }
    current.vector_score = vector_score;
    current.keyword_score = keyword_score;
    current.rerank_score = rerank_score;
    current.match_reason = match_reason;
}

fn max_score(left: Option<f32>, right: Option<f32>) -> Option<f32> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

pub(crate) fn local_score(hit: &SearchHit, query: &str, weights: FusionWeights) -> f32 {
    let vector_score = hit.vector_score.unwrap_or(0.0).clamp(0.0, 1.0);
    // Keyword hits carry a trgm/cosine-like magnitude whose observed ceiling is
    // 2.37; dividing by 2.37 normalizes the channel onto [0, 1] for fusion.
    let keyword_score = (hit.keyword_score.unwrap_or(0.0).min(2.37) / 2.37).clamp(0.0, 1.0);
    let base = vector_score * weights.vector + keyword_score * weights.keyword;

    let query_lc = query.trim().to_lowercase();
    let title_lc = hit.title.to_lowercase();
    let chunk_lc = hit.chunk_text.to_lowercase();
    // Boost tiers multiply the configured boost weight: `weights.boost` is the
    // residual 1 - vector - keyword budget, so under the default weights (boost
    // share 0.10) the 1.8 / 1.4 / 1.0 tiers reproduce the legacy flat 0.18 /
    // 0.14 / 0.10 additions exactly, and rebalancing the fusion weights scales
    // the additions proportionally. The add stays capped by the residual unit
    // budget (1 - base), so fully saturated channel combinations reach the 1.0
    // ceiling while mid-range hits keep their spread.
    let boost_multiplier = if !query_lc.is_empty() && title_lc == query_lc {
        1.8
    } else if !query_lc.is_empty() && title_lc.contains(&query_lc) {
        1.4
    } else if !query_lc.is_empty() && chunk_lc.contains(&query_lc) {
        1.0
    } else {
        0.0
    };
    let boost_add = (boost_multiplier * weights.boost).min(1.0 - base);

    base + boost_add
}

pub(crate) fn compare_hits(left: &SearchHit, right: &SearchHit) -> std::cmp::Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| right.published_at.cmp(&left.published_at))
        .then_with(|| left.document_id.cmp(&right.document_id))
        .then_with(|| left.chunk_index.cmp(&right.chunk_index))
}

pub(crate) fn rerank_document_text(hit: &SearchHit) -> String {
    format!(
        "标题: {}\n来源: {}\n日期: {}\n正文: {}",
        hit.title,
        hit.source_uri,
        hit.published_at
            .map(|date| date.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        hit.chunk_text
    )
}

pub(crate) fn apply_rerank(
    candidates: Vec<SearchHit>,
    rerank_candidates: &[SearchHit],
    reranked: &[RerankHit],
    requested_limit: usize,
) -> Vec<SearchHit> {
    // Map position in the stable `rerank_candidates` snapshot to the
    // relevance rank in the rerank output (its index in `reranked`) and the
    // score. The snapshot is the same regardless of the page offset, so
    // two requests sharing a query/filters/generation hit the same cache
    // entry and produce a consistent cross-page ordering.
    let mut position_to_score: HashMap<usize, f32> = HashMap::new();
    for hit in reranked {
        position_to_score.insert(hit.index, hit.score);
    }
    // Relevance rank: lower is better, assigned by position in `reranked`.
    // This is the key the final sort must use, not the snapshot position
    // (which would re-introduce the local ordering for items the rerank
    // already re-ordered).
    let mut position_to_rank: HashMap<usize, usize> = HashMap::new();
    for (rank, hit) in reranked.iter().enumerate() {
        position_to_rank.insert(hit.index, rank);
    }
    // Build chunk_id -> (relevance rank, rerank score) for snapshot items
    // that actually came back with a score. Items absent from the snapshot or
    // unranked fall back to the local hybrid ordering.
    let mut scored_snapshot: HashMap<Uuid, (usize, f32)> = HashMap::new();
    for (pos, snapshot_hit) in rerank_candidates.iter().enumerate() {
        if let (Some(rank), Some(score)) = (position_to_rank.get(&pos), position_to_score.get(&pos))
        {
            scored_snapshot.insert(snapshot_hit.chunk_id, (*rank, *score));
        }
    }

    // Annotate each candidate: scored items carry the rerank score and
    // the relevance rank, unscored items keep their local score.
    enum Order {
        Scored { rank: usize },
        Local,
    }
    let mut annotated: Vec<(SearchHit, Order)> = candidates
        .into_iter()
        .map(|mut hit| {
            if let Some(&(rank, score)) = scored_snapshot.get(&hit.chunk_id) {
                hit.rerank_score = Some(score);
                hit.score = score;
                (hit, Order::Scored { rank })
            } else {
                (hit, Order::Local)
            }
        })
        .collect();

    // Sort: scored items first, ordered by their relevance rank. Local
    // items follow in the existing deterministic hybrid order. The two
    // regions must not interleave or a page-2 slice could drop a page-1 row.
    annotated.sort_by(|left, right| match (&left.1, &right.1) {
        (Order::Scored { rank: l }, Order::Scored { rank: r }) => l.cmp(r),
        (Order::Scored { .. }, Order::Local) => std::cmp::Ordering::Less,
        (Order::Local, Order::Scored { .. }) => std::cmp::Ordering::Greater,
        (Order::Local, Order::Local) => compare_hits(&left.0, &right.0),
    });

    annotated
        .into_iter()
        .take(requested_limit)
        .map(|(hit, _)| hit)
        .collect()
}

pub(crate) fn merge_cached_item_scores(
    mut hot_scores: Vec<CachedRerankItemScore>,
    persisted_scores: Vec<CachedRerankItemScore>,
) -> Vec<CachedRerankItemScore> {
    for persisted in persisted_scores {
        if !hot_scores
            .iter()
            .any(|existing| existing.chunk_id == persisted.chunk_id)
        {
            hot_scores.push(persisted);
        }
    }
    hot_scores
}
