use super::*;
use std::time::Duration;

#[derive(Deserialize)]
pub(super) struct Client {
    client_id: Option<String>,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
    grant_types: Option<Vec<String>>,
    response_types: Option<Vec<String>>,
}
fn loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}
pub(super) fn callback(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).map_err(|_| Error("invalid_redirect_uri"))?;
    if raw.len() > 2048
        || raw.contains(['\\', '\r', '\n', '\t'])
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https" || (url.scheme() == "http" && loopback(&url)))
    {
        return Err(Error("invalid_redirect_uri"));
    }
    Ok(url)
}
pub(super) fn validate_redirect(raw: &str, registered: &[String]) -> Result<()> {
    let mut url = callback(raw)?;
    for candidate in registered {
        if raw == candidate {
            return Ok(());
        }
        if loopback(&url) && url.scheme() == "http" && url.as_str() == raw {
            let other = callback(candidate)?;
            url.set_port(other.port())
                .map_err(|_| Error("invalid_redirect_uri"))?;
            if url.as_str() == candidate {
                return Ok(());
            }
            url = callback(raw)?;
        }
    }
    Err(Error("invalid_redirect_uri"))
}
impl Client {
    fn validate(&self) -> Result<()> {
        if self.client_name.trim().is_empty()
            || self.client_name.len() > 160
            || self.client_name.chars().any(char::is_control)
            || !(1..=16).contains(&self.redirect_uris.len())
            || self
                .token_endpoint_auth_method
                .as_deref()
                .is_some_and(|m| m != "none")
            || self.response_types.as_ref().is_some_and(|r| r != &["code"])
            || self.grant_types.as_ref().is_some_and(|g| {
                !g.iter().any(|v| v == "authorization_code")
                    || g.iter()
                        .any(|v| !matches!(v.as_str(), "authorization_code" | "refresh_token"))
            })
        {
            return Err(Error("invalid_client_metadata"));
        }
        for uri in &self.redirect_uris {
            callback(uri)?;
        }
        Ok(())
    }
}
pub(super) async fn register(
    State(state): State<ApiState>,
    Json(client): Json<Client>,
) -> Result<impl IntoResponse> {
    configured()?;
    client.validate()?;
    let id = Uuid::new_v4().to_string();
    let result = sqlx::query_file!(
        "src/sql/oauth/register.sql",
        id,
        client.client_name,
        &client.redirect_uris
    )
    .execute(state.app.db.pool())
    .await?;
    if result.rows_affected() == 0 {
        return Err(Error("temporarily_unavailable"));
    }
    Ok((
        StatusCode::CREATED,
        Json(
            json!({"client_id":id,"client_name":client.client_name,"redirect_uris":client.redirect_uris,"token_endpoint_auth_method":"none","grant_types":["authorization_code","refresh_token"],"response_types":["code"]}),
        ),
    ))
}
pub(super) async fn resolve(state: &ApiState, id: &str) -> Result<Client> {
    if !id.starts_with("https://") {
        let row = sqlx::query_file!("src/sql/oauth/client.sql", id)
            .fetch_optional(state.app.db.pool())
            .await?
            .ok_or(Error("invalid_client"))?;
        return Ok(Client {
            client_id: None,
            client_name: row.client_name,
            redirect_uris: row.redirect_uris,
            token_endpoint_auth_method: None,
            grant_types: None,
            response_types: None,
        });
    }
    tokio::time::timeout(Duration::from_secs(5), fetch(id))
        .await
        .map_err(|_| Error("invalid_client"))?
        .ok_or(Error("invalid_client"))
}
async fn fetch(id: &str) -> Option<Client> {
    let url = callback(id).ok()?;
    if url.path() == "/" || url.port().is_some() || url.as_str() != id {
        return None;
    }
    let host = url.domain()?;
    let addr = tokio::net::lookup_host((host, 443)).await.ok()?.find(|a| {
        crate::services::library::remote_proxy::is_public_ip(a.ip())
            && match a.ip() {
                std::net::IpAddr::V6(v) => {
                    (0x2000..0x4000).contains(&v.segments()[0]) && v.segments()[0] != 0x2002
                }
                _ => true,
            }
    })?;
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve(host, addr)
        .build()
        .ok()?;
    let mut res = http
        .get(url)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?;
    if res.status() != StatusCode::OK
        || res
            .headers()
            .get(header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            != "application/json"
    {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.ok()? {
        if data.len() + chunk.len() > 16384 {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    let client: Client = serde_json::from_slice(&data).ok()?;
    client.validate().ok()?;
    (client.client_id.as_deref() == Some(id)).then_some(client)
}
