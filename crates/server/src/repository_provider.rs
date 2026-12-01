//! Bounded reads of explicitly selected files from supported repository hosts.

use crate::{
    http::{Error, INVALID},
    repositories::File,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{
    Client, ClientBuilder, Method, RequestBuilder, Response, StatusCode, Url,
    header::{ACCEPT, AUTHORIZATION, HeaderValue},
};
use serde::Deserialize;
use std::{sync::LazyLock, time::Duration};

const MAX_FILE_BYTES: usize = 8 * 1024;
const MAX_GITHUB_RESPONSE_BYTES: usize = 24 * 1024;
const UNAVAILABLE: Error = Error(StatusCode::BAD_GATEWAY, "repository_unavailable");
const INVALID_FILE: Error = Error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_repository_file");

static CLIENT: LazyLock<Result<Client, reqwest::Error>> =
    LazyLock::new(|| client_builder().https_only(true).build());

fn client_builder() -> ClientBuilder {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(6))
        .user_agent(concat!("Hintstitch/", env!("CARGO_PKG_VERSION")))
}

#[derive(Clone, Copy)]
enum Provider {
    GitHub,
    GitLab,
}

impl Provider {
    fn host(self) -> &'static str {
        match self {
            Self::GitHub => "github.com",
            Self::GitLab => "gitlab.com",
        }
    }

    fn api(self) -> Url {
        match self {
            Self::GitHub => "https://api.github.com/",
            Self::GitLab => "https://gitlab.com/",
        }
        .parse()
        .expect("repository provider URL is valid")
    }

    fn file_url(self, mut url: Url, repository: &str, reference: Option<&str>, file: &str) -> Url {
        {
            let mut path = url
                .path_segments_mut()
                .expect("repository provider URL supports paths");
            match self {
                Self::GitHub => {
                    path.push("repos");
                    path.extend(repository.split('/'));
                    path.push("contents");
                    path.extend(file.split('/'));
                }
                Self::GitLab => {
                    path.extend([
                        "api",
                        "v4",
                        "projects",
                        repository,
                        "repository",
                        "files",
                        file,
                        "raw",
                    ]);
                }
            }
        }
        if let Some(reference) = reference.or(match self {
            Self::GitHub => None,
            Self::GitLab => Some("HEAD"),
        }) {
            url.query_pairs_mut().append_pair("ref", reference);
        }
        url
    }

    fn request(
        self,
        client: &Client,
        method: Method,
        url: Url,
        token: Option<&str>,
    ) -> Result<RequestBuilder, Error> {
        let request = client.request(method, url);
        let mut request = match self {
            Self::GitHub => request.header("x-github-api-version", "2026-03-10"),
            Self::GitLab => request,
        };
        if let Some(token) = token {
            let (name, value) = match self {
                Self::GitHub => (
                    AUTHORIZATION,
                    HeaderValue::from_str(&format!("Bearer {token}")),
                ),
                Self::GitLab => (
                    reqwest::header::HeaderName::from_static("private-token"),
                    HeaderValue::from_str(token),
                ),
            };
            let mut value = value.map_err(|_| INVALID)?;
            value.set_sensitive(true);
            request = request.header(name, value);
        }
        Ok(request)
    }
}

fn parse_repository(value: &str) -> Result<(Provider, &str), Error> {
    let (host, path) = value
        .trim()
        .strip_prefix("https://")
        .and_then(|value| value.split_once('/'))
        .ok_or(INVALID)?;
    let provider = if host.eq_ignore_ascii_case("github.com") {
        Provider::GitHub
    } else if host.eq_ignore_ascii_case("gitlab.com") {
        Provider::GitLab
    } else {
        return Err(INVALID);
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let count = path.split('/').count();
    if path.len() > 512
        || path.ends_with(".git")
        || count < 2
        || matches!(provider, Provider::GitHub) && count != 2
        || !path.split('/').all(|segment| {
            !matches!(segment, "" | "." | ".." | "-")
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        })
    {
        return Err(INVALID);
    }
    Ok((provider, path))
}

pub(crate) fn repository_url(value: &str) -> Result<String, Error> {
    let (provider, path) = parse_repository(value)?;
    Ok(format!("https://{}/{path}", provider.host()))
}

fn valid_ref(reference: &str) -> bool {
    !reference.is_empty()
        && reference.len() <= 255
        && !reference.starts_with('-')
        && !reference.ends_with('.')
        && !reference.contains("..")
        && !reference.contains("@{")
        && reference != "@"
        && !reference
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || "~^:?*[\\".contains(ch))
        && reference.split('/').all(|segment| {
            !segment.is_empty() && !segment.starts_with('.') && !segment.ends_with(".lock")
        })
}

