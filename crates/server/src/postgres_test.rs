//! Runs against a disposable PostgreSQL database in CI.
use crate::{
    config::ProjectConfig,
    secrets::{self, Secrets},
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

#[tokio::test]
async fn postgres_preserves_project_repository_approval_across_connections() {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tower::ServiceExt;

    let project = Uuid::new_v4();
    let projects = BTreeMap::from([(
        project,
        ProjectConfig {
            name: "Customer".into(),
            origin: "https://customer.test".into(),
        },
    )]);
    let open = || async {
        let mut store = Store::connect(
            Path::new(""),
            projects.clone(),
            Secrets::new(&[9; 32]).unwrap(),
        )
        .await
        .unwrap();
        Arc::get_mut(&mut store).unwrap().team_origin = "https://team.localhost".into();
        store
    };
    let store = open().await;
    let email = "admin@example.org";
    workspace::bootstrap(&store, email).await.unwrap();
    let session = secrets::token();
    sqlx::query("INSERT INTO sessions VALUES($1,NULL,$2,$3,$4)")
        .bind(secrets::hash(&session))
        .bind(&store.team_origin)
        .bind(email)
        .bind(crate::store::now() + 300)
        .execute(&store.db)
        .await
        .unwrap();
    let link = secrets::token();
    let draft = json!({
        "id": link, "url": "https://gitlab.com/group/private", "ref": "main",
        "paths": ["README.md"], "files": [{"path": "README.md", "text": "Approved context"}],
        "expiresAt": crate::store::now() + 60, "revision": null,
    });
    let signature = crate::repositories::sign_test_draft(&store, project, email, &draft);
    let path = format!("/team/api/projects/{project}/repositories");
    let request = || {
        Request::builder()
            .uri(&path)
            .header("host", "team.localhost")
            .header("origin", "https://team.localhost")
            .header("cookie", format!("hintstitch_team={session}"))
    };
    let put = request()
        .method("PUT")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"draft": draft, "signature": signature}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        crate::http::router(store)
            .oneshot(put)
            .await
            .unwrap()
            .status(),
        204
    );

    let reopened = crate::http::router(open().await);
    let response = reopened
        .oneshot(request().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let list: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(list[0]["id"], link);
    assert_eq!(list[0]["paths"], json!(["README.md"]));
    assert!(list[0].get("files").is_none());
}
