use super::*;
use crate::{config::ProjectConfig, http::router, secrets::Secrets};
use axum::{
    body::{Body, Bytes, to_bytes},
    http::{Method, Request},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use hintstitch_core::{Submission, SubmitResult, Visitor};
use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use std::collections::BTreeMap;
use tokio::sync::{Notify, mpsc};
use tokio_stream::{StreamExt, wrappers::ReceiverStream};
use tower::ServiceExt;

const REPO: &str = "https://github.com/example/app";
struct Fixture {
    _dir: tempfile::TempDir,
    store: Db,
    project: Uuid,
    admin: String,
}
impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let project = Uuid::new_v4();
        let projects = BTreeMap::from([(
            project,
            ProjectConfig {
                name: "Source lifetime".into(),
                origin: "https://app.example.org".into(),
            },
        )]);
        let store = Store::connect(
            &dir.path().join("db"),
            projects,
            Secrets::new(&[8; 32]).unwrap(),
        )
        .await
        .unwrap();
        crate::workspace::bootstrap(&store, "admin@example.org")
            .await
            .unwrap();
        let admin = secrets::token();
        sqlx::query("INSERT INTO sessions VALUES($1,NULL,$2,$3,$4)")
            .bind(secrets::hash(&admin))
            .bind(&store.team_origin)
            .bind("admin@example.org")
            .bind(now() + 600)
            .execute(&store.db)
            .await
            .unwrap();
        Self {
            _dir: dir,
            store,
            project,
            admin,
        }
    }
    async fn connection(&self, method: Method) -> String {
        let request = Request::builder()
            .method(method.clone())
            .uri(format!("/team/api/projects/{}/build-source", self.project))
            .header("host", self.store.team_origin.split_once("://").unwrap().1)
            .header("origin", &self.store.team_origin)
            .header("cookie", format!("hintstitch_team={}", self.admin))
            .header("content-type", "application/json")
            .body(Body::from(json!({"repository":REPO}).to_string()))
            .unwrap();
        let res = router(self.store.clone()).oneshot(request).await.unwrap();
        assert!(res.status().is_success(), "{}", res.status());
        if method == Method::DELETE {
            return String::new();
        }
        let bytes = to_bytes(res.into_body(), 4096).await.unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["token"]
            .as_str()
            .unwrap()
            .into()
    }
    async fn upload(&self, token: &str, key: &str, body: Body) -> StatusCode {
        let request = Request::put(format!("/ci/v1/projects/{}/builds/{key}", self.project))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        router(self.store.clone())
            .oneshot(request)
            .await
            .unwrap()
            .status()
    }
    async fn report(&self, build: Option<&str>) -> String {
        let visitor = Visitor {
            project: self.project,
            email: "source@example.org".into(),
        };
        let key = secrets::token();
        let input = Submission::new(&visitor, &key, "Feedback").unwrap();
        let SubmitResult::Accepted(id) = self
            .store
            .submit_build(input, "/", None, None, build)
            .await
            .unwrap()
        else {
            panic!("expected report")
        };
        id
    }
}
fn snapshot(label: &str) -> String {
    fn oid(kind: &str, raw: &[u8]) -> String {
        let data = [format!("{kind} {}\0", raw.len()).as_bytes(), raw].concat();
        digest(&SHA1_FOR_LEGACY_USE_ONLY, &data)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    let tree = oid("tree", b"");
    let data = format!("tree {tree}\n\n{label}");
    let commit = oid("commit", data.as_bytes());
    json!({"repository":REPO,"commit":commit,"objects":{(tree):"",(commit):STANDARD.encode(data)}})
        .to_string()
}

// The first poll occurs after upload authentication. Hold the remaining body
// until the competing request has completed, without relying on scheduler timing.
fn delayed() -> (
    Body,
    Arc<Notify>,
    mpsc::Sender<Result<Bytes, std::io::Error>>,
) {
    let started = Arc::new(Notify::new());
    let signal = started.clone();
    let (sender, receiver) = mpsc::channel(1);
    let stream = tokio_stream::once(())
        .map(move |()| {
            signal.notify_one();
            Ok(Bytes::new())
        })
        .chain(ReceiverStream::new(receiver));
    (Body::from_stream(stream), started, sender)
}
#[tokio::test]
async fn overlapping_uploads_preserve_build_identity_across_reconnect() {
    let f = Fixture::new().await;
    let token = f.connection(Method::POST).await;
    let a = snapshot("A");
    let b = snapshot("B");
    let (body, started, release) = delayed();
    let first = f.upload(&token, "shared", body);
    let compete = async {
        started.notified().await;
        assert_eq!(f.upload(&token, "shared", Body::from(b.clone())).await, 201);
        release.send(Ok(Bytes::from(a.clone()))).await.unwrap();
        drop(release);
    };
    let (status, ()) = tokio::join!(first, compete);
    assert_eq!(status, 409);
    assert_eq!(f.upload(&token, "shared", Body::from(b.clone())).await, 204);
    sqlx::query("UPDATE source_builds SET created=$1 WHERE project=$2")
        .bind(now() - RETENTION)
        .bind(f.project)
        .execute(&f.store.db)
        .await
        .unwrap();
    assert_eq!(f.upload(&token, "shared", Body::from(b)).await, 410);
    let (body, started, release) = delayed();
    let stale = f.upload(&token, "stale", body);
    let reconnect = async {
        started.notified().await;
        f.connection(Method::DELETE).await;
        let fresh = f.connection(Method::POST).await;
        assert_eq!(f.upload(&fresh, "shared", Body::from(a.clone())).await, 409);
        release.send(Ok(Bytes::from(a.clone()))).await.unwrap();
        drop(release);
        fresh
    };
    let (status, fresh) = tokio::join!(stale, reconnect);
    assert_eq!(status, 401);
    assert_eq!(f.upload(&fresh, "stale", Body::from(a)).await, 201);
    let report = f.report(Some("shared")).await;
    assert!(
        pinned(&f.store, f.project, &report)
            .await
            .ok()
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn disconnect_drains_dispatch_and_rejects_buffered_source() {
    let f = Fixture::new().await;
    let token = f.connection(Method::POST).await;
    assert_eq!(
        f.upload(&token, "build", Body::from(snapshot("A"))).await,
        201
    );
    let report = f.report(Some("build")).await;
    let unkeyed = f.report(None).await;
    let build = pinned(&f.store, f.project, &report)
        .await
        .ok()
        .unwrap()
        .unwrap();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (signal, gate) = (entered.clone(), release.clone());
    let provider = Router::new().route(
        "/",
        post(move || {
            let signal = signal.clone();
            let gate = gate.clone();
            async move {
                signal.notify_one();
                gate.notified().await;
                "ok"
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let service = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let send = || {
        dispatch(
            &f.store,
            f.project,
            &report,
            &build,
            f.store.ai_client.post(&url).body("source"),
        )
    };
    let revoke = async {
        entered.notified().await;
        let delete = f.connection(Method::DELETE);
        tokio::pin!(delete);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), &mut delete)
                .await
                .is_err()
        );
        release.notify_one();
        delete.await
    };
    let (res, _) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(send(), revoke)
    })
    .await
    .unwrap();
    assert!(res.is_ok());
    assert!(matches!(send().await, Err(Error(StatusCode::NOT_FOUND, _))));
    let build_mode: bool = sqlx::query_scalar("SELECT build_source_mode FROM reports WHERE id=$1")
        .bind(unkeyed)
        .fetch_one(&f.store.db)
        .await
        .unwrap();
    assert!(build_mode);
    service.abort();
}

// Hold the same unique key that publication inserts just after validating the
// connection for the second time. This places the uploader inside its write
// transaction and exercises the PostgreSQL row lock against a real DELETE.
#[cfg(feature = "postgres")]
#[tokio::test]
async fn postgres_disconnect_waits_for_an_authenticated_upload() {
    let f = Arc::new(Fixture::new().await);
    let token = f.connection(Method::POST).await;
    let mut blocker = f.store.db.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    sqlx::query("INSERT INTO reserved_build_keys(project,build_key) VALUES($1,'blocked')")
        .bind(f.project)
        .execute(&mut *blocker)
        .await
        .unwrap();
    let uploader = f.clone();
    let upload = tokio::spawn(async move {
        uploader
            .upload(&token, "blocked", Body::from(snapshot("A")))
            .await
    });
    let wait_for = |pid: i32, statement: &'static str| {
        let pool = f.store.db.clone();
        async move {
            tokio::time::timeout(std::time::Duration::from_secs(8),async {
                loop {
                    let blocked:Option<i32>=sqlx::query_scalar("SELECT pid FROM pg_stat_activity WHERE query LIKE $2 AND $1=ANY(pg_blocking_pids(pid)) LIMIT 1").bind(pid).bind(statement).fetch_optional(&pool).await.unwrap();
                    if let Some(pid)=blocked{return pid}
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            }).await.unwrap()
        }
    };
    let writer_pid = wait_for(pid, "INSERT INTO reserved_build_keys%").await;
    let admin = f.clone();
    let disconnect = tokio::spawn(async move { admin.connection(Method::DELETE).await });
    wait_for(writer_pid, "DELETE FROM source_connections%").await;
    blocker.rollback().await.unwrap();
    assert_eq!(upload.await.unwrap(), 201);
    disconnect.await.unwrap();
    let fresh = f.connection(Method::POST).await;
    assert_eq!(
        f.upload(&fresh, "blocked", Body::from(snapshot("B"))).await,
        409
    );
}
