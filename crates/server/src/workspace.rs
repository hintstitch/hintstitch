pub(crate) mod board;
use crate::{
    config::{project_name, valid_origin},
    http::{Error, FORBIDDEN, INVALID, LIMITED, MISSING, UNAUTHORIZED, check_origin, internal},
    mail::{Mail, enqueue},
    secrets,
    store::{MONTH, Store, Verification, now},
};
use axum::{
    Form, Json, Router,
    extract::{DefaultBodyLimit, FromRequest, FromRequestParts, OriginalUri, Path, Request, State},
    http::{HeaderMap, StatusCode, Uri, header, request::Parts},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

type Db = Arc<Store>;
type App = State<Db>;
type Api<T> = Result<T, Error>;
pub(crate) const MAX_REPLIES_PER_KIND: i64 = 128;

pub fn routes() -> Router<Db> {
    Router::new()
        .route("/team/api/challenges", post(login))
        .route("/team/api/sessions", post(verify).get(me).delete(logout))
        .route("/team/api/projects", get(projects).post(create_project))
        .route("/team/api/projects/{p}", put(update_project))
        .merge(crate::repositories::routes())
        .merge(crate::build_source::admin_routes())
        .route(
            "/team/api/projects/{p}/members",
            get(members).post(invite).delete(revoke),
        )
        .route(
            "/team/api/projects/{p}/reports/{r}/board",
            put(board::publish).delete(board::withdraw),
        )
        .route("/team/api/projects/{p}/reports", get(inbox))
        .route(
            "/team/api/projects/{p}/reports/{r}",
            get(detail).patch(status),
        )
        .route("/team/api/projects/{p}/reports/{r}/image", get(team_image))
        .route(
            "/team/api/projects/{p}/reports/{r}/messages",
            post(reply)
                .layer(DefaultBodyLimit::max(crate::files::REQUEST_LIMIT))
                .layer(axum::middleware::from_fn(crate::files::observe_upload)),
        )
        .route("/feedback/open", get(open_link).post(exchange_link))
        .route(
            "/feedback/reports/{token}",
            get(public_report)
                .post(public_reply)
                .layer(DefaultBodyLimit::max(crate::files::REQUEST_LIMIT))
                .layer(axum::middleware::from_fn(crate::files::observe_upload)),
        )
        .route("/feedback/reports/{token}/image", get(public_image))
        .route(
            "/team/api/projects/{p}/reports/{r}/files/{id}",
            get(team_file),
        )
        .route("/feedback/reports/{token}/files/{id}", get(public_file))
        .layer(axum::middleware::map_response(
            |mut response: Response| async move {
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
                response
                    .headers_mut()
                    .insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
                response
            },
        ))
}

fn address(raw: &str) -> Option<String> {
    let parsed: lettre::Address = raw.trim().parse().ok()?;
    Some(format!(
        "{}@{}",
        parsed.user(),
        parsed.domain().to_ascii_lowercase()
    ))
}
pub async fn bootstrap(store: &Store, raw: &str) -> anyhow::Result<()> {
    let email = address(raw).ok_or_else(|| anyhow::anyhow!("invalid administrator email"))?;
    let mut tx = store.begin_write().await?;
    let current: Option<String> = sqlx::query_scalar("SELECT email FROM administrators LIMIT 1")
        .fetch_optional(&mut *tx)
        .await?;
    anyhow::ensure!(
        current.as_ref().is_none_or(|c| c == &email),
        "installation already bootstrapped"
    );
    sqlx::query("INSERT INTO administrators VALUES($1) ON CONFLICT DO NOTHING")
        .bind(email)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
#[derive(Deserialize)]
struct Email {
    email: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Code {
    challenge_id: String,
    code: String,
}

async fn login(
    State(s): App,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
    Json(input): Json<Email>,
) -> Api<Json<Value>> {
    check_origin(&s.team_origin, &h, &uri, true)?;
    let email = address(&input.email).ok_or(INVALID)?;
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM administrators WHERE email=$1 UNION SELECT 1 FROM members WHERE email=$2)")
        .bind(&email).bind(&email).fetch_one(&s.db).await.map_err(internal)?;
    let id = if allowed {
        s.challenge(None, &s.team_origin, &email)
            .await
            .map_err(internal)?
            .unwrap_or_else(secrets::token)
    } else {
        secrets::token()
    };
    Ok(Json(json!({"challengeId":id})))
}
async fn verify(
    State(s): App,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
    Json(input): Json<Code>,
) -> Api<Response> {
    check_origin(&s.team_origin, &h, &uri, true)?;
    match s
        .verify(None, &s.team_origin, &input.challenge_id, &input.code)
        .await
        .map_err(internal)?
    {
        Verification::Session(t) => {
            let email = s
                .session_email(None, &s.team_origin, &t)
                .await
                .map_err(internal)?
                .ok_or(UNAUTHORIZED)?;
            sqlx::query("UPDATE members SET accepted=1 WHERE email=$1")
                .bind(email)
                .execute(&s.db)
                .await
                .map_err(internal)?;
            Ok((StatusCode::NO_CONTENT,[(header::SET_COOKIE,format!("hintstitch_team={t}; Path=/team/api/; Secure; HttpOnly; SameSite=Strict; Max-Age={MONTH}"))]).into_response())
        }
        Verification::Limited => Err(LIMITED),
        Verification::Invalid => Err(UNAUTHORIZED),
    }
}
#[derive(Serialize)]
pub(crate) struct Team {
    pub(crate) email: String,
    admin: bool,
    #[serde(skip)]
    token: String,
}
impl FromRequestParts<Db> for Team {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, s: &Db) -> Api<Self> {
        check_origin(
            &s.team_origin,
            &parts.headers,
            &parts.uri,
            parts.method != axum::http::Method::GET,
        )?;
        let token = parts
            .headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.split(';')
                    .find_map(|v| v.trim().strip_prefix("hintstitch_team="))
            })
            .ok_or(UNAUTHORIZED)?;
        let email = s
            .session_email(None, &s.team_origin, token)
            .await
            .map_err(internal)?
            .ok_or(UNAUTHORIZED)?;
        let admin =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM administrators WHERE email=$1)")
                .bind(&email)
                .fetch_one(&s.db)
                .await
                .map_err(internal)?;
        Ok(Self {
            email,
            admin,
            token: token.into(),
        })
    }
}
impl Team {
    pub(crate) fn administrator(&self) -> Api<()> {
        if self.admin { Ok(()) } else { Err(FORBIDDEN) }
    }
    pub(crate) async fn project(&self, s: &Store, p: Uuid) -> Api<()> {
        let ok:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=$1 AND ($2 OR EXISTS(SELECT 1 FROM members WHERE project=id AND email=$3 AND accepted=1)))").bind(p).bind(self.admin).bind(&self.email).fetch_one(&s.db).await.map_err(internal)?;
        if ok { Ok(()) } else { Err(MISSING) }
    }
}
async fn me(t: Team) -> Json<Team> {
    Json(t)
}
async fn logout(State(s): App, t: Team) -> Api<Response> {
    sqlx::query("DELETE FROM sessions WHERE digest=$1 AND project IS NULL")
        .bind(secrets::hash(&t.token))
        .execute(&s.db)
        .await
        .map_err(internal)?;
    Ok((
        StatusCode::NO_CONTENT,
        [(
            header::SET_COOKIE,
            "hintstitch_team=; Path=/team/api/; Max-Age=0; HttpOnly; Secure; SameSite=Strict",
        )],
    )
        .into_response())
}
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Project {
    id: Uuid,
    name: String,
    origin: String,
    identity_public_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectSettings {
    name: String,
    origin: String,
    identity_public_key: Option<String>,
}

impl ProjectSettings {
    fn validate(self, id: Uuid) -> Api<Project> {
        let name = project_name(&self.name).ok_or(INVALID)?;
        if !valid_origin(&self.origin)
            || self
                .identity_public_key
                .as_deref()
                .is_some_and(|key| crate::identity::public_key(key).is_none())
        {
            return Err(INVALID);
        }
        Ok(Project {
            id,
            name: name.into(),
            origin: self.origin,
            identity_public_key: self.identity_public_key,
        })
    }
}

async fn projects(State(s): App, t: Team) -> Api<Json<Vec<Project>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT id,name,origin,identity_public_key FROM projects
             WHERE $1 OR EXISTS(SELECT 1 FROM members WHERE project=id AND email=$2 AND accepted=1)
             ORDER BY name,id",
        )
        .bind(t.admin)
        .bind(t.email)
        .fetch_all(&s.db)
        .await
        .map_err(internal)?,
    ))
}

