use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{delete, get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

use crate::{
    http::{Error, INVALID, MISSING, internal},
    repository_provider, secrets,
    store::{Store, now},
    workspace::Team,
};

const MAX_LINKS: i64 = 5;
const MAX_PROJECT_BYTES: i64 = 24 * 1024;
const PREVIEW_TTL: i64 = 10 * 60;
const CONFLICT: Error = Error(StatusCode::CONFLICT, "repository_conflict");
const LIMIT: Error = Error(StatusCode::CONFLICT, "repository_limit");

pub(crate) fn routes() -> Router<Arc<Store>> {
    Router::new()
        .route(
            "/team/api/projects/{project}/repositories",
            get(list).put(approve),
        )
        .route(
            "/team/api/projects/{project}/repositories/preview",
            post(preview),
        )
        .route(
            "/team/api/projects/{project}/repositories/{id}",
            delete(remove),
        )
        .layer(DefaultBodyLimit::max(256 * 1024))
}

#[derive(Serialize, Deserialize)]
pub(crate) struct File {
    pub(crate) path: String,
    pub(crate) text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewInput {
    id: Option<String>,
    url: String,
    #[serde(rename = "ref")]
    reference: Option<String>,
    paths: Vec<String>,
    token: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    id: String,
    url: String,
    #[serde(rename = "ref")]
    reference: Option<String>,
    paths: Vec<String>,
    files: Vec<File>,
    expires_at: i64,
    revision: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    draft: Draft,
    signature: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    id: String,
    url: String,
    #[serde(rename = "ref")]
    reference: Option<String>,
    paths: Vec<String>,
    updated_at: i64,
}

async fn require_project(s: &Store, team: &Team, project: &str) -> Result<(), Error> {
    team.administrator()?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=$1)")
        .bind(project)
        .fetch_one(&s.db)
        .await
        .map_err(internal)?;
    if exists { Ok(()) } else { Err(MISSING) }
}

async fn list(
    State(s): State<Arc<Store>>,
    team: Team,
    Path(project): Path<String>,
) -> Result<Json<Vec<Repository>>, Error> {
    require_project(&s, &team, &project).await?;
    let records: Vec<(String, String, Option<String>, String, i64)> = sqlx::query_as(
        "SELECT id,url,reference,files,updated_at FROM project_repositories WHERE project=$1 ORDER BY url",
    )
    .bind(project)
    .fetch_all(&s.db)
    .await
    .map_err(internal)?;
    let repositories = records
        .into_iter()
        .map(|(id, url, reference, files, updated_at)| {
            let files: Vec<File> = serde_json::from_str(&files).map_err(internal)?;
            Ok(Repository {
                id,
                url,
                reference,
                paths: files.into_iter().map(|file| file.path).collect(),
                updated_at,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(Json(repositories))
}

async fn preview(
    State(s): State<Arc<Store>>,
    team: Team,
    Path(project): Path<String>,
    Json(input): Json<PreviewInput>,
) -> Result<Json<Preview>, Error> {
    require_project(&s, &team, &project).await?;
    let url = repository_provider::repository_url(&input.url)?;
    let (id, revision) = match input.id {
        Some(id) => {
            let revision = sqlx::query_scalar(
                "SELECT revision FROM project_repositories WHERE project=$1 AND id=$2",
            )
            .bind(&project)
            .bind(&id)
            .fetch_optional(&s.db)
            .await
            .map_err(internal)?
            .ok_or(MISSING)?;
            (id, Some(revision))
        }
        None => (secrets::token(), None),
    };
    let files = repository_provider::fetch(
        &url,
        input.reference.as_deref(),
        &input.paths,
        input.token.as_deref(),
    )
    .await?;
    let draft = Draft {
        id,
        url,
        reference: input.reference,
        paths: input.paths,
        files,
        expires_at: now() + PREVIEW_TTL,
        revision,
    };
    let payload = preview_payload(&project, &team.email, &draft)?;
    let signature = URL_SAFE_NO_PAD.encode(s.secrets.verifier("repository-preview", &payload));
    Ok(Json(Preview { draft, signature }))
}

fn preview_payload(project: &str, email: &str, draft: &Draft) -> Result<String, Error> {
    serde_json::to_string(&(project, email, draft)).map_err(internal)
}

#[cfg(test)]
pub(crate) fn sign_test_draft(
    store: &Store,
    project: &str,
    email: &str,
    draft: &serde_json::Value,
) -> String {
    let draft = serde_json::from_value(draft.clone()).unwrap();
    let payload = preview_payload(project, email, &draft)
        .unwrap_or_else(|_| panic!("test draft must serialize"));
    URL_SAFE_NO_PAD.encode(store.secrets.verifier("repository-preview", &payload))
}

async fn approve(
    State(s): State<Arc<Store>>,
    team: Team,
    Path(project): Path<String>,
    Json(preview): Json<Preview>,
) -> Result<StatusCode, Error> {
    require_project(&s, &team, &project).await?;
    let draft = preview.draft;
    let signature = URL_SAFE_NO_PAD
        .decode(preview.signature)
        .map_err(|_| INVALID)?;
    let payload = preview_payload(&project, &team.email, &draft)?;
    if !s.secrets.verify("repository-preview", &payload, &signature) {
        return Err(INVALID);
    }

    let mut tx = s.begin_write().await.map_err(internal)?;
    let time = now();
    if draft.expires_at <= time {
        return Err(INVALID);
    }
    let current: Option<i64> =
        sqlx::query_scalar("SELECT revision FROM project_repositories WHERE project=$1 AND id=$2")
            .bind(&project)
            .bind(&draft.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?;
    if current != draft.revision {
        return Err(CONFLICT);
    }
    if current.is_none() {
        let removed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM removed_project_repositories
             WHERE project=$1 AND id=$2 AND expires_at>$3)",
        )
        .bind(&project)
        .bind(&draft.id)
        .bind(time)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
        if removed {
            return Err(CONFLICT);
        }
    }

    let (links, other_bytes): (i64, i64) = sqlx::query_as(
        "SELECT count(*),CAST(COALESCE(SUM(text_bytes),0) AS BIGINT) FROM project_repositories
         WHERE project=$1 AND id<>$2",
    )
    .bind(&project)
    .bind(&draft.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    let text_bytes = draft
        .files
        .iter()
        .map(|file| file.text.len() as i64)
        .sum::<i64>();
    if links >= MAX_LINKS || other_bytes + text_bytes > MAX_PROJECT_BYTES {
        return Err(LIMIT);
    }
    let files = serde_json::to_string(&draft.files).map_err(internal)?;
    sqlx::query(
        "INSERT INTO project_repositories(project,id,url,reference,files,text_bytes,revision,updated_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)
         ON CONFLICT(project,id) DO UPDATE SET url=excluded.url,reference=excluded.reference,
           files=excluded.files,text_bytes=excluded.text_bytes,revision=excluded.revision,
           updated_at=excluded.updated_at",
    )
    .bind(project)
    .bind(draft.id)
    .bind(draft.url)
    .bind(draft.reference)
    .bind(files)
    .bind(text_bytes)
    .bind(current.unwrap_or(0) + 1)
    .bind(time)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        if error.as_database_error().is_some_and(|db| db.is_unique_violation()) {
            CONFLICT
        } else {
            internal(error)
        }
    })?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(
    State(s): State<Arc<Store>>,
    team: Team,
    Path((project, id)): Path<(String, String)>,
) -> Result<StatusCode, Error> {
    require_project(&s, &team, &project).await?;
    let mut tx = s.begin_write().await.map_err(internal)?;
    let removed = sqlx::query("DELETE FROM project_repositories WHERE project=$1 AND id=$2")
        .bind(&project)
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    if removed.rows_affected() == 0 {
        return Err(MISSING);
    }
    let time = now();
    sqlx::query("DELETE FROM removed_project_repositories WHERE expires_at<=$1")
        .bind(time)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    // Keep only the ID until all previews for the removed link have expired.
    sqlx::query("INSERT INTO removed_project_repositories(project,id,expires_at) VALUES($1,$2,$3)")
        .bind(project)
        .bind(id)
        .bind(time + PREVIEW_TTL)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn context(s: &Store, project: &str) -> Result<Vec<File>, Error> {
    let snapshots: Vec<String> =
        sqlx::query_scalar("SELECT files FROM project_repositories WHERE project=$1 ORDER BY url")
            .bind(project)
            .fetch_all(&s.db)
            .await
            .map_err(internal)?;
    let mut files = Vec::new();
    for snapshot in snapshots {
        let snapshot: Vec<File> = serde_json::from_str(&snapshot).map_err(internal)?;
        files.extend(snapshot);
    }
    Ok(files)
}
