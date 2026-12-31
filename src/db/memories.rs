use super::Database;
use crate::db::entity::mcp_memories::{ActiveModel, Column as C, Entity, Model};
use chrono::Utc;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, TransactionTrait, sea_query::Expr,
};
use uuid::Uuid;

pub struct Entry {
    pub kind: String,
    pub text: String,
    pub tags: Vec<String>,
    pub expires_at: Option<chrono::DateTime<Utc>>,
}

pub struct Replacement {
    pub id: Uuid,
    pub version: i64,
    pub entry: Entry,
}

pub struct Revision {
    pub id: Uuid,
    pub version: i64,
}

fn active() -> Condition {
    Condition::any()
        .add(C::ExpiresAt.is_null())
        .add(C::ExpiresAt.gt(Utc::now()))
}

fn scope(user: i64, project: &str) -> Condition {
    Condition::all()
        .add(C::UserId.eq(user))
        .add(C::Project.eq(project))
        .add(active())
}

fn revision(id: Uuid, version: i64) -> Condition {
    Condition::all()
        .add(C::Id.eq(id))
        .add(C::Version.eq(version))
}

fn select_memories(semantic: bool) -> sea_orm::Select<Entity> {
    let embedding = if semantic {
        Expr::cust(
            "CASE WHEN array_ndims(embedding) = 1 AND array_lower(embedding, 1) = 1 THEN CASE WHEN array_position(embedding, NULL) IS NULL THEN embedding END END",
        )
    } else {
        Expr::value(None::<Vec<f32>>)
    };
    Entity::find()
        .select_only()
        .columns([
            C::Id,
            C::UserId,
            C::Project,
            C::Kind,
            C::Content,
            C::Tags,
            C::CreatedAt,
            C::UpdatedAt,
            C::ExpiresAt,
            C::Version,
            C::RetryAt,
            C::Fingerprint,
        ])
        .column_as(embedding, C::Embedding)
}

impl Database {
    pub(crate) async fn insert_memories(
        &self,
        user: i64,
        project: &str,
        entries: Vec<Entry>,
    ) -> Result<Vec<Model>, DbErr> {
        let mut rows = Vec::new();
        for entry in entries {
            let now = Utc::now();
            rows.push(ActiveModel {
                id: Set(Uuid::new_v4()),
                user_id: Set(user),
                project: Set(project.to_owned()),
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
        Entity::insert_many(rows)
            .exec_with_returning(self.orm())
            .await
    }

    pub(crate) async fn replace_memories(
        &self,
        user: i64,
        project: &str,
        entries: Vec<Replacement>,
    ) -> Result<Option<Vec<Model>>, DbErr> {
        let mut items = Vec::new();
        let tx = self.orm().begin().await?;
        for item in entries {
            let entry = item.entry;
            let Some(row) = Entity::update_many()
                .filter(scope(user, project))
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
                .await?
                .pop()
            else {
                return Ok(None);
            };
            items.push(row);
        }
        tx.commit().await?;
        Ok(Some(items))
    }

    pub(crate) async fn delete_memories(
        &self,
        user: i64,
        project: &str,
        items: Vec<Revision>,
    ) -> Result<Option<usize>, DbErr> {
        let mut revisions = Condition::any();
        for item in &items {
            revisions = revisions.add(revision(item.id, item.version));
        }
        let tx = self.orm().begin().await?;
        let deleted = Entity::delete_many()
            .filter(scope(user, project))
            .filter(revisions)
            .exec(&tx)
            .await?
            .rows_affected as usize;

        if deleted != items.len() {
            return Ok(None);
        }
        tx.commit().await?;
        Ok(Some(deleted))
    }

    pub(crate) async fn memory(
        &self,
        user: i64,
        project: &str,
        id: Uuid,
    ) -> Result<Option<Model>, DbErr> {
        select_memories(true)
            .filter(C::Id.eq(id))
            .filter(scope(user, project))
            .one(self.orm())
            .await
    }

    pub(crate) async fn memories(
        &self,
        user: i64,
        project: &str,
        offset: u64,
        limit: u64,
    ) -> Result<Vec<Model>, DbErr> {
        select_memories(true)
            .filter(scope(user, project))
            .order_by_desc(C::UpdatedAt)
            .order_by_asc(C::Id)
            .offset(offset)
            .limit(limit)
            .all(self.orm())
            .await
    }

    pub(crate) async fn scan_memories(
        &self,
        user: i64,
        project: &str,
        semantic: bool,
        mut visit: impl FnMut(Model),
    ) -> Result<(), DbErr> {
        use sea_orm::{AccessMode, IsolationLevel};

        let tx = self
            .orm()
            .begin_with_config(
                Some(IsolationLevel::RepeatableRead),
                Some(AccessMode::ReadOnly),
            )
            .await?;
        let query = select_memories(semantic)
            .filter(scope(user, project))
            .order_by_desc(C::UpdatedAt)
            .order_by_asc(C::Id);
        const PAGE: u64 = 128;
        let mut next = query.clone();
        loop {
            let page = next.limit(PAGE).all(&tx).await?;
            let cursor = page
                .get(PAGE as usize - 1)
                .map(|row| (row.updated_at, row.id));
            page.into_iter().for_each(&mut visit);
            let Some((timestamp, id)) = cursor else {
                break;
            };
            next = query.clone().filter(
                Condition::any().add(C::UpdatedAt.lt(timestamp)).add(
                    Condition::all()
                        .add(C::UpdatedAt.eq(timestamp))
                        .add(C::Id.gt(id)),
                ),
            );
        }
        tx.commit().await
    }

    pub(crate) async fn pending_memory_vectors(
        &self,
        fingerprint: &str,
    ) -> Result<Vec<Model>, DbErr> {
        select_memories(false)
            .filter(active())
            .filter(
                Condition::any()
                    .add(C::Fingerprint.is_null())
                    .add(C::Fingerprint.ne(fingerprint))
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
            .all(self.orm())
            .await
    }

    pub(crate) async fn store_memory_vector(
        &self,
        row: &Model,
        fingerprint: &str,
        vector: Option<Vec<f32>>,
    ) -> Result<(), DbErr> {
        let update = Entity::update_many()
            .filter(revision(row.id, row.version))
            .filter(active());
        let update = match vector {
            Some(vector) => update
                .col_expr(C::Embedding, Expr::value(vector))
                .col_expr(C::Fingerprint, Expr::value(fingerprint.to_owned()))
                .col_expr(C::RetryAt, Expr::value(None::<chrono::DateTime<Utc>>)),
            None => update.col_expr(
                C::RetryAt,
                Expr::value(Utc::now() + chrono::Duration::seconds(60)),
            ),
        };
        update.exec(self.orm()).await?;

        Ok(())
    }
}
