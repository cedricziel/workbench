//! Forgejo pull requests for code-workspace branches.

use async_trait::async_trait;
use serde_json::json;
use std::time::Duration;
use workbench_core::util::{redact, remote_failure, transport_failure};
use workbench_core::{
    Error, ForgejoConfig, NewPullRequest, Project, PullRequest, PullRequests, Result,
};

const MAX_ERROR_BODY: usize = 400;
const MAX_PR_PAGES: usize = 50;

/// Opens pull requests on the configured Forgejo instance.
pub struct ForgejoPullRequests {
    client: reqwest::Client,
    host: String,
    token: String,
}

impl ForgejoPullRequests {
    pub fn new(config: &ForgejoConfig) -> Result<Self> {
        crate::crypto::install_provider();
        let client = reqwest::Client::builder()
            .user_agent("workbench")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| Error::Config(format!("http client: {err}")))?;
        Ok(Self {
            client,
            host: config.host().trim_end_matches('/').to_string(),
            token: config.token().to_string(),
        })
    }

    fn redact(&self, text: &str) -> String {
        redact(&self.token, text)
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

    fn transport_error(&self, action: &str, err: reqwest::Error) -> Error {
        tracing::warn!(
            action,
            error = %self.redact(&err.to_string()),
            "forgejo could not be reached"
        );
        Error::Repository(transport_failure("forgejo", action))
    }

    /// Parses `owner/repo` from a project repository URL on the configured
    /// host. A URL on another host is refused so the token never leaves.
    fn repository(&self, project: &Project) -> Result<(String, String)> {
        let base = reqwest::Url::parse(&self.host)
            .map_err(|err| Error::Config(format!("invalid forgejo host: {err}")))?;
        let url = reqwest::Url::parse(&project.repository_url).map_err(|err| {
            Error::InvalidRequest(format!(
                "project repository URL is not usable for pull requests: {err}"
            ))
        })?;
        let same_origin = url.scheme() == base.scheme()
            && url.host_str() == base.host_str()
            && url.port_or_known_default() == base.port_or_known_default();
        if !same_origin {
            return Err(Error::InvalidRequest(
                "project repository is not on the configured forge host".into(),
            ));
        }
        let path = url.path().trim_matches('/').trim_end_matches(".git");
        let mut parts = path.split('/');
        let owner = parts.next().unwrap_or_default();
        let repo = parts.next().unwrap_or_default();
        if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
            return Err(Error::InvalidRequest(format!(
                "project repository URL must name one owner and repository: {}",
                project.repository_url
            )));
        }
        Ok((owner.to_string(), repo.to_string()))
    }

    fn api_path(&self, project: &Project, suffix: &str) -> Result<String> {
        let (owner, repo) = self.repository(project)?;
        Ok(format!("{}/api/v1/repos/{owner}/{repo}{suffix}", self.host))
    }
}

#[async_trait]
impl PullRequests for ForgejoPullRequests {
    fn supports(&self) -> bool {
        true
    }

    async fn open(&self, project: &Project, request: NewPullRequest) -> Result<PullRequest> {
        let endpoint = self.api_path(project, "/pulls")?;
        let response = self
            .client
            .post(endpoint)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("token {}", self.token),
            )
            .json(&json!({
                "head": request.branch,
                "base": request.base,
                "title": request.title,
                "body": request.body,
            }))
            .send()
            .await
            .map_err(|err| self.transport_error("open pull request", err))?;

