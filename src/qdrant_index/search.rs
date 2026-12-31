use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use context69_search::SearchExclusions;
use qdrant_client::qdrant::{Condition, CountPointsBuilder, Filter, Range, SearchPointsBuilder};
use std::time::Instant;
use tracing::info;
use uuid::Uuid;

use super::errors::format_qdrant_error;
use super::payload::{
    deleted_document_condition, deleted_file_condition, hidden_point_condition,
    metadata_filter_condition,
};
use super::{QdrantIndex, SearchPointHit, date_to_timestamp, point_id_to_uuid};
use crate::contracts::SearchRequest;
use crate::domain::AccessScope;

impl QdrantIndex {
    pub async fn search(
        &self,
        vector: Vec<f32>,
        request: &SearchRequest,
        scope: &AccessScope,
        exclusions: &SearchExclusions,
    ) -> Result<Vec<SearchPointHit>> {
        let conditions = self.build_search_conditions(request, scope, exclusions)?;
        if conditions.is_short_circuit {
            return Ok(Vec::new());
        }

        let started = Instant::now();
        let hits = self
            .search_point_ids(
                "search_points",
                vector,
                request.limit as u64,
                conditions.into_filter(),
            )
            .await?;
        info!(
            candidate_count = hits.len(),
            metadata_filter_count = request.metadata_filters.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "qdrant search completed"
        );
        Ok(hits)
    }

    /// One raw search shared by document and code; the caller owns the filter
    /// and operation label.
    pub(super) async fn search_point_ids(
        &self,
        operation: &str,
        vector: Vec<f32>,
        limit: u64,
        filter: Filter,
    ) -> Result<Vec<SearchPointHit>> {
        let collection = self.collection_name.clone();
        let extra = format!("limit={limit}");
        let result = self
            .client
            .search_points(
                SearchPointsBuilder::new(&self.collection_name, vector, limit).filter(filter),
            )
            .await
            .map_err(|err| format_qdrant_error(operation, &collection, &extra, err.into()))?;
        result
            .result
            .into_iter()
            .map(|point| {
                let point_id = point.id.context("missing qdrant point id")?;
                let chunk_id = point_id_to_uuid(point_id)?;
                Ok(SearchPointHit {
                    chunk_id,
                    score: point.score,
                })
            })
            .collect::<Result<Vec<_>>>()
    }

