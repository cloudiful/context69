use chrono::{DateTime, Utc};
use sqlx::{FromRow, types::Json};

use crate::config::{PostgresSqlConnectorConfig, SourceConfig, parse_sync_strategy};
use crate::contracts::{SourceConfigInput, SourceStatus};
use crate::db::Database;

mod mappers;
mod queries;
mod validation;

use mappers::{row_to_source_config, row_to_source_status};
pub use validation::MAX_SOURCE_EXAMPLE_QUERIES;

const MAX_SOURCE_EXAMPLE_QUERY_LEN: usize = 120;

#[derive(Clone)]
pub struct SourceStore {
    db: Database,
}

#[derive(Debug, Clone)]
pub struct SourceScope {
    pub group_id: i64,
    pub group_key: String,
    pub group_path: String,
    pub visibility: crate::contracts::Visibility,
}

#[derive(Debug, Clone, FromRow)]
struct SourceStatusRow {
    group_id: i64,
    group_key: String,
    group_path: String,
    visibility: String,
    source_key: String,
    display_name: Option<String>,
    description: Option<String>,
    example_queries: Json<Vec<String>>,
    connection: String,
    sync_strategy: String,
    base_query: String,
    batch_size: i64,
    last_cursor_updated_at: Option<DateTime<Utc>>,
    last_cursor_external_id: Option<String>,
    last_success_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow)]
struct SourceConfigRow {
    source_key: String,
    display_name: Option<String>,
    description: Option<String>,
    example_queries: Json<Vec<String>>,
    connection: String,
    sync_strategy: String,
    connector_type: String,
    base_query: String,
    batch_size: i64,
}

impl SourceStore {
    pub fn new(db: Database) -> Self {
        Self { db }
    }
}
