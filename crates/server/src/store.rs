use std::{collections::BTreeMap, path::Path, sync::Arc};

use crate::database::{self, Database, Pool};
use anyhow::Result;
use hintstitch_core::{FeedbackStore, Submission, SubmitResult};
use uuid::Uuid;

use crate::{
    config::ProjectConfig,
    mail::{Mail, enqueue},
    secrets::{self, Secrets},
};

pub const MONTH: i64 = 30 * 24 * 3600;
pub const CODE_TTL: i64 = 600;
pub fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

pub struct Store {
    pub db: Pool,
    pub source_uploads: tokio::sync::Semaphore,
    #[cfg(not(feature = "postgres"))]
    pub database_path: std::path::PathBuf,
    pub ai_endpoint: Option<crate::provider::Provider>,
    pub ai_client: reqwest::Client,
    pub team_origin: String,
    pub secrets: Secrets,
}

pub enum Verification {
    Invalid,
    Limited,
    Session(String),
}

impl Store {
    pub async fn connect(
        path: &Path,
        projects: BTreeMap<Uuid, ProjectConfig>,
        secrets: Secrets,
    ) -> Result<Arc<Self>> {
        let team_origin = std::env::var("HINTSTITCH_TEAM_ORIGIN")
            .unwrap_or_else(|_| "http://localhost:8080".into());
        anyhow::ensure!(
            crate::config::valid_origin(&team_origin),
            "invalid public server origin"
        );
        let db = database::connect(path).await?;
        for (id, project) in projects {
            sqlx::query(
                "INSERT INTO projects(id,name,origin) VALUES($1,$2,$3) ON CONFLICT(id) DO NOTHING",
            )
            .bind(id)
            .bind(project.name.trim())
            .bind(project.origin)
            .execute(&db)
            .await?;
        }
        Ok(Arc::new(Self {
            db,
            source_uploads: tokio::sync::Semaphore::new(2),
            #[cfg(not(feature = "postgres"))]
            database_path: path.canonicalize()?,
            ai_endpoint: std::env::var("HINTSTITCH_AI_URL")
                .ok()
                .filter(|v| !v.is_empty())
                .map(|url| {
                    crate::provider::Provider::parse(&url, std::env::var("HINTSTITCH_AI_KEY").ok())
                })
                .transpose()?,
            ai_client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            team_origin,
            secrets,
        }))
    }

    pub async fn begin_write(&self) -> sqlx::Result<sqlx::Transaction<'_, Database>> {
        database::begin_write(&self.db).await
    }

    pub async fn challenge(
        &self,
        project: Option<Uuid>,
        origin: &str,
        email: &str,
    ) -> Result<Option<String>> {
        let mut tx = self.begin_write().await?;
        let time = now();
        // Keep the full rate-limit window, including consumed challenges.
        sqlx::query("DELETE FROM challenges WHERE issued <= $1")
            .bind(time - 3600)
            .execute(&mut *tx)
            .await?;
        let (project_count, total): (i64, i64) = sqlx::query_as(
            "SELECT count(CASE WHEN project IS NOT DISTINCT FROM $1 THEN 1 END), count(*) FROM challenges",
        )
        .bind(project)
        .fetch_one(&mut *tx)
        .await?;
        if project_count >= 120 || total >= 1000 {
            return Ok(None);
        }
        let (count, last): (i64, Option<i64>) = sqlx::query_as(
            "SELECT count(*), max(issued) FROM challenges WHERE project IS NOT DISTINCT FROM $1 AND email=$2 AND issued>$3",
        )
        .bind(project)
        .bind(email)
        .bind(time - 3600)
        .fetch_one(&mut *tx)
        .await?;
        if count >= 5 || last.is_some_and(|t| t > time - 60) {
            return Ok(None);
        }
        let id = secrets::token();
        let code = secrets::code();
        sqlx::query(
            "INSERT INTO challenges(id,project,origin,email,verifier,issued) VALUES ($1,$2,$3,$4,$5,$6)",
        )
        .bind(&id)
        .bind(project)
        .bind(origin)
        .bind(email)
        .bind(self.secrets.verifier(&id, &code))
        .bind(time)
        .execute(&mut *tx)
        .await?;
        enqueue(
            &mut tx,
            &self.secrets,
            Mail::code(email, &code),
            time,
            time + CODE_TTL,
        )
        .await?;
        tx.commit().await?;
        Ok(Some(id))
    }

    pub async fn verify(
        &self,
        project: Option<Uuid>,
        origin: &str,
        id: &str,
        code: &str,
    ) -> Result<Verification> {
        let mut tx = self.begin_write().await?;
        let time = now();
        let row: Option<(String, Vec<u8>, i64)> = sqlx::query_as(
            "SELECT email, verifier, attempts FROM challenges
             WHERE id=$1 AND project IS NOT DISTINCT FROM $2 AND origin=$3 AND issued>$4 AND consumed=0",
        )
        .bind(id)
        .bind(project)
        .bind(origin)
        .bind(time - CODE_TTL)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((email, verifier, attempts)) = row else {
            return Ok(Verification::Invalid);
        };
        if attempts >= 5 {
            return Ok(Verification::Limited);
        }
        if !self.secrets.verify(id, code, &verifier) {
            sqlx::query("UPDATE challenges SET attempts=attempts+1 WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(if attempts == 4 {
                Verification::Limited
            } else {
                Verification::Invalid
            });
        }
        let session = secrets::token();
        sqlx::query("UPDATE challenges SET consumed=1 WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO sessions(digest,project,origin,email,expires) VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(secrets::hash(&session))
        .bind(project)
        .bind(origin)
        .bind(email)
        .bind(time + if project.is_none() { MONTH } else { 8 * 3600 })
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Verification::Session(session))
    }

    pub async fn session_email(
        &self,
        project: Option<Uuid>,
        origin: &str,
        token: &str,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT email FROM sessions WHERE digest=$1 AND project IS NOT DISTINCT FROM $2 AND origin=$3 AND expires>$4",
        )
        .bind(secrets::hash(token))
        .bind(project)
        .bind(origin)
        .bind(now())
        .fetch_optional(&self.db)
        .await?)
    }
}

