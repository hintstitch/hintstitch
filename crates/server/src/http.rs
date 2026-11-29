use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, OriginalUri, Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
use lettre::Address;
use serde::Deserialize;
use serde_json::json;

use crate::{
    secrets,
    store::{MONTH, Store, Verification, now},
};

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
        .route("/feedback/v1/projects/{project}/feedback", post(submit))
        .route("/feedback/reports/{token}", get(report))
        .layer(DefaultBodyLimit::max(128 * 1024))
        .with_state(store)
}

struct Error(StatusCode, &'static str);
const INVALID: Error = Error(StatusCode::BAD_REQUEST, "invalid_request");
const UNAUTHORIZED: Error = Error(StatusCode::UNAUTHORIZED, "verification_required");
const LIMITED: Error = Error(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
const FORBIDDEN: Error = Error(StatusCode::FORBIDDEN, "origin_mismatch");
const MISSING: Error = Error(StatusCode::NOT_FOUND, "not_found");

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
fn internal(_: impl std::fmt::Display) -> Error {
    tracing::error!("request failed during internal processing");
    Error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
}
fn unpack<T>(body: Body<T>) -> Result<T, Error> {
    body.map(|Json(value)| value)
        .map_err(|e| Error(e.status(), "invalid_request"))
}

fn project_origin<'a>(
    store: &'a Store,
    project: &str,
    headers: &HeaderMap,
    uri: &Uri,
    write: bool,
) -> Result<&'a str, Error> {
    let origin = store.projects.get(project).ok_or(MISSING)?;
    let host = uri
        .authority()
        .map(|a| a.as_str())
        .or_else(|| headers.get(header::HOST)?.to_str().ok());
    if host.is_none_or(|host| !origin["https://".len()..].eq_ignore_ascii_case(host)) {
        return Err(FORBIDDEN);
    }
    match headers.get(header::ORIGIN) {
        Some(value) if value.as_bytes() == origin.as_bytes() => Ok(origin),
        None if !write => Ok(origin),
        _ => Err(FORBIDDEN),
    }
}
async fn visitor(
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
    let origin = project_origin(&store, &project, &headers, &uri, true)?;
    let body = unpack(body)?;
    let address: Address = body.email.trim().parse().map_err(|_| INVALID)?;
    let email = format!(
        "{}@{}",
        address.user(),
        address.domain().to_ascii_lowercase()
    );
    let id = store
        .challenge(&project, origin, &email)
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
    let origin = project_origin(&store, &project, &headers, &uri, true)?;
    let body = unpack(body)?;
    match store
        .verify(&project, origin, &body.challenge_id, &body.code)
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
    let origin = project_origin(&store, &project, &headers, &uri, false)?;
    visitor(&store, &project, origin, &headers).await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}
#[derive(Deserialize)]
struct Feedback {
    comment: String,
}
async fn submit(
    State(store): App,
    Path(project): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Body<Feedback>,
) -> Result<Response, Error> {
    let origin = project_origin(&store, &project, &headers, &uri, true)?;
    let visitor = visitor(&store, &project, origin, &headers).await?;
    let key = headers
        .get("idempotency-key")
        .and_then(|h| h.to_str().ok())
        .ok_or(INVALID)?;
    let body = unpack(body)?;
    let submission = Submission::new(&visitor, key, &body.comment).map_err(|_| INVALID)?;
    match store.submit(submission).await.map_err(internal)? {
        SubmitResult::Accepted(id) => {
            Ok((StatusCode::CREATED, Json(json!({"feedbackId":id}))).into_response())
        }
        SubmitResult::Conflict => Err(Error(StatusCode::CONFLICT, "idempotency_conflict")),
    }
}
async fn report(
    State(store): App,
    Path(token): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Response, Error> {
    let row: Option<(String, String, i64)> = sqlx::query_as(
        "SELECT project,comment,created FROM reports WHERE link_digest=? AND link_expires>?",
    )
    .bind(secrets::hash(&token))
    .bind(now())
    .fetch_optional(&store.db)
    .await
    .map_err(internal)?;
    let (project, comment, created) = row.ok_or(MISSING)?;
    project_origin(&store, &project, &headers, &uri, false).map_err(|_| MISSING)?;
    let escaped = comment
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let date = time::OffsetDateTime::from_unix_timestamp(created)
        .map_err(internal)?
        .date();
    let html = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>Your feedback</title><main><h1>Your feedback</h1><p>Received {date} (UTC)</p><pre>{escaped}</pre></main></html>"
    );
    Ok((
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; frame-ancestors 'none'",
            ),
        ],
        Html(html),
    )
        .into_response())
}
