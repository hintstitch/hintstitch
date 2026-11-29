use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode},
};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;

use crate::{
    http::router,
    mail::{Delivery, Mail, deliver_next},
    secrets::Secrets,
    store::{CODE_TTL, Store, Verification},
};

#[derive(Default)]
struct Inbox(Mutex<Vec<Mail>>);
impl Delivery for Inbox {
    async fn send(&self, mail: Mail) -> Result<()> {
        self.0.lock().unwrap().push(mail);
        Ok(())
    }
}

async fn open(path: &Path) -> Arc<Store> {
    let projects = BTreeMap::from([
        ("a".into(), "https://app.test".into()),
        ("b".into(), "https://other.test".into()),
    ]);
    Store::connect(path, projects, Secrets::new(&[7; 32]).unwrap())
        .await
        .unwrap()
}

async fn request(
    app: &Router,
    path: &str,
    body: Option<Value>,
    cookie: &str,
    host: &str,
) -> (StatusCode, HeaderMap, String) {
    let mut req = Request::builder()
        .uri(path)
        .header("host", host)
        .header("cookie", cookie);
    let payload = if let Some(json) = body {
        req = req
            .method("POST")
            .header("origin", format!("https://{host}"))
            .header("content-type", "application/json")
            .header("idempotency-key", "stable-key");
        Body::from(json.to_string())
    } else {
        Body::empty()
    };
    let response = app
        .clone()
        .oneshot(req.body(payload).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let text = String::from_utf8(to_bytes(body, 128 * 1024).await.unwrap().to_vec()).unwrap();
    (parts.status, parts.headers, text)
}

async fn code_from_mail(store: &Store, inbox: &Inbox) -> String {
    assert!(deliver_next(store, inbox).await.unwrap());
    let messages = inbox.0.lock().unwrap();
    messages
        .last()
        .unwrap()
        .body
        .split_whitespace()
        .find_map(|word| {
            let word = word.trim_end_matches('.');
            (word.len() == 6 && word.bytes().all(|b| b.is_ascii_digit())).then(|| word.to_owned())
        })
        .unwrap()
}

#[tokio::test]
async fn visitor_flow_survives_retries_and_restart() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("feedback.db");
    let store = open(&file).await;
    let app = router(store.clone());
    let inbox = Inbox::default();
    let host = "app.test";
    let challenges = "/feedback/v1/projects/a/challenges";
    let sessions = "/feedback/v1/projects/a/sessions";
    let feedback = "/feedback/v1/projects/a/feedback";

    let (status, _, body) = request(
        &app,
        challenges,
        Some(json!({"email":"user@EXAMPLE.org"})),
        "",
        host,
    )
    .await;
    assert_eq!(status, 202);
    let challenge = serde_json::from_str::<Value>(&body).unwrap()["challengeId"].clone();
    let code = code_from_mail(&store, &inbox).await;
    let verify = Some(json!({"challengeId":challenge,"code":code}));
    let (first, second) = tokio::join!(
        request(&app, sessions, verify.clone(), "", host),
        request(&app, sessions, verify, "", host)
    );
    let (ok, reused) = if first.0 == 204 {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(ok.0, 204);
    assert_eq!(reused.0, 401);
    let header = ok.1["set-cookie"].to_str().unwrap();
    for flag in [
        "Secure",
        "HttpOnly",
        "SameSite=Strict",
        "Path=/feedback/v1/projects/a/",
    ] {
        assert!(header.contains(flag));
    }
    let cookie = header.split(';').next().unwrap();
    assert_eq!(request(&app, sessions, None, cookie, host).await.0, 204);
    assert_eq!(
        request(
            &app,
            "/feedback/v1/projects/b/sessions",
            None,
            cookie,
            "other.test"
        )
        .await
        .0,
        401
    );
    assert_eq!(
        request(&app, sessions, None, cookie, "other.test").await.0,
        403
    );
    let comment = Some(json!({"comment":"<script>alert(1)</script>"}));
    assert_eq!(
        request(&app, feedback, comment.clone(), "", host).await.0,
        401
    );
    let (a, b) = tokio::join!(
        request(&app, feedback, comment.clone(), cookie, host),
        request(&app, feedback, comment.clone(), cookie, host)
    );
    assert_eq!((a.0, b.0), (StatusCode::CREATED, StatusCode::CREATED));
    assert_eq!(a.2, b.2);
    assert_eq!(
        request(
            &app,
            feedback,
            Some(json!({"comment":"changed"})),
            cookie,
            host
        )
        .await
        .0,
        409
    );
    let counts: (i64, i64) =
        sqlx::query_as("SELECT (SELECT count(*) FROM reports),(SELECT count(*) FROM outbox)")
            .fetch_one(&store.db)
            .await
            .unwrap();
    assert_eq!(counts, (1, 1));

    struct Offline;
    impl Delivery for Offline {
        async fn send(&self, _: Mail) -> Result<()> {
            anyhow::bail!("SMTP offline")
        }
    }
    assert!(deliver_next(&store, &Offline).await.unwrap());
    assert!(!deliver_next(&store, &inbox).await.unwrap());
    sqlx::query("UPDATE outbox SET due=0")
        .execute(&store.db)
        .await
        .unwrap();
    drop(app);
    store.db.close().await;
    let store = open(&file).await;
    let app = router(store.clone());
    assert!(deliver_next(&store, &inbox).await.unwrap());
    assert!(!deliver_next(&store, &inbox).await.unwrap());
    let mail = inbox.0.lock().unwrap().pop().unwrap();
    assert_eq!(mail.to, "user@example.org");
    let path = mail
        .body
        .lines()
        .last()
        .unwrap()
        .strip_prefix("https://app.test")
        .unwrap();
    let (status, headers, html) = request(&app, path, None, "", host).await;
    assert_eq!(status, 200);
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(html.contains("&lt;script&gt;"));
    assert_eq!(request(&app, path, None, "", "other.test").await.0, 404);
    sqlx::query("UPDATE reports SET link_expires=0")
        .execute(&store.db)
        .await
        .unwrap();
    assert_eq!(request(&app, path, None, "", host).await.0, 404);
    sqlx::query("UPDATE sessions SET expires=0")
        .execute(&store.db)
        .await
        .unwrap();
    assert_eq!(request(&app, sessions, None, cookie, host).await.0, 401);
}

#[tokio::test]
async fn challenge_limits_and_project_boundaries() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let origin = "https://app.test";
    let issue = || store.challenge("a", origin, "one@app.test");
    let id = issue().await.unwrap().unwrap();
    assert!(issue().await.unwrap().is_none());
    let code = code_from_mail(&store, &Inbox::default()).await;
    assert!(matches!(
        store.verify("b", origin, &id, &code).await.unwrap(),
        Verification::Invalid
    ));
    for _ in 0..4 {
        assert!(matches!(
            store.verify("a", origin, &id, "wrong").await.unwrap(),
            Verification::Invalid
        ));
    }
    assert!(matches!(
        store.verify("a", origin, &id, "wrong").await.unwrap(),
        Verification::Limited
    ));
    assert!(matches!(
        store.verify("a", origin, &id, &code).await.unwrap(),
        Verification::Limited
    ));
    for _ in 0..4 {
        sqlx::query("UPDATE challenges SET issued=issued-61")
            .execute(&store.db)
            .await
            .unwrap();
        assert!(issue().await.unwrap().is_some());
    }
    sqlx::query("UPDATE challenges SET issued=issued-61")
        .execute(&store.db)
        .await
        .unwrap();
    assert!(issue().await.unwrap().is_none());
    sqlx::query("UPDATE challenges SET issued=issued-?")
        .bind(CODE_TTL)
        .execute(&store.db)
        .await
        .unwrap();
    assert!(matches!(
        store.verify("a", origin, &id, &code).await.unwrap(),
        Verification::Invalid
    ));
}

