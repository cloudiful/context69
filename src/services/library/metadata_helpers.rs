use anyhow::Result;

use crate::domain_errors::DomainError;
use serde_json::{Value, json};

use crate::domain::LibraryFileRecord;

pub(super) fn library_system_metadata(
    file: &LibraryFileRecord,
    folder_path: &str,
    section_key: &str,
    section_label: &str,
) -> Value {
    json!({
        "is_library_file": true,
        "library_file_id": file.id,
        "library_path": folder_path,
        "library_section_key": section_key,
        "library_section_label": section_label,
        "library_filename": file.filename,
        "library_media_type": file.media_type,
    })
}

pub(super) fn compose_library_metadata(
    section_metadata: &Value,
    file_metadata: &Value,
    system_metadata: Value,
) -> Result<Value> {
    let Some(system_object) = system_metadata.as_object() else {
        return Err(
            DomainError::unprocessable_entity("system library metadata must be an object").into(),
        );
    };
    let mut merged = match section_metadata {
        Value::Null => serde_json::Map::new(),
        Value::Object(map) => map.clone(),
        _ => {
            return Err(
                DomainError::unprocessable_entity("metadata_json must be an object").into(),
            );
        }
    };
    let file_object = file_metadata
        .as_object()
        .ok_or_else(|| DomainError::unprocessable_entity("file metadata_json must be an object"))
        .map_err(anyhow::Error::from)?;
    for (key, value) in file_object {
        merged.insert(key.clone(), value.clone());
    }
    merged.remove("record_hash");
    for (key, value) in system_object {
        merged.insert(key.clone(), value.clone());
    }
    Ok(Value::Object(merged))
}
