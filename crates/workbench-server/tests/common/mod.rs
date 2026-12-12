#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axum::body::{to_bytes, Body, BodyDataStream};
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use serde_json::{json, Value};
use tokio_stream::StreamExt;
use tower::ServiceExt;
use uuid::Uuid;
use workbench_core::test_support::TestDatabase;
use workbench_core::{Attempt, Config, Factory, Stage};
use workbench_server::Server;

const DEFAULT_TEST_TIMEOUT_SECS: u64 = 60;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const POINTER_POLL_INTERVAL: Duration = Duration::from_millis(25);
const POINTER_TIMEOUT: Duration = Duration::from_secs(10);

/// Starts a container and a server on a fresh data directory.
///
/// The container is returned so it outlives the server; dropping it removes the
/// database.
pub async fn test_server() -> (Server, tempfile::TempDir, TestDatabase) {
    test_server_with(workbench_core::testing::FakePullRequests::new()).await
}

/// Starts a server without the in-process dispatcher for worker API tests.
pub async fn test_server_without_dispatch() -> (Server, tempfile::TempDir, TestDatabase) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = TestDatabase::start().await;
    let server = Server::build_without_dispatch_for_tests(Config::local(dir.path(), db.url()))
        .await
        .expect("server should build on a local data dir without dispatch");
    (server, dir, db)
}

pub async fn customer_server() -> (Server, tempfile::TempDir, TestDatabase) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = TestDatabase::start().await;
    let config = Config::local(dir.path(), db.url())
        .with_customer_link_secret("customer-link-secret-for-http-contract-tests-32-bytes")
        .expect("customer link secret");
    let server = Server::build_with_config(config)
        .await
        .expect("server should build with customer link secret");
    (server, dir, db)
}

/// Like `test_server`, with the given pull request adapter.
pub async fn test_server_with(
    pull_requests: std::sync::Arc<dyn workbench_core::PullRequests>,
) -> (Server, tempfile::TempDir, TestDatabase) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = TestDatabase::start().await;
    let server = Server::build_with_config_and_pull_requests(
        Config::local(dir.path(), db.url()),
        Some(pull_requests),
    )
    .await
    .expect("server should build on a local data dir");
    (server, dir, db)
}

pub async fn call_raw(
    router: &Router,
    method: Method,
    uri: &str,
    content_type: Option<&str>,
    body: Body,
) -> Response {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(content_type) = content_type {
        builder = builder.header(header::CONTENT_TYPE, content_type);
    }
    router
        .clone()
        .oneshot(builder.body(body).expect("request"))
        .await
        .expect("router should answer")
}

pub async fn call(router: &Router, method: Method, uri: &str, body: Option<Value>) -> Response {
    let scoped_uri = if uri == "/api/projects" {
        format!("/api/orgs/{}/projects", default_org_id(router).await)
    } else {
        uri.to_string()
    };
    match body {
        Some(value) => {
            call_raw(
                router,
                method,
                &scoped_uri,
                Some("application/json"),
                Body::from(value.to_string()),
            )
            .await
        }
        None => call_raw(router, method, &scoped_uri, None, Body::empty()).await,
    }
}

pub async fn json(response: Response) -> Value {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).unwrap_or_else(|err| {
        panic!(
            "expected JSON body from {status}, got {:?}: {err}",
            String::from_utf8_lossy(&bytes)
        )
    })
}

pub async fn text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    String::from_utf8(bytes.to_vec()).expect("utf-8 body")
}

pub async fn default_org_id(router: &Router) -> String {
    let orgs = json(call_raw(router, Method::GET, "/api/orgs", None, Body::empty()).await).await;
    if let Some(org) = orgs.as_array().and_then(|items| items.first()) {
        org["id"].as_str().expect("org id").to_string()
    } else {
        let response = call_raw(
            router,
            Method::POST,
            "/api/orgs",
            Some("application/json"),
            Body::from(json!({"name":"Test Org"}).to_string()),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED, "create test org");
        json(response).await["id"]
            .as_str()
            .expect("org id")
            .to_string()
    }
}