fn valid_file_path(path: &str) -> bool {
    path.len() <= 512
        && !path.chars().any(|ch| ch.is_control() || ch == '\\')
        && path
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."))
}

fn validate_fetch(
    url: &str,
    reference: Option<&str>,
    paths: &[String],
    token: Option<&str>,
) -> Result<(), Error> {
    if reference.is_some_and(|reference| !valid_ref(reference))
        || !(1..=3).contains(&paths.len())
        || paths
            .iter()
            .enumerate()
            .any(|(i, path)| !valid_file_path(path) || paths[..i].contains(path))
        || token.is_some_and(|token| {
            token.is_empty()
                || token.len() > 1024
                || !token.bytes().all(|byte| byte.is_ascii_graphic())
                || url.contains(token)
                || reference.is_some_and(|reference| reference.contains(token))
                || paths.iter().any(|path| path.contains(token))
        })
    {
        return Err(INVALID);
    }
    Ok(())
}

pub(crate) async fn fetch(
    url: &str,
    reference: Option<&str>,
    paths: &[String],
    token: Option<&str>,
) -> Result<Vec<File>, Error> {
    let (provider, repository) = parse_repository(url)?;
    validate_fetch(url, reference, paths, token)?;
    let client = CLIENT.as_ref().map_err(|_| UNAVAILABLE)?;
    tokio::time::timeout(
        Duration::from_secs(12),
        fetch_files(
            provider,
            client,
            provider.api(),
            repository,
            reference,
            paths,
            token,
        ),
    )
    .await
    .map_err(|_| UNAVAILABLE)?
}

async fn fetch_files(
    provider: Provider,
    client: &Client,
    base: Url,
    repository: &str,
    reference: Option<&str>,
    paths: &[String],
    token: Option<&str>,
) -> Result<Vec<File>, Error> {
    let commit = if let [first, _, ..] = paths {
        Some(
            resolve_commit(
                provider,
                client,
                base.clone(),
                repository,
                reference,
                first,
                token,
            )
            .await?,
        )
    } else {
        None
    };
    let reference = commit.as_deref().or(reference);
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let url = provider.file_url(base.clone(), repository, reference, path);
        let text = fetch_file(provider, client, url, token).await?;
        files.push(File {
            path: path.clone(),
            text,
        });
    }
    Ok(files)
}

async fn resolve_commit(
    provider: Provider,
    client: &Client,
    mut base: Url,
    repository: &str,
    reference: Option<&str>,
    first_path: &str,
    token: Option<&str>,
) -> Result<String, Error> {
    let commit = match provider {
        Provider::GitHub => {
            base.path_segments_mut()
                .expect("repository provider URL supports paths")
                .push("repos")
                .extend(repository.split('/'))
                .push("commits")
                .push(reference.unwrap_or("HEAD"));
            let request = provider
                .request(client, Method::GET, base, token)?
                .header(ACCEPT, "application/vnd.github.sha");
            let bytes = read_bounded(send(request).await?, 64).await?;
            String::from_utf8(bytes).map_err(|_| UNAVAILABLE)?
        }
        Provider::GitLab => {
            // The file metadata uses the same read_repository scope as the content endpoint.
            let mut url = provider.file_url(base, repository, reference, first_path);
            url.path_segments_mut()
                .expect("repository provider URL supports paths")
                .pop(); // Remove /raw to request file metadata.
            send(provider.request(client, Method::HEAD, url, token)?)
                .await?
                .headers()
                .get("x-gitlab-commit-id")
                .and_then(|value| value.to_str().ok())
                .ok_or(UNAVAILABLE)?
                .to_owned()
        }
    };
    let commit = commit.trim();
    if commit.len() != 40 || !commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(UNAVAILABLE);
    }
    Ok(commit.to_owned())
}

#[derive(Deserialize)]
struct GitHubFile {
    #[serde(rename = "type")]
    kind: String,
    size: usize,
    encoding: String,
    content: String,
}

