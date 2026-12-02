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

#[tokio::test]
async fn ci_pins_two_deployed_builds_and_reads_only_on_demand() {
    for endpoint in [
        "/v1/chat/completions?model=test",
        "/v1/messages?model=test",
        "/v1/projects/test/locations/global/publishers/google/models/test:generateContent",
    ] {
        verify_build_upload_and_chat(endpoint).await;
    }
}

async fn verify_build_upload_and_chat(endpoint: &str) {
    use std::process::Command;
    let payloads = Arc::new(Mutex::new(Vec::new()));
    let recorded = payloads.clone();
    let fallback_started = Arc::new(tokio::sync::Notify::new());
    let finish_fallback = Arc::new(tokio::sync::Notify::new());
    let gates = (fallback_started.clone(), finish_fallback.clone());
    let provider=Router::new().fallback(post(move |uri:axum::http::Uri,Json(body):Json<Value>| {
        let recorded=recorded.clone();
        let (entered,release)=gates.clone();
        async move {
            let text=body.to_string();
            let wants_read=body.get("tools").is_some() && !text.contains("visual only") && !text.contains("marker-build-");
            if text.contains("fallback lease probe") {
                if body.get("tools").is_some(){
                    return (StatusCode::BAD_REQUEST,Json(json!({"error":"unsupported tools"})));
                }
                entered.notify_one();
                release.notified().await;
            }else{
                recorded.lock().unwrap().push(body);
            }
            let args=json!({"action":"read","query":"settings.txt"});
            let answer="Thanks for reporting.";
            let reply=if uri.path().ends_with("/messages") {
                if wants_read {json!({"content":[{"type":"tool_use","id":"read","name":"inspect_build","input":args}]})}
                else {json!({"content":[{"type":"text","text":answer}]})}
            }else if uri.path().ends_with("generateContent") {
                let part=if wants_read{json!({"functionCall":{"id":"read","name":"inspect_build","args":args}})}else{json!({"text":answer})};
                json!({"candidates":[{"content":{"role":"model","parts":[part]}}]})
            }else{
                let message=if wants_read{json!({"role":"assistant","tool_calls":[{"id":"read","type":"function","function":{"name":"inspect_build","arguments":args.to_string()}}]})}else{json!({"role":"assistant","content":answer})};
                json!({"choices":[{"message":message}]})
            };
            (StatusCode::OK,Json(reply))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}{endpoint}", listener.local_addr().unwrap());
    let ai = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let dir = tempdir().unwrap();
    let mut store = open(&dir.path().join("db")).await;
    Arc::get_mut(&mut store).unwrap().ai_endpoint =
        Some(crate::provider::Provider::parse(&url, Some("fixture".to_owned())).unwrap());
    admin_session(&store).await;
    let app = router(store.clone());
    let (status, response) = team_request(
        &app,
        Method::POST,
        &format!("/team/api/projects/{PROJECT_A}/build-source"),
        "admin",
        Some(json!({"repository":REPO})),
    )
    .await;
    assert_eq!(status, 200);
    let token = serde_json::from_str::<Value>(&response).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = app.clone();
    let server = tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let gitdir = dir.path().join("repo");
    std::fs::create_dir(&gitdir).unwrap();
    tokio::task::spawn_blocking(move || {
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .current_dir(&gitdir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        git(&["init"]);
        for build in ["build-a", "build-b"] {
            std::fs::write(gitdir.join("settings.txt"), format!("marker-{build}")).unwrap();
            git(&["add", "settings.txt"]);
            git(&[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                build,
            ]);
            let result = Command::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../scripts/publish-build"
            ))
            .current_dir(&gitdir)
            .env("HINTSTITCH_BUILD_TOKEN", &token)
            .args([
                "--server",
                &address,
                "--project",
                &PROJECT_A.to_string(),
                "--repository",
                REPO,
                "--commit",
                "HEAD",
                "--build",
                build,
            ])
            .output()
            .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    })
    .await
    .unwrap();
    let visitor = Visitor {
        project: PROJECT_A,
        email: "visitor@example.org".into(),
    };
    session(
        &store,
        Some(PROJECT_A),
        "https://app.test",
        &visitor.email,
        "visitor",
    )
    .await;
    let mut original = String::new();
    for (key, build, comment) in [
        ("a", "build-a", "What happens?"),
        ("b", "build-b", "What happens?"),
        ("c", "build-a", "visual only"),
        ("d", "unregistered", "unknown build"),
    ] {
        let boundary = "example-boundary";
        let form = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"comment\"\r\n\r\n{comment}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"buildId\"\r\n\r\n{build}\r\n--{boundary}--\r\n"
        );
        let req = Request::post(format!("/feedback/v1/projects/{PROJECT_A}/feedback"))
            .header("host", "team.localhost")
            .header("origin", "https://app.test")
            .header("authorization", "Bearer visitor")
            .header("idempotency-key", key)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(form))
            .unwrap();
        let receipt = app.clone().oneshot(req).await.unwrap();
        assert!(receipt.status().is_success(), "{}", receipt.status());
        let receipt: Value =
            serde_json::from_slice(&to_bytes(receipt.into_body(), 8192).await.unwrap()).unwrap();
        let id = receipt["feedbackId"].as_str().unwrap();
        let path = format!("/feedback/v1/projects/{PROJECT_A}/feedback/{id}/assistant");
        if key == "a" {
            original = path.clone();
        }
        assert_eq!(
            request(
                &app,
                &path,
                Some(json!({"turn":0,"body":""})),
                "visitor",
                "app.test"
            )
            .await
            .0,
            200
        );
    }
    let SubmitResult::Accepted(probe) = store
        .submit_build(
            Submission::new(&visitor, "fallback-probe", "fallback lease probe").unwrap(),
            "/",
            None,
            None,
            Some("build-a"),
        )
        .await
        .unwrap()
    else {
        panic!("expected a pinned report")
    };
    let probe_path = format!("/feedback/v1/projects/{PROJECT_A}/feedback/{probe}/assistant");
    let ask = || {
        request(
            &app,
            &probe_path,
            Some(json!({"turn":0,"body":""})),
            "visitor",
            "app.test",
        )
    };
    let retry = async {
        fallback_started.notified().await;
        assert_eq!(ask().await.0, 429);
        finish_fallback.notify_one();
    };
    let (answer, ()) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(ask(), retry)
    })
    .await
    .unwrap();
    assert_eq!(answer.0, 200);
    assert_eq!(ask().await.0, 200);
    let legacy_marker = "curated content outside the deployment";
    let approval = signed(
        &store,
        PROJECT_A,
        draft(&secrets::token(), "docs/legacy.md", legacy_marker, None),
    );
    assert_eq!(
        approve(&app, &repository_path(PROJECT_A), approval).await,
        204
    );
    let SubmitResult::Accepted(unkeyed) = store
        .submit_build(
            Submission::new(&visitor, "unkeyed", "Which build?").unwrap(),
            "/",
            None,
            None,
            None,
        )
        .await
        .unwrap()
    else {
        panic!("expected an unkeyed report")
    };
    let question = |turn| Some(json!({"turn":turn,"body":"Please explain."}));
    assert_eq!(
        request(&app, &original, question(1), "visitor", "app.test")
            .await
            .0,
        200
    );
    assert_eq!(
        team_request(
            &app,
            Method::DELETE,
            &format!("/team/api/projects/{PROJECT_A}/build-source"),
            "admin",
            None
        )
        .await
        .0,
        204
    );
    assert_eq!(
        request(&app, &original, question(2), "visitor", "app.test")
            .await
            .0,
        200
    );
    let path = format!("/feedback/v1/projects/{PROJECT_A}/feedback/{unkeyed}/assistant");
    assert_eq!(
        request(
            &app,
            &path,
            Some(json!({"turn":0,"body":""})),
            "visitor",
            "app.test"
        )
        .await
        .0,
        200
    );
    let requests = payloads.lock().unwrap();
    assert_eq!(requests.len(), 10);
    assert!(!requests.last().unwrap().to_string().contains(legacy_marker));
    for (i, payload) in requests.iter().enumerate() {
        let text = payload.to_string();
        assert_eq!(text.contains("marker-build-a"), i == 1 || i == 7);
        assert_eq!(text.contains("marker-build-b"), i == 3);
    }
    server.abort();
    ai.abort();
}
