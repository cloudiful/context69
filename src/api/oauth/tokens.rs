use super::*;

#[derive(Deserialize)]
pub(super) struct Exchange {
    grant_type: String,
    client_id: String,
    resource: String,
    code: Option<String>,
    code_verifier: Option<String>,
    redirect_uri: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
}

fn token_id(token: &str, prefix: &str) -> Option<Uuid> {
    token.strip_prefix(prefix)?.split_once('.')?.0.parse().ok()
}

pub(super) async fn exchange(
    State(state): State<ApiState>,
    Form(req): Form<Exchange>,
) -> Result<Json<Value>> {
    if !valid_resource(&configured()?, &req.resource) {
        return Err(Error("invalid_target"));
    }
    let (token, prefix) = match req.grant_type.as_str() {
        "authorization_code" => (req.code, "c69oc_"),
        "refresh_token" => (req.refresh_token, "c69or_"),
        _ => return Err(Error("unsupported_grant_type")),
    };
    let token = token.ok_or(Error("invalid_request"))?;
    let id = token_id(&token, prefix).ok_or(Error("invalid_grant"))?;
    let mut tx = state.app.db.pool().begin().await?;
    let row = sqlx::query_file!("src/sql/oauth/lock.sql", id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error("invalid_grant"))?;
    if row.client_id != req.client_id || row.resource != req.resource {
        return Err(Error("invalid_grant"));
    }
    let hash = digest(&token);
    if prefix == "c69oc_" {
        let verifier = req.code_verifier.ok_or(Error("invalid_request"))?;
        if !(43..=128).contains(&verifier.len())
            || !verifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            || digest(&verifier) != row.challenge
            || req
                .redirect_uri
                .as_ref()
                .is_some_and(|uri| uri != &row.redirect_uri)
            || row.code_hash.as_ref() != Some(&hash)
        {
            return Err(Error("invalid_grant"));
        }
    } else if row.refresh_hash.as_ref() != Some(&hash) {
        sqlx::query_file!("src/sql/oauth/replay.sql", id, hash)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(Error("invalid_grant"));
    }
    let allowed = if let Some(raw) = req.scope {
        let selected = scopes(&raw)?;
        if !selected.iter().all(|s| row.scopes.contains(s)) {
            return Err(Error("invalid_scope"));
        }
        selected
    } else {
        row.scopes
    };
    let access = secret("c69oa_", id);
    let refresh = secret("c69or_", id);
    let result = sqlx::query_file!(
        "src/sql/oauth/rotate.sql",
        id,
        digest(&access),
        digest(&refresh),
        &allowed
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error("invalid_grant"))?;
    tx.commit().await?;
    Ok(Json(
        json!({"access_token":access,"refresh_token":refresh,"token_type":"Bearer","expires_in":result.ttl,"scope":allowed.join(" ")}),
    ))
}

#[derive(Deserialize)]
pub(super) struct Revoke {
    client_id: String,
    token: String,
}
pub(super) async fn revoke(
    State(state): State<ApiState>,
    Form(req): Form<Revoke>,
) -> Result<StatusCode> {
    configured()?;
    if let Some(id) = token_id(&req.token, "c69oa_").or_else(|| token_id(&req.token, "c69or_")) {
        sqlx::query_file!(
            "src/sql/oauth/revoke.sql",
            id,
            req.client_id,
            digest(&req.token)
        )
        .execute(state.app.db.pool())
        .await?;
    }
    Ok(StatusCode::OK)
}
