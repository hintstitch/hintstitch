use super::*;

async fn upload(
    app: &Router,
    path: &str,
    credential: &str,
    fields: &[(&str, &str)],
    name: &str,
    content: &str,
) -> axum::response::Response {
    let mut body = String::new();
    for (field, value) in fields {
        body.push_str(&format!(
            "--boundary\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
        ));
    }
    body.push_str(&format!("--boundary\r\nContent-Disposition: form-data; name=\"attachments\"; filename=\"{name}\"\r\n\r\n{content}\r\n--boundary--\r\n"));
    let mut req = Request::post(path)
        .header("host", "team.localhost")
        .header("content-type", "multipart/form-data; boundary=boundary");
    if path.starts_with("/feedback/v1/") {
        req = req
            .header("authorization", format!("Bearer {credential}"))
            .header("origin", "https://app.test")
            .header("idempotency-key", "stable");
    } else {
        req = req
            .header("cookie", credential)
            .header("origin", "https://team.localhost");
    }
    app.clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn file_only_report_and_human_replies_survive_retry_and_restore() {
    let dir = tempdir().unwrap();
    let store = open(&dir.path().join("live")).await;
    crate::workspace::bootstrap(&store, "staff@app.test")
        .await
        .unwrap();
    for (token, p, origin) in [
        ("visitor", Some(PROJECT_A), "https://app.test"),
        ("team", None, "https://team.localhost"),
    ] {
        sqlx::query("INSERT INTO sessions VALUES($1,$2,$3,'staff@app.test',$4)")
            .bind(crate::secrets::hash(token))
            .bind(p)
            .bind(origin)
            .bind(crate::store::now() + 300)
            .execute(&store.db)
            .await
            .unwrap();
    }
    let app = router(store.clone());
    let path = format!("/feedback/v1/projects/{PROJECT_A}/feedback");
    let submit = || {
        upload(
            &app,
            &path,
            "visitor",
            &[("comment", "")],
            "sample.csv",
            "x,y",
        )
    };
    let (a, b) = tokio::join!(submit(), submit());
    assert_eq!((a.status().as_u16(), b.status().as_u16()), (201, 201));
    assert_eq!(
        upload(
            &app,
            &path,
            "visitor",
            &[("comment", "")],
            "renamed.csv",
            "x,y"
        )
        .await
        .status(),
        409
    );
    let id: String = sqlx::query_scalar("SELECT id FROM reports")
        .fetch_one(&store.db)
        .await
        .unwrap();
    let root = format!("/team/api/projects/{PROJECT_A}/reports/{id}");
    let team = "hintstitch_team=team";
    let team_path = format!("{root}/messages");
    let reply = || {
        upload(
            &app,
            &team_path,
            team,
            &[("draft", "teamdraft"), ("body", "Please send an example.")],
            "columns.txt",
            "columns",
        )
    };
    assert_eq!(reply().await.status(), 204);
    assert_eq!(reply().await.status(), 204);
    let history = format!("/feedback/v1/projects/{PROJECT_A}/history/{id}");
    let messages_path = format!("{history}/messages");
    let visitor_reply = || {
        upload(
            &app,
            &messages_path,
            "visitor",
            &[("draft", "historyreply")],
            "more.csv",
            "x,y",
        )
    };
    assert_eq!(visitor_reply().await.status(), 204);
    assert_eq!(visitor_reply().await.status(), 204);
    let (status, _, detail) = request(&app, &history, None, "visitor", "app.test").await;
    assert_eq!(status, 200);
    let detail: Value = serde_json::from_str(&detail).unwrap();
    let file = detail["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "more.csv")
        .unwrap();
    let file_path = format!("{history}/files/{}", file["id"].as_str().unwrap());
    assert_eq!(
        request(&app, &file_path, None, "visitor", "app.test")
            .await
            .2,
        "x,y"
    );
    let private = format!("/feedback/reports/{id}");
    sqlx::query("UPDATE reports SET link_digest=$1 WHERE id=$2")
        .bind(crate::secrets::hash("private"))
        .bind(&id)
        .execute(&store.db)
        .await
        .unwrap();
    let cookie = "hintstitch_report=private";
    let (_, _, html) = request(&app, &private, None, cookie, "team.localhost").await;
    let value = |key: &str| {
        html.split_once(&format!("name={key} value='"))
            .unwrap()
            .1
            .split_once('\'')
            .unwrap()
            .0
    };
    let fields = [
        ("draft", value("draft")),
        ("signature", value("signature")),
        ("body", ""),
    ];
    assert_eq!(
        upload(&app, &private, cookie, &fields, "example.csv", "1,2")
            .await
            .status(),
        303
    );
    assert_eq!(
        upload(&app, &private, cookie, &fields, "example.csv", "3,4")
            .await
            .status(),
        409
    );
    let (_, _, json) = request(&app, &root, None, team, "team.localhost").await;
    let detail: Value = serde_json::from_str(&json).unwrap();
    let files = detail["attachments"].as_array().unwrap();
    assert_eq!(files.len(), 4);
    let file = files.iter().find(|f| f["name"] == "example.csv").unwrap();
    assert!(
        detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == file["message"] && m["kind"] == "Visitor")
    );
    let suffix = format!("/files/{}", file["id"].as_str().unwrap());
    for (base, access) in [(&private, cookie), (&root, team)] {
        let url = format!("{base}{suffix}");
        assert_ne!(request(&app, &url, None, "", "team.localhost").await.0, 200);
        let (status, headers, body) = request(&app, &url, None, access, "team.localhost").await;
        assert_eq!(status, 200);
        assert_eq!(headers["content-type"], "text/csv");
        assert_eq!(body, "1,2");
    }
    // Fill the budget through metadata so the test need not allocate a GiB.
    sqlx::query("UPDATE feedback_files SET size = 1073741824-17 WHERE name='sample.csv'")
        .execute(&store.db)
        .await
        .unwrap();
    let first_draft = [("draft", "budget-a"), ("body", "")];
    let other_draft = [("draft", "budget-b"), ("body", "")];
    let (a, b) = tokio::join!(
        upload(&app, &team_path, team, &first_draft, "a.txt", "four"),
        upload(&app, &team_path, team, &other_draft, "b.txt", "four")
    );
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [204, 429]);
    assert_eq!(reply().await.status(), 204);
    let restored = dir.path().join("restore");
    sqlx::query("VACUUM INTO ?")
        .bind(restored.to_str().unwrap())
        .execute(&store.db)
        .await
        .unwrap();
    let app = router(open(&restored).await);
    assert_eq!(
        request(
            &app,
            &format!("{private}{suffix}"),
            None,
            cookie,
            "team.localhost"
        )
        .await
        .2,
        "1,2"
    );
}
