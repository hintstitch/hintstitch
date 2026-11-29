use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};

use anyhow::Result;
use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

use crate::{
    mail::{Mail, enqueue},
    secrets::{self, Secrets},
};

pub const MONTH: i64 = 30 * 24 * 3600;
pub const CODE_TTL: i64 = 600;
pub fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

pub struct Store {
    pub db: SqlitePool,
    pub projects: BTreeMap<String, String>,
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
        projects: BTreeMap<String, String>,
        secrets: Secrets,
    ) -> Result<Arc<Self>> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(5));
        let db = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await?;
        sqlx::migrate!().run(&db).await?;
        Ok(Arc::new(Self {
            db,
            projects,
            secrets,
        }))
    }

    pub async fn challenge(
        &self,
        project: &str,
        origin: &str,
        email: &str,
    ) -> Result<Option<String>> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let time = now();
        let (count, last): (i64, Option<i64>) = sqlx::query_as(
            "SELECT count(*), max(issued) FROM challenges WHERE project=? AND email=? AND issued>?",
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
            "INSERT INTO challenges(id,project,origin,email,verifier,issued) VALUES (?,?,?,?,?,?)",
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
        project: &str,
        origin: &str,
        id: &str,
        code: &str,
    ) -> Result<Verification> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let time = now();
        let row: Option<(String, Vec<u8>, i64)> = sqlx::query_as(
            "SELECT email, verifier, attempts FROM challenges
             WHERE id=? AND project=? AND origin=? AND issued>? AND consumed=0",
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
            sqlx::query("UPDATE challenges SET attempts=attempts+1 WHERE id=?")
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
        sqlx::query("UPDATE challenges SET consumed=1 WHERE id=?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO sessions(digest,project,origin,email,expires) VALUES (?,?,?,?,?)")
            .bind(secrets::hash(&session))
            .bind(project)
            .bind(origin)
            .bind(email)
            .bind(time + MONTH)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Verification::Session(session))
    }

    pub async fn visitor(
        &self,
        project: &str,
        origin: &str,
        token: &str,
    ) -> Result<Option<Visitor>> {
        let email: Option<String> = sqlx::query_scalar(
            "SELECT email FROM sessions WHERE digest=? AND project=? AND origin=? AND expires>?",
        )
        .bind(secrets::hash(token))
        .bind(project)
        .bind(origin)
        .bind(now())
        .fetch_optional(&self.db)
        .await?;
        Ok(email.map(|email| Visitor {
            project: project.into(),
            email,
        }))
    }
}

impl FeedbackStore for Store {
    type Error = anyhow::Error;
    async fn submit(&self, submission: Submission<'_>) -> Result<SubmitResult> {
        let visitor = submission.visitor;
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let previous: Option<(String, String)> = sqlx::query_as(
            "SELECT id, comment FROM reports WHERE project=? AND email=? AND submission_key=?",
        )
        .bind(&visitor.project)
        .bind(&visitor.email)
        .bind(submission.key())
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((id, comment)) = previous {
            return Ok(submission.replay(&comment, id));
        }
        let time = now();
        let id = secrets::token();
        let token = secrets::token();
        let origin = self
            .projects
            .get(&visitor.project)
            .ok_or_else(|| anyhow::anyhow!("unknown project"))?;
        sqlx::query(
            "INSERT INTO reports(id, project, email, submission_key, comment, created, link_digest, link_expires)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
            .bind(&id)
.bind(&visitor.project)
.bind(&visitor.email)
.bind(submission.key())
.bind(submission.comment())
            .bind(time)
.bind(secrets::hash(&token))
.bind(time + MONTH)
.execute(&mut *tx)
.await?;
        enqueue(
            &mut tx,
            &self.secrets,
            Mail::receipt(
                &visitor.email,
                &format!("{origin}/feedback/reports/{token}"),
            ),
            time,
            time + MONTH,
        )
        .await?;
        tx.commit().await?;
        Ok(SubmitResult::Accepted(id))
    }
}