async fn fetch_file(
    provider: Provider,
    client: &Client,
    url: Url,
    token: Option<&str>,
) -> Result<String, Error> {
    let mut request = provider.request(client, Method::GET, url, token)?;
    if matches!(provider, Provider::GitHub) {
        request = request.header(ACCEPT, "application/vnd.github+json");
    }
    let response = send(request).await?;
    let bytes = match provider {
        Provider::GitHub => {
            let body = read_bounded(response, MAX_GITHUB_RESPONSE_BYTES).await?;
            let file: GitHubFile = serde_json::from_slice(&body).map_err(|_| INVALID_FILE)?;
            if file.kind != "file" || file.encoding != "base64" || file.size > MAX_FILE_BYTES {
                return Err(INVALID_FILE);
            }
            let encoded: Vec<_> = file
                .content
                .bytes()
                .filter(|byte| !matches!(*byte, b'\r' | b'\n'))
                .collect();
            let bytes = STANDARD.decode(encoded).map_err(|_| INVALID_FILE)?;
            if bytes.len() != file.size {
                return Err(INVALID_FILE);
            }
            bytes
        }
        Provider::GitLab => read_bounded(response, MAX_FILE_BYTES).await?,
    };
    let text = String::from_utf8(bytes).map_err(|_| INVALID_FILE)?;
    if text.contains('\0') || token.is_some_and(|token| text.contains(token)) {
        return Err(INVALID_FILE);
    }
    Ok(text)
}

async fn send(request: RequestBuilder) -> Result<Response, Error> {
    let response = request.send().await.map_err(|_| UNAVAILABLE)?;
    if response.status() != StatusCode::OK {
        return Err(UNAVAILABLE);
    }
    Ok(response)
}