impl FeedbackStore for Store {
    type Error = anyhow::Error;
    async fn submit(&self, submission: Submission<'_>) -> Result<SubmitResult> {
        self.submit_with_capture(submission, "", None, None).await
    }
}
impl Store {
    pub async fn submit_with_capture(
        &self,
        submission: Submission<'_>,
        path: &str,
        png: Option<&[u8]>,
        context: Option<&str>,
    ) -> Result<SubmitResult> {
        self.submit_build(submission, path, png, context, None)
            .await
    }
    pub async fn submit_build(
        &self,
        submission: Submission<'_>,
        path: &str,
        png: Option<&[u8]>,
        context: Option<&str>,
        build: Option<&str>,
    ) -> Result<SubmitResult> {
        self.submit_files(submission, path, png, context, build, &[])
            .await
    }
    pub async fn submit_files(
        &self,
        submission: Submission<'_>,
        path: &str,
        png: Option<&[u8]>,
        context: Option<&str>,
        build: Option<&str>,
        files: &[crate::files::File],
    ) -> Result<SubmitResult> {
        let visitor = submission.visitor;
        let mut tx = self.begin_write().await?;
        type StoredCapture = (
            String,
            String,
            String,
            Option<Vec<u8>>,
            Option<String>,
            Option<String>,
        );
        let previous: Option<StoredCapture> = sqlx::query_as(
            "SELECT id, comment, path, (SELECT png FROM attachments WHERE report=reports.id),context,build_key FROM reports WHERE project=$1 AND email=$2 AND submission_key=$3",
        )
        .bind(visitor.project)
        .bind(&visitor.email)
        .bind(submission.key())
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((id, comment, saved_path, saved_png, saved_context, saved_build)) = previous {
            if !crate::files::matches(&mut tx, &id, None, files).await?
                || build != saved_build.as_deref()
                || context != saved_context.as_deref()
                || path != saved_path
                || png != saved_png.as_deref()
            {
                return Ok(SubmitResult::Conflict);
            }
            return Ok(submission.replay(&comment, id));
        }
        let time = now();
        // Check after replay so a client can always retrieve an existing receipt.
        let (daily_visitor, daily_project, total): (i64, i64, i64) = sqlx::query_as(
            "SELECT count(CASE WHEN created >= $2 AND email=$3 THEN 1 END),
                    count(CASE WHEN created >= $2 THEN 1 END), count(*)
             FROM reports WHERE project=$1",
        )
        .bind(visitor.project)
        .bind(time - 86400)
        .bind(&visitor.email)
        .fetch_one(&mut *tx)
        .await?;
        if daily_visitor >= 50 || daily_project >= 500 || total >= 10_000 {
            return Ok(SubmitResult::Limited);
        }
        if !crate::files::fits(&mut tx, visitor.project, png.map_or(0, |b| b.len()), files).await? {
            return Ok(SubmitResult::Limited);
        }
        let id = secrets::token();
        let token = secrets::token();
        let insert = "INSERT INTO reports(id, project, email, submission_key, comment, created, link_digest, link_expires, path, context, build_key, source_build, build_source_mode)
                      VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, (SELECT b.id FROM source_builds b JOIN source_connections c ON c.project=b.project JOIN projects p ON p.id=c.project WHERE b.project=$2 AND b.build_key=$11 AND c.origin=p.origin AND b.created>$12), ($11 IS NOT NULL OR EXISTS (SELECT 1 FROM source_connections WHERE project=$2)))";
        sqlx::query(insert)
            .bind(&id)
            .bind(visitor.project)
            .bind(&visitor.email)
            .bind(submission.key())
            .bind(submission.comment())
            .bind(time)
            .bind(secrets::hash(&token))
            .bind(time + MONTH)
            .bind(path)
            .bind(context)
            .bind(build)
            .bind(time - crate::build_source::RETENTION)
            .execute(&mut *tx)
            .await?;
        if let Some(bytes) = png {
            sqlx::query("INSERT INTO attachments VALUES($1,$2)")
                .bind(&id)
                .bind(bytes)
                .execute(&mut *tx)
                .await?;
        }
        crate::files::save(&mut tx, &id, None, files).await?;
        if self.ai_endpoint.is_none() {
            crate::assistant::record_handoff(&mut tx, &id).await?;
        }
        enqueue(
            &mut tx,
            &self.secrets,
            Mail::receipt(
                &visitor.email,
                &format!("{}/feedback/open#{token}", self.team_origin),
            ),
            time,
            time + MONTH,
        )
        .await?;
        tx.commit().await?;
        Ok(SubmitResult::Accepted(id))
    }
}