pub async fn create_project(router: &Router, name: &str) -> Value {
    let org_id = default_org_id(router).await;
    let response = call(
        router,
        Method::POST,
        &format!("/api/orgs/{org_id}/projects"),
        Some(json!({ "name": name })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED, "create project");
    json(response).await
}

pub async fn submit_attempt(router: &Router, project_id: &str, prompt: &str) -> Value {
    let response = call(
        router,
        Method::POST,
        &format!("/api/projects/{project_id}/attempts"),
        Some(json!({ "prompt": prompt })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED, "submit attempt");
    json(response).await
}

/// Reads an SSE body as whole frames, however the transport chunks it.
pub struct Frames {
    stream: BodyDataStream,
    buffer: String,
}

impl Frames {
    pub fn new(body: Body) -> Self {
        Self {
            stream: body.into_data_stream(),
            buffer: String::new(),
        }
    }

    pub async fn next_block(&mut self) -> String {
        loop {
            if let Some(index) = self.buffer.find("\n\n") {
                let block = self.buffer[..index].to_string();
                self.buffer.drain(..index + 2);
                return block;
            }
            let chunk = tokio::time::timeout(Duration::from_secs(5), self.stream.next())
                .await
                .expect("event frame timed out")
                .expect("event stream ended")
                .expect("event body chunk");
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
        }
    }

    pub async fn next_event(&mut self, name: &str) -> String {
        loop {
            let block = self.next_block().await;
            if block.starts_with(&format!("event: {name}\n")) {
                return block;
            }
        }
    }
}

pub fn uuid(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().expect("uuid string")).expect("uuid")
}

pub fn test_timeout() -> Duration {
    let secs = std::env::var("WORKBENCH_TEST_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_TEST_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

/// Polls until the attempt reaches a terminal stage, failing the test on
/// timeout. Returns the terminal attempt.
pub async fn wait_for_terminal(factory: &Factory, id: Uuid) -> Attempt {
    let timeout = test_timeout();
    let started = Instant::now();
    loop {
        let attempt = factory
            .get_attempt(id)
            .await
            .expect("attempt should stay readable");
        if attempt.stage.is_terminal() {
            return attempt;
        }
        if started.elapsed() >= timeout {
            panic!(
                "attempt {id} did not finish within {timeout:?} \
                 (elapsed {:?}, stage {})",
                started.elapsed(),
                attempt.stage.as_str()
            );
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

pub async fn wait_for_deployed(factory: &Factory, id: Uuid) -> Attempt {
    let attempt = wait_for_terminal(factory, id).await;
    assert_eq!(
        attempt.stage,
        Stage::Deployed,
        "attempt {id} failed: {}",
        attempt.error.unwrap_or_default()
    );
    attempt
}

pub async fn wait_for_failed(factory: &Factory, id: Uuid) -> Attempt {
    let attempt = wait_for_terminal(factory, id).await;
    assert_eq!(attempt.stage, Stage::Failed, "attempt {id} should fail");
    attempt
}

pub fn repo_path(data_dir: &Path, slug: &str) -> PathBuf {
    data_dir.join("repos").join(format!("{slug}.git"))
}

/// Waits until the project's `current` pointer exists, and until it names
/// `expected` when one is given, then returns the served version dir.
///
/// The factory records an attempt as deployed before the deployer moves the
/// pointer, so reading the pointer straight after `wait_for_deployed` races
/// the write.
pub async fn wait_for_current_version(
    deployments: &Path,
    project_id: &str,
    expected: Option<Uuid>,
) -> PathBuf {
    let project_dir = deployments.join(project_id);
    let pointer = project_dir.join("current");
    let started = Instant::now();
    loop {
        let seen = tokio::fs::read_to_string(&pointer)
            .await
            .map(|text| text.trim().to_string());
        if let Ok(current) = &seen {
            if expected.is_none_or(|id| *current == id.to_string()) {
                return project_dir.join(current);
            }
        }
        if started.elapsed() >= POINTER_TIMEOUT {
            let waiting_for = match expected {
                Some(id) => format!("it to name version {id}"),
                None => "it to exist".to_string(),
            };
            panic!(
                "waited {POINTER_TIMEOUT:?} for the pointer {} to be activated, expecting {waiting_for}; last read: {seen:?}",
                pointer.display()
            );
        }
        tokio::time::sleep(POINTER_POLL_INTERVAL).await;
    }
}

/// Waits for the project's `current` pointer and returns the served version dir.
pub async fn current_version_dir(deployments: &Path, project_id: &str) -> PathBuf {
    wait_for_current_version(deployments, project_id, None).await
}

/// Waits for the attempt to be deployed and for its version to be live, so a
/// request for the served app cannot overtake the pointer.
pub async fn wait_for_deployed_and_live(server: &Server, id: Uuid) -> Attempt {
    let attempt = wait_for_deployed(&server.factory, id).await;
    wait_for_current_version(
        &server.deployments_dir,
        &attempt.project_id.to_string(),
        Some(attempt.id),
    )
    .await;
    attempt
}

/// Commits reachable from any branch. Attempts push `attempt/<id>` branches,
/// so no single branch holds the history.
pub async fn git_rev_list_count(repo: &Path) -> usize {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-list", "--count", "--branches"])
        .output()
        .await
        .expect("git should run");
    assert!(
        output.status.success(),
        "git rev-list failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .parse()
        .expect("commit count")
}

pub async fn git_log_subjects(repo: &Path) -> Vec<String> {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "--format=%s", "--branches"])
        .output()
        .await
        .expect("git should run");
    assert!(
        output.status.success(),
        "git log failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .lines()
        .map(str::to_string)
        .collect()
}

/// The address the workbench uses for Forgejo, and which clients must never see.
pub const INTERNAL_FORGE: &str = "http://192.168.178.6:30142";
pub const PUBLIC_FORGE: &str = "https://code.example.test";
pub const INTERNAL_CLONE_URL: &str = "http://192.168.178.6:30142/workbench/workbench-demo.git";

/// A server configured for Forgejo whose database already holds a managed
/// project cloned from the internal host, an attempt whose log and error name
/// that host (as rows written before the fix did), and nothing else.
///
/// Nothing calls Forgejo: the repository adapter is only constructed.
pub async fn forge_server(
    public_host: Option<&str>,
) -> (
    Server,
    workbench_core::Project,
    workbench_core::Attempt,
    tempfile::TempDir,
    TestDatabase,
) {
    use workbench_core::{PostgresStore, Project, Store};

    let dir = tempfile::tempdir().expect("temp dir");
    let db = TestDatabase::start().await;

    let store = PostgresStore::connect(db.url()).await.expect("store");
    let org = store
        .create_org(Some("Local"), "local", "local")
        .await
        .expect("org");
    let project = Project::with_org(
        org.id,
        &org.slug,
        "demo",
        "Demo",
        INTERNAL_CLONE_URL,
        workbench_core::RepositoryOrigin::Managed,
    );
    let mut attempt = Attempt::new(&project, "build it");
    attempt.log(format!("committed and pushed to {INTERNAL_CLONE_URL}"));
    attempt.error = Some(format!(
        "repository failed: could not reach {INTERNAL_FORGE}/api/v1/repos"
    ));
    store
        .insert_project(project.clone())
        .await
        .expect("seed project");
    store
        .insert_attempt(attempt.clone())
        .await
        .expect("seed attempt");

    let values = std::collections::HashMap::from([
        ("WORKBENCH_DATA_DIR", dir.path().to_str().unwrap()),
        ("WORKBENCH_DATABASE_URL", db.url()),
        ("WORKBENCH_FORGEJO_HOST", INTERNAL_FORGE),
        ("WORKBENCH_FORGEJO_OWNER", "workbench"),
        ("WORKBENCH_FORGEJO_TOKEN", "test-token"),
    ]);
    let config = Config::from_lookup(|key| {
        if key == "WORKBENCH_FORGEJO_PUBLIC_HOST" {
            return public_host.map(str::to_string);
        }
        values.get(key).map(|value| value.to_string())
    })
    .expect("forge config");
    let server = Server::build_with_config(config).await.expect("server");
    (server, project, attempt, dir, db)
}

/// Panics when `body` names the internal forge host or its port.
pub fn assert_no_internal_forge(what: &str, body: &str) {
    for needle in ["192.168.178.6", "30142"] {
        assert!(!body.contains(needle), "{what} leaked {needle}: {body}");
    }
}

pub async fn git_branches(repo: &Path) -> Vec<String> {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["for-each-ref", "--format=%(refname)", "refs/heads"])
        .output()
        .await
        .expect("git should run");
    assert!(
        output.status.success(),
        "git for-each-ref failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .lines()
        .map(str::to_string)
        .collect()
}

/// Pull request adapter that, like a forge, rejects a pull request whose base
/// or head branch does not exist in the project's repository.
#[derive(Default)]
pub struct BranchCheckingPullRequests {
    opened: std::sync::Mutex<Vec<workbench_core::NewPullRequest>>,
}

impl BranchCheckingPullRequests {
    pub fn opened(&self) -> Vec<workbench_core::NewPullRequest> {
        self.opened.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl workbench_core::PullRequests for BranchCheckingPullRequests {
    fn supports(&self) -> bool {
        true
    }

    async fn open(
        &self,
        project: &workbench_core::Project,
        request: workbench_core::NewPullRequest,
    ) -> workbench_core::Result<workbench_core::PullRequest> {
        let repository = project
            .repository_url
            .strip_prefix("file://")
            .expect("local repository url");
        for branch in [&request.base, &request.branch] {
            let found = std::process::Command::new("git")
                .arg("-C")
                .arg(repository)
                .args(["rev-parse", "--verify", "--quiet"])
                .arg(format!("refs/heads/{branch}"))
                .output()
                .expect("git should run")
                .status
                .success();
            if !found {
                return Err(workbench_core::Error::Repository(format!(
                    "branch {branch} does not exist"
                )));
            }
        }
        self.opened.lock().unwrap().push(request);
        Ok(workbench_core::PullRequest {
            number: 1,
            url: "https://forge.test/acme/notes/pulls/1".to_string(),
        })
    }

    async fn find(
        &self,
        _project: &workbench_core::Project,
        _branch: &str,
    ) -> workbench_core::Result<Option<workbench_core::PullRequest>> {
        Ok(None)
    }
}

pub async fn git_rev_parse(repo: &Path, revision: &str) -> String {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", revision])
        .output()
        .await
        .expect("git should run");
    assert!(
        output.status.success(),
        "git rev-parse {revision} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}
