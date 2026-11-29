use std::path::Path;

#[cfg(feature = "postgres")]
pub use sqlx::{PgConnection as Connection, PgPool as Pool, Postgres as Database};
#[cfg(not(feature = "postgres"))]
pub use sqlx::{Sqlite as Database, SqliteConnection as Connection, SqlitePool as Pool};

#[cfg(not(feature = "postgres"))]
pub async fn connect(path: &Path) -> anyhow::Result<Pool> {
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(std::time::Duration::from_secs(5));
    let db = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;
    sqlx::migrate!().run(&db).await?;
    Ok(db)
}

#[cfg(feature = "postgres")]
pub async fn connect(_: &Path) -> anyhow::Result<Pool> {
    let url = std::env::var("DATABASE_URL")?;
    let db = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await?;
    sqlx::migrate!("./postgres-migrations").run(&db).await?;
    Ok(db)
}

pub async fn begin_write(pool: &Pool) -> sqlx::Result<sqlx::Transaction<'_, Database>> {
    #[cfg(not(feature = "postgres"))]
    {
        pool.begin_with("BEGIN IMMEDIATE").await
    }
    #[cfg(feature = "postgres")]
    {
        // Serialize read-then-write operations across instances, including revision rollouts.
        let mut tx = pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(178923461)")
            .execute(&mut *tx)
            .await?;
        Ok(tx)
    }
}
