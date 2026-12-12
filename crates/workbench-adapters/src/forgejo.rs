use crate::git::{clone_into, commit_and_push, GitRunner};
use async_trait::async_trait;
use std::path::PathBuf;
use std::time::Duration;
use workbench_core::util::{redact, remote_failure, transport_failure};
use workbench_core::{
    normalize_repository_ref, AttemptId, Error, ForgejoConfig, Project, Repository, Result,
    DEFAULT_BRANCH,
};

const MAX_ERROR_BODY: usize = 400;

/// Forgejo-backed repositories over the HTTP API plus ordinary git.
///
/// Repositories are always created in the configured organization. The token
/// needs the `write:organization` and `write:repository` scopes.
///
/// The token only appears in the `Authorization` header and in the git child
/// environment; it is redacted from every error message.
pub struct ForgejoRepository {
    client: reqwest::Client,
    host: String,
    public_host: Option<String>,
    owner: String,
    repo_prefix: String,
    token: String,
    factory_repository: Option<String>,
    git: GitRunner,
}

impl ForgejoRepository {
    pub fn new(config: &ForgejoConfig, askpass: PathBuf) -> Result<Self> {
        crate::crypto::install_provider();
        let client = reqwest::Client::builder()
            .user_agent("workbench")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| Error::Config(format!("http client: {err}")))?;
        Ok(Self {
            client,
            host: config.host().trim_end_matches('/').to_string(),
            public_host: config.public_host().map(str::to_string),
            owner: config.owner().to_string(),
            repo_prefix: config.repo_prefix().to_string(),
            token: config.token().to_string(),
            factory_repository: None,
            git: GitRunner::with_credentials(askpass, config.owner(), config.token()),
        })
    }

    /// Refuses to attach the repository workbench is built from. `None` refuses
    /// nothing. The value is normalised the same way a candidate URL is.
    pub fn with_factory_repository(mut self, factory_repository: Option<&str>) -> Self {
        self.factory_repository = factory_repository
            .map(normalize_repository_ref)
            .filter(|value| !value.is_empty());
        self
    }

    pub fn repo_name(&self, slug: &str) -> String {
        format!("{}{slug}", self.repo_prefix)
    }

    fn clone_url(&self, slug: &str) -> String {
        format!("{}/{}/{}.git", self.host, self.owner, self.repo_name(slug))
    }

    fn api_repo_path(&self, slug: &str) -> String {
        format!("/api/v1/repos/{}/{}", self.owner, self.repo_name(slug))
    }

    async fn create_repository(&self, endpoint: &str, name: &str) -> Result<reqwest::Response> {
        self.client
            .post(format!("{}{endpoint}", self.host))
            .header(
                reqwest::header::AUTHORIZATION,
                format!("token {}", self.token),
            )
            .json(&serde_json::json!({
                "name": name,
                "auto_init": true,
                "default_branch": DEFAULT_BRANCH,
                "private": true,
            }))
            .send()
            .await
            .map_err(|err| self.transport_error("create repository", err))
    }

    fn redact(&self, text: &str) -> String {
        redact(&self.token, text)
    }

    fn transport_error(&self, action: &str, err: reqwest::Error) -> Error {
        tracing::warn!(
            action,
            error = %self.redact(&err.to_string()),
            "forgejo could not be reached"
        );
        Error::Repository(transport_failure("forgejo", action))
    }

    fn status_error(&self, action: &str, status: reqwest::StatusCode, body: &str) -> Error {
        let body = body.chars().take(MAX_ERROR_BODY).collect::<String>();
        tracing::warn!(
            action,
            %status,
            body = %self.redact(body.trim()),
            "forgejo rejected the request"
        );
        Error::Repository(remote_failure("forgejo", action, &status.to_string()))
    }

    async fn delete_repository(&self, slug: &str) -> Result<()> {
        let response = self
            .client
            .delete(format!("{}{}", self.host, self.api_repo_path(slug)))
            .header(
                reqwest::header::AUTHORIZATION,
                format!("token {}", self.token),
            )
            .send()
            .await
            .map_err(|err| self.transport_error("delete repository", err))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = response.text().await.unwrap_or_default();
        Err(self.status_error("delete repository", status, &body))
    }
}