async fn create_project(
    State(s): App,
    t: Team,
    Json(input): Json<ProjectSettings>,
) -> Api<(StatusCode, Json<Project>)> {
    t.administrator()?;
    let project = input.validate(Uuid::new_v4())?;
    sqlx::query("INSERT INTO projects(id,name,origin,identity_public_key) VALUES($1,$2,$3,$4)")
        .bind(project.id)
        .bind(&project.name)
        .bind(&project.origin)
        .bind(&project.identity_public_key)
        .execute(&s.db)
        .await
        .map_err(internal)?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn update_project(
    State(s): App,
    t: Team,
    Path(id): Path<Uuid>,
    Json(input): Json<ProjectSettings>,
) -> Api<Json<Project>> {
    t.administrator()?;
    let project = input.validate(id)?;
    let result =
        sqlx::query("UPDATE projects SET name=$1,origin=$2,identity_public_key=$3 WHERE id=$4")
            .bind(&project.name)
            .bind(&project.origin)
            .bind(&project.identity_public_key)
            .bind(project.id)
            .execute(&s.db)
            .await
            .map_err(internal)?;
    if result.rows_affected() == 0 {
        return Err(MISSING);
    }
    Ok(Json(project))
}
#[derive(Serialize, sqlx::FromRow)]
struct Member {
    email: String,
    accepted: bool,
}
async fn members(State(s): App, t: Team, Path(p): Path<Uuid>) -> Api<Json<Vec<Member>>> {
    t.administrator()?;
    Ok(Json(
        sqlx::query_as(
            "SELECT email,(accepted=1) AS accepted FROM members WHERE project=$1 ORDER BY email",
        )
        .bind(p)
        .fetch_all(&s.db)
        .await
        .map_err(internal)?,
    ))
}
async fn invite(
    State(s): App,
    t: Team,
    Path(p): Path<Uuid>,
    Json(i): Json<Email>,
) -> Api<StatusCode> {
    t.administrator()?;
    let email = address(&i.email).ok_or(INVALID)?;
    let mut tx = s.db.begin().await.map_err(internal)?;
    let name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id=$1")
        .bind(p)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or(MISSING)?;
    let inserted =
        sqlx::query("INSERT INTO members(project,email) VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(p)
            .bind(&email)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
    if inserted.rows_affected() > 0 {
        enqueue(
            &mut tx,
            &s.secrets,
            Mail {
                to: email,
                subject: "Your Hintstitch invitation".into(),
                body: format!(
                    "Sign in with this email address to join {name}:\n{}",
                    s.team_origin
                ),
            },
            now(),
            now() + MONTH,
        )
        .await
        .map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn revoke(
    State(s): App,
    t: Team,
    Path(p): Path<Uuid>,
    Json(i): Json<Email>,
) -> Api<StatusCode> {
    t.administrator()?;
    sqlx::query("DELETE FROM members WHERE project=$1 AND email=$2")
        .bind(p)
        .bind(address(&i.email).ok_or(INVALID)?)
        .execute(&s.db)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Serialize, sqlx::FromRow)]
struct Report {
    id: String,
    email: String,
    comment: String,
    status: String,
    path: String,
    created: i64,
    image: bool,
    finalized: bool,
}
const SELECT_REPORT: &str = "SELECT id,email,comment,status,path,created,EXISTS(SELECT 1 FROM attachments WHERE report=reports.id) AS image,EXISTS(SELECT 1 FROM messages WHERE report=reports.id AND kind='Handoff') AS finalized FROM reports";
#[derive(Deserialize, Default)]
struct InboxPage {
    #[serde(default)]
    page: u32,
}
async fn inbox(
    State(s): App,
    t: Team,
    Path(p): Path<Uuid>,
    axum::extract::Query(page): axum::extract::Query<InboxPage>,
) -> Api<Json<Vec<Report>>> {
    t.project(&s, p).await?;
    Ok(Json(
        sqlx::query_as(&format!(
            "{SELECT_REPORT} WHERE project=$1 ORDER BY created DESC,id LIMIT 50 OFFSET $2"
        ))
        .bind(p)
        .bind(i64::from(page.page) * 50)
        .fetch_all(&s.db)
        .await
        .map_err(internal)?,
    ))
}
#[derive(Serialize, sqlx::FromRow)]
struct Message {
    id: i64,
    kind: String,
    body: String,
    created: i64,
}
async fn conversation(s: &Store, p: Uuid, r: &str) -> Api<(Report, Vec<Message>)> {
    let report = sqlx::query_as(&format!("{SELECT_REPORT} WHERE project=$1 AND id=$2"))
        .bind(p)
        .bind(r)
        .fetch_optional(&s.db)
        .await
        .map_err(internal)?
        .ok_or(MISSING)?;
    let messages =
        sqlx::query_as("SELECT id,kind,body,created FROM messages WHERE report=$1 ORDER BY id")
            .bind(r)
            .fetch_all(&s.db)
            .await
            .map_err(internal)?;
    Ok((report, messages))
}
async fn report_context(s: &Store, p: Uuid, r: &str) -> Api<Option<crate::capture::Context>> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT context FROM reports WHERE project=$1 AND id=$2")
            .bind(p)
            .bind(r)
            .fetch_one(&s.db)
            .await
            .map_err(internal)?;
    raw.map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(internal)
}
async fn detail(State(s): App, t: Team, Path((p, r)): Path<(Uuid, String)>) -> Api<Json<Value>> {
    t.project(&s, p).await?;
    let (report, messages) = conversation(&s, p, &r).await?;
    let (build,repository,commit):(Option<String>,Option<String>,Option<String>)=sqlx::query_as("SELECT r.build_key,c.repository,b.commit_id FROM reports r LEFT JOIN source_builds b ON b.id=r.source_build LEFT JOIN source_connections c ON c.project=b.project WHERE r.id=$1 AND r.project=$2").bind(&r).bind(p).fetch_one(&s.db).await.map_err(internal)?;
    let source = build.map(|key| json!({"build":key,"repository":repository,"commit":commit}));
    Ok(Json(
        json!({ "attachments":file_list(&s,&r).await?,"publication":board::publication(&s,p,&r).await?,"source":source,"report":report,"messages":messages,"context":report_context(&s,p,&r).await? }),
    ))
}
#[derive(Deserialize)]
struct Status {
    status: String,
}
async fn status(
    State(s): App,
    t: Team,
    Path((p, r)): Path<(Uuid, String)>,
    Json(input): Json<Status>,
) -> Api<StatusCode> {
    t.project(&s, p).await?;
    if !hintstitch_core::REPORT_STATUSES.contains(&input.status.as_str()) {
        return Err(INVALID);
    }
    let updated =
        sqlx::query("UPDATE reports SET status=$1,status_updated=$4 WHERE project=$2 AND id=$3")
            .bind(input.status)
            .bind(p)
            .bind(r)
            .bind(now())
            .execute(&s.db)
            .await
            .map_err(internal)?;
    if updated.rows_affected() == 0 {
        return Err(MISSING);
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn image(s: &Store, p: Uuid, r: &str) -> Api<Response> {
    let bytes: Vec<u8> = sqlx::query_scalar(
        "SELECT png FROM attachments JOIN reports ON report=id WHERE project=$1 AND id=$2",
    )
    .bind(p)
    .bind(r)
    .fetch_optional(&s.db)
    .await
    .map_err(internal)?
    .ok_or(MISSING)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}
async fn team_image(State(s): App, t: Team, Path((p, r)): Path<(Uuid, String)>) -> Api<Response> {
    t.project(&s, p).await?;
    image(&s, p, &r).await
}

#[derive(Serialize, sqlx::FromRow)]
struct FileInfo {
    id: String,
    message: Option<i64>,
    name: String,
    mime: String,
    size: i64,
}
async fn file_list(s: &Store, r: &str) -> Api<Vec<FileInfo>> {
    sqlx::query_as(
        "SELECT id,message,name,mime,size FROM feedback_files WHERE report=$1 ORDER BY message,position",
    )
    .bind(r)
    .fetch_all(&s.db)
    .await
    .map_err(internal)
}
async fn download(s: &Store, p: Uuid, r: &str, id: &str) -> Api<Response> {
    let (name, mime, bytes): (String, String, Vec<u8>) = sqlx::query_as(
        "SELECT name,mime,content FROM feedback_files f JOIN reports r ON r.id=f.report
         WHERE f.id=$1 AND f.report=$2 AND r.project=$3",
    )
    .bind(id)
    .bind(r)
    .bind(p)
    .fetch_optional(&s.db)
    .await
    .map_err(internal)?
    .ok_or(MISSING)?;
    let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    let disposition = format!("attachment; filename*=UTF-8''{encoded}");
    Ok((
        [
            (header::CONTENT_TYPE, mime.as_str()),
            (header::CONTENT_DISPOSITION, disposition.as_str()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "sandbox"),
        ],
        bytes,
    )
        .into_response())
}
async fn team_file(
    State(s): App,
    t: Team,
    Path((p, r, id)): Path<(Uuid, String, String)>,
) -> Api<Response> {
    t.project(&s, p).await?;
    download(&s, p, &r, &id).await
}
async fn public_file(
    State(s): App,
    Path((token, id)): Path<(String, String)>,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
) -> Api<Response> {
    let (p, r) = resolve(&s, &token, &h, &uri, false).await?;
    download(&s, p, &r, &id).await
}

fn multipart(req: &Request) -> bool {
    req.headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("multipart/form-data"))
}
async fn multipart_reply(req: Request) -> Api<(Reply, Option<String>, Vec<crate::files::File>)> {
    let mut form = axum::extract::Multipart::from_request(req, &())
        .await
        .map_err(|_| INVALID)?;
    let (mut body, mut draft, mut signature) = (None, None, None);
    let mut files = Vec::new();
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| Error(e.status(), "invalid_request"))?
    {
        match field.name() {
            Some("attachments") => crate::files::collect(&mut files, field).await?,
            Some("body") if body.is_none() => body = Some(field.text().await.map_err(|_| INVALID)?),
            Some("draft") if draft.is_none() => {
                draft = Some(field.text().await.map_err(|_| INVALID)?)
            }
            Some("signature") if signature.is_none() => {
                signature = Some(field.text().await.map_err(|_| INVALID)?)
            }
            _ => return Err(INVALID),
        }
    }
    Ok((
        Reply {
            body: body.unwrap_or_default(),
            draft: draft.ok_or(INVALID)?,
        },
        signature,
        files,
    ))
}
async fn bounded(req: Request) -> Api<Request> {
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 128 * 1024)
        .await
        .map_err(|_| Error(StatusCode::PAYLOAD_TOO_LARGE, "invalid_request"))?;
    Ok(Request::from_parts(parts, bytes.into()))
}

#[derive(Deserialize)]
struct Reply {
    body: String,
    draft: String,
}
async fn add_message(
    s: &Store,
    p: Uuid,
    r: &str,
    team: Option<&Team>,
    input: Reply,
    files: &[crate::files::File],
) -> Api<()> {
    if !hintstitch_core::valid_reply_with_files(&input.body, !files.is_empty(), &input.draft) {
        return Err(INVALID);
    }
    let mut tx = s.begin_write().await.map_err(internal)?;
    let email: String = sqlx::query_scalar("SELECT email FROM reports WHERE project=$1 AND id=$2")
        .bind(p)
        .bind(r)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or(MISSING)?;
    let (kind, author) = team
        .map(|t| ("Team", t.email.as_str()))
        .unwrap_or(("Visitor", email.as_str()));
    let saved: Option<(i64, String)> = sqlx::query_as(
        "SELECT id,body FROM messages WHERE report=$1 AND kind=$2 AND author=$3 AND draft=$4",
    )
    .bind(r)
    .bind(kind)
    .bind(author)
    .bind(&input.draft)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    if let Some((id, saved)) = saved {
        return if saved == input.body
            && crate::files::matches(&mut tx, r, Some(id), files)
                .await
                .map_err(internal)?
        {
            Ok(())
        } else {
            Err(Error(StatusCode::CONFLICT, "idempotency_conflict"))
        };
    }
    let replies: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE report=$1 AND kind=$2")
            .bind(r)
            .bind(kind)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
    if replies >= MAX_REPLIES_PER_KIND {
        return Err(Error(StatusCode::CONFLICT, "conversation_limit_reached"));
    }
    if !crate::files::fits(&mut tx, p, 0, files)
        .await
        .map_err(internal)?
    {
        return Err(LIMITED);
    }
    let time = now();
    let id:i64=sqlx::query_scalar(
        "INSERT INTO messages(report,author,kind,body,created,draft) VALUES($1,$2,$3,$4,$5,$6) RETURNING id",
    )
    .bind(r)
    .bind(author)
    .bind(kind)
    .bind(input.body)
    .bind(time)
    .bind(input.draft)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    crate::files::save(&mut tx, r, Some(id), files)
        .await
        .map_err(internal)?;
    if team.is_some() {
        let token = secrets::token();
        sqlx::query("INSERT INTO conversation_links VALUES($1,$2,$3)")
            .bind(secrets::hash(&token))
            .bind(r)
            .bind(time + MONTH)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        enqueue(
            &mut tx,
            &s.secrets,
            Mail {
                to: email,
                subject: "A reply to your feedback".into(),
                body: format!(
                    "Read the reply and continue the conversation:\n{}/feedback/open#{token}",
                    s.team_origin
                ),
            },
            time,
            time + MONTH,
        )
        .await
        .map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    Ok(())
}
async fn reply(
    State(s): App,
    t: Team,
    Path((p, r)): Path<(Uuid, String)>,
    req: Request,
) -> Api<StatusCode> {
    t.project(&s, p).await?;
    let (input, files) = if multipart(&req) {
        let (input, _, files) = multipart_reply(req).await?;
        (input, files)
    } else {
        (
            Json::<Reply>::from_request(bounded(req).await?, &())
                .await
                .map_err(|e| Error(e.status(), "invalid_request"))?
                .0,
            Vec::new(),
        )
    };
    add_message(&s, p, &r, Some(&t), input, &files).await?;
    Ok(StatusCode::NO_CONTENT)
}
// Browser fragments stay out of HTTP request targets. Exchange the emailed
// bearer for a report-path cookie before opening the HTML conversation.
async fn open_link() -> Response {
    let nonce = secrets::token();
    let html = format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>Open your feedback</title><p id="status">Opening your report…</p><noscript>Enable JavaScript to open this private link.</noscript><script nonce="{nonce}">
const token = location.hash.slice(1);
history.replaceState(null, "", location.pathname);
async function openReport() {{
    const response = await fetch("/feedback/open", {{
        method: "POST", headers: {{"Content-Type": "application/json"}},
        referrerPolicy: "same-origin", body: JSON.stringify({{token}})
    }});
    if (!response.ok) throw new Error();
    const {{path}} = await response.json();
    location.replace(path);
}}
openReport().catch(() => {{ document.getElementById("status").textContent = "Report unavailable. Check the latest email about your feedback."; }});
</script></html>"#
    );
    ([(header::CONTENT_SECURITY_POLICY, format!("default-src 'none'; script-src 'nonce-{nonce}'; connect-src 'self'; frame-ancestors 'none'"))], Html(html)).into_response()
}

#[derive(Deserialize)]
struct PrivateLink {
    token: String,
}

async fn exchange_link(
    State(s): App,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Json(link): Json<PrivateLink>,
) -> Api<Response> {
    let (_, report) = resolve_bearer(&s, &link.token, &headers, &uri, true).await?;
    let path = format!("/feedback/reports/{report}");
    let cookie = format!(
        "hintstitch_report={}; Path={path}; Secure; HttpOnly; SameSite=Strict",
        link.token
    );
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "path": path })),
    )
        .into_response())
}

