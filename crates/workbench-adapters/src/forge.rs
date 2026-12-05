//! Forge write clients used by event agents. The only action is a comment on
//! the triggering issue or pull request.

use async_trait::async_trait;
use std::time::Duration;
use workbench_core::util::{redact, remote_failure, transport_failure};
use workbench_core::{Error, Forge, ForgeClient, ForgejoConfig, GithubConfig, RepoRef, Result};

const MAX_ERROR_BODY: usize = 400;

pub struct ForgejoClient {
    client: reqwest::Client,
    host: String,
    token: String,
}

impl ForgejoClient {
    pub fn new(config: &ForgejoConfig) -> Result<Self> {
        crate::crypto::install_provider();
        Ok(Self {
            client: client()?,
            host: config.host().trim_end_matches('/').to_string(),
            token: config.token().to_string(),
        })
    }

    fn redact(&self, text: &str) -> String {
        redact(&self.token, text)
    }
}

#[async_trait]
impl ForgeClient for ForgejoClient {
    fn forge(&self) -> Forge {
        Forge::Forgejo
    }

    async fn comment(&self, repository: &RepoRef, number: u64, body: &str) -> Result<()> {
        let url = format!(
            "{}/api/v1/repos/{}/{}/issues/{number}/comments",
            self.host, repository.owner, repository.name
        );
        let response = self
            .client
            .post(url)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("token {}", self.token),
            )
            .json(&serde_json::json!({ "body": body }))
            .send()
            .await
            .map_err(|err| {
                tracing::warn!(
                    error = %self.redact(&err.to_string()),
                    "forgejo could not be reached"
                );
                Error::Forge(transport_failure("forgejo", "comment"))
            })?;
        finish(response, "forgejo", &self.token).await
    }
}

pub struct GithubClient {
    client: reqwest::Client,
    api_url: String,
    token: String,
}

impl GithubClient {
    pub fn new(config: &GithubConfig) -> Result<Self> {
        crate::crypto::install_provider();
        Ok(Self {
            client: client()?,
            api_url: config.api_url().trim_end_matches('/').to_string(),
            token: config.token().to_string(),
        })
    }
}

#[async_trait]
impl ForgeClient for GithubClient {
    fn forge(&self) -> Forge {
        Forge::Github
    }

    async fn comment(&self, repository: &RepoRef, number: u64, body: &str) -> Result<()> {
        let url = format!(
            "{}/repos/{}/{}/issues/{number}/comments",
            self.api_url, repository.owner, repository.name
        );
        let response = self
            .client
            .post(url)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.token),
            )
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .json(&serde_json::json!({ "body": body }))
            .send()
            .await
            .map_err(|err| {
                tracing::warn!(
                    error = %redact(&self.token, &err.to_string()),
                    "github could not be reached"
                );
                Error::Forge(transport_failure("github", "comment"))
            })?;
        finish(response, "github", &self.token).await
    }
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("workbench")
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|err| Error::Forge(format!("http client: {err}")))
}

