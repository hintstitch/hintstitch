use std::sync::Arc;

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::post,
};
use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
use lettre::Address;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::store::{Store, Verification};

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
            post(submit)
                .layer(DefaultBodyLimit::max(crate::files::REQUEST_LIMIT))
                .layer(axum::middleware::from_fn(crate::files::observe_upload)),
        )
        .route(
            "/feedback/v1/projects/{project}/feedback/{report}/assistant",
            post(crate::assistant::chat),
        )
        .route(
            "/feedback/v1/projects/{project}/feedback/{report}/handoff",
            post(crate::assistant::handoff),
        )
        .merge(crate::workspace::board::visitor_routes())
        .route_layer(axum::middleware::from_fn_with_state(
            store.clone(),
            visitor_cors,
        ))
        .merge(crate::workspace::routes())
        .merge(crate::build_source::publish_routes())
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

fn check_host(origin: &str, headers: &HeaderMap, uri: &Uri) -> Result<(), Error> {
    let host = uri
        .authority()
        .map(|a| a.as_str())
        .or_else(|| headers.get(header::HOST)?.to_str().ok());
    if !host.is_some_and(|h| {
        origin
            .split_once("://")
            .map(|(_, authority)| authority)
            .is_some_and(|expected| expected.eq_ignore_ascii_case(h))
    }) {
        return Err(FORBIDDEN);
    }
    Ok(())
}

pub(crate) fn check_origin(
    origin: &str,
    headers: &HeaderMap,
    uri: &Uri,
    write: bool,
) -> Result<(), Error> {
    check_host(origin, headers, uri)?;
    match headers.get(header::ORIGIN) {
        Some(h) if h.as_bytes() == origin.as_bytes() => Ok(()),
        None if !write => Ok(()),
        _ => Err(FORBIDDEN),
    }
}
#[derive(Clone)]
pub(crate) struct VisitorProject {
    pub id: Uuid,
    origin: String,
}

async fn visitor_cors(
    State(store): App,
    Path(params): Path<std::collections::HashMap<String, String>>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<Response, Error> {
    let raw = &params["project"];
    let id = Uuid::parse_str(raw)
        .ok()
        .filter(|id| id.to_string() == *raw)
        .ok_or(MISSING)?;
    let origin: String = sqlx::query_scalar("SELECT origin FROM projects WHERE id=$1")
        .bind(id)
        .fetch_optional(&store.db)
        .await
        .map_err(internal)?
        .ok_or(MISSING)?;
    check_host(&store.team_origin, req.headers(), req.uri())?;
    match req.headers().get(header::ORIGIN) {
        Some(value) if value.as_bytes() == origin.as_bytes() => (),
        None if req.method() == axum::http::Method::GET && origin == store.team_origin => (),
        _ => return Err(FORBIDDEN),
    }
    let allowed_origin = origin.parse().map_err(internal)?;
    let mut response = if req.method() == axum::http::Method::OPTIONS {
        (
            StatusCode::NO_CONTENT,
            [
                (header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST"),
                (
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    "Authorization, Content-Type, Idempotency-Key, Accept",
                ),
            ],
        )
            .into_response()
    } else {
        req.extensions_mut().insert(VisitorProject { id, origin });
        next.run(req).await
    };
    response
        .headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed_origin);
    response.headers_mut().insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        header::HeaderValue::from_static(
            "Hintstitch-AI-Enabled, Hintstitch-Annotation-Version, Hintstitch-Attachment-Version",
        ),
    );
    response.headers_mut().insert(
        header::HeaderName::from_static("hintstitch-annotation-version"),
        header::HeaderValue::from_static("1"),
    );
    response
        .headers_mut()
        .append(header::VARY, header::HeaderValue::from_static("Origin"));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(response)
}
pub(crate) async fn visitor(
    store: &Store,
    project: &VisitorProject,
    headers: &HeaderMap,
) -> Result<Visitor, Error> {
    let session = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .ok_or(UNAUTHORIZED)?;
    if session.contains('.') {
        let key: Option<String> = sqlx::query_scalar(
            "SELECT identity_public_key FROM projects WHERE id=$1 AND origin=$2",
        )
        .bind(project.id)
        .bind(&project.origin)
        .fetch_optional(&store.db)
        .await
        .map_err(internal)?
        .flatten();
        let audience = format!("{}/feedback/v1/projects/{}", store.team_origin, project.id);
        let email = crate::identity::verify(
            session,
            &key.ok_or(UNAUTHORIZED)?,
            &project.origin,
            &audience,
            crate::store::now(),
        )
        .ok_or(UNAUTHORIZED)?;
        return Ok(Visitor {
            project: project.id,
            email,
        });
    }
    let email = store
        .session_email(Some(project.id), &project.origin, session)
        .await
        .map_err(internal)?
        .ok_or(UNAUTHORIZED)?;
    Ok(Visitor {
        project: project.id,
        email,
    })
}

