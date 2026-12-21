use std::collections::HashSet;

use anyhow::bail;
use chrono::{DateTime, Utc};
use context69_contracts::tasks::DoclingTiming;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::ingest_progress::PipelineProgressStage;

pub const PIPELINE_STAGE_HISTORY_KEY: &str = "pipeline_stage_history";

pub const PIPELINE_STAGE_HISTORY_VERSION: u32 = 1;

pub const PIPELINE_STAGE_HISTORY_MAX_BYTES: usize = 1024;

pub const PIPELINE_STAGE_HISTORY_MAX_ENTRIES: usize = 5;

pub const PIPELINE_STAGE_HISTORY_STAGES: [PipelineProgressStage; 5] = [
    PipelineProgressStage::Storage,
    PipelineProgressStage::Parsing,
    PipelineProgressStage::Docling,
    PipelineProgressStage::Indexing,
    PipelineProgressStage::Finalizing,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageCompletion {
    pub stage: PipelineProgressStage,
    pub completed_at: DateTime<Utc>,
    pub docling_timing: Option<DoclingTiming>,
}

#[derive(Serialize, Deserialize)]
struct StoredStage {
    stage: String,
    completed_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    docling_timing: Option<DoclingTiming>,
}

#[derive(Serialize, Deserialize)]
struct StoredHistory {
    v: u32,
    stages: Vec<StoredStage>,
}

pub fn stage_history_to_value(stages: &[StageCompletion]) -> anyhow::Result<Value> {
    if stages.len() > PIPELINE_STAGE_HISTORY_MAX_ENTRIES {
        bail!("pipeline stage history exceeds its entry bound");
    }
    let mut seen = HashSet::new();
    let mut stored = Vec::with_capacity(stages.len());
    for completion in stages {
        if !PIPELINE_STAGE_HISTORY_STAGES.contains(&completion.stage) {
            bail!("pipeline stage history carries an unsupported stage");
        }
        if !seen.insert(completion.stage) {
            bail!("pipeline stage history repeats a stage");
        }
        stored.push(StoredStage {
            stage: completion.stage.as_str().to_string(),
            completed_at: completion.completed_at,
            docling_timing: completion.docling_timing.clone(),
        });
    }
    let value = serde_json::to_value(StoredHistory {
        v: PIPELINE_STAGE_HISTORY_VERSION,
        stages: stored,
    })?;
    if serde_json::to_string(&value).unwrap_or_default().len() > PIPELINE_STAGE_HISTORY_MAX_BYTES {
        bail!("pipeline stage history exceeds bounded size");
    }
    Ok(value)
}

pub fn stage_history_from_value(value: &Value) -> Option<Vec<StageCompletion>> {
    if serde_json::to_string(value).ok()?.len() > PIPELINE_STAGE_HISTORY_MAX_BYTES {
        return None;
    }
    let fields = value.as_object()?;
    if fields.get("v")?.as_u64()? != u64::from(PIPELINE_STAGE_HISTORY_VERSION) {
        return None;
    }
    let stored: StoredHistory = serde_json::from_value(value.clone()).ok()?;
    if stored.stages.len() > PIPELINE_STAGE_HISTORY_MAX_ENTRIES {
        return None;
    }
    let mut seen = HashSet::new();
    let mut stages = Vec::with_capacity(stored.stages.len());
    for entry in stored.stages {
        let stage = PipelineProgressStage::parse(&entry.stage)?;
        if !PIPELINE_STAGE_HISTORY_STAGES.contains(&stage) || !seen.insert(stage) {
            return None;
        }
        stages.push(StageCompletion {
            stage,
            completed_at: entry.completed_at,
            docling_timing: entry
                .docling_timing
                .filter(|_| stage == PipelineProgressStage::Docling),
        });
    }
    Some(stages)
}

pub fn parse_stage_history(payload: &Value) -> Option<Vec<StageCompletion>> {
    payload
        .get(PIPELINE_STAGE_HISTORY_KEY)
        .and_then(stage_history_from_value)
}

pub fn payload_with_stage_completion(
    payload: &Value,
    stage: PipelineProgressStage,
    completed_at: DateTime<Utc>,
) -> anyhow::Result<Value> {
    payload_with_timed_completion(payload, stage, completed_at, None)
}

pub(crate) fn payload_with_timed_completion(
    payload: &Value,
    stage: PipelineProgressStage,
    completed_at: DateTime<Utc>,
    docling_timing: Option<DoclingTiming>,
) -> anyhow::Result<Value> {
    let mut stages = parse_stage_history(payload).unwrap_or_default();
    if stages.iter().any(|completion| completion.stage == stage) {
        return Ok(payload.clone());
    }
    stages.push(StageCompletion {
        stage,
        completed_at,
        docling_timing,
    });
    let history = stage_history_to_value(&stages)?;
    let mut next = payload.clone();
    match &mut next {
        Value::Object(map) => {
            map.insert(PIPELINE_STAGE_HISTORY_KEY.to_string(), history);
        }
        _ => {
            let mut map = Map::new();
            map.insert(PIPELINE_STAGE_HISTORY_KEY.to_string(), history);
            next = Value::Object(map);
        }
    }
    Ok(next)
}
