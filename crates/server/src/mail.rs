use std::{future::Future, sync::Arc, time::Duration};

use crate::database::Database;
use anyhow::{Context, Result};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor, message::Mailbox,
    transport::smtp::authentication::Credentials,
};
use serde::{Deserialize, Serialize};
use sqlx::Transaction;

use crate::{
    config::Smtp,
    secrets::Secrets,
    store::{Store, now},
};

#[derive(Serialize, Deserialize)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub body: String,
}
impl Mail {
    pub fn code(to: &str, code: &str) -> Self {
        Self {
            to: to.into(),
            subject: "Hintstitch verification code".into(),
            body: format!("Your verification code is {code}. It expires in 10 minutes."),
        }
    }
    pub fn receipt(to: &str, link: &str) -> Self {
        Self {
            to: to.into(),
            subject: "Your Hintstitch report".into(),
            body: format!("Read your report using this private link (valid for 30 days):\n{link}"),
        }
    }
}

pub async fn enqueue(
    tx: &mut Transaction<'_, Database>,
    secrets: &Secrets,
    mail: Mail,
    due: i64,
    expires: i64,
) -> Result<()> {
    let envelope = secrets.seal(serde_json::to_vec(&mail)?)?;
    sqlx::query("INSERT INTO outbox(envelope,due,expires) VALUES ($1,$2,$3)")
        .bind(envelope)
        .bind(due)
        .bind(expires)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub trait Delivery: Sync {
    fn send(&self, mail: Mail) -> impl Future<Output = Result<()>> + Send;
}

pub struct SmtpDelivery {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}
impl SmtpDelivery {
    pub fn new(config: &Smtp) -> Result<Self> {
        let mut builder = if config.local_plaintext {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)?
        };
        if let Some(user) = &config.username {
            builder = builder.credentials(Credentials::new(
                user.clone(),
                std::env::var("HINTSTITCH_SMTP_PASSWORD").context("missing SMTP password")?,
            ));
        }
        Ok(Self {
            transport: builder
                .port(config.port)
                .timeout(Some(Duration::from_secs(15)))
                .build(),
            from: config.from.parse()?,
        })
    }
}
impl Delivery for SmtpDelivery {
    async fn send(&self, mail: Mail) -> Result<()> {
        let message = Message::builder()
            .from(self.from.clone())
            .to(mail.to.parse()?)
            .subject(mail.subject)
            .body(mail.body)?;
        self.transport.send(message).await?;
        Ok(())
    }
}

/// Claim a delivery before contacting SMTP. A crashed worker leaves a retryable lease.
pub async fn deliver_next(store: &Store, transport: &impl Delivery) -> Result<bool> {
    let time = now();
    sqlx::query("DELETE FROM outbox WHERE expires<=$1")
        .bind(time)
        .execute(&store.db)
        .await?;
    let mut tx = store.begin_write().await?;
    let next: Option<(i64, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT id,envelope,attempts FROM outbox WHERE due<=$1 ORDER BY due,id LIMIT 1",
    )
    .bind(time)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, mut envelope, attempts)) = next else {
        return Ok(false);
    };
    sqlx::query("UPDATE outbox SET due=$1 WHERE id=$2")
        .bind(time + 120)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let result = async {
        let mail = serde_json::from_slice(&store.secrets.open(&mut envelope)?)?;
        transport.send(mail).await
    }
    .await;
    if result.is_ok() {
        sqlx::query("DELETE FROM outbox WHERE id=$1")
            .bind(id)
            .execute(&store.db)
            .await?;
    } else {
        let delay = (5_i64 << attempts.min(10)).min(3600);
        sqlx::query("UPDATE outbox SET attempts=attempts+1,due=$1 WHERE id=$2")
            .bind(now() + delay)
            .bind(id)
            .execute(&store.db)
            .await?;
        tracing::warn!(delivery_id = id, "mail delivery deferred");
    }
    Ok(true)
}

pub async fn work(
    store: Arc<Store>,
    transport: SmtpDelivery,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    while !*stop.borrow() {
        match deliver_next(&store, &transport).await {
            Ok(true) => continue,
            Err(_) => tracing::error!("could not process mail queue"),
            Ok(false) => (),
        }
        tokio::select! { _ = tokio::time::sleep(Duration::from_secs(1)) => (), _ = stop.changed() => return }
    }
}
