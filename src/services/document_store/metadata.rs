use anyhow::Result;

use crate::domain_errors::DomainError;
use chrono::{DateTime, Utc};
use context69_contracts::{MetadataDataType, MetadataIndexResponse, MetadataValueKind};
use serde_json::Value;

use crate::db::StoredMetadataIndex;

#[derive(Debug, Clone, Default)]
pub struct TypedMetadataValue {
    pub keyword_value: Option<String>,
    pub integer_value: Option<i64>,
    pub float_value: Option<f64>,
    pub boolean_value: Option<bool>,
    pub datetime_value: Option<DateTime<Utc>>,
}

pub fn validate_definition(
    path: &str,
    value_kind: MetadataValueKind,
    sortable: bool,
) -> Result<()> {
    let path = path.trim();
    if path.is_empty() || path.len() > 200 {
        return Err(
            DomainError::invalid_argument("metadata path must contain 1..=200 characters").into(),
        );
    }
    if path.split('.').count() > 8 {
        return Err(
            DomainError::invalid_argument("metadata path must have at most 8 segments").into(),
        );
    }
    if path.split('.').any(|segment| {
        segment.is_empty()
            || !segment
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    }) {
        return Err(DomainError::invalid_argument(
            "metadata path segments may contain only ASCII letters, digits, '_' and '-'",
        )
        .into());
    }
    if sortable && value_kind == MetadataValueKind::Array {
        return Err(
            DomainError::invalid_argument("array metadata indexes cannot be sortable").into(),
        );
    }
    Ok(())
}

pub fn extract_values(
    definition: &StoredMetadataIndex,
    metadata: &Value,
) -> Result<Vec<TypedMetadataValue>> {
    let Some(value) = resolve_path(metadata, &definition.field_path) else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let values = if definition.value_kind == "array" {
        value
            .as_array()
            .ok_or_else(|| DomainError::internal("expected array"))?
            .iter()
            .collect::<Vec<_>>()
    } else {
        vec![value]
    };
    values
        .into_iter()
        .map(|value| typed_value(&definition.data_type, value))
        .collect()
}

pub fn resolve_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |current, segment| current.as_object()?.get(segment))
}

fn typed_value(data_type: &str, value: &Value) -> Result<TypedMetadataValue> {
    let mut result = TypedMetadataValue::default();
    match data_type {
        "keyword" => {
            result.keyword_value = Some(
                value
                    .as_str()
                    .ok_or_else(|| DomainError::internal("expected string"))?
                    .to_string(),
            )
        }
        "integer" => {
            result.integer_value = Some(
                value
                    .as_i64()
                    .ok_or_else(|| DomainError::internal("expected integer"))?,
            )
        }
        "float" => {
            result.float_value = Some(
                value
                    .as_f64()
                    .ok_or_else(|| DomainError::internal("expected number"))?,
            )
        }
        "boolean" => {
            result.boolean_value = Some(
                value
                    .as_bool()
                    .ok_or_else(|| DomainError::internal("expected boolean"))?,
            )
        }
        "datetime" => {
            result.datetime_value = Some(
                DateTime::parse_from_rfc3339(
                    value
                        .as_str()
                        .ok_or_else(|| DomainError::internal("expected RFC 3339 string"))?,
                )?
                .with_timezone(&Utc),
            )
        }
        _ => {
            return Err(DomainError::invalid_argument(format!(
                "unsupported metadata data type {data_type}"
            ))
            .into());
        }
    }
    Ok(result)
}

pub(super) fn data_type_str(value: MetadataDataType) -> &'static str {
    use MetadataDataType::*;
    match value {
        Keyword => "keyword",
        Integer => "integer",
        Float => "float",
        Boolean => "boolean",
        Datetime => "datetime",
    }
}

pub(super) fn value_kind_str(value: MetadataValueKind) -> &'static str {
    match value {
        MetadataValueKind::Scalar => "scalar",
        MetadataValueKind::Array => "array",
    }
}

pub(super) fn map_index(value: StoredMetadataIndex) -> Result<MetadataIndexResponse> {
    Ok(MetadataIndexResponse {
        index_id: value.index_id,
        group_path: value.group_path,
        source_key: value.source_key,
        path: value.field_path,
        data_type: serde_json::from_value(serde_json::Value::String(value.data_type))?,
        value_kind: serde_json::from_value(serde_json::Value::String(value.value_kind))?,
        sortable: value.sortable,
        status: serde_json::from_value(serde_json::Value::String(value.status))?,
        processed_documents: value.processed_documents,
        total_documents: value.total_documents,
        error_message: value.error_message,
        created_at: value.created_at,
        updated_at: value.updated_at,
    })
}
