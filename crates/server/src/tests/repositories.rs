use super::{PROJECT_A, PROJECT_B, open, request};
use crate::{
    http::router,
    repositories::sign_test_draft,
    secrets,
    store::{Store, now},
    workspace,
};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
    routing::post,
};
use hintstitch_core::{Submission, SubmitResult, Visitor};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tempfile::tempdir;
use tower::ServiceExt;
use uuid::Uuid;

const ADMIN: &str = "admin@example.org";
const REPO: &str = "https://github.com/team/private-repo";
fn repository_path(project: Uuid) -> String {
    format!("/team/api/projects/{project}/repositories")
}

async fn session(store: &Store, project: Option<Uuid>, origin: &str, email: &str, token: &str) {
    sqlx::query("INSERT INTO sessions VALUES($1,$2,$3,$4,$5)")
        .bind(secrets::hash(token))
        .bind(project)
        .bind(origin)
        .bind(email)
        .bind(now() + 300)
        .execute(&store.db)
        .await
        .unwrap();
}

async fn admin_session(store: &Store) {
    workspace::bootstrap(store, ADMIN).await.unwrap();
    session(store, None, &store.team_origin, ADMIN, "admin").await;
}

async fn team_request(
    app: &Router,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "team.localhost")
        .header("origin", "https://team.localhost");
    if !token.is_empty() {
        request = request.header("cookie", format!("hintstitch_team={token}"));
    }
    let body = if let Some(body) = body {
        request = request.header("content-type", "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, 128 * 1024).await.unwrap();
    (parts.status, String::from_utf8(body.to_vec()).unwrap())
}

fn draft(id: &str, path: &str, text: &str, revision: Option<i64>) -> Value {
    json!({
        "id": id, "url": REPO, "ref": null, "paths": [path],
        "files": [{"path": path, "text": text}],
        "expiresAt": now() + 60, "revision": revision,
    })
}

fn signed(store: &Store, project: Uuid, draft: Value) -> Value {
    let signature = sign_test_draft(store, project, ADMIN, &draft);
    json!({"draft": draft, "signature": signature})
}

async fn approve(app: &Router, path: &str, body: Value) -> StatusCode {
    team_request(app, Method::PUT, path, "admin", Some(body))
        .await
        .0
}

#[tokio::test]
async fn repository_approval_is_admin_only_project_bound_and_versioned() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    admin_session(&store).await;
    sqlx::query("INSERT INTO members VALUES($1,'member@example.org',1)")
        .bind(PROJECT_A)
        .execute(&store.db)
        .await
        .unwrap();
    session(
        &store,
        None,
        &store.team_origin,
        "member@example.org",
        "member",
    )
    .await;
    let app = router(store.clone());
    let a = &repository_path(PROJECT_A);
    let b = &repository_path(PROJECT_B);
    let id = secrets::token();
    let link = format!("{a}/{id}");
    let original = draft(&id, "docs/guide.md", "Original reviewed source", None);
    let creation = signed(&store, PROJECT_A, original.clone());
    assert_eq!(team_request(&app, Method::GET, a, "", None).await.0, 401);
    for (method, path, payload) in [
        (Method::GET, a.to_string(), None),
        (
            Method::POST,
            format!("{a}/preview"),
            Some(json!({"url":REPO,"paths":["docs/guide.md"]})),
        ),
        (Method::PUT, a.to_string(), Some(creation.clone())),
        (Method::DELETE, link.clone(), None),
    ] {
        assert_eq!(
            team_request(&app, method, &path, "member", payload).await.0,
            403
        );
    }

    assert_eq!(approve(&app, b, creation.clone()).await, 400);
    let mut expired = original.clone();
    expired["expiresAt"] = json!(now() - 1);
    assert_eq!(
        approve(&app, a, signed(&store, PROJECT_A, expired)).await,
        400
    );
    let signature = sign_test_draft(&store, PROJECT_A, "another-admin@example.org", &original);
    assert_eq!(
        approve(&app, a, json!({"draft":original,"signature":signature})).await,
        400
    );
    assert_eq!(approve(&app, a, creation.clone()).await, 204);

    let mut tampered = signed(
        &store,
        PROJECT_A,
        draft(&id, "docs/new.md", "Reviewed replacement", Some(1)),
    );
    tampered["draft"]["files"][0]["text"] = json!("Unreviewed replacement");
    assert_eq!(approve(&app, a, tampered).await, 400);
    let (status, body) = team_request(&app, Method::GET, a, "admin", None).await;
    assert_eq!(status, 200);
    let rows: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rows[0]["paths"], json!(["docs/guide.md"]));
    assert!(rows[0].get("files").is_none());
    assert!(rows[0].get("token").is_none());
    assert!(!body.contains("Original reviewed source"));
    assert_eq!(
        team_request(&app, Method::GET, b, "admin", None).await.1,
        "[]"
    );

    let replacement = signed(
        &store,
        PROJECT_A,
        draft(&id, "docs/new.md", "Reviewed replacement", Some(1)),
    );
    assert_eq!(approve(&app, a, replacement.clone()).await, 204);
    assert_eq!(approve(&app, a, replacement.clone()).await, 409);
    let (_, body) = team_request(&app, Method::GET, a, "admin", None).await;
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()[0]["paths"],
        json!(["docs/new.md"])
    );
    assert_eq!(
        team_request(&app, Method::DELETE, &link, "admin", None)
            .await
            .0,
        204
    );
    assert_eq!(approve(&app, a, replacement).await, 409);
    assert_eq!(approve(&app, a, creation).await, 409);
    assert_eq!(
        team_request(&app, Method::GET, a, "admin", None).await.1,
        "[]"
    );
}

