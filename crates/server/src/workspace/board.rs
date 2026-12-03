use super::*;
use crate::http::{VisitorProject, visitor};
use axum::{Extension, extract::Query};

pub(crate) fn visitor_routes() -> Router<Db> {
    Router::new()
        .route("/feedback/v1/projects/{project}/history", get(history))
        .route("/feedback/v1/projects/{project}/board", get(board))
        .route(
            "/feedback/v1/projects/{project}/history/{report}",
            get(read),
        )
        .route(
            "/feedback/v1/projects/{project}/history/{report}/image",
            get(screenshot),
        )
        .route(
            "/feedback/v1/projects/{project}/history/{report}/files/{file}",
            get(file),
        )
        .route(
            "/feedback/v1/projects/{project}/history/{report}/messages",
            post(respond)
                .layer(DefaultBodyLimit::max(crate::files::REQUEST_LIMIT))
                .layer(axum::middleware::from_fn(crate::files::observe_upload)),
        )
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
pub(super) struct Publication {
    title: String,
    summary: String,
}
pub(super) async fn publication(s: &Store, p: Uuid, r: &str) -> Api<Option<Publication>> {
    sqlx::query_as("SELECT board_title AS title,board_summary AS summary FROM reports WHERE project=$1 AND id=$2 AND published IS NOT NULL")
        .bind(p).bind(r).fetch_optional(&s.db).await.map_err(internal)
}
pub(super) async fn publish(
    State(s): App,
    t: Team,
    Path((p, r)): Path<(Uuid, String)>,
    Json(input): Json<Publication>,
) -> Api<StatusCode> {
    t.project(&s, p).await?;
    let title = input.title.trim();
    let summary = input.summary.trim();
    if title.is_empty() || title.len() > 200 || summary.is_empty() || summary.len() > 4000 {
        return Err(INVALID);
    }
    let result=sqlx::query("UPDATE reports SET board_title=$1,board_summary=$2,published=COALESCE(published,$3) WHERE project=$4 AND id=$5")
        .bind(title).bind(summary).bind(now()).bind(p).bind(r).execute(&s.db).await.map_err(internal)?;
    if result.rows_affected() == 0 {
        return Err(MISSING);
    }
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn withdraw(
    State(s): App,
    t: Team,
    Path((p, r)): Path<(Uuid, String)>,
) -> Api<StatusCode> {
    t.project(&s, p).await?;
    let result=sqlx::query("UPDATE reports SET board_title=NULL,board_summary=NULL,published=NULL WHERE project=$1 AND id=$2")
        .bind(p).bind(r).execute(&s.db).await.map_err(internal)?;
    if result.rows_affected() == 0 {
        return Err(MISSING);
    }
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Serialize, sqlx::FromRow)]
struct BoardItem {
    title: String,
    summary: String,
    status: String,
}
async fn board(
    State(s): App,
    Extension(p): Extension<VisitorProject>,
    h: HeaderMap,
    Query(page): Query<InboxPage>,
) -> Api<Json<Vec<BoardItem>>> {
    visitor(&s, &p, &h).await?;
    Ok(Json(sqlx::query_as("SELECT board_title AS title,board_summary AS summary,status FROM reports WHERE project=$1 AND published IS NOT NULL ORDER BY published DESC,id LIMIT 50 OFFSET $2")
        .bind(p.id).bind(i64::from(page.page)*50).fetch_all(&s.db).await.map_err(internal)?))
}
#[derive(Serialize, sqlx::FromRow)]
struct HistoryItem {
    id: String,
    summary: String,
    status: String,
    updated: i64,
}
async fn history(
    State(s): App,
    Extension(p): Extension<VisitorProject>,
    h: HeaderMap,
    Query(page): Query<InboxPage>,
) -> Api<Json<Vec<HistoryItem>>> {
    let v = visitor(&s, &p, &h).await?;
    Ok(Json(sqlx::query_as("SELECT id,substr(comment,1,160) AS summary,status,(SELECT MAX(stamp) FROM (SELECT r.created AS stamp UNION ALL SELECT r.status_updated UNION ALL SELECT MAX(created) FROM messages WHERE report=r.id) times) AS updated FROM reports r WHERE project=$1 AND email=$2 ORDER BY updated DESC,id LIMIT 50 OFFSET $3")
        .bind(p.id).bind(v.email).bind(i64::from(page.page)*50).fetch_all(&s.db).await.map_err(internal)?))
}
async fn owned(s: &Store, p: &VisitorProject, h: &HeaderMap, r: &str) -> Api<()> {
    let v = visitor(s, p, h).await?;
    sqlx::query("SELECT id FROM reports WHERE project=$1 AND email=$2 AND id=$3")
        .bind(p.id)
        .bind(v.email)
        .bind(r)
        .fetch_optional(&s.db)
        .await
        .map_err(internal)?
        .ok_or(MISSING)?;
    Ok(())
}
async fn read(
    State(s): App,
    Extension(p): Extension<VisitorProject>,
    Path((_, r)): Path<(Uuid, String)>,
    h: HeaderMap,
) -> Api<Json<Value>> {
    owned(&s, &p, &h, &r).await?;
    let (report, messages) = conversation(&s, p.id, &r).await?;
    Ok(Json(
        json!({"report":report,"messages":messages,"attachments":file_list(&s,&r).await?,"context":report_context(&s,p.id,&r).await?}),
    ))
}
async fn screenshot(
    State(s): App,
    Extension(p): Extension<VisitorProject>,
    Path((_, r)): Path<(Uuid, String)>,
    h: HeaderMap,
) -> Api<Response> {
    owned(&s, &p, &h, &r).await?;
    image(&s, p.id, &r).await
}
async fn file(
    State(s): App,
    Extension(p): Extension<VisitorProject>,
    Path((_, r, id)): Path<(Uuid, String, String)>,
    h: HeaderMap,
) -> Api<Response> {
    owned(&s, &p, &h, &r).await?;
    download(&s, p.id, &r, &id).await
}
async fn respond(
    State(s): App,
    Extension(p): Extension<VisitorProject>,
    Path((_, r)): Path<(Uuid, String)>,
    req: Request,
) -> Api<StatusCode> {
    owned(&s, &p, req.headers(), &r).await?;
    let (input, _, files) = multipart_reply(req).await?;
    add_message(&s, p.id, &r, None, input, &files).await?;
    Ok(StatusCode::NO_CONTENT)
}