async fn read_bounded(mut response: Response, max_bytes: usize) -> Result<Vec<u8>, Error> {
    if response
        .content_length()
        .is_some_and(|bytes| bytes > max_bytes as u64)
    {
        return Err(INVALID_FILE);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if chunk.len() > max_bytes - body.len() {
            return Err(INVALID_FILE);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(all(test, not(feature = "postgres")))]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::Body,
        extract::OriginalUri,
        http::{HeaderMap, header::LOCATION},
        routing::get,
    };
    use serde_json::json;

    #[test]
    fn canonicalizes_repository_roots_and_rejects_non_repository_urls() {
        assert_eq!(
            repository_url(" https://GitHub.com/owner/repo.git/ ").ok(),
            Some("https://github.com/owner/repo".to_owned())
        );
        assert_eq!(
            repository_url("https://gitlab.com/group/subgroup/repo").ok(),
            Some("https://gitlab.com/group/subgroup/repo".to_owned())
        );
        for invalid in [
            "http://github.com/owner/repo",
            "https://github.com.evil.example/owner/repo",
            "https://github.com:443/owner/repo",
            "https://user@github.com/owner/repo",
            "https://github.com/owner/repo?query",
            "https://github.com/owner/repo#fragment",
            "https://github.com/owner/repo/tree/main",
            "https://gitlab.com/group/../repo",
            "https://gitlab.com/group/repo/-/tree/main",
            "https://gitlab.com/group/%2E%2E/repo",
            "https://gitlab.com/group/repo.git.git",
        ] {
            assert!(repository_url(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn validates_selected_paths_refs_and_tokens() {
        let repository = "https://github.com/owner/repo";
        assert!(
            validate_fetch(
                repository,
                Some("release/v1"),
                &[
                    "src/feature files.ts".into(),
                    ".github/workflows/test.yml".into()
                ],
                Some("ghp_example_token"),
            )
            .is_ok()
        );
        for invalid in [
            "",
            "/src/lib.rs",
            "../README.md",
            "./README.md",
            "a//b",
            "a\\b",
            "a\0b",
        ] {
            assert!(validate_fetch(repository, None, &[invalid.into()], None).is_err());
        }
        for invalid in [
            "",
            "refs/../heads/main",
            "feature//branch",
            "with space",
            "ref@{1}",
        ] {
            assert!(
                validate_fetch(repository, Some(invalid), &["README.md".into()], None).is_err()
            );
        }
        assert!(validate_fetch(repository, None, &[], None).is_err());
        assert!(
            validate_fetch(
                repository,
                None,
                &["README.md".into(), "README.md".into()],
                None
            )
            .is_err()
        );
        assert!(
            validate_fetch(
                repository,
                None,
                &["a".into(), "b".into(), "c".into(), "d".into()],
                None
            )
            .is_err()
        );
        assert!(validate_fetch(repository, None, &["a".into()], Some("line\nbreak")).is_err());
        assert!(
            validate_fetch(
                repository,
                None,
                &["ghp_example_token".into()],
                Some("ghp_example_token")
            )
            .is_err()
        );
    }

    async fn serve(app: Router) -> (Url, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, task)
    }

    #[tokio::test]
    async fn requests_github_content_and_gitlab_raw_files() {
        const TOKEN: &str = "test_token_for_preview";
        const COMMIT: &str = "3d21ec53a331a6f037a91c368710b99387d012c1";
        let app = Router::new().route(
            "/{*path}",
            get(|OriginalUri(uri): OriginalUri, method: Method, headers: HeaderMap| async move {
                let pinned_ref = format!("ref={COMMIT}");
                let path = uri.path();
                if path.starts_with("/repos/") {
                    assert_eq!(method, Method::GET);
                    assert_eq!(headers[AUTHORIZATION], format!("Bearer {TOKEN}"));
                    assert!(!headers.contains_key("private-token"));
                    if path == "/repos/owner/repo/commits/feature%2Fpreview" {
                        assert_eq!(headers[ACCEPT], "application/vnd.github.sha");
                        assert_eq!(uri.query(), None);
                        return (HeaderMap::new(), COMMIT.to_owned());
                    }
                    assert!(matches!(path, "/repos/owner/repo/contents/src/code%20sample.rs" | "/repos/owner/repo/contents/README.md"));
                    assert_eq!(uri.query(), Some(pinned_ref.as_str()));
                    assert_eq!(headers[ACCEPT], "application/vnd.github+json");
                    return (HeaderMap::new(), json!({"type":"file", "size":5, "encoding":"base64", "content":"Y29k\nZQo="}).to_string());
                }

                let mut response_headers = HeaderMap::new();
                assert_eq!(headers["private-token"], TOKEN);
                assert!(!headers.contains_key(AUTHORIZATION));
                match (method, path) {
                    (Method::HEAD, "/api/v4/projects/group%2Fsub%2Frepo/repository/files/src%2Fcode%20sample.rs") => {
                        assert_eq!(uri.query(), Some("ref=HEAD"));
                        response_headers.insert("x-gitlab-commit-id", HeaderValue::from_static(COMMIT));
                    }
                    (Method::GET, "/api/v4/projects/group%2Fsub%2Frepo/repository/files/src%2Fcode%20sample.rs/raw"
                    | "/api/v4/projects/group%2Fsub%2Frepo/repository/files/README.md/raw") => {
                        assert_eq!(uri.query(), Some(pinned_ref.as_str()));
                    }
                    (method, path) => panic!("unexpected method and path: {method} {path}"),
                }
                (response_headers, "code\n".to_owned())
            }),
        );
        let (base, task) = serve(app).await;
        let client = client_builder().no_proxy().build().unwrap();
        let paths = ["src/code sample.rs".to_owned(), "README.md".to_owned()];
        for (provider, repository, reference) in [
            (Provider::GitHub, "owner/repo", Some("feature/preview")),
            (Provider::GitLab, "group/sub/repo", None),
        ] {
            let files = fetch_files(
                provider,
                &client,
                base.clone(),
                repository,
                reference,
                &paths,
                Some(TOKEN),
            )
            .await
            .ok()
            .unwrap();
            assert_eq!(files.len(), paths.len());
            for (file, path) in files.iter().zip(&paths) {
                assert_eq!(&file.path, path);
                assert_eq!(file.text, "code\n");
            }
        }
        task.abort();
    }

    #[tokio::test]
    async fn rejects_redirects_oversized_binary_or_credential_content() {
        let app = Router::new()
            .route("/empty", get(|| async { "" }))
            .route("/limit", get(|| async { "a".repeat(MAX_FILE_BYTES) }))
            .route(
                "/oversized",
                get(|| async {
                    Body::from_stream(tokio_stream::iter([
                        Ok::<_, std::io::Error>(vec![b'a'; MAX_FILE_BYTES]),
                        Ok(vec![b'b']),
                    ]))
                }),
            )
            .route("/binary", get(|| async { vec![0xff, 0x00] }))
            .route("/credential", get(|| async { "SECRET_TOKEN_VALUE" }))
            .route(
                "/redirect",
                get(|| async { (StatusCode::FOUND, [(LOCATION, "/empty")]) }),
            );
        let (base, task) = serve(app).await;
        let client = client_builder().no_proxy().build().unwrap();
        let fetch = |path| {
            fetch_file(
                Provider::GitLab,
                &client,
                base.join(path).unwrap(),
                Some("SECRET_TOKEN_VALUE"),
            )
        };
        assert_eq!(fetch("empty").await.ok().as_deref(), Some(""));
        assert_eq!(
            fetch("limit").await.ok().map(|text| text.len()),
            Some(MAX_FILE_BYTES)
        );
        for path in ["oversized", "binary", "credential"] {
            assert_eq!(
                fetch(path).await.err().map(|error| error.1),
                Some(INVALID_FILE.1)
            );
        }
        assert_eq!(
            fetch("redirect").await.err().map(|error| error.1),
            Some(UNAVAILABLE.1)
        );
        task.abort();
    }
}