#[tokio::test]
async fn repository_limits_count_only_active_links_and_replacement_bytes() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("db")).await;
    admin_session(&store).await;
    let app = router(store.clone());
    let a = &repository_path(PROJECT_A);
    let id = secrets::token();
    let text = "ö".repeat(4096);
    let largest = |revision| {
        let paths = ["docs/main.md", "docs/secondary.md", "docs/third.md"];
        let mut value = draft(&id, paths[0], &text, revision);
        value["paths"] = json!(paths);
        value["files"] = Value::Array(paths.map(|path| json!({"path":path,"text":text})).to_vec());
        signed(&store, PROJECT_A, value)
    };
    assert_eq!(approve(&app, a, largest(None)).await, 204);
    assert_eq!(approve(&app, a, largest(Some(1))).await, 204);

    let extra_repo = |index| {
        let mut value = draft(&secrets::token(), "docs/guide.md", "Details", None);
        value["url"] = json!(format!("https://github.com/team/repository-{index}"));
        signed(&store, PROJECT_A, value)
    };
    assert_eq!(approve(&app, a, extra_repo(0)).await, 409);
    let link = format!("{a}/{id}");
    assert_eq!(
        team_request(&app, Method::DELETE, &link, "admin", None)
            .await
            .0,
        204
    );
    for index in 0..5 {
        assert_eq!(approve(&app, a, extra_repo(index)).await, 204);
    }
    assert_eq!(approve(&app, a, extra_repo(5)).await, 409);
}

#[tokio::test]
async fn assistant_reads_only_current_approval_for_the_report_project() {
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let capture = requests.clone();
    let provider = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let capture = capture.clone();
            async move {
                capture.lock().unwrap().push(body);
                Json(json!({"choices":[{"message":{"content":"Thanks for the details."}}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions?model=test",
        listener.local_addr().unwrap()
    );
    let worker = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let dir = tempdir().unwrap();
    let mut store = open(&dir.path().join("db")).await;
    Arc::get_mut(&mut store).unwrap().ai_endpoint =
        Some(crate::provider::Provider::parse(&endpoint, None).unwrap());
    admin_session(&store).await;
    let app = router(store.clone());
    let a = &repository_path(PROJECT_A);
    let b = &repository_path(PROJECT_B);
    let id_a = secrets::token();
    let id_b = secrets::token();
    let snippet_a = "Alpha correctly requires a post code.";
    let snippet_b = "Beta uses an entirely different checkout.";
    for (project, path, id, file, snippet) in [
        (PROJECT_A, a, &id_a, "docs/alpha.md", snippet_a),
        (PROJECT_B, b, &id_b, "docs/beta.md", snippet_b),
    ] {
        let body = signed(&store, project, draft(id, file, snippet, None));
        assert_eq!(approve(&app, path, body).await, 204);
    }
    let mut reports = Vec::new();
    for (project, host) in [(PROJECT_A, "app.test"), (PROJECT_B, "other.test")] {
        let owner = Visitor {
            project,
            email: "visitor@example.org".into(),
        };
        let token = project.to_string();
        session(
            &store,
            Some(project),
            &format!("https://{host}"),
            &owner.email,
            &token,
        )
        .await;
        let SubmitResult::Accepted(id) = store
            .submit_with_capture(
                Submission::new(&owner, "draft", "Unexpected checkout").unwrap(),
                "/checkout",
                None,
                None,
            )
            .await
            .unwrap()
        else {
            panic!("expected a report")
        };
        let path = format!("/feedback/v1/projects/{project}/feedback/{id}/assistant");
        let first = Some(json!({"turn":0,"body":"","locale":"en"}));
        assert_eq!(request(&app, &path, first, &token, host).await.0, 200);
        reports.push(path);
    }

    let link = format!("{a}/{id_a}");
    assert_eq!(
        team_request(&app, Method::DELETE, &link, "admin", None)
            .await
            .0,
        204
    );
    let question = "Why is a post code needed?";
    let body = Some(json!({"turn":1,"body":question}));
    let token = PROJECT_A.to_string();
    let answer = request(&app, &reports[0], body.clone(), &token, "app.test").await;
    assert_eq!(answer.0, 200);
    assert_eq!(
        request(&app, &reports[0], body, &token, "app.test").await.2,
        answer.2
    );

    let payloads = requests.lock().unwrap();
    assert_eq!(payloads.len(), 3);
    let first = payloads[0].to_string();
    let second = payloads[1].to_string();
    let after_removal = payloads[2].to_string();
    assert!(first.contains(snippet_a));
    assert!(!first.contains(snippet_b));
    assert!(second.contains(snippet_b));
    assert!(!second.contains(snippet_a));
    assert!(!after_removal.contains(snippet_a));
    assert!(!after_removal.contains(snippet_b));
    assert!(after_removal.contains(question));
    assert!(!first.contains(REPO));
    worker.abort();
}
