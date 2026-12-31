mod vectors;
use super::app::Context69App;
use crate::db::{
    Database,
    entity::mcp_memories::Model,
    memories::{Entry, Replacement, Revision},
};
use chrono::Utc;
use uuid::Uuid;

pub(crate) use vectors::start;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub(crate) enum Error {
    Invalid,
    Missing,
    Storage,
}

impl From<sea_orm::DbErr> for Error {
    fn from(_: sea_orm::DbErr) -> Self {
        Self::Storage
    }
}

fn valid(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && !s.contains('\0') && s.chars().count() <= max
}

fn scope(project: Option<&str>) -> Result<&str> {
    if project.is_some_and(|p| !valid(p, 128) || p.trim() != p) {
        return Err(Error::Invalid);
    }
    Ok(project.unwrap_or_default())
}

fn limit(n: Option<u8>) -> Result<u64> {
    match n.unwrap_or(10) {
        n @ 1..=20 => Ok(n.into()),
        _ => Err(Error::Invalid),
    }
}

fn batch<T>(items: &[T]) -> Result<()> {
    if !(1..=20).contains(&items.len()) {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn validate(entry: &Entry) -> Result<()> {
    if !valid(&entry.text, 2048)
        || !valid(&entry.kind, 48)
        || entry.tags.len() > 16
        || entry.tags.iter().any(|s| !valid(s, 64))
        || entry
            .expires_at
            .is_some_and(|t| t <= Utc::now() || t.timestamp() < 0)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub(crate) async fn remember(
    db: &Database,
    user: i64,
    project: Option<&str>,
    items: Vec<Entry>,
) -> Result<Vec<Model>> {
    batch(&items)?;
    let project = scope(project)?;
    items.iter().try_for_each(validate)?;
    Ok(db.insert_memories(user, project, items).await?)
}

pub(crate) async fn update(
    db: &Database,
    user: i64,
    project: Option<&str>,
    items: Vec<Replacement>,
) -> Result<Vec<Model>> {
    batch(&items)?;
    let mut ids = std::collections::HashSet::new();
    for item in &items {
        validate(&item.entry)?;
        if !ids.insert(item.id) || !(1..i64::MAX).contains(&item.version) {
            return Err(Error::Invalid);
        }
    }

    db.replace_memories(user, scope(project)?, items)
        .await?
        .ok_or(Error::Missing)
}

pub(crate) async fn forget(
    db: &Database,
    user: i64,
    project: Option<&str>,
    items: Vec<Revision>,
) -> Result<usize> {
    batch(&items)?;
    if items.iter().any(|item| item.version < 1) {
        return Err(Error::Invalid);
    }
    db.delete_memories(user, scope(project)?, items)
        .await?
        .ok_or(Error::Missing)
}

pub(crate) async fn get(
    db: &Database,
    user: i64,
    project: Option<&str>,
    id: Uuid,
) -> Result<Model> {
    db.memory(user, scope(project)?, id)
        .await?
        .ok_or(Error::Missing)
}

pub(crate) async fn list(
    db: &Database,
    user: i64,
    project: Option<&str>,
    offset: u32,
    count: Option<u8>,
) -> Result<Vec<Model>> {
    if offset > 10000 {
        return Err(Error::Invalid);
    }
    Ok(db
        .memories(user, scope(project)?, offset.into(), limit(count)?)
        .await?)
}

pub(crate) struct RecallResult {
    pub items: Vec<Model>,
    pub semantic_used: bool,
    pub keyword_fallback: bool,
}

pub(crate) async fn recall(
    app: &Context69App,
    user: i64,
    project: Option<&str>,
    text: &str,
    count: Option<u8>,
) -> Result<RecallResult> {
    let n = limit(count)? as usize;
    if !valid(text, 256) {
        return Err(Error::Invalid);
    }

    let project = scope(project)?;
    let query = vectors::query(app, text).await;
    let rows = app.db.memories(user, project, 0, 256).await?;
    let query = query.filter(|q| q.current(app));
    let text = text.trim().to_lowercase();
    let mut semantic_used = false;
    let mut keyword_fallback = query.is_none();
    let mut hits = Vec::new();
    for row in rows {
        let semantic = query.as_ref().and_then(|q| q.score(&row));
        semantic_used |= semantic.is_some();
        keyword_fallback |= semantic.is_none();
        let body = format!("{} {} {}", row.kind, row.content, row.tags.join(" ")).to_lowercase();
        let keyword = if body.contains(&text) {
            2.0
        } else if text.split_whitespace().any(|t| body.contains(t)) {
            1.0
        } else {
            0.0
        };
        let score = keyword + semantic.unwrap_or_default().max(0.0);
        if score > 0.0 {
            hits.push((score, row));
        }
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let items = hits.into_iter().take(n).map(|(_, row)| row).collect();
    Ok(RecallResult {
        items,
        semantic_used,
        keyword_fallback,
    })
}
