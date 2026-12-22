use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::contracts::LibraryIngestStatus;
use crate::db::Database;

pub(crate) struct FileQuery<'a> {
    pub group_id: i64,
    pub file_ids: Option<&'a [Uuid]>,
    pub status: Option<LibraryIngestStatus>,
    pub media_type: Option<&'a str>,
    pub ingested_before: Option<DateTime<Utc>>,
    pub filename_contains: Option<&'a str>,
    pub cursor: Option<(DateTime<Utc>, Uuid)>,
    pub has_image_placeholder: Option<bool>,
    pub limit: i64,
}

pub(crate) struct FileRow {
    pub id: Uuid,
    pub filename: String,
    pub media_type: String,
    pub ingest_status: String,
    pub size_bytes: i64,
    pub created_at: DateTime<Utc>,
    pub ingested_at: Option<DateTime<Utc>>,
    pub source_released_at: Option<DateTime<Utc>>,
    pub source_uri: Option<String>,
    pub external_id: Option<String>,
    pub delete_source_after_processing: bool,
    pub first_document_id: Option<i64>,
}

impl Database {
    pub(crate) async fn query_group_files(
        &self,
        query: FileQuery<'_>,
    ) -> anyhow::Result<Vec<FileRow>> {
        let (created, id) = query.cursor.unzip();
        Ok(sqlx::query_file_as!(
            FileRow,
            "src/sql/library_store/files/query_group_files.sql",
            query.group_id,
            query.file_ids,
            query.status.map(LibraryIngestStatus::as_str),
            query.media_type,
            query.ingested_before,
            query.filename_contains,
            created,
            id,
            query.has_image_placeholder,
            query.limit
        )
        .fetch_all(self.pool())
        .await?)
    }
}
