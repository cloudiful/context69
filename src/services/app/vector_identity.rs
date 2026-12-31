use sha2::{Digest, Sha256};

use crate::config::Config;

pub fn fingerprint(config: &Config) -> String {
    digest_parts([
        config.qdrant.url.trim_end_matches('/').to_string(),
        config.qdrant.collection_name.clone(),
        config.embedding.base_url.trim_end_matches('/').to_string(),
        config.embedding.model.clone(),
        config.embedding.dimensions.to_string(),
    ])
}

pub fn configuration_fingerprint(config: &Config) -> String {
    digest_parts([
        "embedding_vector".to_string(),
        config.qdrant.url.trim_end_matches('/').to_string(),
        config.qdrant.collection_name.clone(),
        config.embedding.base_url.trim_end_matches('/').to_string(),
        config.embedding.api_key.clone().unwrap_or_default(),
        config.embedding.model.clone(),
        config.embedding.dimensions.to_string(),
    ])
}

fn digest_parts(parts: impl IntoIterator<Item = String>) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update((part.len() as u64).to_le_bytes());
        digest.update(part.as_bytes());
        digest.update([0]);
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
