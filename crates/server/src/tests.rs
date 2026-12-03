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
use uuid::{Uuid, uuid};

use crate::{
    config::ProjectConfig,
    http::router,
    mail::{Delivery, Mail, deliver_next},
    secrets::Secrets,
    store::{CODE_TTL, Store, Verification},
};

const PROJECT_A: Uuid = uuid!("8e6ab9a5-62c2-4655-a454-d74356544bb0");
const PROJECT_B: Uuid = uuid!("55138a24-d3eb-4487-aadb-2f7fc727a484");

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
        (
            PROJECT_A,
            ProjectConfig {
                name: "Alpha".into(),
                origin: "https://app.test".into(),
            },
        ),
        (
            PROJECT_B,
            ProjectConfig {
                name: "Beta".into(),
                origin: "https://other.test".into(),
            },
        ),
    ]);
    let mut store = Store::connect(path, projects, Secrets::new(&[7; 32]).unwrap())
        .await
        .unwrap();
    Arc::get_mut(&mut store).unwrap().team_origin = "https://team.localhost".into();
    store
}

async fn request(
    app: &Router,
    path: &str,
    body: Option<Value>,
    credential: &str,
    host: &str,
) -> (StatusCode, HeaderMap, String) {
    let mut req = Request::builder().uri(path);
    if path.starts_with("/feedback/v1/") {
        req = req
            .header("host", "team.localhost")
            .header("origin", format!("https://{host}"));
        if !credential.is_empty() {
            req = req.header("authorization", format!("Bearer {credential}"));
        }
    } else {
        req = req.header("host", host).header("cookie", credential);
        if body.is_some() {
            req = req.header("origin", format!("https://{host}"));
        }
    }
    let payload = if let Some(json) = body {
        req = req
            .method("POST")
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
    let challenges = &format!("/feedback/v1/projects/{PROJECT_A}/challenges");
    let sessions = &format!("/feedback/v1/projects/{PROJECT_A}/sessions");
    let feedback = &format!("/feedback/v1/projects/{PROJECT_A}/feedback");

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
    let (ok, reused) = if first.0 == 200 {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(ok.0, 200);
    assert_eq!(reused.0, 401);
    assert_eq!(ok.1["hintstitch-ai-enabled"], "false");
    assert_eq!(ok.1["hintstitch-annotation-version"], "1");
    assert!(
        ok.1["access-control-expose-headers"]
            .to_str()
            .unwrap()
            .contains("Hintstitch-Annotation-Version")
    );
    assert!(!ok.1.contains_key("set-cookie"));
    let session: Value = serde_json::from_str(&ok.2).unwrap();
    let bearer = session["accessToken"].as_str().unwrap();
    assert_eq!(request(&app, sessions, None, bearer, host).await.0, 204);
    assert_eq!(
        request(
            &app,
            &format!("/feedback/v1/projects/{PROJECT_B}/sessions"),
            None,
            bearer,
            "other.test"
        )
        .await
        .0,
        401
    );
    assert_eq!(
        request(&app, sessions, None, bearer, "other.test").await.0,
        403
    );
    let comment = Some(json!({"comment":"<script>alert(1)</script>"}));
    assert_eq!(
        request(&app, feedback, comment.clone(), "", host).await.0,
        401
    );
    let (a, b) = tokio::join!(
        request(&app, feedback, comment.clone(), bearer, host),
        request(&app, feedback, comment.clone(), bearer, host)
    );
    assert_eq!((a.0, b.0), (StatusCode::CREATED, StatusCode::CREATED));
    assert_eq!(a.2, b.2);
    assert_eq!(
        serde_json::from_str::<Value>(&a.2).unwrap()["finalized"],
        true
    );
    assert_eq!(
        request(
            &app,
            feedback,
            Some(json!({"comment":"changed"})),
            bearer,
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
        .strip_prefix("https://team.localhost")
        .unwrap();
    let (landing, token) = path.split_once('#').unwrap();
    assert_eq!(landing, "/feedback/open");
    let exchange = json!({"token": token});
    assert_eq!(
        request(&app, landing, Some(exchange.clone()), "", "other.test")
            .await
            .0,
        404
    );
    let (status, headers, body) =
        request(&app, landing, Some(exchange), "", "team.localhost").await;
    assert_eq!(status, 200);
    let body: Value = serde_json::from_str(&body).unwrap();
    let path = body["path"].as_str().unwrap();
    assert!(!path.contains(token));
    let set_cookie = headers["set-cookie"].to_str().unwrap();
    assert!(set_cookie.contains(&format!("Path={path}; Secure; HttpOnly; SameSite=Strict")));
    let report_cookie = set_cookie.split(';').next().unwrap();
    assert_eq!(request(&app, path, None, "", "team.localhost").await.0, 404);
    let (status, headers, html) = request(&app, path, None, report_cookie, "team.localhost").await;
    assert_eq!(status, 200);
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains(token));
    assert_eq!(
        request(&app, path, None, report_cookie, "other.test")
            .await
            .0,
        404
    );
    sqlx::query("UPDATE reports SET link_expires=0")
        .execute(&store.db)
        .await
        .unwrap();
    assert_eq!(
        request(&app, path, None, report_cookie, "team.localhost")
            .await
            .0,
        404
    );
    sqlx::query("UPDATE sessions SET expires=0")
        .execute(&store.db)
        .await
        .unwrap();
    assert_eq!(request(&app, sessions, None, bearer, host).await.0, 401);
}

#[tokio::test]
async fn challenge_limits_and_project_boundaries() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let origin = "https://app.test";
    let issue = || store.challenge(Some(PROJECT_A), origin, "one@app.test");
    let id = issue().await.unwrap().unwrap();
    assert!(issue().await.unwrap().is_none());
    let code = code_from_mail(&store, &Inbox::default()).await;
    assert!(matches!(
        store
            .verify(Some(PROJECT_B), origin, &id, &code)
            .await
            .unwrap(),
        Verification::Invalid
    ));
    for _ in 0..4 {
        assert!(matches!(
            store
                .verify(Some(PROJECT_A), origin, &id, "wrong")
                .await
                .unwrap(),
            Verification::Invalid
        ));
    }
    assert!(matches!(
        store
            .verify(Some(PROJECT_A), origin, &id, "wrong")
            .await
            .unwrap(),
        Verification::Limited
    ));
    assert!(matches!(
        store
            .verify(Some(PROJECT_A), origin, &id, &code)
            .await
            .unwrap(),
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
        store
            .verify(Some(PROJECT_A), origin, &id, &code)
            .await
            .unwrap(),
        Verification::Invalid
    ));
}

#[tokio::test]
async fn same_origin_posts_require_browser_origin_even_with_correct_host() {
    let dir = tempdir().unwrap();
    let app = router(open(&dir.path().join("db")).await);
    for origin in [None, Some("https://other.test")] {
        let mut req = Request::post(format!("/feedback/v1/projects/{PROJECT_A}/challenges"))
            .header("host", "team.localhost")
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
        project: PROJECT_A,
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
        (PROJECT_A, "one@app.test"),
        (PROJECT_B, "one@app.test"),
        (PROJECT_A, "two@app.test"),
    ] {
        let visitor = Visitor {
            project,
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
        .challenge(Some(PROJECT_A), "https://app.test", "expired@app.test")
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE outbox SET expires=0")
        .execute(&store.db)
        .await
        .unwrap();
    store
        .challenge(Some(PROJECT_A), "https://app.test", "current@app.test")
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
        let req = Request::post(format!("/feedback/v1/projects/{PROJECT_A}/challenges"))
            .header("host", "team.localhost")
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

#[tokio::test]
async fn later_schema_migrations_preserve_receipts() {
    use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
    use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqliteConnectOptions};
    let dir = tempdir().unwrap();
    let file = dir.path().join("initial.sqlite");
    let db = SqlitePool::connect_with(
        SqliteConnectOptions::new()
            .filename(&file)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    let mut initial: Migrator = sqlx::migrate!();
    initial.migrations = initial.migrations[..1].to_vec().into();
    initial.run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects VALUES (?,'Alpha','https://app.test')")
        .bind(PROJECT_A)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO reports VALUES ('existing',?,'one@app.test','draft','Original feedback',1,?,?)")
        .bind(PROJECT_A).bind(crate::secrets::hash("original-link")).bind(crate::store::now()+3600).execute(&db).await.unwrap();
    db.close().await;
    let store = open(&file).await;
    let visitor = Visitor {
        project: PROJECT_A,
        email: "one@app.test".into(),
    };
    let result = store
        .submit(Submission::new(&visitor, "draft", "Original feedback").unwrap())
        .await
        .unwrap();
    assert_eq!(result, SubmitResult::Accepted("existing".into()));
}

#[tokio::test]
async fn tenant_scope_applies_to_messages_and_images_even_for_known_report_ids() {
    use hintstitch_core::{Submission, SubmitResult, Visitor};
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let v = Visitor {
        project: PROJECT_B,
        email: "v@app.test".into(),
    };
    let SubmitResult::Accepted(id) = store
        .submit_with_capture(
            Submission::new(&v, "draft", "Private comment").unwrap(),
            "/checkout",
            Some(b"stored image"),
            None,
        )
        .await
        .unwrap()
    else {
        panic!()
    };
    sqlx::query("INSERT INTO members VALUES (?,'staff@app.test',1)")
        .bind(PROJECT_A)
        .execute(&store.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sessions VALUES (?,NULL,?,'staff@app.test',?)")
        .bind(crate::secrets::hash("staff"))
        .bind(&store.team_origin)
        .bind(crate::store::now() + 60)
        .execute(&store.db)
        .await
        .unwrap();
    let app = router(store);
    for p in [PROJECT_A, PROJECT_B] {
        for suffix in ["", "/image", "/messages"] {
            let path = format!("/team/api/projects/{p}/reports/{id}{suffix}");
            let body = (suffix == "/messages").then(|| json!({"body":"a reply","draft":"draft"}));
            assert_eq!(
                request(&app, &path, body, "hintstitch_team=staff", "team.localhost")
                    .await
                    .0,
                404
            );
        }
    }
}

#[tokio::test]
async fn reply_and_notification_commit_together_and_retries_are_idempotent() {
    use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let v = Visitor {
        project: PROJECT_A,
        email: "v@app.test".into(),
    };
    let SubmitResult::Accepted(id) = store
        .submit(Submission::new(&v, "draft", "Original").unwrap())
        .await
        .unwrap()
    else {
        panic!()
    };
    crate::workspace::bootstrap(&store, "staff@app.test")
        .await
        .unwrap();
    sqlx::query("INSERT INTO sessions VALUES (?,NULL,?,'staff@app.test',?)")
        .bind(crate::secrets::hash("staff"))
        .bind(&store.team_origin)
        .bind(crate::store::now() + 60)
        .execute(&store.db)
        .await
        .unwrap();
    let app = router(store.clone());
    let path = format!("/team/api/projects/{PROJECT_A}/reports/{id}/messages");
    let send = || {
        request(
            &app,
            &path,
            Some(json!({"body":"Which browser?","draft":"reply-1"})),
            "hintstitch_team=staff",
            "team.localhost",
        )
    };
    sqlx::query(
        "CREATE TRIGGER fail BEFORE INSERT ON outbox BEGIN SELECT RAISE(ABORT,'fail'); END",
    )
    .execute(&store.db)
    .await
    .unwrap();
    assert_eq!(send().await.0, 500);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM messages WHERE kind != 'Handoff'")
        .fetch_one(&store.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    sqlx::query("DROP TRIGGER fail")
        .execute(&store.db)
        .await
        .unwrap();
    let (first, second) = tokio::join!(send(), send());
    assert_eq!(first.0, 204);
    assert_eq!(second.0, 204);
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM messages WHERE kind != 'Handoff'),(SELECT count(*) FROM conversation_links),(SELECT count(*) FROM outbox)").fetch_one(&store.db).await.unwrap();
    assert_eq!(counts, (1, 1, 2));
    for draft in 1..crate::workspace::MAX_REPLIES_PER_KIND {
        sqlx::query("INSERT INTO messages(report,author,kind,body,created,draft) VALUES(?,'staff@app.test','Team','Follow-up',0,?)")
            .bind(&id)
            .bind(format!("stored-{draft}"))
            .execute(&store.db)
            .await
            .unwrap();
    }
    assert_eq!(send().await.0, 204);
    assert_eq!(
        request(
            &app,
            &path,
            Some(json!({"body":"New reply","draft":"new"})),
            "hintstitch_team=staff",
            "team.localhost"
        )
        .await
        .0,
        409
    );
}

#[tokio::test]
async fn element_only_report_compares_context_on_retry() {
    use hintstitch_core::{Submission, SubmitResult, Visitor};
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    let visitor = Visitor {
        project: PROJECT_A,
        email: "reader@app.test".into(),
    };
    let draft = || Submission::with_attachment(&visitor, "draft", "", true).unwrap();
    let context = r#"{"width":800,"height":600,"elements":[{"tag":"h1","note":"Check this heading","bounds":[10,20,60,30]}]}"#;
    let accepted = store
        .submit_with_capture(draft(), "/", None, Some(context))
        .await
        .unwrap();
    assert!(matches!(accepted, SubmitResult::Accepted(_)));
    assert_eq!(
        store
            .submit_with_capture(draft(), "/", None, Some(context))
            .await
            .unwrap(),
        accepted
    );
    let changed = context.replace("heading", "title");
    assert_eq!(
        store
            .submit_with_capture(draft(), "/", None, Some(&changed))
            .await
            .unwrap(),
        SubmitResult::Conflict
    );
}

#[tokio::test]
async fn assistant_reads_scoped_capture_and_replays_complete_turns() {
    use axum::{Json, routing::post};
    use hintstitch_core::{Submission, SubmitResult, Visitor};
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = seen.clone();
    let provider = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let requests = requests.clone();
            async move {
                requests.lock().unwrap().push(body);
                Json(json!({"choices":[{"message":{"content":"Which action did you expect?"}}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let dir = tempdir().unwrap();
    let mut store = open(&dir.path().join("db")).await;
    Arc::get_mut(&mut store).unwrap().ai_endpoint = Some(
        crate::provider::Provider::parse(
            &format!("{endpoint}/v1/chat/completions?model=test"),
            None,
        )
        .unwrap(),
    );
    let owner = Visitor {
        project: PROJECT_A,
        email: "owner@app.test".into(),
    };
    let ctx = r#"{"app":{"period":"internal-period"},"width":100,"height":100,"elements":[{"tag":"button","note":"Missing","bounds":[2,6,20,10]}]}"#;
    let SubmitResult::Accepted(report) = store
        .submit_with_capture(
            Submission::new(&owner, "draft", "Unexpected checkout").unwrap(),
            "/checkout",
            Some(b"png"),
            Some(ctx),
        )
        .await
        .unwrap()
    else {
        panic!()
    };
    for (token, email) in [("owner", &owner.email[..]), ("other", "other@app.test")] {
        sqlx::query("INSERT INTO sessions VALUES(?,?,'https://app.test',?,?)")
            .bind(crate::secrets::hash(token))
            .bind(PROJECT_A)
            .bind(email)
            .bind(crate::store::now() + 600)
            .execute(&store.db)
            .await
            .unwrap();
    }
    let app = router(store.clone());
    let path = format!("/feedback/v1/projects/{PROJECT_A}/feedback/{report}/assistant");
    let first = Some(json!({"turn":0,"body":"","locale":"en"}));
    assert_eq!(
        request(&app, &path, first.clone(), "other", "app.test")
            .await
            .0,
        404
    );
    let run = |body| request(&app, &path, body, "owner", "app.test");
    let initial = run(first.clone()).await;
    assert_eq!(initial.0, 200);
    assert_eq!(run(first).await.2, initial.2);
    let follow = Some(json!({"turn":1,"body":"Apply the discount"}));
    let result = run(follow.clone()).await;
    assert_eq!(result.0, 200);
    assert_eq!(run(follow).await.2, result.2);
    assert_eq!(
        run(Some(json!({"turn":1,"body":"Another reply"}))).await.0,
        409
    );
    worker.abort();
    let _ = worker.await;
    assert_eq!(
        run(Some(json!({"turn":2,"body":"One last detail"})))
            .await
            .0,
        503
    );
    let handoff = format!("/feedback/v1/projects/{PROJECT_A}/feedback/{report}/handoff");
    let note = Some(json!({"turn":2,"body":"One last detail"}));
    assert_eq!(
        request(&app, &handoff, note.clone(), "other", "app.test")
            .await
            .0,
        404
    );
    for _ in 0..2 {
        assert_eq!(
            request(&app, &handoff, note.clone(), "owner", "app.test")
                .await
                .0,
            204
        );
    }
    assert_eq!(run(Some(json!({"turn":2,"body":"Continue"}))).await.0, 409);
    let finalized: Vec<String> = sqlx::query_scalar(
        "SELECT body FROM messages WHERE report=? AND author='handoff' ORDER BY id",
    )
    .bind(&report)
    .fetch_all(&store.db)
    .await
    .unwrap();
    assert_eq!(
        finalized,
        ["One last detail", "Feedback finalized for the team."]
    );
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let input = &requests[0]["messages"][1];
    assert_eq!(
        input["content"][1]["image_url"]["url"],
        "data:image/png;base64,cG5n"
    );
    assert!(
        input["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Missing")
    );
    assert!(
        input["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Unexpected checkout")
    );
    assert!(
        !input["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("internal-period")
    );
    assert_eq!(requests[1]["messages"][2]["role"], "assistant");
    assert_eq!(requests[1]["messages"][3]["content"], "Apply the discount");
}

mod plugin;
mod repositories;

#[tokio::test]
async fn visitor_preflight_allows_only_the_registered_app() {
    let dir = tempdir().unwrap();
    let app = router(open(&dir.path().join("db")).await);
    for (origin, expected) in [
        ("https://app.test", 204),
        ("https://other.test", 403),
        ("null", 403),
    ] {
        let req = Request::builder()
            .method("OPTIONS")
            .uri(format!("/feedback/v1/projects/{PROJECT_A}/sessions"))
            .header("host", "team.localhost")
            .header("origin", origin)
            .header("access-control-request-method", "GET")
            .header("access-control-request-headers", "authorization")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), expected);
        if expected == 204 {
            assert_eq!(response.headers()["access-control-allow-origin"], origin);
        } else {
            assert!(
                !response
                    .headers()
                    .contains_key("access-control-allow-origin")
            );
        }
    }
}

#[tokio::test]
async fn team_cooldown_keeps_unknown_and_known_accounts_indistinguishable() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    crate::workspace::bootstrap(&store, "member@example.org")
        .await
        .unwrap();
    let app = router(store.clone());
    for email in [
        "member@example.org",
        "member@example.org",
        "stranger@example.org",
        "stranger@example.org",
    ] {
        let (status, _, body) = request(
            &app,
            "/team/api/challenges",
            Some(json!({"email":email})),
            "",
            "team.localhost",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(serde_json::from_str::<Value>(&body).unwrap()["challengeId"].is_string());
    }
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
        .fetch_one(&store.db)
        .await
        .unwrap();
    assert_eq!(queued, 1);
}

#[tokio::test]
async fn aggregate_challenge_and_submission_budgets_preserve_replays() {
    use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    for n in 0..120 {
        assert!(
            store
                .challenge(
                    Some(PROJECT_A),
                    "https://app.test",
                    &format!("user{n}@example.org")
                )
                .await
                .unwrap()
                .is_some()
        );
    }
    assert!(
        store
            .challenge(Some(PROJECT_A), "https://app.test", "another@example.org")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .challenge(Some(PROJECT_B), "https://other.test", "another@example.org")
            .await
            .unwrap()
            .is_some()
    );
    let visitor = Visitor {
        project: PROJECT_A,
        email: "reporter@example.org".into(),
    };
    for n in 0..50 {
        let key = format!("submission-{n}");
        let result = store
            .submit(Submission::new(&visitor, &key, "Note").unwrap())
            .await
            .unwrap();
        assert!(matches!(result, SubmitResult::Accepted(_)));
    }
    let submit = |key| Submission::new(&visitor, key, "Note").unwrap();
    assert_eq!(
        store.submit(submit("new-draft")).await.unwrap(),
        SubmitResult::Limited
    );
    assert!(matches!(
        store.submit(submit("submission-0")).await.unwrap(),
        SubmitResult::Accepted(_)
    ));
}

#[tokio::test]
async fn app_identity_authenticates_only_the_scoped_visitor() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as b64};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("identity.db")).await;
    let signer = Ed25519KeyPair::from_seed_unchecked(&[3; 32]).unwrap();
    sqlx::query("UPDATE projects SET identity_public_key=$1")
        .bind(b64.encode(signer.public_key().as_ref()))
        .execute(&store.db)
        .await
        .unwrap();
    let app = router(store.clone());
    let now = crate::store::now();
    let audience = &format!("https://team.localhost/feedback/v1/projects/{PROJECT_A}");
    let sign = |iss: &str, aud: &str, iat: i64, exp: i64| {
        let header = b64.encode(br#"{"alg":"EdDSA","typ":"JWT"}"#);
        let body = b64.encode(
            json!({"iss":iss,"aud":aud,"iat":iat,"exp":exp,"sub":"known@EXAMPLE.ORG"}).to_string(),
        );
        let input = format!("{header}.{body}");
        format!(
            "{input}.{}",
            b64.encode(signer.sign(input.as_bytes()).as_ref())
        )
    };
    let issuer = "https://app.test";
    let token = sign(issuer, audience, now, now + 120);
    let sessions = &format!("/feedback/v1/projects/{PROJECT_A}/sessions");
    assert_eq!(
        request(&app, sessions, None, &token, "app.test").await.0,
        204
    );
    assert_eq!(
        request(
            &app,
            &format!("/feedback/v1/projects/{PROJECT_B}/sessions"),
            None,
            &token,
            "other.test"
        )
        .await
        .0,
        401
    );
    for invalid in [
        sign(issuer, audience, now - 10, now - 1),
        sign(issuer, audience, now, now + 301),
        sign(issuer, audience, now + 60, now + 90),
        sign("https://other.test", audience, now, now + 60),
        sign(issuer, "https://elsewhere.test", now, now + 60),
        format!("{token}invalid"),
    ] {
        assert_eq!(
            request(&app, sessions, None, &invalid, "app.test").await.0,
            401
        );
    }
    let (status, _, _) = request(
        &app,
        &format!("/feedback/v1/projects/{PROJECT_A}/feedback"),
        Some(json!({"comment":"Known app user"})),
        &token,
        "app.test",
    )
    .await;
    assert_eq!(status, 201);
    let email: String = sqlx::query_scalar("SELECT email FROM reports WHERE project=?")
        .bind(PROJECT_A)
        .fetch_one(&store.db)
        .await
        .unwrap();
    assert_eq!(email, "known@example.org");
    sqlx::query("UPDATE projects SET identity_public_key=NULL")
        .execute(&store.db)
        .await
        .unwrap();
    assert_eq!(
        request(&app, sessions, None, &token, "app.test").await.0,
        401
    );
}
mod files;
