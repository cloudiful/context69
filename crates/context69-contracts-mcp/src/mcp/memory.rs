use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Batch<T> {
    pub project: Option<String>,
    #[schemars(length(min = 1, max = 20))]
    pub items: Vec<T>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    #[serde(rename = "type")]
    #[schemars(length(min = 1, max = 48))]
    pub kind: String,
    #[schemars(length(min = 1, max = 2048))]
    pub text: String,
    #[serde(default)]
    #[schemars(length(max = 16))]
    pub tags: Vec<String>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub id: Uuid,
    pub version: i64,
    pub entry: Entry,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub id: Uuid,
    pub version: i64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Get {
    pub project: Option<String>,
    pub id: Uuid,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct List {
    pub project: Option<String>,
    #[schemars(range(min = 1, max = 20))]
    pub limit: Option<u8>,
    #[schemars(range(max = 10000))]
    pub offset: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Recall {
    pub project: Option<String>,
    #[schemars(length(min = 1, max = 256))]
    pub query: String,
    #[schemars(range(min = 1, max = 20))]
    pub limit: Option<u8>,
}

#[derive(Serialize, JsonSchema)]
pub struct Memory {
    pub id: Uuid,
    pub project: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub version: i64,
}

#[derive(Serialize, JsonSchema)]
pub struct Memories {
    pub items: Vec<Memory>,
}

#[derive(Serialize, JsonSchema)]
pub struct RecallResult {
    pub items: Vec<Memory>,
    pub semantic_used: bool,
    pub keyword_fallback: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Forgotten {
    pub deleted: usize,
}
