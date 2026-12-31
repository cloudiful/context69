use super::*;
use crate::embedding::{
    EmbeddingProvider, embedding_runtime::vector_identity_fingerprint, private_embedding,
};
use std::{sync::Arc, time::Duration};
use tokio::time::{sleep, timeout};

struct Space {
    fingerprint: String,
    dimensions: usize,
    provider: Arc<dyn EmbeddingProvider>,
}

impl Space {
    fn ready(app: &Context69App) -> Option<Self> {
        let (provider, id) = app.embedding_runtime.snapshot()?;
        let id = id?;
        let fingerprint =
            vector_identity_fingerprint("", "mcp_memories", &id.base_url, &id.model, id.dimensions);
        Some(Self {
            fingerprint,
            dimensions: id.dimensions,
            provider,
        })
    }

    fn current(&self, app: &Context69App) -> bool {
        Self::ready(app).is_some_and(|s| {
            s.fingerprint == self.fingerprint && Arc::ptr_eq(&self.provider, &s.provider)
        })
    }

    fn normalize(&self, mut vector: Vec<f32>) -> Option<Vec<f32>> {
        let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        if vector.len() != self.dimensions || !norm.is_finite() || norm == 0.0 {
            return None;
        }
        for v in &mut vector {
            *v /= norm;
        }
        Some(vector)
    }
}

pub(super) struct Query {
    space: Space,
    vector: Vec<f32>,
}

impl Query {
    pub(super) fn current(&self, app: &Context69App) -> bool {
        self.space.current(app)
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
            .zip(&self.vector)
            .map(|(a, b)| a * b)
            .sum::<f32>();
        score.is_finite().then_some(score)
    }
}

pub(super) async fn query(app: &Context69App, text: &str) -> Option<Query> {
    let space = Space::ready(app)?;
    let raw = timeout(
        Duration::from_secs(4),
        private_embedding(space.provider.embed_query(text)),
    )
    .await
    .ok()?
    .ok()?;
    Some(Query {
        vector: space.normalize(raw)?,
        space,
    })
}

pub(in crate::mcp) fn start(app: &Arc<Context69App>) {
    let weak = Arc::downgrade(app);
    tokio::spawn(async move {
        while let Some(app) = weak.upgrade() {
            if let Some(space) = Space::ready(&app) {
                let _ = index(&app, space).await;
            }
            drop(app);
            sleep(Duration::from_secs(3)).await;
        }
    });
}

async fn index(app: &Context69App, space: Space) -> std::result::Result<(), DbErr> {
    let db = app.db.orm();
    let rows = Entity::find()
        .filter(active())
        .filter(
            Condition::any()
                .add(C::Fingerprint.is_null())
                .add(C::Fingerprint.ne(&space.fingerprint))
                .add(C::Embedding.is_null()),
        )
        .filter(
            Condition::any()
                .add(C::RetryAt.is_null())
                .add(C::RetryAt.lte(Utc::now())),
        )
        .order_by_asc(C::UpdatedAt)
        .order_by_asc(C::Id)
        .limit(8u64)
        .all(db)
        .await?;
    if rows.is_empty() {
        return Ok(());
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
    for row in rows {
        if !space.current(app) {
            break;
        }
        let update = Entity::update_many()
            .filter(revision(row.id, row.version))
            .filter(active());
        let update = match vectors.next().and_then(|v| space.normalize(v)) {
            Some(vector) => update
                .col_expr(C::Embedding, Expr::value(vector))
                .col_expr(C::Fingerprint, Expr::value(space.fingerprint.clone()))
                .col_expr(C::RetryAt, Expr::value(None::<chrono::DateTime<Utc>>)),
            None => update.col_expr(
                C::RetryAt,
                Expr::value(Utc::now() + chrono::Duration::seconds(60)),
            ),
        };
        update.exec(db).await?;
    }
    Ok(())
}