#[derive(Deserialize)]
struct Challenge {
    email: String,
}
async fn challenge(
    State(store): App,
    Extension(project): Extension<VisitorProject>,
    body: Body<Challenge>,
) -> Result<Response, Error> {
    let body = unpack(body)?;
    let address: Address = body.email.trim().parse().map_err(|_| INVALID)?;
    let email = format!(
        "{}@{}",
        address.user(),
        address.domain().to_ascii_lowercase()
    );
    let id = store
        .challenge(Some(project.id), &project.origin, &email)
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
    Extension(project): Extension<VisitorProject>,
    body: Body<Verify>,
) -> Result<Response, Error> {
    let body = unpack(body)?;
    match store
        .verify(
            Some(project.id),
            &project.origin,
            &body.challenge_id,
            &body.code,
        )
        .await
        .map_err(internal)?
    {
        Verification::Invalid => Err(UNAUTHORIZED),
        Verification::Limited => Err(LIMITED),
        Verification::Session(token) => Ok((
            [
                (
                    header::HeaderName::from_static("hintstitch-attachment-version"),
                    "1",
                ),
                capability(&store),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Json(json!({"accessToken":token})),
        )
            .into_response()),
    }
}
fn capability(store: &Store) -> (header::HeaderName, &'static str) {
    (
        header::HeaderName::from_static("hintstitch-ai-enabled"),
        if store.ai_endpoint.is_some() {
            "true"
        } else {
            "false"
        },
    )
}
async fn session(
    State(store): App,
    Extension(project): Extension<VisitorProject>,
    headers: HeaderMap,
) -> Result<Response, Error> {
    visitor(&store, &project, &headers).await?;
    Ok((
        StatusCode::NO_CONTENT,
        [
            (header::CACHE_CONTROL, "no-store"),
            capability(&store),
            (
                header::HeaderName::from_static("hintstitch-attachment-version"),
                "1",
            ),
        ],
    )
        .into_response())
}
#[derive(Deserialize)]
pub(crate) struct Feedback {
    pub(crate) comment: String,
}
async fn submit(
    State(store): App,
    Extension(project): Extension<VisitorProject>,
    headers: HeaderMap,
    req: axum::extract::Request,
) -> Result<Response, Error> {
    let visitor = visitor(&store, &project, &headers).await?;
    let key = headers
        .get("idempotency-key")
        .and_then(|h| h.to_str().ok())
        .ok_or(INVALID)?;
    use axum::extract::FromRequest;
    let is_capture = headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|v| v.starts_with("multipart/form-data"));
    let (body, path, png, context, build, files) = if is_capture {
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
            None,
            Vec::new(),
        )
    };
    let submission = Submission::with_attachment(
        &visitor,
        key,
        &body.comment,
        !files.is_empty()
            || png.is_some()
            || context.as_ref().is_some_and(|c| !c.elements.is_empty()),
    )
    .map_err(|_| INVALID)?;
    let context = context
        .map(|c| serde_json::to_string(&c))
        .transpose()
        .map_err(internal)?;
    let result = if is_capture {
        store
            .submit_files(
                submission,
                &path,
                png.as_deref(),
                context.as_deref(),
                build.as_deref(),
                &files,
            )
            .await
    } else {
        store.submit(submission).await
    };
    match result.map_err(internal)? {
        SubmitResult::Accepted(id) => {
            let finalized = crate::assistant::is_finalized(
                &mut *store.db.acquire().await.map_err(internal)?,
                &id,
            )
            .await?;
            Ok((
                StatusCode::CREATED,
                Json(json!({"feedbackId":id, "finalized":finalized})),
            )
                .into_response())
        }
        SubmitResult::Limited => Err(LIMITED),
        SubmitResult::Conflict => Err(Error(StatusCode::CONFLICT, "idempotency_conflict")),
    }
}
