use super::{Context69App, Database, Model, WRITES};
use crate::embedding::{
    EmbeddingIdentity, EmbeddingProvider, EmbeddingRuntime,
    embedding_runtime::vector_identity_fingerprint, private_embedding,
};
use sea_orm::DbErr;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

struct Space {
    fingerprint: String,
    identity: EmbeddingIdentity,
    provider: Arc<dyn EmbeddingProvider>,
}

impl Space {
    fn ready(runtime: &EmbeddingRuntime) -> Option<Self> {
        let (provider, id) = runtime.snapshot()?;
        let identity = id?;
        let fingerprint = vector_identity_fingerprint(
            "",
            "mcp_memories",
            &identity.base_url,
            &identity.model,
            identity.dimensions,
        );
        Some(Self {
            fingerprint,
            identity,
            provider,
        })
    }

    fn current(&self, runtime: &EmbeddingRuntime) -> bool {
        runtime.snapshot().is_some_and(|(provider, id)| {
            id.as_ref() == Some(&self.identity) && Arc::ptr_eq(&self.provider, &provider)
        })
    }

    fn normalize(&self, mut vector: Vec<f32>) -> Option<Vec<f32>> {
        if vector.len() != self.identity.dimensions {
            return None;
        }
        let norm = norm(&vector)?;
        for v in &mut vector {
            *v /= norm;
        }
        Some(vector)
    }
}

fn norm(vector: &[f32]) -> Option<f32> {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    (norm.is_finite() && norm > 0.0).then_some(norm)
}

pub(super) struct Query {
    space: Space,
    vector: Arc<[f32]>,
}

impl Query {
    pub(super) fn current(&self, app: &Context69App) -> bool {
        self.space.current(&app.embedding_runtime)
    }

    pub(super) fn score(&self, row: &Model) -> Option<f32> {
        let vector = row.embedding.as_ref()?;
        if row.fingerprint.as_deref()? != self.space.fingerprint
            || vector.len() != self.vector.len()
        {
            return None;
        }
        let score = vector
            .iter()
            .zip(self.vector.iter())
            .map(|(a, b)| a * b)
            .sum::<f32>()
            / norm(vector)?;
        score.is_finite().then_some(score.clamp(-1.0, 1.0))
    }
}

const CACHE_TTL: Duration = Duration::from_secs(30);
const CACHE_LIMIT: usize = 128;

struct Cached {
    created: Instant,
    user: i64,
    project: String,
    digest: [u8; 32],
    provider: Weak<dyn EmbeddingProvider>,
    identity: EmbeddingIdentity,
    vector: Arc<[f32]>,
}

#[derive(Default)]
pub(crate) struct State {
    cache: Mutex<VecDeque<Cached>>,
    worker: OnceLock<Option<JoinHandle<()>>>,
}

impl Drop for State {
    fn drop(&mut self) {
        self.stop();
    }
}

impl State {
    pub(crate) fn stop(&self) {
        if let Some(worker) = self.worker.get_or_init(|| None) {
            worker.abort();
        }
    }
}

pub(super) async fn query(
    app: &Context69App,
    user: i64,
    project: &str,
    text: &str,
) -> Option<Query> {
    let space = Space::ready(&app.embedding_runtime)?;
    let digest = Sha256::digest(text.as_bytes()).into();
    let provider = Arc::downgrade(&space.provider);
    let cache = || app.memory.cache.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut entries = cache();
        entries.retain(|entry| {
            entry.created.elapsed() < CACHE_TTL && entry.provider.strong_count() > 0
        });
        if let Some(entry) = entries.iter().find(|entry| {
            entry.user == user
                && entry.project == project
                && entry.digest == digest
                && entry.provider.ptr_eq(&provider)
                && entry.identity == space.identity
        }) {
            return Some(Query {
                vector: entry.vector.clone(),
                space,
            });
        }
    }
    let raw = timeout(
        Duration::from_secs(4),
        private_embedding(space.provider.embed_query(text)),
    )
    .await
    .ok()?
    .ok()?;
    let vector: Arc<[f32]> = space.normalize(raw)?.into();
    if !space.current(&app.embedding_runtime) {
        return None;
    }
    let mut entries = cache();
    if entries.len() >= CACHE_LIMIT {
        entries.pop_front();
    }
    entries.push_back(Cached {
        created: Instant::now(),
        user,
        project: project.to_owned(),
        digest,
        provider,
        identity: space.identity.clone(),
        vector: vector.clone(),
    });
    Some(Query { vector, space })
}

pub(crate) fn start(app: &Arc<Context69App>) {
    app.memory.worker.get_or_init(|| {
        Some(tokio::spawn(run(
            app.db.clone(),
            app.embedding_runtime.clone(),
        )))
    });
}

enum Batch {
    Idle,
    Progress,
    Failed,
}

async fn run(db: Database, runtime: EmbeddingRuntime) {
    let mut writes = WRITES.subscribe();
    let mut delay = Duration::from_secs(3);
    loop {
        if let Some(space) = Space::ready(&runtime) {
            match index(&db, &runtime, space).await {
                Ok(Batch::Progress) => {
                    delay = Duration::from_secs(3);
                    sleep(Duration::from_millis(50)).await;
                    continue;
                }
                Err(_) | Ok(Batch::Failed) => {
                    sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(30));
                    continue;
                }
                Ok(Batch::Idle) => {}
            }
        }
        tokio::select! {
            _ = writes.changed() => delay = Duration::from_secs(3),
            _ = sleep(delay) => delay = (delay * 2).min(Duration::from_secs(30)),
        }
    }
}

async fn index(db: &Database, runtime: &EmbeddingRuntime, space: Space) -> Result<Batch, DbErr> {
    let rows = db.pending_memory_vectors(&space.fingerprint).await?;
    if rows.is_empty() || !space.current(runtime) {
        return Ok(Batch::Idle);
    }
    let texts: Vec<_> = rows.iter().map(|r| r.content.clone()).collect();
    let mut vectors = timeout(
        Duration::from_secs(20),
        private_embedding(space.provider.embed_texts(&texts)),
    )
    .await
    .ok()
    .and_then(|r| r.ok())
    .filter(|v| v.len() == rows.len())
    .unwrap_or_default()
    .into_iter();
    let mut progress = false;
    for row in rows {
        if !space.current(runtime) {
            break;
        }
        let vector = vectors.next().and_then(|v| space.normalize(v));
        progress |= vector.is_some();
        db.store_memory_vector(&row, &space.fingerprint, vector)
            .await?;
    }
    Ok(if progress {
        Batch::Progress
    } else {
        Batch::Failed
    })
}