        let status = response.status();
        if status == reqwest::StatusCode::CONFLICT {
            return self
                .find(project, &request.branch)
                .await?
                .ok_or_else(|| Error::Conflict("pull request already exists".into()));
        }
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(self.status_error("open pull request", status, &body));
        }
        let value: serde_json::Value = serde_json::from_str(&body).map_err(|err| {
            Error::Repository(format!(
                "forgejo returned an unreadable pull request: {err}"
            ))
        })?;
        let number = value
            .get("number")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| Error::Repository("forgejo pull request has no number".into()))?;
        let url = value
            .get("html_url")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Repository("forgejo pull request has no URL".into()))?;
        Ok(PullRequest {
            number,
            url: url.to_string(),
        })
    }

    async fn find(&self, project: &Project, branch: &str) -> Result<Option<PullRequest>> {
        let endpoint = self.api_path(project, "/pulls?state=all")?;
        let response = self
            .client
            .get(endpoint)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("token {}", self.token),
            )
            .send()
            .await
            .map_err(|err| self.transport_error("list pull requests", err))?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(self.status_error("list pull requests", status, &body));
        }
        let prs: Vec<serde_json::Value> = serde_json::from_str(&body).map_err(|err| {
            Error::Repository(format!(
                "forgejo returned an unreadable pull request list: {err}"
            ))
        })?;
        for pr in prs.iter().take(MAX_PR_PAGES) {
            if pr
                .get("head")
                .and_then(|head| head.get("ref"))
                .and_then(serde_json::Value::as_str)
                == Some(branch)
            {
                let number = pr
                    .get("number")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default();
                let url = pr
                    .get("html_url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                return Ok(Some(PullRequest {
                    number,
                    url: url.to_string(),
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forgejo::tests::{
        assert_self_authored, assert_unreachable, refused_host, MockForgejo, HOSTILE_BODY,
    };
    use workbench_core::RepositoryOrigin;

    fn repository(host: &str) -> ForgejoPullRequests {
        let config = ForgejoConfig::new(host, "acme", "workbench-", "secret-token");
        ForgejoPullRequests::new(&config).unwrap()
    }

    fn project(host: &str) -> Project {
        Project::with_origin(
            "workbench",
            "Workbench",
            format!("{host}/cedricziel/workbench.git"),
            RepositoryOrigin::Attached,
        )
    }

    fn request() -> NewPullRequest {
        NewPullRequest {
            branch: "workbench/ws-1234".into(),
            base: "main".into(),
            title: "Change things".into(),
            body: "Body".into(),
        }
    }

    #[tokio::test]
    async fn opens_a_pull_request_with_the_branch_and_token() {
        let mock = MockForgejo::start(vec![(
            201,
            r#"{"number":7,"html_url":"http://forge/cedricziel/workbench/pulls/7"}"#.to_string(),
        )])
        .await;
        let repository = repository(&mock.host);

        let pr = repository
            .open(&project(&mock.host), request())
            .await
            .unwrap();
        assert_eq!(pr.number, 7);
        assert_eq!(pr.url, "http://forge/cedricziel/workbench/pulls/7");

        let requests = mock.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/api/v1/repos/cedricziel/workbench/pulls");
        assert_eq!(
            requests[0].authorization.as_deref(),
            Some("token secret-token")
        );
        let body: serde_json::Value = serde_json::from_str(&requests[0].body).unwrap();
        assert_eq!(body["head"], "workbench/ws-1234");
        assert_eq!(body["base"], "main");
        assert_eq!(body["title"], "Change things");
    }

    #[tokio::test]
    async fn a_rejected_open_carries_the_status_and_never_the_body() {
        let mock = MockForgejo::start(vec![(422, HOSTILE_BODY.to_string())]).await;
        let repository = repository(&mock.host);

        let err = repository
            .open(&project(&mock.host), request())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
        assert_self_authored(
            &err.to_string(),
            "forgejo open pull request rejected with 422 Unprocessable Entity",
        );
    }

    #[tokio::test]
    async fn an_unreachable_forge_is_reported_without_its_address() {
        let (host, port) = refused_host().await;
        let repository = repository(&host);

        let err = repository
            .open(&project(&host), request())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
        assert_unreachable(
            &err.to_string(),
            port,
            "forgejo open pull request could not be reached",
        );
    }

    #[tokio::test]
    async fn a_conflict_looks_up_the_existing_pull_request() {
        let mock = MockForgejo::start(vec![
            (409, r#"{"message":"already exists"}"#.to_string()),
            (
                200,
                r#"[{"number":9,"html_url":"http://forge/pulls/9","head":{"ref":"workbench/ws-1234"}}]"#
                    .to_string(),
            ),
        ])
        .await;
        let repository = repository(&mock.host);

        let pr = repository
            .open(&project(&mock.host), request())
            .await
            .unwrap();
        assert_eq!(pr.number, 9);
        assert_eq!(pr.url, "http://forge/pulls/9");
    }

    #[tokio::test]
    async fn a_foreign_host_is_refused_before_any_request() {
        let mock = MockForgejo::start(vec![]).await;
        let repository = repository(&mock.host);
        let mut project = project(&mock.host);
        project.repository_url = "https://elsewhere.example/acme/workbench.git".into();
        let err = repository.open(&project, request()).await.unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err:?}");
        assert!(mock.requests().await.is_empty());
    }
}
