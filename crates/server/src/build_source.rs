mod tree;
use crate::{
    http::{Error, INVALID, MISSING, UNAUTHORIZED, internal},
    repository_provider::repository_url,
    secrets,
    store::{Store, now},
    workspace::Team,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

type Db = Arc<Store>;
const CONFLICT: Error = Error(StatusCode::CONFLICT, "build_conflict");
pub(crate) fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub fn admin_routes() -> Router<Db> {
    Router::new().route(
        "/team/api/projects/{project}/build-source",
        get(status).post(enable).delete(disable),
    )
}
pub fn publish_routes() -> Router<Db> {
    Router::new()
        .route("/ci/v1/projects/{project}/builds/{key}", put(publish))
        .layer(DefaultBodyLimit::max(40 * 1024 * 1024))
}
async fn status(
    State(s): State<Db>,
    team: Team,
    Path(project): Path<Uuid>,
) -> Result<Json<Value>, Error> {
    team.administrator()?;
    team.project(&s, project).await?;
    let url: Option<String> =
        sqlx::query_scalar("SELECT repository FROM source_connections WHERE project=$1")
            .bind(project)
            .fetch_optional(&s.db)
            .await
            .map_err(internal)?;
    Ok(Json(json!({"repository":url})))
}
#[derive(Deserialize)]
struct Connect {
    repository: String,
}
async fn enable(
    State(s): State<Db>,
    team: Team,
    Path(project): Path<Uuid>,
    Json(input): Json<Connect>,
) -> Result<Json<Value>, Error> {
    team.administrator()?;
    team.project(&s, project).await?;
    let url = repository_url(&input.repository)?;
    let token = secrets::token();
    let mut tx = s.begin_write().await.map_err(internal)?;
    let result=sqlx::query("INSERT INTO source_connections(project,repository,origin,token_hash) SELECT id,$2,origin,$3 FROM projects WHERE id=$1 ON CONFLICT(project) DO NOTHING").bind(project).bind(url).bind(secrets::hash(&token)).execute(&mut *tx).await.map_err(internal)?;
    if result.rows_affected() != 1 {
        return Err(CONFLICT);
    }
    tx.commit().await.map_err(internal)?;
    Ok(Json(json!({"token":token})))
}
async fn disable(
    State(s): State<Db>,
    team: Team,
    Path(project): Path<Uuid>,
) -> Result<StatusCode, Error> {
    team.administrator()?;
    team.project(&s, project).await?;
    #[cfg(not(feature = "postgres"))]
    let _guard = dispatch_file(&s, project, true).await?;
    sqlx::query("DELETE FROM source_connections WHERE project=$1")
        .bind(project)
        .execute(&s.db)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn publish(
    State(s): State<Db>,
    Path((project, key)): Path<(Uuid, String)>,
    headers: HeaderMap,
    req: axum::extract::Request,
) -> Result<StatusCode, Error> {
    use axum::extract::FromRequest;
    if !valid_key(&key) {
        return Err(INVALID);
    }
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(UNAUTHORIZED)?;
    let hash = secrets::hash(token);
    let authorized = "SELECT repository FROM source_connections c JOIN projects p ON c.project=p.id WHERE project=$1 AND token_hash=$2 AND p.origin=c.origin";
    let repository: String = sqlx::query_scalar(authorized)
        .bind(project)
        .bind(&hash)
        .fetch_optional(&s.db)
        .await
        .map_err(internal)?
        .ok_or(UNAUTHORIZED)?;
    let _permit = s
        .source_uploads
        .try_acquire()
        .map_err(|_| crate::http::LIMITED)?;
    let Json(snapshot) = Json::<tree::Snapshot>::from_request(req, &())
        .await
        .map_err(|_| INVALID)?;
    if repository_url(&snapshot.repository)? != repository {
        return Err(INVALID);
    }
    let commit = snapshot.commit.clone();
    let entries = tokio::task::spawn_blocking(move || snapshot.entries())
        .await
        .map_err(internal)??;
    let mut tx = s.begin_write().await.map_err(internal)?;
    // SQLite already owns the writer slot. PostgreSQL must also lock the
    // credentialed connection row against deletion until publication commits.
    #[cfg(feature = "postgres")]
    let locked_query = format!("{authorized} FOR SHARE OF c");
    #[cfg(feature = "postgres")]
    let authorized = locked_query.as_str();
    sqlx::query_scalar::<_, String>(authorized)
        .bind(project)
        .bind(hash)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or(UNAUTHORIZED)?;
    let prior: Option<(String, i64)> = sqlx::query_as(
        "SELECT commit_id,created FROM source_builds WHERE project=$1 AND build_key=$2",
    )
    .bind(project)
    .bind(&key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    if let Some((prior, created)) = prior {
        if prior == commit && created <= now() - RETENTION {
            return Err(Error(StatusCode::GONE, "build_expired"));
        }
        return if prior == commit {
            Ok(StatusCode::NO_CONTENT)
        } else {
            Err(CONFLICT)
        };
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM source_builds WHERE project=$1 AND created>$2")
            .bind(project)
            .bind(now() - RETENTION)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
    if count >= 64 {
        return Err(Error(StatusCode::CONFLICT, "build_quota"));
    }
    let reservation=sqlx::query("INSERT INTO reserved_build_keys(project,build_key) VALUES($1,$2) ON CONFLICT(project,build_key) DO NOTHING")
        .bind(project).bind(&key).execute(&mut *tx).await.map_err(internal)?;
    if reservation.rows_affected() == 0 {
        return Err(CONFLICT);
    }
    let id = secrets::token();
    sqlx::query(
        "INSERT INTO source_builds(id,project,build_key,commit_id,created) VALUES($1,$2,$3,$4,$5)",
    )
    .bind(&id)
    .bind(project)
    .bind(key)
    .bind(commit)
    .bind(now())
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    for entry in entries {
        if let Some(text) = entry.body {
            sqlx::query("INSERT INTO source_blobs(project,oid,body) VALUES($1,$2,$3) ON CONFLICT(project,oid) DO NOTHING").bind(project).bind(&entry.oid).bind(text).execute(&mut *tx).await.map_err(internal)?;
        }
        sqlx::query("INSERT INTO source_files(build,path,kind,oid) VALUES($1,$2,$3,$4)")
            .bind(&id)
            .bind(entry.path)
            .bind(entry.kind)
            .bind(entry.oid)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::CREATED)
}

const PIN_QUERY: &str = "SELECT b.id FROM reports r
    JOIN source_builds b ON b.id=r.source_build AND b.project=r.project
    JOIN source_connections c ON c.project=b.project JOIN projects p ON p.id=c.project
    WHERE r.id=$1 AND r.project=$2 AND p.origin=c.origin AND b.created>$3";

pub async fn pinned(s: &Store, project: Uuid, report: &str) -> Result<Option<String>, Error> {
    sqlx::query_scalar(PIN_QUERY)
        .bind(report)
        .bind(project)
        .bind(now() - RETENTION)
        .fetch_optional(&s.db)
        .await
        .map_err(internal)
}

// A separate file per database and project keeps slow model requests out of
// SQLite's database-wide writer lock. The operating system releases it on exit.
#[cfg(not(feature = "postgres"))]
async fn dispatch_file(s: &Store, project: Uuid, exclusive: bool) -> Result<std::fs::File, Error> {
    let mut path = s.database_path.as_os_str().to_owned();
    path.push(format!(".{project}.source-lock"));
    tokio::task::spawn_blocking(move || {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        if exclusive {
            file.lock()?;
        } else {
            file.lock_shared()?;
        }
        Ok::<_, std::io::Error>(file)
    })
    .await
    .map_err(internal)?
    .map_err(internal)
}

pub async fn dispatch(
    s: &Store,
    project: Uuid,
    report: &str,
    build: &str,
    request: reqwest::RequestBuilder,
) -> Result<reqwest::Response, Error> {
    // Hold the read guard until the provider acknowledges the request headers.
    // Disconnect must take the conflicting guard before it can return success.
    #[cfg(not(feature = "postgres"))]
    let _guard = dispatch_file(s, project, false).await?;
    #[cfg(feature = "postgres")]
    let mut tx = s.db.begin().await.map_err(internal)?;
    #[cfg(feature = "postgres")]
    let pin: Option<String> = sqlx::query_scalar(&format!("{PIN_QUERY} FOR SHARE OF c"))
        .bind(report)
        .bind(project)
        .bind(now() - RETENTION)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?;
    #[cfg(not(feature = "postgres"))]
    let pin = pinned(s, project, report).await?;
    if pin.as_deref() != Some(build) {
        return Err(MISSING);
    }
    request
        .send()
        .await
        .map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "assistant_unavailable"))
}

#[derive(Deserialize)]
pub struct Query {
    action: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    column: usize,
}
pub async fn inspect(s: &Store, build: &str, input: Value) -> Result<Value, Error> {
    let q: Query = serde_json::from_value(input).map_err(|_| INVALID)?;
    if q.query.len() > 1024 || q.offset > 24 * 1024 * 1024 || q.column > 24 * 1024 * 1024 {
        return Err(INVALID);
    }
    match q.action.as_str() {
        "list" | "search" => {
            let term = q
                .query
                .replace('!', "!!")
                .replace('%', "!%")
                .replace('_', "!_");
            let pattern = if q.action == "list" {
                format!("{term}%")
            } else {
                format!("%{term}%")
            };
            let rows:Vec<(String,String)>=sqlx::query_as("SELECT path,kind FROM source_entries WHERE build=$1 AND (path LIKE $2 ESCAPE '!' OR ($3 AND body LIKE $2 ESCAPE '!')) ORDER BY path LIMIT 17 OFFSET $4")
                .bind(build).bind(pattern).bind(q.action=="search").bind(q.offset as i64).fetch_all(&s.db).await.map_err(internal)?;
            Ok(
                json!({"files":rows.iter().take(16).map(|(path,kind)|json!({"path":path,"kind":kind})).collect::<Vec<_>>(),"more":rows.len()>16}),
            )
        }
        "read" => {
            let (kind, body): (String, Option<String>) =
                sqlx::query_as("SELECT kind,body FROM source_entries WHERE build=$1 AND path=$2")
                    .bind(build)
                    .bind(&q.query)
                    .fetch_optional(&s.db)
                    .await
                    .map_err(internal)?
                    .ok_or(MISSING)?;
            let mut lines = Vec::new();
            let mut remaining = 6000;
            let mut next = None;
            for (index, line) in body
                .as_deref()
                .unwrap_or("")
                .lines()
                .enumerate()
                .skip(q.offset)
            {
                let column = if index == q.offset { q.column } else { 0 };
                let tail = line.get(column..).ok_or(INVALID)?;
                if lines.len() == 80 || remaining == 0 {
                    next = Some(json!({"offset":index,"column":column}));
                    break;
                }
                let mut end = tail.len().min(remaining);
                while !tail.is_char_boundary(end) {
                    end -= 1;
                }
                lines.push(&tail[..end]);
                remaining -= end;
                if end < tail.len() {
                    next = Some(json!({"offset":index,"column":column+end}));
                    break;
                }
            }
            Ok(json!({"path":q.query,"kind":kind,"firstLine":q.offset+1,"lines":lines,"next":next}))
        }
        _ => Err(INVALID),
    }
}

pub const RETENTION: i64 = 30 * 86400;
pub async fn maintain(s: Db) {
    let mut timer = tokio::time::interval(std::time::Duration::from_secs(3600));
    loop {
        timer.tick().await;
        if purge(&s).await.is_err() {
            tracing::error!("build source cleanup failed");
        }
    }
}
async fn purge(s: &Store) -> sqlx::Result<()> {
    let mut tx = s.begin_write().await?;
    sqlx::query(
        "DELETE FROM source_files WHERE build IN (SELECT id FROM source_builds WHERE created<=$1)",
    )
    .bind(now() - RETENTION)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM source_blobs WHERE NOT EXISTS (SELECT 1 FROM source_files f JOIN source_builds b ON b.id=f.build WHERE b.project=source_blobs.project AND f.oid=source_blobs.oid)").execute(&mut *tx).await?;
    tx.commit().await
}

#[cfg(test)]
mod lifetime_tests;
