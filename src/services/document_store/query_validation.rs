use anyhow::Result;

use context69_contracts::{DocumentQueryRequest, DocumentSortField};

use crate::{db::StoredMetadataIndex, domain_errors::DomainError};

pub(super) fn validate_query(request: &DocumentQueryRequest) -> Result<()> {
    if request.limit == 0 || request.limit > 200 {
        return Err(DomainError::invalid_argument("limit must be between 1 and 200").into());
    }
    if request.sort.len() > 3 {
        return Err(DomainError::invalid_argument("sort supports at most 3 fields").into());
    }
    Ok(())
}

pub(super) fn validate_query_definitions(
    request: &DocumentQueryRequest,
    definitions: &[StoredMetadataIndex],
) -> Result<()> {
    for path in request
        .metadata_filters
        .iter()
        .map(|item| item.path.as_str())
        .chain(request.sort.iter().filter_map(|item| match &item.field {
            DocumentSortField::Metadata { path } => Some(path.as_str()),
            _ => None,
        }))
    {
        let definition = definitions
            .iter()
            .find(|item| item.field_path == path)
            .ok_or_else(|| {
                DomainError::invalid_argument(format!("metadata field '{path}' is not declared"))
            })?;
        if definition.status != "ready" {
            return Err(DomainError::invalid_argument(format!(
                "metadata field '{path}' is not ready"
            ))
            .into());
        }
        if request
            .sort
            .iter()
            .any(|item| matches!(&item.field, DocumentSortField::Metadata { path: value } if value == path))
            && !definition.sortable
        {
            return Err(
                DomainError::invalid_argument(format!("metadata field '{path}' is not sortable"))
                    .into(),
            );
        }
    }
    Ok(())
}
