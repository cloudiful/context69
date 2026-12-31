mod vectors;

use super::{Context69App, McpError, mem::*};
use crate::db::entity::mcp_memories::{ActiveModel, Column as C, Entity, Model};
use chrono::Utc;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, TransactionTrait, sea_query::Expr,
};
use uuid::Uuid;

pub(super) use vectors::start;

type Result<T> = std::result::Result<T, McpError>;

fn storage_error(_: DbErr) -> McpError {
    McpError::internal_error("memory storage unavailable", None)
}

fn invalid() -> McpError {
    McpError::invalid_params("invalid memory parameters or limits", None)
}

fn missing() -> McpError {
    McpError::invalid_params("memory not found or version conflict", None)
}

fn valid(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && !s.contains('\0') && s.chars().count() <= max
}

fn active() -> Condition {
    Condition::any()
        .add(C::ExpiresAt.is_null())
        .add(C::ExpiresAt.gt(Utc::now()))
}

fn scope(user: i64, project: &Option<String>) -> Result<Condition> {
    if project
        .as_ref()
        .is_some_and(|p| !valid(p, 128) || p.trim() != p)
    {
        return Err(invalid());
    }
    Ok(Condition::all()
        .add(C::UserId.eq(user))
        .add(C::Project.eq(project.as_deref().unwrap_or_default()))
        .add(active()))
}

fn revision(id: Uuid, version: i64) -> Condition {
    Condition::all()
        .add(C::Id.eq(id))
        .add(C::Version.eq(version))
}

fn limit(n: Option<u8>) -> Result<u64> {
    match n.unwrap_or(10) {
        n @ 1..=20 => Ok(n.into()),
        _ => Err(invalid()),
    }
}

fn batch<T>(items: &[T]) -> Result<()> {
    if !(1..=20).contains(&items.len()) {
        return Err(invalid());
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
        return Err(invalid());
    }
    Ok(())
}

fn project(row: Model) -> Memory {
    Memory {
        id: row.id,
        project: (!row.project.is_empty()).then_some(row.project),
        kind: row.kind,
        text: row.content,
        tags: row.tags,
        created_at: row.created_at,
        updated_at: row.updated_at,
        expires_at: row.expires_at,
        version: row.version,
    }
}

pub(super) async fn remember(
    app: &Context69App,
    user: i64,
    args: Batch<Entry>,
) -> Result<Memories> {
    batch(&args.items)?;
    scope(user, &args.project)?;
    let mut rows = Vec::new();
    for entry in args.items {
        validate(&entry)?;
        let now = Utc::now();
        rows.push(ActiveModel {
            id: Set(Uuid::new_v4()),
            user_id: Set(user),
            project: Set(args.project.clone().unwrap_or_default()),
            kind: Set(entry.kind),
            content: Set(entry.text),
            tags: Set(entry.tags),
            created_at: Set(now),
            updated_at: Set(now),
            expires_at: Set(entry.expires_at),
            version: Set(1),
            ..Default::default()
        });
    }
    let rows = Entity::insert_many(rows)
        .exec_with_returning(app.db.orm())
        .await
        .map_err(storage_error)?;
    Ok(Memories {
        items: rows.into_iter().map(project).collect(),
    })
}

pub(super) async fn update(
    app: &Context69App,
    user: i64,
    args: Batch<Replacement>,
) -> Result<Memories> {
    batch(&args.items)?;
    let mut ids = std::collections::HashSet::new();
    for item in &args.items {
        validate(&item.entry)?;
        if !ids.insert(item.id) || !(1..i64::MAX).contains(&item.version) {
            return Err(invalid());
        }
    }
    let mut items = Vec::new();
    let tx = app.db.orm().begin().await.map_err(storage_error)?;
    for item in args.items {
        let entry = item.entry;
        let row = Entity::update_many()
            .filter(scope(user, &args.project)?)
            .filter(revision(item.id, item.version))
            .col_expr(C::Kind, Expr::value(entry.kind))
            .col_expr(C::Content, Expr::value(entry.text))
            .col_expr(C::Tags, Expr::value(entry.tags))
            .col_expr(C::ExpiresAt, Expr::value(entry.expires_at))
            .col_expr(C::UpdatedAt, Expr::value(Utc::now()))
            .col_expr(C::Version, Expr::value(item.version + 1))
            .col_expr(C::Fingerprint, Expr::value(None::<String>))
            .col_expr(C::Embedding, Expr::value(None::<Vec<f32>>))
            .col_expr(C::RetryAt, Expr::value(None::<chrono::DateTime<Utc>>))
            .exec_with_returning(&tx)
            .await
            .map_err(storage_error)?
            .pop()
            .ok_or_else(missing)?;
        items.push(project(row));
    }
    tx.commit().await.map_err(storage_error)?;
    Ok(Memories { items })
}

pub(super) async fn forget(
    app: &Context69App,
    user: i64,
    args: Batch<Revision>,
) -> Result<Forgotten> {
    batch(&args.items)?;
    let mut revisions = Condition::any();
    for item in &args.items {
        if item.version < 1 {
            return Err(invalid());
        }
        revisions = revisions.add(revision(item.id, item.version));
    }
    let tx = app.db.orm().begin().await.map_err(storage_error)?;
    let deleted = Entity::delete_many()
        .filter(scope(user, &args.project)?)
        .filter(revisions)
        .exec(&tx)
        .await
        .map_err(storage_error)?
        .rows_affected as usize;
    if deleted != args.items.len() {
        return Err(missing());
    }
    tx.commit().await.map_err(storage_error)?;
    Ok(Forgotten { deleted })
}

pub(super) async fn get(app: &Context69App, user: i64, args: Get) -> Result<Memory> {
    Entity::find_by_id(args.id)
        .filter(scope(user, &args.project)?)
        .one(app.db.orm())
        .await
        .map_err(storage_error)?
        .map(project)
        .ok_or_else(missing)
}

pub(super) async fn list(app: &Context69App, user: i64, args: List) -> Result<Memories> {
    let offset = args.offset.unwrap_or_default();
    if offset > 10000 {
        return Err(invalid());
    }
    let rows = Entity::find()
        .filter(scope(user, &args.project)?)
        .order_by_desc(C::UpdatedAt)
        .order_by_asc(C::Id)
        .offset(u64::from(offset))
        .limit(limit(args.limit)?)
        .all(app.db.orm())
        .await
        .map_err(storage_error)?;
    Ok(Memories {
        items: rows.into_iter().map(project).collect(),
    })
}

pub(super) async fn recall(app: &Context69App, user: i64, args: Recall) -> Result<RecallResult> {
    let n = limit(args.limit)? as usize;
    if !valid(&args.query, 256) {
        return Err(invalid());
    }
    let filter = scope(user, &args.project)?;
    let query = vectors::query(app, &args.query).await;
    let rows = Entity::find()
        .filter(filter)
        .filter(active())
        .order_by_desc(C::UpdatedAt)
        .order_by_asc(C::Id)
        .limit(256u64)
        .all(app.db.orm())
        .await
        .map_err(storage_error)?;
    let query = query.filter(|q| q.current(app));
    let text = args.query.trim().to_lowercase();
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
    let items = hits
        .into_iter()
        .take(n)
        .map(|(_, row)| project(row))
        .collect();
    Ok(RecallResult {
        items,
        semantic_used,
        keyword_fallback,
    })
}
