//! Runs against a disposable PostgreSQL database in CI.
use crate::{
    secrets::{self, Secrets},
    store::{Store, Verification},
    workspace,
};
use hintstitch_core::{FeedbackStore, Submission, SubmitResult};
use std::{collections::BTreeMap, path::Path};

#[tokio::test]
async fn postgres_preserves_feedback_and_retries_across_connections() {
    let project = secrets::token();
    let projects = BTreeMap::from([(project.clone(), "https://customer.test".to_owned())]);
    let open = || {
        Store::connect(
            Path::new(""),
            projects.clone(),
            Secrets::new(&[9; 32]).unwrap(),
        )
    };
    let first = open().await.unwrap();
    let id = first
        .challenge(&project, "https://customer.test", "tester@example.org")
        .await
        .unwrap()
        .unwrap();
    // Retrieve the synthetic email exactly as the delivery worker sees it.
    let mut envelope: Vec<u8> =
        sqlx::query_scalar("SELECT envelope FROM outbox ORDER BY id DESC LIMIT 1")
            .fetch_one(&first.db)
            .await
            .unwrap();
    let email: crate::mail::Mail =
        serde_json::from_slice(&first.secrets.open(&mut envelope).unwrap()).unwrap();
    let code = email
        .body
        .split_whitespace()
        .find_map(|word| {
            let value = word.trim_end_matches('.');
            (value.len() == 6 && value.bytes().all(|b| b.is_ascii_digit())).then_some(value)
        })
        .unwrap();
    let Verification::Session(token) = first
        .verify(&project, "https://customer.test", &id, code)
        .await
        .unwrap()
    else {
        panic!("verification failed")
    };
    let visitor = first
        .visitor(&project, "https://customer.test", &token)
        .await
        .unwrap()
        .unwrap();
    let submit = || Submission::new(&visitor, "stable-key", "A report").unwrap();
    let other = open().await.unwrap();
    let (one, two) = tokio::join!(first.submit(submit()), other.submit(submit()));
    let (SubmitResult::Accepted(id), SubmitResult::Accepted(replay)) = (one.unwrap(), two.unwrap())
    else {
        panic!("concurrent submissions must be accepted")
    };
    assert_eq!(id, replay);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM reports WHERE project=$1")
        .bind(&project)
        .fetch_one(&other.db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    workspace::bootstrap(&other, "admin@example.org")
        .await
        .unwrap();
}
