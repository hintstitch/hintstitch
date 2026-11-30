use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf};

use anyhow::{Result, ensure};
use serde::Deserialize;
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    pub database: PathBuf,
    pub projects: BTreeMap<String, String>,
    pub smtp: Smtp,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Smtp {
    pub host: String,
    pub port: u16,
    pub from: String,
    pub username: Option<String>,
    #[serde(default)]
    pub local_plaintext: bool,
}

/// HTTP development origins are limited to the local machine.
pub fn valid_origin(origin: &str) -> bool {
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    url.origin().ascii_serialization() == origin
        && (url.scheme() == "https" || (url.scheme() == "http" && loopback))
}

impl Config {
    #[cfg(feature = "postgres")]
    pub fn cloud_run() -> Result<Self> {
        use anyhow::Context;
        use std::env;
        let port = env::var("PORT").unwrap_or_else(|_| "8080".into()).parse()?;
        let projects = match (
            env::var("HINTSTITCH_PROJECT_ID").ok(),
            env::var("HINTSTITCH_APP_ORIGIN").ok(),
        ) {
            (Some(id), Some(origin)) => BTreeMap::from([(id, origin)]),
            (None, None) => BTreeMap::new(),
            _ => anyhow::bail!("set both HINTSTITCH_PROJECT_ID and HINTSTITCH_APP_ORIGIN"),
        };
        let team = env::var("HINTSTITCH_TEAM_ORIGIN").context("missing team origin")?;
        ensure!(
            team.starts_with("https://")
                && Url::parse(&team)?.origin().ascii_serialization() == team,
            "invalid team origin"
        );
        Ok(Self {
            listen: ([0, 0, 0, 0], port).into(),
            database: PathBuf::new(),
            projects,
            smtp: Smtp {
                host: env::var("HINTSTITCH_SMTP_HOST").context("missing SMTP host")?,
                port: env::var("HINTSTITCH_SMTP_PORT")
                    .unwrap_or_else(|_| "587".into())
                    .parse()?,
                username: env::var("HINTSTITCH_SMTP_USER").ok(),
                from: env::var("HINTSTITCH_SMTP_FROM").context("missing SMTP sender")?,
                local_plaintext: false,
            },
        })
    }

    pub fn validate(&self) -> Result<()> {
        for (id, origin) in &self.projects {
            ensure!(
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "invalid project ID"
            );
            ensure!(
                valid_origin(origin),
                "project origin must be a canonical HTTPS or HTTP loopback origin"
            );
        }
        if self.smtp.local_plaintext {
            ensure!(
                matches!(self.smtp.host.as_str(), "localhost" | "127.0.0.1" | "::1")
                    && self.smtp.username.is_none(),
                "plaintext SMTP requires unauthenticated loopback"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::valid_origin;

    #[test]
    fn plaintext_origins_are_limited_to_canonical_loopback_addresses() {
        for origin in [
            "http://127.0.0.1:14731",
            "http://localhost",
            "http://[::1]:8080",
            "https://app.example.org",
        ] {
            assert!(valid_origin(origin), "{origin}");
        }
        for origin in [
            "http://app.example.org",
            "http://localhost.example.org",
            "http://0.0.0.0:8080",
            "http://user@localhost",
            "http://localhost/path",
        ] {
            assert!(!valid_origin(origin), "{origin}");
        }
    }
}
