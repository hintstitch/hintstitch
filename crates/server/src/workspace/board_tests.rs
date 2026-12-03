use super::*;
use crate::{config::ProjectConfig, secrets::Secrets};
use axum::body::{Body, to_bytes};
use hintstitch_core::{FeedbackStore, Submission, SubmitResult, Visitor};
use tower::ServiceExt;

#[tokio::test]
async fn board_lifecycle_and_private_history_are_project_scoped() {
    let dir = tempfile::tempdir().unwrap();
    let p = Uuid::new_v4();
    let other = Uuid::new_v4();
    let origin = "https://app.test";
    let team = "https://team.localhost";
    let projects = [p, other]
        .into_iter()
        .map(|id| {
            (
                id,
                ProjectConfig {
                    name: "Test".into(),
                    origin: origin.into(),
                },
            )
        })
        .collect();
    let mut store = Store::connect(
        &dir.path().join("db"),
        projects,
        Secrets::new(&[8; 32]).unwrap(),
    )
    .await
    .unwrap();
    Arc::get_mut(&mut store).unwrap().team_origin = team.into();
    let owner = Visitor {
        project: p,
        email: "owner@example.org".into(),
    };
    let SubmitResult::Accepted(id) = store
        .submit(Submission::new(&owner, "draft", "Private original").unwrap())
        .await
        .unwrap()
    else {
        panic!()
    };
    let owner_token = secrets::token();
    let reader = secrets::token();
    let outsider = secrets::token();
    let staff = secrets::token();
    let staff_email = format!("{p}@example.org");
    sqlx::query("INSERT INTO members VALUES($1,$2,$3)")
        .bind(p)
        .bind(&staff_email)
        .bind(1_i64)
        .execute(&store.db)
        .await
        .unwrap();
    for (token, project, host, email) in [
        (&owner_token, Some(p), origin, owner.email.as_str()),
        (&reader, Some(p), origin, "reader@example.org"),
        (&outsider, Some(other), origin, owner.email.as_str()),
        (&staff, None, team, staff_email.as_str()),
    ] {
        sqlx::query("INSERT INTO sessions VALUES($1,$2,$3,$4,$5)")
            .bind(secrets::hash(token))
            .bind(project)
            .bind(host)
            .bind(email)
            .bind(now() + 600)
            .execute(&store.db)
            .await
            .unwrap();
    }
    let app = crate::http::router(store);
    let request = async |method: &str, path: String, token: &str, body: Value| {
        let mut req = Request::builder()
            .method(method)
            .uri(&path)
            .header("host", "team.localhost")
            .header("content-type", "application/json");
        req = if path.starts_with("/team/") {
            req.header("origin", team)
                .header("cookie", format!("hintstitch_team={token}"))
        } else {
            req.header("origin", origin)
                .header("authorization", format!("Bearer {token}"))
        };
        let res = app
            .clone()
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = res.status().as_u16();
        let bytes = to_bytes(res.into_body(), 65536).await.unwrap();
        (
            status,
            serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
        )
    };
    let base = format!("/feedback/v1/projects/{p}");
    let admin = format!("/team/api/projects/{p}/reports/{id}");
    let board = format!("{base}/board");
    let empty = (200, json!([]));
    assert_eq!(
        request("GET", board.clone(), &reader, Value::Null).await,
        empty
    );
    assert_eq!(
        request("GET", format!("{base}/history"), &reader, Value::Null).await,
        empty
    );
    let (status, items) =
        request("GET", format!("{base}/history"), &owner_token, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(items[0]["id"], id);
    assert_eq!(items[0]["summary"], "Private original");
    assert_eq!(
        request(
            "GET",
            format!("{base}/history?page=1"),
            &owner_token,
            Value::Null
        )
        .await,
        empty
    );
    for suffix in ["", "/image", "/files/example", "/messages"] {
        assert_eq!(
            request(
                if suffix == "/messages" { "POST" } else { "GET" },
                format!("{base}/history/{id}{suffix}"),
                &reader,
                Value::Null
            )
            .await
            .0,
            404
        );
    }
    assert_eq!(
        request(
            "GET",
            format!("{base}/history/{id}"),
            &owner_token,
            Value::Null
        )
        .await
        .0,
        200
    );
    for title in ["First title", "Updated title"] {
        assert_eq!(
            request(
                "PUT",
                format!("{admin}/board"),
                &staff,
                json!({"title":title,"summary":"Reviewed text"})
            )
            .await
            .0,
            204
        );
        assert_eq!(
            request("GET", board.clone(), &reader, Value::Null).await,
            (
                200,
                json!([{"title":title,"summary":"Reviewed text","status":"Open"}])
            )
        );
    }
    assert_eq!(
        request("PATCH", admin.clone(), &staff, json!({"status":"Resolved"}))
            .await
            .0,
        204
    );
    assert_eq!(
        request("GET", board.clone(), &owner_token, Value::Null)
            .await
            .1[0]["status"],
        "Resolved"
    );
    assert_eq!(
        request(
            "GET",
            format!("/feedback/v1/projects/{other}/board"),
            &outsider,
            Value::Null
        )
        .await,
        empty
    );
    assert_eq!(
        request("GET", board.clone(), &outsider, Value::Null)
            .await
            .0,
        401
    );
    assert_eq!(
        request("DELETE", format!("{admin}/board"), &staff, Value::Null)
            .await
            .0,
        204
    );
    assert_eq!(request("GET", board, &reader, Value::Null).await, empty);
}
