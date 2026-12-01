use crate::{http::router, secrets, store::Store, workspace};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    token: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", "team.localhost")
                .header("origin", "https://team.localhost")
                .header("cookie", format!("hintstitch_team={token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let data = to_bytes(body, 16 * 1024).await.unwrap();
    (parts.status, serde_json::from_slice(&data).unwrap())
}

#[tokio::test]
async fn project_creation_and_rename_keeps_reports_scoped_to_the_same_uuid() {
    use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::connect(
        &dir.path().join("projects.sqlite"),
        Default::default(),
        secrets::Secrets::new(&[8; 32]).unwrap(),
    )
    .await
    .unwrap();
    std::sync::Arc::get_mut(&mut store).unwrap().team_origin = "https://team.localhost".into();
    workspace::bootstrap(&store, "admin@example.org")
        .await
        .unwrap();
    let admin_token = secrets::token();
    let member_token = secrets::token();
    for (token, email) in [
        (&admin_token, "admin@example.org"),
        (&member_token, "member@example.org"),
    ] {
        sqlx::query(
            "INSERT INTO sessions(digest,project,origin,email,expires) VALUES($1,NULL,$2,$3,$4)",
        )
        .bind(secrets::hash(token))
        .bind(&store.team_origin)
        .bind(email)
        .bind(crate::store::now() + 60)
        .execute(&store.db)
        .await
        .unwrap();
    }

    let app = router(store.clone());
    let settings = json!({"name":"  Demo  ","origin":"https://demo.example.org"});
    let (status, project) = request(
        &app,
        "POST",
        "/team/api/projects",
        &admin_token,
        settings.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = Uuid::parse_str(project["id"].as_str().unwrap()).unwrap();
    assert_eq!(id.get_version_num(), 4);
    assert_eq!(project["name"], "Demo");
    assert!(
        store
            .session_email(Some(id), &store.team_origin, &admin_token)
            .await
            .unwrap()
            .is_none()
    );

    let (_, other) = request(&app, "POST", "/team/api/projects", &admin_token, settings).await;
    let other_id = Uuid::parse_str(other["id"].as_str().unwrap()).unwrap();
    assert_ne!(id, other_id);
    let error = sqlx::query("INSERT INTO members(project,email) VALUES($1,$2)")
        .bind(Uuid::new_v4())
        .bind("member@example.org")
        .execute(&store.db)
        .await
        .unwrap_err();
    assert!(
        error
            .as_database_error()
            .unwrap()
            .is_foreign_key_violation()
    );
    sqlx::query("INSERT INTO members(project,email,accepted) VALUES($1,$2,1)")
        .bind(id)
        .bind("member@example.org")
        .execute(&store.db)
        .await
        .unwrap();

    let visitor = Visitor {
        project: id,
        email: "visitor@example.org".into(),
    };
    let SubmitResult::Accepted(report_id) = store
        .submit(Submission::new(&visitor, "draft", "Original report").unwrap())
        .await
        .unwrap()
    else {
        panic!("report was not stored");
    };
    let (status, renamed) = request(
        &app,
        "PUT",
        &format!("/team/api/projects/{id}"),
        &admin_token,
        json!({"name":"Renamed","origin":"https://demo.example.org"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["id"], project["id"]);
    assert_eq!(renamed["name"], "Renamed");
    let (status, visible) = request(
        &app,
        "GET",
        "/team/api/projects",
        &member_token,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(visible, json!([renamed]));
    let path = format!("/team/api/projects/{id}/reports/{report_id}");
    let (status, report) = request(&app, "GET", &path, &member_token, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(report["report"]["comment"], "Original report");
    let path = format!("/team/api/projects/{other_id}/reports/{report_id}");
    for token in [&admin_token, &member_token] {
        assert_eq!(
            request(&app, "GET", &path, token, Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
    }
}