async fn resolve(
    s: &Store,
    handle: &str,
    h: &HeaderMap,
    uri: &Uri,
    write: bool,
) -> Api<(Uuid, String)> {
    let cookie = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|v| v.trim().strip_prefix("hintstitch_report="))
        .filter(|token| !token.is_empty())
        .ok_or(MISSING)?;
    let (project, report) = resolve_bearer(s, cookie, h, uri, write).await?;
    if report != handle {
        return Err(MISSING);
    }
    Ok((project, report))
}

async fn resolve_bearer(
    s: &Store,
    token: &str,
    h: &HeaderMap,
    uri: &Uri,
    write: bool,
) -> Api<(Uuid, String)> {
    let hash = secrets::hash(token);
    let (p,r):(Uuid,String)=sqlx::query_as("SELECT project,id FROM reports WHERE (link_digest=$1 AND link_expires>$2) OR id=(SELECT report FROM conversation_links WHERE digest=$3 AND expires>$4)").bind(&hash).bind(now()).bind(&hash).bind(now()).fetch_optional(&s.db).await.map_err(internal)?.ok_or(MISSING)?;
    check_origin(&s.team_origin, h, uri, write).map_err(|_| MISSING)?;
    Ok((p, r))
}
async fn public_image(
    State(s): App,
    Path(token): Path<String>,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
) -> Api<Response> {
    let (p, r) = resolve(&s, &token, &h, &uri, false).await?;
    image(&s, p, &r).await
}
#[derive(Deserialize)]
struct VisitorReply {
    body: String,
    draft: String,
    signature: String,
}