#[tokio::test]
async fn same_origin_posts_require_browser_origin_even_with_correct_host() {
    let dir = tempdir().unwrap();
    let app = router(open(&dir.path().join("db")).await);
    for origin in [None, Some("https://other.test")] {
        let mut req = Request::post("/feedback/v1/projects/a/challenges")
            .header("host", "app.test")
            .header("content-type", "application/json");
        if let Some(origin) = origin {
            req = req.header("origin", origin);
        }
        let response = app
            .clone()
            .oneshot(
                req.body(Body::from(r#"{"email":"user@app.test"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn failed_receipt_enqueue_rolls_back_report_and_allows_retry() {
    use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};

    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let visitor = Visitor {
        project: "a".into(),
        email: "one@app.test".into(),
    };
    let draft = || Submission::new(&visitor, "draft", "A report").unwrap();

    sqlx::query(
        "CREATE TRIGGER reject_mail BEFORE INSERT ON outbox
                 BEGIN SELECT RAISE(ABORT, 'simulated storage failure'); END",
    )
    .execute(&store.db)
    .await
    .unwrap();
    assert!(store.submit(draft()).await.is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM reports")
        .fetch_one(&store.db)
        .await
        .unwrap();
    assert_eq!(count, 0);

    sqlx::query("DROP TRIGGER reject_mail")
        .execute(&store.db)
        .await
        .unwrap();
    let receipt = store.submit(draft()).await.unwrap();
    assert!(matches!(receipt, SubmitResult::Accepted(_)));
    assert_eq!(store.submit(draft()).await.unwrap(), receipt);
    let inbox = Inbox::default();
    assert!(deliver_next(&store, &inbox).await.unwrap());
    assert!(!deliver_next(&store, &inbox).await.unwrap());
}

#[tokio::test]
async fn different_visitors_and_projects_can_reuse_the_same_draft_key() {
    use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
    use std::collections::HashSet;

    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let mut ids = HashSet::new();
    for (project, email) in [
        ("a", "one@app.test"),
        ("b", "one@app.test"),
        ("a", "two@app.test"),
    ] {
        let visitor = Visitor {
            project: project.into(),
            email: email.into(),
        };
        let draft = Submission::new(&visitor, "same-key", "same comment").unwrap();
        let SubmitResult::Accepted(id) = store.submit(draft).await.unwrap() else {
            panic!("independent submission conflicted")
        };
        assert!(
            ids.insert(id),
            "independent visitors must receive distinct reports"
        );
    }
}

#[tokio::test]
async fn expired_mail_is_removed_before_delivery() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    store
        .challenge("a", "https://app.test", "expired@app.test")
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE outbox SET expires=0")
        .execute(&store.db)
        .await
        .unwrap();
    store
        .challenge("a", "https://app.test", "current@app.test")
        .await
        .unwrap()
        .unwrap();
    let inbox = Inbox::default();
    assert!(deliver_next(&store, &inbox).await.unwrap());
    assert!(!deliver_next(&store, &inbox).await.unwrap());
    let mail = inbox.0.lock().unwrap();
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0].to, "current@app.test");
}

#[tokio::test]
async fn rejected_challenge_requests_return_contract_errors_without_queuing_mail() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let app = router(store.clone());
    let oversized = json!({"email":"x".repeat(128 * 1024)}).to_string();
    for (body, status) in [
        ("{", StatusCode::BAD_REQUEST),
        ("{}", StatusCode::UNPROCESSABLE_ENTITY),
        (r#"{"email":"invalid"}"#, StatusCode::BAD_REQUEST),
        (oversized.as_str(), StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let req = Request::post("/feedback/v1/projects/a/challenges")
            .header("host", "app.test")
            .header("origin", "https://app.test")
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), status);
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"error":"invalid_request"})
        );
    }
    let counts: (i64, i64) =
        sqlx::query_as("SELECT (SELECT count(*) FROM challenges), (SELECT count(*) FROM outbox)")
            .fetch_one(&store.db)
            .await
            .unwrap();
    assert_eq!(counts, (0, 0));
}
