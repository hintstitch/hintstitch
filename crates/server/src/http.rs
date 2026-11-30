use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, OriginalUri, Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::post,
};
use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
use lettre::Address;
use serde::Deserialize;
use serde_json::json;

use crate::store::{MONTH, Store, Verification};

type App = State<Arc<Store>>;
type Body<T> = Result<Json<T>, JsonRejection>;

pub fn router(store: Arc<Store>) -> Router {
    Router::new()
        .route(
            "/feedback/v1/projects/{project}/challenges",
            post(challenge),
        )
        .route(
            "/feedback/v1/projects/{project}/sessions",
            post(verify).get(session),
        )
        .route(
            "/feedback/v1/projects/{project}/feedback",
            post(submit).layer(DefaultBodyLimit::max(5 * 1024 * 1024)),
        )
        .route(
            "/feedback/v1/projects/{project}/feedback/{report}/assistant",
            post(crate::assistant::chat),
        )
        .route(
            "/feedback/v1/projects/{project}/feedback/{report}/handoff",
            post(crate::assistant::handoff),
        )
        .merge(crate::workspace::routes())
        .merge(crate::plugin_auth::routes())
        .layer(DefaultBodyLimit::max(128 * 1024))
        .with_state(store)
}

pub(crate) struct Error(pub(crate) StatusCode, pub(crate) &'static str);
pub(crate) const INVALID: Error = Error(StatusCode::BAD_REQUEST, "invalid_request");
pub(crate) const UNAUTHORIZED: Error = Error(StatusCode::UNAUTHORIZED, "verification_required");
pub(crate) const LIMITED: Error = Error(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
pub(crate) const FORBIDDEN: Error = Error(StatusCode::FORBIDDEN, "origin_mismatch");
pub(crate) const MISSING: Error = Error(StatusCode::NOT_FOUND, "not_found");

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"error":self.1})),
        )
            .into_response()
    }
}
pub(crate) fn internal(_: impl std::fmt::Display) -> Error {
    tracing::error!("request failed during internal processing");
    Error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
}
fn unpack<T>(body: Body<T>) -> Result<T, Error> {
    body.map(|Json(value)| value)
        .map_err(|e| Error(e.status(), "invalid_request"))
}

pub(crate) fn check_origin(
    origin: &str,
    headers: &HeaderMap,
    uri: &Uri,
    write: bool,
) -> Result<(), Error> {
    let host = uri
        .authority()
        .map(|a| a.as_str())
        .or_else(|| headers.get(header::HOST)?.to_str().ok());
    if !host.is_some_and(|h| {
        origin
            .strip_prefix("https://")
            .is_some_and(|expected| expected.eq_ignore_ascii_case(h))
    }) {
        return Err(FORBIDDEN);
    }
    match headers.get(header::ORIGIN) {
        Some(h) if h.as_bytes() == origin.as_bytes() => Ok(()),
        None if !write => Ok(()),
        _ => Err(FORBIDDEN),
    }
}
pub(crate) async fn project_origin(
    store: &Store,
    project: &str,
    headers: &HeaderMap,
    uri: &Uri,
    write: bool,
) -> Result<String, Error> {
    let origin: String = sqlx::query_scalar("SELECT origin FROM projects WHERE id=$1")
        .bind(project)
        .fetch_optional(&store.db)
        .await
        .map_err(internal)?
        .ok_or(MISSING)?;
    // Managed HTTPS upstreams require their own Host. Only an authenticated
    // customer proxy can assert the public application host.
    if let Some(host) = headers.get("x-hintstitch-host") {
        let key = headers
            .get("x-hintstitch-key")
            .and_then(|v| v.to_str().ok())
            .ok_or(FORBIDDEN)?;
        let digest = store.proxy_key.as_deref().ok_or(FORBIDDEN)?;
        if !store.secrets.verify("customer-proxy", key, digest) {
            return Err(FORBIDDEN);
        }
        let mut forwarded = headers.clone();
        forwarded.insert(header::HOST, host.clone());
        check_origin(&origin, &forwarded, &Uri::from_static("/"), write)?;
    } else {
        check_origin(&origin, headers, uri, write)?;
    }
    Ok(origin)
}
pub(crate) async fn visitor(
    store: &Store,
    project: &str,
    origin: &str,
    headers: &HeaderMap,
) -> Result<Visitor, Error> {
    let session = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|pair| pair.trim().strip_prefix("hintstitch_session="))
        .ok_or(UNAUTHORIZED)?;
    store
        .visitor(project, origin, session)
        .await
        .map_err(internal)?
        .ok_or(UNAUTHORIZED)
}