#[async_trait]
impl Repository for ForgejoRepository {
    fn name(&self) -> &'static str {
        "forgejo"
    }

    async fn provision(&self, slug: &str) -> Result<String> {
        let name = self.repo_name(slug);
        let org_endpoint = format!("/api/v1/orgs/{}/repos", self.owner);
        let response = self.create_repository(&org_endpoint, &name).await?;

        let status = response.status();
        if matches!(
            status,
            reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::NOT_FOUND
        ) {
            return Err(Error::Repository(self.redact(&format!(
                "forgejo could not create repository {name} in organization {}: {status}; \
                 the organization must exist and the token needs the write:organization scope",
                self.owner
            ))));
        }
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(self.status_error("create repository", status, &body));
        }
        let body = response.text().await.unwrap_or_default();

        let expected = format!("{}/{}", self.owner, name);
        let full_name = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| {
                value
                    .get("full_name")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            });
        if full_name.as_deref() != Some(expected.as_str()) {
            let cleanup = self.delete_repository(slug).await;
            if let Err(err) = cleanup {
                tracing::error!(
                    slug = %slug,
                    error = %err,
                    "could not delete mismatched forgejo repository"
                );
            }
            tracing::warn!(
                expected = %expected,
                full_name = %self.redact(
                    &full_name.as_deref().unwrap_or_default().chars().take(200).collect::<String>()
                ),
                "forgejo created an unexpected repository"
            );
            return Err(Error::Repository(self.redact(&format!(
                "forgejo created unexpected repository; expected {expected}"
            ))));
        }

        Ok(self.clone_url(slug))
    }

    fn validate_attached(&self, url: &str) -> Result<String> {
        let base = reqwest::Url::parse(&self.host)
            .map_err(|err| Error::Config(format!("invalid forgejo host: {err}")))?;
        let candidate = reqwest::Url::parse(url).map_err(|err| {
            Error::InvalidRequest(format!("attached repository URL is invalid: {err}"))
        })?;
        let same_origin = |other: &reqwest::Url| {
            candidate.scheme() == other.scheme()
                && candidate.host_str() == other.host_str()
                && candidate.port_or_known_default() == other.port_or_known_default()
        };
        // Clients are shown the public host, so a project read from the API
        // can be attached again. The stored form stays the internal one.
        let on_public_host = self
            .public_host
            .as_deref()
            .and_then(|public| reqwest::Url::parse(public).ok())
            .is_some_and(|public| same_origin(&public));
        if !same_origin(&base) && !on_public_host {
            return Err(Error::InvalidRequest(
                "attached repository must be on the configured forge host".into(),
            ));
        }
        if !candidate.username().is_empty() || candidate.password().is_some() {
            return Err(Error::InvalidRequest(
                "attached repository URL must not contain credentials".into(),
            ));
        }
        if candidate.path().trim_matches('/').is_empty() {
            return Err(Error::InvalidRequest(
                "attached repository URL must name a repository".into(),
            ));
        }
        let normalized = normalize_repository_ref(candidate.as_str());
        if self.factory_repository.as_deref() == Some(normalized.as_str()) {
            return Err(Error::InvalidRequest(format!(
                "refusing to attach {normalized}: that is the repository workbench is built from"
            )));
        }
        if on_public_host && !same_origin(&base) {
            return Ok(format!("{}{}", self.host, candidate.path()));
        }
        Ok(candidate.to_string())
    }

    async fn checkout(&self, project: &Project, dir: &std::path::Path) -> Result<()> {
        clone_into(&self.git, &project.repository_url, dir).await
    }

    async fn source_snapshot(
        &self,
        project: &Project,
        attempt: &workbench_core::Attempt,
    ) -> Result<Vec<u8>> {
        crate::worker_artifact::create_repository_source_snapshot(self, project, attempt).await
    }

    async fn commit_generated_source(
        &self,
        project: &Project,
        attempt: &workbench_core::Attempt,
        archive: &[u8],
        max_bytes: usize,
    ) -> Result<()> {
        crate::worker_artifact::commit_generated_source(self, project, attempt, archive, max_bytes)
            .await
    }

    async fn head(&self, dir: &std::path::Path) -> Result<String> {
        crate::git::head(&self.git, dir).await
    }

    async fn diff(&self, dir: &std::path::Path) -> Result<workbench_core::RepoDiff> {
        crate::git::diff(&self.git, dir).await
    }

    async fn publish_branch(
        &self,
        _project: &Project,
        dir: &std::path::Path,
        branch: &str,
        message: &str,
    ) -> Result<()> {
        crate::git::publish_branch(&self.git, dir, branch, message).await
    }

    async fn commit_and_push(
        &self,
        _project: &Project,
        attempt: AttemptId,
        dir: &std::path::Path,
        summary: &str,
    ) -> Result<()> {
        commit_and_push(&self.git, dir, attempt, summary).await
    }

    async fn replace_attempt_branch(
        &self,
        _project: &Project,
        attempt: AttemptId,
        dir: &std::path::Path,
        summary: &str,
    ) -> Result<()> {
        crate::git::commit_and_force_push_attempt(&self.git, dir, attempt, summary).await
    }

    async fn remove(&self, slug: &str) -> Result<()> {
        self.delete_repository(slug).await
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    /// A remote error body carrying everything that must never reach a
    /// persisted error: JSON, a token-shaped string and a URL.
    pub(crate) const HOSTILE_BODY: &str = r#"{"message":"invalid key sk-ant-api03-AbCdEf0123456789","url":"https://api.example.com/v1/messages"}"#;

    /// A host and port that refuse connections: bound once, then released.
    pub(crate) async fn refused_host() -> (String, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        (format!("http://127.0.0.1:{port}"), port)
    }

    pub(crate) fn assert_unreachable(error: &str, port: u16, expected: &str) {
        assert_self_authored(error, expected);
        assert!(!error.contains("127.0.0.1"), "{error}");
        assert!(!error.contains(&port.to_string()), "{error}");
    }

    pub(crate) fn assert_self_authored(error: &str, expected: &str) {
        assert!(error.contains(expected), "{error}");
        for foreign in ["{", "sk-ant", "http"] {
            assert!(!error.contains(foreign), "{foreign:?} in {error}");
        }
    }

    #[derive(Debug, Clone)]
    pub(crate) struct Recorded {
        pub(crate) method: String,
        pub(crate) path: String,
        pub(crate) authorization: Option<String>,
        pub(crate) body: String,
    }

    pub(crate) struct MockForgejo {
        pub(crate) host: String,
        requests: Arc<Mutex<Vec<Recorded>>>,
    }

    impl MockForgejo {
        pub(crate) async fn start(responses: Vec<(u16, String)>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let recorded = Arc::clone(&requests);
            let responses = Arc::new(Mutex::new(responses));
            tokio::spawn(async move {
                // Keep serving until the test runtime shuts down.
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        break;
                    };
                    let request = read_request(&mut socket).await;
                    recorded.lock().await.push(request);
                    let (status, body) = {
                        let mut responses = responses.lock().await;
                        if responses.is_empty() {
                            (500, "{\"message\":\"unexpected request\"}".to_string())
                        } else {
                            responses.remove(0)
                        }
                    };
                    let reason = if status < 400 { "OK" } else { "Error" };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                }
            });
            Self {
                host: format!("http://127.0.0.1:{port}"),
                requests,
            }
        }

        pub(crate) async fn requests(&self) -> Vec<Recorded> {
            self.requests.lock().await.clone()
        }
    }

    async fn read_request(socket: &mut tokio::net::TcpStream) -> Recorded {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let read = socket.read(&mut chunk).await.unwrap_or(0);
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(headers_end) = find_headers_end(&buffer) {
                let content_length = parse_content_length(&buffer[..headers_end]);
                if buffer.len() >= headers_end + 4 + content_length {
                    break;
                }
            }
        }
        let headers_end = find_headers_end(&buffer).unwrap_or(buffer.len());
        let headers = String::from_utf8_lossy(&buffer[..headers_end]).to_string();
        let mut lines = headers.lines();
        let request_line = lines.next().unwrap_or_default();
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts.next().unwrap_or_default().to_string();
        let authorization = lines
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
            .map(|(_, value)| value.trim().to_string());
        let body = buffer
            .get(headers_end + 4..)
            .map(|body| String::from_utf8_lossy(body).to_string())
            .unwrap_or_default();
        Recorded {
            method,
            path,
            authorization,
            body,
        }
    }

    fn find_headers_end(buffer: &[u8]) -> Option<usize> {
        buffer.windows(4).position(|window| window == b"\r\n\r\n")
    }

    fn parse_content_length(headers: &[u8]) -> usize {
        String::from_utf8_lossy(headers)
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse().ok())
            .unwrap_or(0)
    }

    fn repository(host: &str) -> (tempfile::TempDir, ForgejoRepository) {
        let dir = tempfile::tempdir().unwrap();
        let askpass = dir.path().join("git-askpass.sh");
        let config = ForgejoConfig::new(host, "acme", "workbench-", "secret-token");
        let repository = ForgejoRepository::new(&config, askpass).unwrap();
        (dir, repository)
    }

    #[tokio::test]
    async fn validate_attached_requires_the_configured_host() {
        let mock = MockForgejo::start(vec![]).await;
        let (_dir, repository) = repository(&mock.host);

        let url = format!("{}/acme/existing.git", mock.host);
        assert_eq!(repository.validate_attached(&url).unwrap(), url);
        assert!(repository
            .validate_attached("http://elsewhere.example/acme/existing.git")
            .is_err());
        assert!(repository
            .validate_attached(&format!(
                "{}/acme/existing.git",
                mock.host.replace("http://", "https://")
            ))
            .is_err());
        assert!(repository
            .validate_attached(&format!(
                "{}/acme/existing.git",
                mock.host.replacen("http://", "http://user:pass@", 1)
            ))
            .is_err());
        assert!(repository
            .validate_attached(&format!("{}/", mock.host))
            .is_err());
    }

    #[tokio::test]
    async fn validate_attached_accepts_the_public_host_and_stores_the_internal_form() {
        let mock = MockForgejo::start(vec![]).await;
        let dir = tempfile::tempdir().unwrap();
        let config = ForgejoConfig::new(&mock.host, "acme", "workbench-", "secret-token")
            .with_public_host("https://code.example.test");
        let repository =
            ForgejoRepository::new(&config, dir.path().join("git-askpass.sh")).unwrap();

        assert_eq!(
            repository
                .validate_attached("https://code.example.test/acme/existing.git")
                .unwrap(),
            format!("{}/acme/existing.git", mock.host)
        );
        assert!(repository
            .validate_attached("https://code.example.test/")
            .is_err());
        assert!(repository
            .validate_attached("https://other.example.test/acme/existing.git")
            .is_err());
    }

    #[tokio::test]
    async fn validate_attached_refuses_the_factory_repository() {
        let mock = MockForgejo::start(vec![]).await;
        let (_dir, repository) = repository(&mock.host);
        let repository = repository.with_factory_repository(Some("Acme/Workbench"));

        for path in [
            "acme/workbench",
            "acme/workbench.git",
            "ACME/Workbench.git/",
            // Already refused before the canonicalisation fix: regression
            // coverage for trailing slashes, not proof of that fix.
            "acme/workbench/",
            "acme/workbench.git/",
        ] {
            let err = repository
                .validate_attached(&format!("{}/{path}", mock.host))
                .unwrap_err();
            assert!(matches!(err, Error::InvalidRequest(_)), "{path}: {err:?}");
            assert_eq!(
                err.to_string(),
                "invalid request: refusing to attach acme/workbench: \
                 that is the repository workbench is built from",
                "{path}"
            );
        }

        let other = format!("{}/acme/existing.git", mock.host);
        assert_eq!(repository.validate_attached(&other).unwrap(), other);
        let prefixed = format!("{}/acme/workbench-notes.git", mock.host);
        assert_eq!(repository.validate_attached(&prefixed).unwrap(), prefixed);
    }

    #[tokio::test]
    async fn validate_attached_refuses_percent_encoded_and_uncollapsed_forms() {
        let mock = MockForgejo::start(vec![]).await;
        let (_dir, repository) = repository(&mock.host);
        let repository = repository.with_factory_repository(Some("acme/workbench"));

        // Each of these resolves to the factory repository on the forge's
        // git-http route (the last, uppercase one does not, but is closed too).
        for path in [
            "acme/workbench%2Egit",
            "acme/%77orkbench",
            "%61cme/workbench",
            "acme//workbench.git",
            "ACME/WORKBENCH.GIT",
        ] {
            let err = repository
                .validate_attached(&format!("{}/{path}", mock.host))
                .unwrap_err();
            assert!(matches!(err, Error::InvalidRequest(_)), "{path}: {err:?}");
        }
    }

    #[tokio::test]
    async fn validate_attached_decodes_only_once() {
        let mock = MockForgejo::start(vec![]).await;
        let (_dir, repository) = repository(&mock.host);
        let repository = repository.with_factory_repository(Some("acme/workbench"));

        // `%252E` is the literal text `%2E` after one decode, which the forge
        // does not treat as `.`, so it names a different repository.
        let url = format!("{}/acme/workbench%252Egit", mock.host);
        assert_eq!(repository.validate_attached(&url).unwrap(), url);
    }

    #[tokio::test]
    async fn validate_attached_refuses_nothing_without_a_factory_repository() {
        let mock = MockForgejo::start(vec![]).await;
        let (_dir, repository) = repository(&mock.host);

        let url = format!("{}/acme/workbench.git", mock.host);
        assert_eq!(repository.validate_attached(&url).unwrap(), url);
    }

    #[tokio::test]
    async fn validate_attached_refuses_the_factory_repository_on_the_public_host() {
        let mock = MockForgejo::start(vec![]).await;
        let dir = tempfile::tempdir().unwrap();
        let config = ForgejoConfig::new(&mock.host, "acme", "workbench-", "secret-token")
            .with_public_host("https://code.example.test");
        let repository = ForgejoRepository::new(&config, dir.path().join("git-askpass.sh"))
            .unwrap()
            .with_factory_repository(Some("acme/workbench"));

        let err = repository
            .validate_attached("https://code.example.test/Acme/Workbench.git")
            .unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err:?}");
        assert_eq!(
            err.to_string(),
            "invalid request: refusing to attach acme/workbench: \
             that is the repository workbench is built from"
        );
        for url in [
            "https://code.example.test/acme/workbench%2Egit",
            "https://code.example.test/%61cme//workbench.git",
        ] {
            let err = repository.validate_attached(url).unwrap_err();
            assert!(matches!(err, Error::InvalidRequest(_)), "{url}: {err:?}");
        }
        assert_eq!(
            repository
                .validate_attached("https://code.example.test/acme/existing.git")
                .unwrap(),
            format!("{}/acme/existing.git", mock.host)
        );
    }

    #[tokio::test]
    async fn provisioning_uses_the_org_endpoint_and_verifies_full_name() {
        let mock = MockForgejo::start(vec![(
            201,
            r#"{"full_name":"acme/workbench-acme-notes"}"#.to_string(),
        )])
        .await;
        let (_dir, repository) = repository(&mock.host);

        let url = repository.provision("acme-notes").await.unwrap();
        assert_eq!(url, format!("{}/acme/workbench-acme-notes.git", mock.host));

        let requests = mock.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/api/v1/orgs/acme/repos");
        assert_eq!(
            requests[0].authorization.as_deref(),
            Some("token secret-token")
        );
        let body: serde_json::Value = serde_json::from_str(&requests[0].body).unwrap();
        assert_eq!(body["name"], "workbench-acme-notes");
        assert_eq!(body["auto_init"], true);
        assert_eq!(body["default_branch"], DEFAULT_BRANCH);
        assert_eq!(body["private"], true);
    }

    #[tokio::test]
    async fn organization_failures_name_the_org_and_required_scope() {
        for status in [403u16, 404u16] {
            let mock =
                MockForgejo::start(vec![(status, r#"{"message":"denied"}"#.to_string())]).await;
            let (_dir, repository) = repository(&mock.host);

            let err = repository.provision("demo").await.unwrap_err();
            assert!(matches!(err, Error::Repository(_)), "{err:?}");
            let message = err.to_string();
            assert!(message.contains("acme"), "{message}");
            assert!(message.contains("write:organization"), "{message}");
            assert!(message.contains(&status.to_string()), "{message}");

            let requests = mock.requests().await;
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].path, "/api/v1/orgs/acme/repos");
            assert!(
                !requests
                    .iter()
                    .any(|request| request.path.contains("/user/")),
                "a personal namespace was used: {requests:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_rejected_create_carries_the_status_and_never_the_body() {
        let mock = MockForgejo::start(vec![(422, HOSTILE_BODY.to_string())]).await;
        let (_dir, repository) = repository(&mock.host);

        let err = repository.provision("demo").await.unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
        assert_self_authored(
            &err.to_string(),
            "forgejo create repository rejected with 422 Unprocessable Entity",
        );
    }

    #[tokio::test]
    async fn a_repository_name_collision_is_not_deleted_as_rollback() {
        let mock = MockForgejo::start(vec![(409, r#"{"message":"already exists"}"#.into())]).await;
        let (_dir, repository) = repository(&mock.host);

        let err = repository.provision("a-b-c").await.unwrap_err();

        assert!(matches!(err, Error::Repository(_)), "{err:?}");
        assert!(err.to_string().contains("409 Conflict"));
        let requests = mock.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/api/v1/orgs/acme/repos");
    }

    #[tokio::test]
    async fn an_unreachable_forge_is_reported_without_its_address() {
        let (host, port) = refused_host().await;
        let (_dir, repository) = repository(&host);

        let err = repository.provision("demo").await.unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
        assert_unreachable(
            &err.to_string(),
            port,
            "forgejo create repository could not be reached",
        );
    }

    #[tokio::test]
    async fn a_mismatched_repository_is_deleted_and_reported() {
        let mock = MockForgejo::start(vec![
            (
                201,
                r#"{"full_name":"https://evil.example/sk-ant-api03-AbCdEf0123456789"}"#.to_string(),
            ),
            (204, String::new()),
        ])
        .await;
        let (_dir, repository) = repository(&mock.host);

        let err = repository.provision("demo").await.unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
        assert_self_authored(
            &err.to_string(),
            "forgejo created unexpected repository; expected acme/workbench-demo",
        );
        assert!(!err.to_string().contains("evil"), "{err}");

        let requests = mock.requests().await;
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].method, "DELETE");
        assert_eq!(requests[1].path, "/api/v1/repos/acme/workbench-demo");
    }

    #[tokio::test]
    async fn remove_deletes_the_repository() {
        let mock = MockForgejo::start(vec![(204, String::new())]).await;
        let (_dir, repository) = repository(&mock.host);

        repository.remove("demo").await.unwrap();
        let requests = mock.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "DELETE");
        assert_eq!(requests[0].path, "/api/v1/repos/acme/workbench-demo");
        assert_eq!(
            requests[0].authorization.as_deref(),
            Some("token secret-token")
        );
    }

    #[tokio::test]
    async fn token_never_appears_in_repository_errors() {
        let mock = MockForgejo::start(vec![(
            500,
            r#"{"message":"rejected secret-token"}"#.to_string(),
        )])
        .await;
        let (_dir, repository) = repository(&mock.host);

        let err = repository.provision("demo").await.unwrap_err();
        let message = err.to_string();
        assert!(!message.contains("secret-token"), "{message}");
        assert!(!message.contains("rejected secret"), "{message}");
    }

    #[tokio::test]
    async fn checkout_and_commit_use_the_configured_git_runner() {
        let dir = tempfile::tempdir().unwrap();
        let local = crate::LocalRepository::new(dir.path().join("repos"));
        let url = local.provision("notes").await.unwrap();
        let project = Project::new("notes", "notes", url);

        let mock = MockForgejo::start(vec![]).await;
        let (_askpass, repository) = repository(&mock.host);
        let worktree = dir.path().join("worktrees").join("attempt");

        repository.checkout(&project, &worktree).await.unwrap();
        tokio::fs::write(worktree.join("index.html"), "<h1>one</h1>")
            .await
            .unwrap();
        repository
            .commit_and_push(&project, AttemptId::new_v4(), &worktree, "add a page")
            .await
            .unwrap();
        assert!(mock.requests().await.is_empty());
    }
}
