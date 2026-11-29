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

impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.projects.is_empty(), "configure at least one project");
        for (id, origin) in &self.projects {
            ensure!(
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "invalid project ID"
            );
            let url = Url::parse(origin)?;
            ensure!(
                url.scheme() == "https" && url.origin().ascii_serialization() == *origin,
                "project origin must be a canonical HTTPS origin"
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