#[derive(Deserialize)]
struct Challenge {
    email: String,
}
async fn challenge(
    State(store): App,
    Path(project): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Body<Challenge>,
) -> Result<Response, Error> {
    let origin = project_origin(&store, &project, &headers, &uri, true).await?;
    let body = unpack(body)?;
    let address: Address = body.email.trim().parse().map_err(|_| INVALID)?;
    let email = format!(
        "{}@{}",
        address.user(),
        address.domain().to_ascii_lowercase()
    );
    let id = store
        .challenge(&project, &origin, &email)
        .await
        .map_err(internal)?
        .ok_or(LIMITED)?;
    Ok((StatusCode::ACCEPTED, Json(json!({"challengeId":id}))).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verify {
    challenge_id: String,
    code: String,
}
async fn verify(
    State(store): App,
    Path(project): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Body<Verify>,
) -> Result<Response, Error> {
    let origin = project_origin(&store, &project, &headers, &uri, true).await?;
    let body = unpack(body)?;
    match store
        .verify(&project, &origin, &body.challenge_id, &body.code)
        .await
        .map_err(internal)?
    {
        Verification::Invalid => Err(UNAUTHORIZED),
        Verification::Limited => Err(LIMITED),
        Verification::Session(token) => {
            let cookie = format!(
                "hintstitch_session={token}; Path=/feedback/v1/projects/{project}/; Max-Age={MONTH}; Secure; HttpOnly; SameSite=Strict"
            );
            Ok((
                StatusCode::NO_CONTENT,
                [
                    (header::SET_COOKIE, cookie.as_str()),
                    (header::CACHE_CONTROL, "no-store"),
                ],
            )
                .into_response())
        }
    }
}
async fn session(
    State(store): App,
    Path(project): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Response, Error> {
    let origin = project_origin(&store, &project, &headers, &uri, false).await?;
    visitor(&store, &project, &origin, &headers).await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}
#[derive(Deserialize)]
pub(crate) struct Feedback {
    pub(crate) comment: String,
}
async fn submit(
    State(store): App,
    Path(project): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    req: axum::extract::Request,
) -> Result<Response, Error> {
    let origin = project_origin(&store, &project, &headers, &uri, true).await?;
    let visitor = visitor(&store, &project, &origin, &headers).await?;
    let key = headers
        .get("idempotency-key")
        .and_then(|h| h.to_str().ok())
        .ok_or(INVALID)?;
    use axum::extract::FromRequest;
    let is_capture = headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|v| v.starts_with("multipart/form-data"));
    let (body, path, png, context) = if is_capture {
        crate::capture::parse(req).await?
    } else {
        let bytes = axum::body::to_bytes(req.into_body(), 128 * 1024)
            .await
            .map_err(|_| Error(StatusCode::PAYLOAD_TOO_LARGE, "invalid_request"))?;
        let mut req = axum::extract::Request::new(axum::body::Body::from(bytes));
        *req.headers_mut() = headers.clone();
        (
            unpack(Json::<Feedback>::from_request(req, &()).await)?,
            String::new(),
            None,
            None,
        )
    };
    let submission = Submission::with_attachment(
        &visitor,
        key,
        &body.comment,
        png.is_some() || context.as_ref().is_some_and(|c| !c.elements.is_empty()),
    )
    .map_err(|_| INVALID)?;
    let context = context
        .map(|c| serde_json::to_string(&c))
        .transpose()
        .map_err(internal)?;
    let result = if is_capture {
        store
            .submit_with_capture(submission, &path, png.as_deref(), context.as_deref())
            .await
    } else {
        store.submit(submission).await
    };
    match result.map_err(internal)? {
        SubmitResult::Accepted(id) => {
            Ok((StatusCode::CREATED, Json(json!({"feedbackId":id}))).into_response())
        }
        SubmitResult::Limited => Err(LIMITED),
        SubmitResult::Conflict => Err(Error(StatusCode::CONFLICT, "idempotency_conflict")),
    }
}
