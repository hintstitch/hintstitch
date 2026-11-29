mod assistant;
mod capture;
mod config;
mod http;
mod mail;
mod secrets;
mod store;
mod workspace;

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_max_level(tracing::Level::INFO)
        .init();
    let path = std::env::args_os()
        .nth(1)
        .context("usage: hintstitch-server CONFIG.toml")?;
    let config: config::Config = toml::from_str(&std::fs::read_to_string(path)?)?;
    config.validate()?;
    let key = STANDARD
        .decode(std::env::var("HINTSTITCH_MASTER_KEY").context("missing HINTSTITCH_MASTER_KEY")?)?;
    let store = store::Store::connect(
        &config.database,
        config.projects,
        secrets::Secrets::new(&key)?,
    )
    .await?;
    if let Some(command) = std::env::args().nth(2) {
        anyhow::ensure!(command == "bootstrap-admin", "unknown command");
        workspace::bootstrap(
            &store,
            &std::env::args()
                .nth(3)
                .context("expected administrator email")?,
        )
        .await?;
        return Ok(());
    }
    let mail = mail::SmtpDelivery::new(&config.smtp)?;
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    tracing::info!(address=%listener.local_addr()?, "accepting requests");
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn(mail::work(store.clone(), mail, receiver));
    let result = axum::serve(listener, http::router(store))
        .with_graceful_shutdown(shutdown())
        .await;
    stop.send_replace(true);
    worker.await?;
    Ok(result?)
}
async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("install SIGTERM listener");
        tokio::select! { _ = tokio::signal::ctrl_c() => (), _ = term.recv() => () }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests;