async fn public_reply(
    State(s): App,
    Path(token): Path<String>,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
    req: Request,
) -> Api<Response> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    // Native forms under no-referrer submit an opaque Origin in Chromium.
    // The signed per-form nonce also binds these requests to the private report.
    let opaque = h.get(header::ORIGIN).is_some_and(|v| v == "null");
    let mut headers = h;
    if opaque {
        headers.remove(header::ORIGIN);
    }
    let (p, r) = resolve(&s, &token, &headers, &uri, !opaque).await?;
    let (input, signature, files) = if multipart(&req) {
        match multipart_reply(req).await {
            Ok(parsed) => parsed,
            Err(error) => return Ok(reply_error(error)),
        }
    } else {
        let Form(v) = Form::<VisitorReply>::from_request(bounded(req).await?, &())
            .await
            .map_err(|e| Error(e.status(), "invalid_request"))?;
        (
            Reply {
                body: v.body,
                draft: v.draft,
            },
            Some(v.signature),
            Vec::new(),
        )
    };
    let signature = URL_SAFE_NO_PAD
        .decode(signature.ok_or(FORBIDDEN)?)
        .map_err(|_| FORBIDDEN)?;
    if !s
        .secrets
        .verify(&format!("report-form/{token}"), &input.draft, &signature)
    {
        return Err(FORBIDDEN);
    }
    if let Err(error) = add_message(&s, p, &r, None, input, &files).await {
        return Ok(reply_error(error));
    }
    Ok(Redirect::to(&format!("/feedback/reports/{token}")).into_response())
}
fn reply_error(error: Error) -> Response {
    (error.0,Html("<main><h1>Reply could not be sent</h1><p>Go back to your report, check the text and file limits, and select your files again if needed.</p></main>")).into_response()
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
async fn public_report(
    State(s): App,
    Path(token): Path<String>,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
) -> Api<Response> {
    let (p,r)=match resolve(&s,&token,&h,&uri,false).await{
        Err(Error(StatusCode::NOT_FOUND,_))=>return Ok((StatusCode::NOT_FOUND,Html("<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>Report unavailable · Hintstitch</title><main><h1>Report unavailable</h1><p>This private link has expired or is invalid. Check the latest email about your feedback.</p></main></html>")).into_response()),
        result=>result?,
    };
    let (report, thread) = conversation(&s, p, &r).await?;
    let files = file_list(&s, &r).await?;
    let render_files = |message: Option<i64>| {
        files
            .iter()
            .filter(|f| f.message == message)
            .map(|f| {
                let href = format!("/feedback/reports/{token}/files/{}", f.id);
                let preview = if f.mime.starts_with("image/") {
                    format!("<img loading=lazy width=160 alt='Attached image' src='{href}'>")
                } else {
                    String::new()
                };
                format!(
                    "<p>{preview}<a href='{href}' download>{}</a> ({} bytes)</p>",
                    escape(&f.name),
                    f.size
                )
            })
            .collect::<String>()
    };
    let original_files = render_files(None);
    let mut messages = String::new();
    for m in thread {
        messages.push_str(&format!(
            "<article><strong>{}</strong><p>{}</p>{}</article>",
            escape(&m.kind),
            escape(&m.body),
            render_files(Some(m.id))
        ));
    }
    let mut annotations = String::new();
    if let Some(context) = report_context(&s, p, &r).await? {
        annotations.push_str(&format!(
            "<small>{} × {} px</small><ol>",
            context.width, context.height
        ));
        for e in context.elements {
            annotations.push_str(&format!("<li>{} {}</li>", escape(&e.tag), escape(&e.note)));
        }
        annotations.push_str("</ol>");
    }
    let picture = if report.image {
        format!("<img alt='Submitted screenshot' src='/feedback/reports/{token}/image'>")
    } else {
        String::new()
    };
    let date = time::OffsetDateTime::from_unix_timestamp(report.created)
        .map_err(internal)?
        .date();
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let draft = secrets::token();
    let signature =
        URL_SAFE_NO_PAD.encode(s.secrets.verifier(&format!("report-form/{token}"), &draft));
    let nonce = secrets::token();
    let script = include_str!("public_files.js");
    let html = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>Your feedback · Hintstitch</title><style>body{{font:16px/1.5 system-ui;color:#202137;background:#f6f7fb;margin:0}}main{{max-width:700px;margin:auto;padding:36px 20px}}article,form{{background:white;border:1px solid #dddde8;border-radius:12px;padding:20px;margin:16px 0}}p{{white-space:pre-wrap;overflow-wrap:anywhere}}img,textarea{{max-width:100%}}textarea{{display:block;width:95%;min-height:80px;padding:8px}}button{{background:#4937cf;color:white;border:0;border-radius:6px;padding:10px 18px;margin-top:12px}}</style><main><b>Hintstitch</b><h1>Your feedback</h1><small>{date} · {}</small><article><p>{}</p>{picture}{annotations}{original_files}</article>{messages}<form method=post enctype=multipart/form-data><label>Your reply<textarea name=body maxlength=16384></textarea></label><label>Attach files <input type=file name=attachments multiple accept='.png,.jpg,.jpeg,.webp,.pdf,.docx,.xlsx,.txt,.csv'></label><ul id=selected-files></ul><small>PNG, JPEG, WebP, PDF, DOCX, XLSX, TXT or CSV. Up to 5 files, 10 MiB each, 20 MiB total. Files are shared as originals.</small><input type=hidden name=signature value='{signature}'><input type=hidden name=draft value='{draft}'><button>Send reply</button></form></main><script nonce='{nonce}'>{script}</script></html>",
        escape(&report.status),
        escape(&report.comment)
    );
    Ok(([(header::CONTENT_SECURITY_POLICY,format!("default-src 'none'; script-src 'nonce-{nonce}'; img-src 'self'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'"))],Html(html)).into_response())
}

#[cfg(test)]
mod board_tests;
