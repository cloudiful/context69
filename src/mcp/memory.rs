use super::{McpError, mem::*};
use crate::{
    db::{entity::mcp_memories::Model, memories},
    services::memory::Error,
};

pub(super) fn error(error: Error) -> McpError {
    match error {
        Error::Storage => McpError::internal_error("memory storage unavailable", None),
        Error::Invalid => McpError::invalid_params("invalid memory parameters or limits", None),
        Error::Missing => McpError::invalid_params("memory not found or version conflict", None),
    }
}

impl From<Entry> for memories::Entry {
    fn from(entry: Entry) -> Self {
        Self {
            kind: entry.kind,
            text: entry.text,
            tags: entry.tags,
            expires_at: entry.expires_at,
        }
    }
}

impl From<Replacement> for memories::Replacement {
    fn from(item: Replacement) -> Self {
        Self {
            id: item.id,
            version: item.version,
            entry: item.entry.into(),
        }
    }
}

impl From<Revision> for memories::Revision {
    fn from(item: Revision) -> Self {
        Self {
            id: item.id,
            version: item.version,
        }
    }
}

pub(super) fn project(row: Model) -> Memory {
    Memory {
        id: row.id,
        project: (!row.project.is_empty()).then_some(row.project),
        kind: row.kind,
        text: row.content,
        tags: row.tags,
        created_at: row.created_at,
        updated_at: row.updated_at,
        expires_at: row.expires_at,
        version: row.version,
    }
}

pub(super) fn items(rows: Vec<Model>) -> Vec<Memory> {
    rows.into_iter().map(project).collect()
}
