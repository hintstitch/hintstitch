use crate::{
    http::{Error, INVALID, internal},
    secrets,
    store::{Store, now},
    workspace::Team,
};
use axum::{
    Form, Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::{get, post},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use url::Url;

type Db = Arc<Store>;
type Api = Result<Json<Value>, Error>;
pub const SCOPE: &str = "reports:read";
const CHATGPT: &str = "hintstitch-chatgpt";
const CODEX: &str = "hintstitch-codex";

pub fn routes() -> Router<Db> {
    Router::new()
        .route("/mcp", post(crate::plugin::handle))
        .route("/.well-known/oauth-protected-resource/mcp", get(resource))
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/team/api/oauth/authorize", post(authorize))
        .route("/oauth/token", post(exchange))
        .route("/oauth/register", post(register))
        .layer(axum::middleware::map_response(
            |mut r: Response| async move {
                r.headers_mut()
                    .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
                r
            },
        ))
}
async fn resource(State(s): State<Db>) -> Json<Value> {
    Json(
        json!({"resource":format!("{}/mcp",s.team_origin),"authorization_servers":[s.team_origin],"scopes_supported":[SCOPE],"bearer_methods_supported":["header"]}),
    )
}
async fn metadata(State(s): State<Db>) -> Json<Value> {
    let origin = &s.team_origin;
    Json(
        json!({"issuer":origin,"registration_endpoint":format!("{origin}/oauth/register"),"authorization_endpoint":format!("{origin}/oauth/authorize"),"token_endpoint":format!("{origin}/oauth/token"),"response_types_supported":["code"],"grant_types_supported":["authorization_code"],"token_endpoint_auth_methods_supported":["none","client_secret_post","client_secret_basic"],"code_challenge_methods_supported":["S256"],"scopes_supported":[SCOPE],"authorization_response_iss_parameter_supported":true}),
    )
}
fn redirect(client: &str, raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let allowed = match client {
        CODEX => {
            url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
                && url.port().is_some()
                && url.path() == "/callback"
                && url.query().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
        }
        dynamic
            if dynamic
                .strip_prefix(LOOPBACK)
                .is_some_and(|id| id == URL_SAFE_NO_PAD.encode(raw)) =>
        {
            return redirect(CODEX, raw);
        }
        CHATGPT => {
            raw == "https://chatgpt.com/connector_platform_oauth_redirect"
                || (std::env::var("HINTSTITCH_CHATGPT_REDIRECT_URI")
                    .ok()
                    .as_deref()
                    == Some(raw)
                    && raw.starts_with("https://chatgpt.com/connector/oauth/")
                    && url.fragment().is_none()
                    && url.query().is_none())
        }
        _ => false,
    };
    allowed.then_some(url)
}
// A loopback registration is a public client. Its ID embeds its exact callback,
// so discovery does not require storing anonymous registrations.
const LOOPBACK: &str = "hintstitch-loopback.";
#[derive(Deserialize)]
struct Registration {
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
}
async fn register(Json(reg): Json<Registration>) -> Result<(StatusCode, Json<Value>), Error> {
    let [callback] = reg.redirect_uris.as_slice() else {
        return Err(INVALID);
    };
    if callback.len() > 256
        || redirect(CODEX, callback).is_none()
        || reg
            .token_endpoint_auth_method
            .as_deref()
            .is_some_and(|method| method != "none")
    {
        return Err(Error(StatusCode::BAD_REQUEST, "invalid_client_metadata"));
    }
    let id = format!("{LOOPBACK}{}", URL_SAFE_NO_PAD.encode(callback));
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "client_id":id, "redirect_uris":reg.redirect_uris, "token_endpoint_auth_method":"none",
            "grant_types":["authorization_code"],"response_types":["code"],"scope":SCOPE
        })),
    ))
}
#[derive(Deserialize)]
struct Authorization {
    client_id: String,
    redirect_uri: String,
    resource: String,
    scope: String,
    response_type: String,
    code_challenge_method: String,
    code_challenge: String,
    state: Option<String>,
    allow: bool,
}
async fn authorize(State(s): State<Db>, team: Team, Json(a): Json<Authorization>) -> Api {
    let mut target = redirect(&a.client_id, &a.redirect_uri).ok_or(INVALID)?;
    if a.response_type != "code"
        || a.scope != SCOPE
        || a.resource != format!("{}/mcp", s.team_origin)
        || a.code_challenge_method != "S256"
        || URL_SAFE_NO_PAD
            .decode(&a.code_challenge)
            .map_or(true, |v| v.len() != 32)
    {
        return Err(INVALID);
    }
    if let Some(state) = a.state {
        target.query_pairs_mut().append_pair("state", &state);
    }
    target.query_pairs_mut().append_pair("iss", &s.team_origin);
    if a.allow {
        let code = secrets::token();
        let mut tx = s.db.begin().await.map_err(internal)?;
        sqlx::query("DELETE FROM plugin_codes WHERE expires<=$1")
            .bind(now())
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        sqlx::query("INSERT INTO plugin_codes VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(secrets::hash(&code))
            .bind(team.email)
            .bind(a.client_id)
            .bind(a.redirect_uri)
            .bind(a.code_challenge)
            .bind(a.resource)
            .bind(now() + 300)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        target.query_pairs_mut().append_pair("code", &code);
    } else {
        target
            .query_pairs_mut()
            .append_pair("error", "access_denied");
    }
    Ok(Json(json!({"redirect":target.as_str()})))
}
#[derive(Deserialize)]
struct Exchange {
    client_id: Option<String>,
    client_secret: Option<String>,
    code: String,
    code_verifier: String,
    resource: String,
    redirect_uri: String,
    grant_type: String,
}
async fn exchange(State(s): State<Db>, headers: HeaderMap, Form(f): Form<Exchange>) -> Api {
    let (client, secret) = if let Some(header) = headers.get(header::AUTHORIZATION) {
        let basic = header
            .to_str()
            .ok()
            .and_then(|v| v.strip_prefix("Basic "))
            .and_then(|v| STANDARD.decode(v).ok())
            .and_then(|v| String::from_utf8(v).ok())
            .ok_or(INVALID)?;
        let (id, secret) = basic.split_once(':').ok_or(INVALID)?;
        if f.client_id.as_deref().is_some_and(|v| v != id) || f.client_secret.is_some() {
            return Err(INVALID);
        }
        (id.to_owned(), Some(secret.to_owned()))
    } else {
        (f.client_id.ok_or(INVALID)?, f.client_secret)
    };
    let authenticated = match client.as_str() {
        CODEX => secret.is_none(),
        dynamic if dynamic.starts_with(LOOPBACK) => {
            secret.is_none() && redirect(dynamic, &f.redirect_uri).is_some()
        }
        CHATGPT => std::env::var("HINTSTITCH_CHATGPT_CLIENT_SECRET")
            .ok()
            .filter(|v| !v.is_empty())
            .zip(secret)
            .is_some_and(|(expected, actual)| {
                s.secrets.verify(
                    "plugin-client",
                    &actual,
                    &s.secrets.verifier("plugin-client", &expected),
                )
            }),
        _ => false,
    };
    if !authenticated {
        return Err(Error(StatusCode::UNAUTHORIZED, "invalid_client"));
    }
    if f.grant_type != "authorization_code"
        || f.resource != format!("{}/mcp", s.team_origin)
        || !(43..=128).contains(&f.code_verifier.len())
        || !f
            .code_verifier
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._~".contains(&c))
    {
        return Err(INVALID);
    }
    let mut tx = s.db.begin().await.map_err(internal)?;
    let email:String=sqlx::query_scalar("DELETE FROM plugin_codes WHERE digest=$1 AND challenge=$2 AND client=$3 AND redirect=$4 AND resource=$5 AND expires>$6 RETURNING email")
        .bind(secrets::hash(&f.code)).bind(URL_SAFE_NO_PAD.encode(secrets::hash(&f.code_verifier))).bind(client).bind(f.redirect_uri).bind(&f.resource).bind(now()).fetch_optional(&mut *tx).await.map_err(internal)?.ok_or(Error(StatusCode::BAD_REQUEST,"invalid_grant"))?;
    let token = secrets::token();
    sqlx::query("DELETE FROM plugin_tokens WHERE expires<=$1")
        .bind(now())
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    sqlx::query("INSERT INTO plugin_tokens VALUES($1,$2,$3,$4)")
        .bind(secrets::hash(&token))
        .bind(email)
        .bind(f.resource)
        .bind(now() + 3600)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(
        json!({"access_token":token,"token_type":"Bearer","expires_in":3600,"scope":SCOPE}),
    ))
}