async fn finish(response: reqwest::Response, forge: &str, token: &str) -> Result<()> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let body = response.text().await.unwrap_or_default();
    let body = body.chars().take(MAX_ERROR_BODY).collect::<String>();
    tracing::warn!(
        forge,
        %status,
        body = %redact(token, body.trim()),
        "forge rejected the comment"
    );
    Err(Error::Forge(remote_failure(
        forge,
        "comment",
        &status.to_string(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use axum::Router;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Clone)]
    struct Recorded {
        path: String,
        authorization: String,
        accept: String,
        body: String,
    }

    type MockState = (Arc<Mutex<Vec<Recorded>>>, StatusCode, &'static str);

    struct Mock {
        base: String,
        requests: Arc<Mutex<Vec<Recorded>>>,
    }

    async fn start(status: StatusCode) -> Mock {
        start_with_body(status, "").await
    }

    async fn start_with_body(status: StatusCode, body: &'static str) -> Mock {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let state = (requests.clone(), status, body);
        let app = Router::new()
            .route(
                "/{*path}",
                post(
                    |State((requests, status, response)): State<MockState>,
                     Path(path): Path<String>,
                     headers: HeaderMap,
                     body: Bytes| async move {
                        requests.lock().unwrap().push(Recorded {
                            path,
                            authorization: headers
                                .get("authorization")
                                .and_then(|value| value.to_str().ok())
                                .unwrap_or_default()
                                .to_string(),
                            accept: headers
                                .get("accept")
                                .and_then(|value| value.to_str().ok())
                                .unwrap_or_default()
                                .to_string(),
                            body: String::from_utf8_lossy(&body).to_string(),
                        });
                        (status, response)
                    },
                ),
            )
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Mock { base, requests }
    }

    fn repo() -> RepoRef {
        RepoRef {
            owner: "acme".to_string(),
            name: "widgets".to_string(),
            full_name: "acme/widgets".to_string(),
            html_url: String::new(),
        }
    }

    #[tokio::test]
    async fn forgejo_comments_with_a_token_header() {
        let mock = start(StatusCode::CREATED).await;
        let client = ForgejoClient::new(&ForgejoConfig::new(
            &mock.base,
            "acme",
            "workbench-",
            "secret-token",
        ))
        .unwrap();
        client.comment(&repo(), 7, "looks good").await.unwrap();
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].path,
            "api/v1/repos/acme/widgets/issues/7/comments"
        );
        assert_eq!(requests[0].authorization, "token secret-token");
        assert!(requests[0].body.contains("looks good"));
    }

    #[tokio::test]
    async fn github_comments_with_bearer_and_api_headers() {
        let mock = start(StatusCode::CREATED).await;
        let client = GithubClient::new(&GithubConfig::new(
            "acme",
            "secret-token",
            "hook-secret",
            &mock.base,
            "https://github.com",
        ))
        .unwrap();
        client.comment(&repo(), 7, "looks good").await.unwrap();
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "repos/acme/widgets/issues/7/comments");
        assert_eq!(requests[0].authorization, "Bearer secret-token");
        assert_eq!(requests[0].accept, "application/vnd.github+json");
    }

    #[tokio::test]
    async fn a_rejected_comment_carries_the_status_and_never_the_body() {
        use crate::forgejo::tests::{assert_self_authored, HOSTILE_BODY};

        let mock = start_with_body(StatusCode::UNPROCESSABLE_ENTITY, HOSTILE_BODY).await;
        let client = ForgejoClient::new(&ForgejoConfig::new(
            &mock.base,
            "acme",
            "workbench-",
            "secret-token",
        ))
        .unwrap();
        let err = client.comment(&repo(), 7, "body").await.unwrap_err();
        assert!(matches!(err, Error::Forge(_)), "{err:?}");
        assert_self_authored(
            &err.to_string(),
            "forgejo comment rejected with 422 Unprocessable Entity",
        );
    }

    #[tokio::test]
    async fn failures_do_not_leak_the_token() {
        let mock = start(StatusCode::UNPROCESSABLE_ENTITY).await;
        let client = GithubClient::new(&GithubConfig::new(
            "acme",
            "secret-token",
            "hook-secret",
            &mock.base,
            "https://github.com",
        ))
        .unwrap();
        let err = client.comment(&repo(), 7, "body").await.unwrap_err();
        assert!(!err.to_string().contains("secret-token"), "{err}");
        assert!(matches!(err, Error::Forge(_)));
    }

    #[tokio::test]
    async fn an_unreachable_forgejo_never_reaches_the_error_as_a_url() {
        use crate::forgejo::tests::{assert_unreachable, refused_host};

        let (host, port) = refused_host().await;
        let client =
            ForgejoClient::new(&ForgejoConfig::new(&host, "acme", "workbench-", "secret")).unwrap();
        let err = client.comment(&repo(), 7, "body").await.unwrap_err();
        assert!(matches!(err, Error::Forge(_)), "{err:?}");
        assert_unreachable(
            &err.to_string(),
            port,
            "forgejo comment could not be reached",
        );
    }

    #[tokio::test]
    async fn an_unreachable_github_never_reaches_the_error_as_a_url() {
        use crate::forgejo::tests::{assert_unreachable, refused_host};

        let (host, port) = refused_host().await;
        let client = GithubClient::new(&GithubConfig::new(
            "acme",
            "secret",
            "hook-secret",
            &host,
            "https://github.com",
        ))
        .unwrap();
        let err = client.comment(&repo(), 7, "body").await.unwrap_err();
        assert!(matches!(err, Error::Forge(_)), "{err:?}");
        assert_unreachable(
            &err.to_string(),
            port,
            "github comment could not be reached",
        );
    }
}
