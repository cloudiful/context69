use std::collections::HashSet;

use anyhow::Result;
use uuid::Uuid;

use crate::contracts::LibraryTextContentFormat;
use crate::library_store::LibraryStore;

use super::storage;

pub(super) async fn resolve_project_text_filename(
    store: &LibraryStore,
    project_id: i64,
    folder_id: Option<Uuid>,
    exclude_file_id: Option<Uuid>,
    title: &str,
    format: LibraryTextContentFormat,
) -> Result<String> {
    let occupied = store
        .list_filenames_in_project_folder(project_id, folder_id, exclude_file_id)
        .await?;
    Ok(next_available_filename(
        &storage::text_filename_from_title(title, format),
        &occupied,
    ))
}

pub(super) async fn resolve_project_file_filename(
    store: &LibraryStore,
    project_id: i64,
    folder_id: Option<Uuid>,
    requested: &str,
) -> Result<String> {
    let occupied = store
        .list_filenames_in_project_folder(project_id, folder_id, None)
        .await?;
    Ok(next_available_filename(requested, &occupied))
}

pub(super) async fn resolve_project_file_filename_on(
    store: &LibraryStore,
    connection: &mut sqlx::PgConnection,
    project_id: i64,
    folder_id: Option<Uuid>,
    requested: &str,
) -> Result<String> {
    let occupied = store
        .list_filenames_in_project_folder_on(connection, project_id, folder_id)
        .await?;
    Ok(next_available_filename(requested, &occupied))
}

fn next_available_filename(base_filename: &str, occupied: &[String]) -> String {
    let occupied = occupied.iter().cloned().collect::<HashSet<_>>();
    if !occupied.contains(base_filename) {
        return base_filename.to_string();
    }

    let (stem, extension) = split_filename(base_filename);
    for index in 2.. {
        let candidate = format!("{stem} ({index}){extension}");
        if !occupied.contains(&candidate) {
            return candidate;
        }
    }

    unreachable!("unbounded filename suffix search should always return");
}

fn split_filename(filename: &str) -> (&str, &str) {
    match filename.rsplit_once('.') {
        Some((stem, _extension)) if !stem.is_empty() => (stem, &filename[stem.len()..]),
        _ => (filename, ""),
    }
}
