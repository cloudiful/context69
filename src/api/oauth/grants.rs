use super::*;
use chrono::{DateTime, Utc};
use utoipa::{IntoParams, ToSchema};

#[derive(Serialize, ToSchema)]
pub(crate) struct OAuthGrant {
    id: Uuid,
    client_id: String,
    client_name: String,
    redirect_uri: String,
    resource: String,
    scopes: Vec<String>,
    group_ids: Option<Vec<i64>>,
    approved_at: Option<DateTime<Utc>>,
    last_used_at: Option<DateTime<Utc>>,
    expires_at: DateTime<Utc>,
}
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in=Query)]
pub(crate) struct Filter {
    request_id: Option<Uuid>,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct OAuthGrants {
    items: Vec<OAuthGrant>,
    enabled: bool,
    user_id: i64,
}
#[derive(Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum OAuthAction {
    Approve {
        id: Uuid,
        scopes: Vec<String>,
        group_ids: Option<Vec<i64>>,
        user_id: i64,
    },
    Deny {
        id: Uuid,
    },
    Restrict {
        id: Uuid,
        scopes: Vec<String>,
        group_ids: Option<Vec<i64>>,
    },
    Revoke {
        id: Uuid,
    },
    RevokeAll,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct OAuthResult {
    redirect: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/auth/oauth/grants", params(Filter),
    responses((status = 200, description = "Current user's grants or a pending authorization request", body = OAuthGrants))
)]
pub(crate) async fn list_oauth_grants(
    State(state): State<ApiState>,
    CurrentUser(session): CurrentUser,
    Query(query): Query<Filter>,
) -> Result<Json<OAuthGrants>> {
    let user_id = session.user.id;
    let Some(base) = issuer() else {
        return Ok(Json(OAuthGrants {
            items: vec![],
            enabled: false,
            user_id,
        }));
    };
    let items = sqlx::query_file_as!(
        OAuthGrant,
        "src/sql/oauth/list.sql",
        query.request_id,
        user_id,
        format!("{base}/mcp"),
        format!("{base}/mcp/oauth")
    )
    .fetch_all(state.app.db.pool())
    .await?;
    Ok(Json(OAuthGrants {
        items,
        enabled: true,
        user_id,
    }))
}

#[utoipa::path(
    post, path = "/v1/auth/oauth/grants", request_body = OAuthAction,
    responses((status = 200, description = "Grant updated or authorization redirect ready", body = OAuthResult))
)]
pub(crate) async fn manage_oauth_grant(
    State(state): State<ApiState>,
    CurrentUser(session): CurrentUser,
    headers: HeaderMap,
    Json(action): Json<OAuthAction>,
) -> Result<Json<OAuthResult>> {
    let base = configured()?;
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(base.as_str()) {
        return Err(Error("forbidden"));
    }
    let user = session.user.id;
    let pool = state.app.db.pool();
    let id = match &action {
        OAuthAction::RevokeAll | OAuthAction::Revoke { .. } => {
            let id = if let OAuthAction::Revoke { id } = action {
                Some(id)
            } else {
                None
            };
            sqlx::query_file!("src/sql/oauth/revoke_owner.sql", user, id)
                .execute(pool)
                .await?;
            return Ok(Json(OAuthResult { redirect: None }));
        }
        OAuthAction::Approve { user_id, .. } if *user_id != user => return Err(Error("forbidden")),
        OAuthAction::Approve { id, .. }
        | OAuthAction::Deny { id }
        | OAuthAction::Restrict { id, .. } => *id,
    };
    let edit = matches!(action, OAuthAction::Restrict { .. });
    let selection = match action {
        OAuthAction::Approve {
            scopes, group_ids, ..
        }
        | OAuthAction::Restrict {
            scopes, group_ids, ..
        } => {
            if let Some(ids) = &group_ids
                && (ids.is_empty()
                    || ids.len() > 500
                    || scopes
                        .iter()
                        .any(|s| crate::authorization::oauth_requires_unrestricted(s))
                    || state
                        .app
                        .db
                        .resolve_accessible_group_ids(user, ids)
                        .await
                        .map_err(|_| Error("server_error"))?
                        .len()
                        != ids.len())
            {
                return Err(Error("invalid_scope"));
            }
            let mut selected = scopes;
            selected.sort();
            selected.dedup();
            Some((
                selected,
                group_ids.map(|mut ids| {
                    ids.sort_unstable();
                    ids.dedup();
                    ids
                }),
            ))
        }
        _ => None,
    };
    let mut tx = pool.begin().await?;
    let row = sqlx::query_file!("src/sql/oauth/lock.sql", id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error("invalid_grant"))?;
    if !valid_resource(&base, &row.resource)
        || row.approved_at.is_some() != edit
        || row.user_id.is_some_and(|owner| owner != user)
    {
        return Err(Error("invalid_grant"));
    }
    let mut callback = clients::callback(&row.redirect_uri)?;
    if let Some((scopes, ids)) = selection {
        if scopes.is_empty()
            || !scopes.iter().all(|s| row.scopes.contains(s))
            || row.group_ids.is_some_and(|prior| {
                ids.as_ref()
                    .is_none_or(|selected| !selected.iter().all(|id| prior.contains(id)))
            })
        {
            return Err(Error("invalid_scope"));
        }
        if edit {
            sqlx::query_file!("src/sql/oauth/restrict.sql", id, &scopes, ids.as_deref())
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(Json(OAuthResult { redirect: None }));
        }
        let code = secret("c69oc_", id);
        sqlx::query_file!(
            "src/sql/oauth/approve.sql",
            id,
            user,
            digest(&code),
            &scopes,
            ids.as_deref()
        )
        .execute(&mut *tx)
        .await?;
        callback.query_pairs_mut().append_pair("code", &code);
    } else {
        sqlx::query_file!("src/sql/oauth/delete.sql", id)
            .execute(&mut *tx)
            .await?;
        callback
            .query_pairs_mut()
            .append_pair("error", "access_denied");
    }
    if let Some(state) = row.state {
        callback.query_pairs_mut().append_pair("state", &state);
    }
    callback.query_pairs_mut().append_pair("iss", &base);
    tx.commit().await?;
    Ok(Json(OAuthResult {
        redirect: Some(callback.into()),
    }))
}