    /// Build the access/locale/source/date/metadata conditions shared by the
    /// relevance search and the date-mode window. Returns
    /// `(filter_conditions, is_short_circuit)` where `is_short_circuit = true`
    /// means the request resolves to an empty result set (e.g. a scoped group
    /// path that no longer maps to a group id) and the caller should skip the
    /// Qdrant round-trip.
    ///
    /// `exclusions` carries the attempt's one registry snapshot: the point ids
    /// the lifecycle hides and the file/document entities that were explicitly
    /// deleted. The point ids become exactly one `must_not has_id` condition,
    /// and the deleted entities become one `must_not` match-any clause on the
    /// indexed `library_file_id` and `document_id` payload fields, so the index
    /// excludes them before applying the request limit. Empty input adds
    /// nothing and leaves the pre-existing filter unchanged. The lists are
    /// never truncated: every caller-supplied id is part of the condition.
    ///
    /// The shared `must` list always carries the hidden index-state clause, so
    /// points marked `staged` or `pending` stay invisible in every search
    /// mode while legacy points without the key keep their current results.
    pub(super) fn build_search_conditions(
        &self,
        request: &SearchRequest,
        scope: &AccessScope,
        exclusions: &SearchExclusions,
    ) -> Result<BuiltSearchConditions> {
        let mut filter = Vec::new();

        // Points in a hidden index state are never visible. The clause is part
        // of the shared `must` list, so relevance search, the date-mode
        // window and the date ceiling all inherit it, and it is added before
        // any early return so the short-circuit path carries it too.
        filter.push(hidden_point_condition());

        if let Some(source_key) = &request.source_key {
            filter.push(Condition::matches("source_key", source_key.clone()));
        }

        let locale_filter = match request.locale.as_deref() {
            Some(locale) => Filter::should(vec![
                Condition::matches("content_locale", locale.to_string()),
                Condition::matches("content_locale", "original".to_string()),
                Condition::is_empty("content_locale"),
            ]),
            None => Filter::should(vec![
                Condition::matches("content_locale", "original".to_string()),
                Condition::is_empty("content_locale"),
            ]),
        };
        filter.push(Condition::from(locale_filter));

        if request.published_after.is_some() || request.published_before.is_some() {
            let range = Range {
                gte: request.published_after.map(date_to_timestamp_f64),
                lte: request.published_before.map(date_to_timestamp_f64),
                ..Default::default()
            };
            filter.push(Condition::range("published_ts", range));
        }

        filter.extend(
            request
                .metadata_filters
                .iter()
                .filter_map(metadata_filter_condition),
        );

        if let Some(group_id) = scope.scoped_group_id {
            filter.push(Condition::matches("group_id", group_id));
        } else if scope.group_path.is_some() {
            // The request was scoped to a group path that no longer resolves.
            // Returning nothing is safer than silently widening the scope.
            return Ok(BuiltSearchConditions {
                filter,
                must_not: exclusion_conditions(exclusions),
                is_short_circuit: true,
            });
        }

        if let Some(allowed_group_ids) = &scope.allowed_group_ids {
            if allowed_group_ids.is_empty() {
                return Ok(BuiltSearchConditions {
                    filter,
                    must_not: exclusion_conditions(exclusions),
                    is_short_circuit: true,
                });
            }
            filter.push(Condition::matches("group_id", allowed_group_ids.clone()));
        }

        let access_condition = if scope.private_group_ids.is_empty() {
            Condition::matches("visibility", "public".to_string())
        } else {
            Condition::from(Filter::should(vec![
                Condition::matches("visibility", "public".to_string()),
                Condition::matches("group_id", scope.private_group_ids.clone()),
            ]))
        };
        filter.push(access_condition);

        Ok(BuiltSearchConditions {
            filter,
            must_not: exclusion_conditions(exclusions),
            is_short_circuit: false,
        })
    }

    pub async fn count_points(&self) -> Result<u64> {
        let operation = "count_points";
        let collection = self.collection_name.clone();
        let extra = String::new();
        let result = self
            .client
            .count(CountPointsBuilder::new(&self.collection_name).exact(true))
            .await
            .map_err(|err| format_qdrant_error(operation, &collection, &extra, err.into()))?;
        Ok(result.result.map(|count| count.count).unwrap_or_default())
    }
}

/// Output of `QdrantIndex::build_search_conditions`. `is_short_circuit = true`
/// means the conditions (e.g. a scoped-but-missing group) resolve to an empty
/// result set and the caller should skip the Qdrant round-trip.
pub(super) struct BuiltSearchConditions {
    pub(super) filter: Vec<Condition>,
    pub(super) must_not: Vec<Condition>,
    pub(super) is_short_circuit: bool,
}

impl BuiltSearchConditions {
    pub(super) fn into_filter(self) -> Filter {
        Filter {
            must: self.filter,
            must_not: self.must_not,
            ..Default::default()
        }
    }
}

/// The `must_not` conditions of one attempt: the hidden point ids, the
/// deleted library files and the deleted documents.
///
/// The point ids are never truncated or sampled. An empty part adds no clause,
/// so the pre-existing filter survives unchanged.
fn exclusion_conditions(exclusions: &SearchExclusions) -> Vec<Condition> {
    let mut conditions = Vec::new();
    if !exclusions.point_ids.is_empty() {
        conditions.push(Condition::has_id(
            exclusions.point_ids.iter().map(Uuid::to_string),
        ));
    }
    if let Some(condition) = deleted_file_condition(&exclusions.file_ids) {
        conditions.push(condition);
    }
    if let Some(condition) = deleted_document_condition(&exclusions.document_ids) {
        conditions.push(condition);
    }
    conditions
}

fn date_to_timestamp_f64(date: DateTime<Utc>) -> f64 {
    i64_to_f64(date_to_timestamp(date))
}

pub(super) fn i64_to_f64(value: i64) -> f64 {
    value as f64
}
