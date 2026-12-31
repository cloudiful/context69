//! Persistence for source connections.
//!
//! The row carries two things a caller must not confuse: the `name`, which is a
//! user-controlled API/display identifier, and `connection_key`, the stable UUID
//! the sealed database URL is keyed by in the shared secret store. The row also
//! records the `internal_secrets` key that owns the value. Reads project those
//! three, so a consumer can answer presence from metadata and resolve the value
//! through the store without this layer knowing anything about encryption — and
//! without the DSN ever being written here.

use anyhow::Result;
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{ActiveValue::Set, EntityTrait, QueryOrder};

use super::entity::runtime_source_connections;
use super::{Database, NewSourceConnection, SourceConnectionRow, StoredSourceConnection};

impl From<runtime_source_connections::Model> for StoredSourceConnection {
    fn from(row: runtime_source_connections::Model) -> Self {
        Self {
            name: row.name,
            connection_key: row.connection_key,
            database_url_secret_key: row.database_url_secret_key,
        }
    }
}

impl From<SourceConnectionRow> for StoredSourceConnection {
    fn from(row: SourceConnectionRow) -> Self {
        Self {
            name: row.name,
            connection_key: row.connection_key,
            database_url_secret_key: row.database_url_secret_key,
        }
    }
}

fn connection_upsert(
    connection: &NewSourceConnection,
) -> sea_orm::Insert<runtime_source_connections::ActiveModel> {
    runtime_source_connections::Entity::insert(runtime_source_connections::ActiveModel {
        name: Set(connection.name.clone()),
        connection_key: Set(connection.connection_key),
        database_url_secret_key: Set(Some(connection.database_url_secret_key.clone())),
        ..Default::default()
    })
    .on_conflict(
        OnConflict::column(runtime_source_connections::Column::Name)
            .update_column(runtime_source_connections::Column::DatabaseUrlSecretKey)
            .value(
                runtime_source_connections::Column::UpdatedAt,
                Expr::current_timestamp(),
            )
            .to_owned(),
    )
}

fn connection_database_error(error: sea_orm::DbErr) -> anyhow::Error {
    use sea_orm::{DbErr, RuntimeErr};
    let (error, wrap): (_, fn(RuntimeErr) -> DbErr) = match error {
        DbErr::Exec(RuntimeErr::SqlxError(error)) => (error, DbErr::Exec),
        DbErr::Query(RuntimeErr::SqlxError(error)) => (error, DbErr::Query),
        DbErr::Conn(RuntimeErr::SqlxError(error)) => (error, DbErr::Conn),
        error => return error.into(),
    };
    match std::sync::Arc::try_unwrap(error) {
        Ok(error) => error.into(),
        Err(error) => wrap(RuntimeErr::SqlxError(error)).into(),
    }
}

impl Database {
    /// Every stored connection, without opening any sealed value.
    pub async fn list_source_connections(&self) -> Result<Vec<StoredSourceConnection>> {
        let rows = runtime_source_connections::Entity::find()
            .order_by_asc(runtime_source_connections::Column::Name)
            .all(&self.orm)
            .await
            .map_err(connection_database_error)?;

        Ok(rows.into_iter().map(StoredSourceConnection::from).collect())
    }

    /// One connection by its user-controlled name, or `None` when unknown.
    pub async fn get_source_connection(
        &self,
        name: &str,
    ) -> Result<Option<StoredSourceConnection>> {
        let row = runtime_source_connections::Entity::find_by_id(name.to_owned())
            .one(&self.orm)
            .await
            .map_err(connection_database_error)?;

        Ok(row.map(StoredSourceConnection::from))
    }

    /// Creates or updates one connection under a known stable identity.
    ///
    /// The caller seals the database URL under
    /// `connection_key.database_url_secret_key` before calling this, because the
    /// reference has to point at a store row that already exists. The identity
    /// itself is never rewritten: an update keeps the `connection_key` the row
    /// was created with, so a re-save cannot orphan the sealed value.
    pub async fn save_source_connection(
        &self,
        connection: &NewSourceConnection,
    ) -> Result<StoredSourceConnection> {
        let row = connection_upsert(connection)
            .exec_with_returning(&self.orm)
            .await
            .map_err(connection_database_error)?;

        Ok(StoredSourceConnection::from(row))
    }

    /// The registry row of one source connection, on a borrowed connection.
    ///
    /// A task-owned write saves the row on the connection of its guarded
    /// transaction, so the registry row and the grant that authorized it commit
    /// together. Sharing a registry row with another task does not authorize a
    /// stale task to write it.
    pub async fn save_source_connection_in(
        &self,
        connection: &mut sqlx::PgConnection,
        source: &NewSourceConnection,
    ) -> Result<StoredSourceConnection> {
        let row = sqlx::query_file_as!(
            SourceConnectionRow,
            "src/sql/db/source_connections/save_source_connection.sql",
            source.connection_key,
            source.name,
            source.database_url_secret_key
        )
        .fetch_one(&mut *connection)
        .await?;

        Ok(StoredSourceConnection::from(row))
    }

    /// Removes the connection record, reporting whether one existed.
    ///
    /// Clearing the connection's sealed database URL is the caller's step and
    /// happens before this call, so a store row is never orphaned by a delete
    /// that then fails.
    pub async fn delete_source_connection(&self, name: &str) -> Result<bool> {
        let result = runtime_source_connections::Entity::delete_by_id(name.to_owned())
            .exec(&self.orm)
            .await
            .map_err(connection_database_error)?;
        Ok(result.rows_affected > 0)
    }
}
