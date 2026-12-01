use super::*;
use crate::secrets;
use axum::http::header;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    let bytes = to_bytes(body, 1024 * 1024).await.unwrap();
    (
        parts.status,
        parts.headers,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}
async fn rpc(app: &Router, token: &str, method: &str, params: Value) -> Value {
    let (status, _, v) = send(
        app,
        Request::post("/mcp")
            .header("host", "team.localhost")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200);
    v["result"].clone()
}
async fn tool(app: &Router, token: &str, name: &str, args: Value) -> Value {
    rpc(
        app,
        token,
        "tools/call",
        json!({"name":name,"arguments":args}),
    )
    .await
}
fn read(result: Value) -> Value {
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}
async fn authorize_member(app: &Router, s: &Store, member: &str) -> String {
    let host = "team.localhost";
    let (_, _, challenge) = request(
        app,
        "/team/api/challenges",
        Some(json!({"email":member})),
        "",
        host,
    )
    .await;
    let challenge: Value = serde_json::from_str(&challenge).unwrap();
    let code = code_from_mail(s, &Inbox::default()).await;
    let (status, h, _) = request(
        app,
        "/team/api/sessions",
        Some(json!({"challengeId":challenge["challengeId"],"code":code})),
        "",
        host,
    )
    .await;
    assert_eq!(status, 204);
    let cookie = h[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let verifier = secrets::token();
    let redirect = "http://127.0.0.1:4321/callback";
    let resource = format!("{}/mcp", s.team_origin);
    let (status, _, registered) = request(
        app,
        "/oauth/register",
        Some(json!({"redirect_uris":[redirect],"token_endpoint_auth_method":"none"})),
        "",
        host,
    )
    .await;
    assert_eq!(status, 201);
    let registered: Value = serde_json::from_str(&registered).unwrap();
    let client = registered["client_id"].as_str().unwrap();
    let params = json!({"client_id":client,"redirect_uri":redirect,"scope":"reports:read","resource":resource,"response_type":"code","state":"one","code_challenge_method":"S256","code_challenge":URL_SAFE_NO_PAD.encode(secrets::hash(&verifier)),"allow":true});
    let endpoint = "/team/api/oauth/authorize";
    assert_eq!(
        request(app, endpoint, Some(params.clone()), "", host)
            .await
            .0,
        401
    );
    for (key, value) in [
        ("redirect_uri", "https://outside.example/callback"),
        ("redirect_uri", "http://127.0.0.1:5432/callback"),
        ("scope", "reports:write"),
        ("resource", "https://other.example/mcp"),
    ] {
        let mut invalid = params.clone();
        invalid[key] = json!(value);
        assert_eq!(
            request(app, endpoint, Some(invalid), cookie, host).await.0,
            400
        );
    }
    let (status, _, body) = request(app, endpoint, Some(params), cookie, host).await;
    assert_eq!(status, 200);
    let body: Value = serde_json::from_str(&body).unwrap();
    let target = url::Url::parse(body["redirect"].as_str().unwrap()).unwrap();
    let values: BTreeMap<_, _> = target.query_pairs().into_owned().collect();
    assert_eq!(values["state"], "one");
    assert_eq!(values["iss"], s.team_origin);
    let exchange = |pkce: &str| {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("code", &values["code"])
            .append_pair("client_id", client)
            .append_pair("grant_type", "authorization_code")
            .append_pair("resource", &resource)
            .append_pair("redirect_uri", redirect)
            .append_pair("code_verifier", pkce)
            .finish();
        send(
            app,
            Request::post("/oauth/token")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
    };
    assert_eq!(exchange(&secrets::token()).await.0, 400);
    let (status, _, body) = exchange(&verifier).await;
    assert_eq!(status, 200);
    assert_eq!(exchange(&verifier).await.0, 400);
    body["access_token"].as_str().unwrap().into()
}
#[tokio::test]
async fn finalized_reports_require_current_project_membership() {
    let dir = tempdir().unwrap();
    let s = open(&dir.path().join("plugin.db")).await;
    let app = router(s.clone());
    for (p, email) in [
        (super::PROJECT_A, "a@test.org"),
        (super::PROJECT_B, "b@test.org"),
    ] {
        sqlx::query("INSERT INTO members VALUES(?,?,0)")
            .bind(p)
            .bind(email)
            .execute(&s.db)
            .await
            .unwrap();
    }
    for (id, p, finalized) in [
        ("one", super::PROJECT_A, true),
        ("two", super::PROJECT_B, true),
        ("draft", super::PROJECT_A, false),
    ] {
        sqlx::query("INSERT INTO reports(id,project,email,submission_key,comment,created,link_digest,link_expires) VALUES(?,?,'visitor@test.org',?,?,0,?,0)").bind(id).bind(p).bind(id).bind(id).bind(secrets::hash(id)).execute(&s.db).await.unwrap();
        sqlx::query("INSERT INTO attachments VALUES(?,?)")
            .bind(id)
            .bind(id.as_bytes())
            .execute(&s.db)
            .await
            .unwrap();
        for kind in ["AI", "Visitor", "Handoff"] {
            if kind == "Handoff" && !finalized {
                continue;
            }
            sqlx::query("INSERT INTO messages(report,kind,author,body,created,draft) VALUES(?,?,'test',?,0,'message')").bind(id).bind(kind).bind(format!("{id}-{kind}")).execute(&s.db).await.unwrap();
        }
    }
    for (member, own, other) in [("a@test.org", "one", "two"), ("b@test.org", "two", "one")] {
        let token = authorize_member(&app, &s, member).await;
        let initialized = rpc(
            &app,
            &token,
            "initialize",
            json!({"protocolVersion":"2025-06-18"}),
        )
        .await;
        assert_eq!(initialized["protocolVersion"], "2025-06-18");
        assert_eq!(
            rpc(&app, &token, "tools/list", json!({})).await["tools"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let list = read(tool(&app, &token, "list_reports", json!({})).await);
        assert_eq!(list["reports"].as_array().unwrap().len(), 1);
        assert_eq!(list["reports"][0]["report_id"], own);
        let args = json!({"report_id":own});
        let detail = read(tool(&app, &token, "get_report", args.clone()).await);
        assert_eq!(detail["conversation"][0]["text"], format!("{own}-AI"));
        assert_eq!(detail["conversation"][1]["text"], format!("{own}-Visitor"));
        assert_eq!(detail["conversation"][2]["role"], "Handoff");
        let image = tool(&app, &token, "get_screenshot", args.clone()).await;
        assert_eq!(
            image["content"][0]["data"],
            base64::engine::general_purpose::STANDARD.encode(own)
        );
        for name in ["get_report", "get_screenshot"] {
            let missing = tool(&app, &token, name, json!({"report_id":"absent"})).await;
            assert_eq!(missing["isError"], true);
            for hidden in [other, "draft"] {
                assert_eq!(
                    tool(&app, &token, name, json!({"report_id":hidden})).await,
                    missing
                );
            }
        }
        sqlx::query("DELETE FROM members WHERE email=?")
            .bind(member)
            .execute(&s.db)
            .await
            .unwrap();
        assert_eq!(
            read(tool(&app, &token, "list_reports", json!({})).await)["reports"],
            json!([])
        );
        for name in ["get_report", "get_screenshot"] {
            assert_eq!(
                tool(&app, &token, name, args.clone()).await["isError"],
                true
            );
        }
    }
    let (status, h, _) = send(
        &app,
        Request::post("/mcp")
            .header("host", "team.localhost")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(status, 401);
    assert!(
        h[header::WWW_AUTHENTICATE]
            .to_str()
            .unwrap()
            .contains("/.well-known/oauth-protected-resource/mcp")
    );
}
