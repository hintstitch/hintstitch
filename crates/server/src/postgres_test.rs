//! Runs against a disposable PostgreSQL database in CI.
use crate::{
    config::ProjectConfig,
    secrets::Secrets,
    store::{Store, Verification},
    workspace,
};
use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
use std::{collections::BTreeMap, path::Path};
use uuid::Uuid;

#[tokio::test]
async fn postgres_preserves_feedback_and_retries_across_connections() {
    let project = Uuid::new_v4();
    let projects = BTreeMap::from([(
        project,
        ProjectConfig {
            name: "Customer".into(),
            origin: "https://customer.test".into(),
        },
    )]);
    let open = || {
        Store::connect(
            Path::new(""),
            projects.clone(),
            Secrets::new(&[9; 32]).unwrap(),
        )
    };
    let first = open().await.unwrap();
    let recipient = format!("tester-{project}@example.org");
    let id = first
        .challenge(Some(project), "https://customer.test", &recipient)
        .await
        .unwrap()
        .unwrap();
    // Retrieve the synthetic email exactly as the delivery worker sees it.
    let envelopes: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT envelope FROM outbox ORDER BY id DESC")
            .fetch_all(&first.db)
            .await
            .unwrap();
    let email = envelopes
        .into_iter()
        .filter_map(|mut envelope| {
            let plaintext = first.secrets.open(&mut envelope).ok()?;
            serde_json::from_slice::<crate::mail::Mail>(&plaintext).ok()
        })
        .find(|email| email.to == recipient)
        .expect("verification email should be queued");
    let code = email
        .body
        .split_whitespace()
        .find_map(|word| {
            let value = word.trim_end_matches('.');
            (value.len() == 6 && value.bytes().all(|b| b.is_ascii_digit())).then_some(value)
        })
        .unwrap();
    let Verification::Session(token) = first
        .verify(Some(project), "https://customer.test", &id, code)
        .await
        .unwrap()
    else {
        panic!("verification failed")
    };
    let email = first
        .session_email(Some(project), "https://customer.test", &token)
        .await
        .unwrap()
        .unwrap();
    let visitor = Visitor { project, email };
    let submit = || Submission::new(&visitor, "stable-key", "A report").unwrap();
    let other = open().await.unwrap();
    let (one, two) = tokio::join!(first.submit(submit()), other.submit(submit()));
    let (SubmitResult::Accepted(id), SubmitResult::Accepted(replay)) = (one.unwrap(), two.unwrap())
    else {
        panic!("concurrent submissions must be accepted")
    };
    assert_eq!(id, replay);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM reports WHERE project=$1")
        .bind(project)
        .fetch_one(&other.db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    workspace::bootstrap(&other, "admin@example.org")
        .await
        .unwrap();
}
