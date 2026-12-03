mod assistant;
mod build_source;
mod capture;
mod config;
mod database;
mod files;
mod http;
mod identity;
mod mail;
mod plugin;
mod plugin_auth;
mod provider;
mod repositories;
mod repository_provider;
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
    #[cfg(not(feature = "postgres"))]
    let path = std::env::args_os()
        .nth(1)
        .context("usage: hintstitch-server CONFIG.toml")?;
    #[cfg(feature = "postgres")]
    let config = config::Config::cloud_run()?;
    #[cfg(not(feature = "postgres"))]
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
    #[cfg(feature = "postgres")]
    if let Ok(admin) = std::env::var("HINTSTITCH_ADMIN_EMAIL") {
        workspace::bootstrap(&store, &admin).await?;
    }
    let mail = mail::SmtpDelivery::new(&config.smtp)?;
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    tracing::info!(address=%listener.local_addr()?, "accepting requests");
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn(mail::work(store.clone(), mail, receiver));
    let cleanup = tokio::spawn(build_source::maintain(store.clone()));
    let app = http::router(store);
    let app = {
        use axum::http::{HeaderValue, header};
        use tower_http::services::{ServeDir, ServeFile};
        use tower_http::set_header::SetResponseHeaderLayer;
        let dashboard = std::path::PathBuf::from(
            std::env::var_os("HINTSTITCH_DASHBOARD_DIR")
                .unwrap_or_else(|| "apps/dashboard/dist".into()),
        );
        let index = ServeFile::new(dashboard.join("index.html"));
        app.nest_service("/assets", ServeDir::new(dashboard.join("assets")))
            .route_service("/", index.clone())
            .route(
                "/oauth/authorize",
                axum::routing::get_service(index).layer(SetResponseHeaderLayer::overriding(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("no-store"),
                )),
            )
            .layer(SetResponseHeaderLayer::if_not_present(
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("frame-ancestors 'none'"),
            ))
            .layer(SetResponseHeaderLayer::if_not_present(
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            ))
    };
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await;
    stop.send_replace(true);
    cleanup.abort();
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

#[cfg(all(test, not(feature = "postgres")))]
mod tests;

#[cfg(all(test, feature = "postgres"))]
mod postgres_test;

#[cfg(test)]
mod project_tests;
