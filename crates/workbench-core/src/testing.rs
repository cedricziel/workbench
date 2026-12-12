//! Deterministic adapters shared by core unit tests. Production code never
//! sees this module.

use crate::app_spec::{SecretReference, ServiceDeclaration};
use crate::auth::{
    AuthProvider, AuthorizationStart, CompletedLogin, Identity, PendingLogin, Session, SessionStore,
};
use crate::domain::{
    Artifact, Attempt, AttemptId, ChatDelta, ChatMessage, ChatToolCall, ChatTurn, CodeWorkspace,
    CodeWorkspaceId, Counts, Deployment, DiscoveryRevision, GeneratedProject, GenerationRequest,
    NewPullRequest, Project, ProjectId, PullRequest, RepoDiff, ThreadId, ToolDefinition,
};
use crate::ports::{
    Agent, Builder, ChatModel, Deployer, DeploymentIdentity, ImageReferences, Ingress,
    IngressRoute, Registry, Repository, RuntimeEnvironmentVariable, Sandbox, SandboxCommand,
    SandboxError, SandboxExecutionResult, SandboxFile, SandboxLimits, SandboxOutput,
    SandboxRequest, SandboxResult, SandboxSession, SecretStore, ServiceProvisioner, SpecWriter,
    Store,
};
use crate::{Error, Result};
use async_trait::async_trait;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Barrier, Notify};
use uuid::Uuid;

pub struct FakeServiceProvisioner {
    state: Mutex<FakeProvisionerState>,
    deprovision_calls: Mutex<Vec<DeploymentIdentity>>,
}

#[derive(Default)]
struct FakeProvisionerState {
    resources: HashMap<(DeploymentIdentity, String), crate::ports::ProvisionedResource>,
    creations: usize,
    reuses: usize,
}

fn fake_calls(calls: &Mutex<Vec<DeploymentIdentity>>) -> Vec<DeploymentIdentity> {
    calls
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

fn record_fake_call(calls: &Mutex<Vec<DeploymentIdentity>>, identity: &DeploymentIdentity) {
    calls
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .push(identity.clone());
}

impl FakeServiceProvisioner {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeProvisionerState::default()),
            deprovision_calls: Mutex::new(Vec::new()),
        })
    }

    pub fn creation_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .creations
    }

    pub fn reuse_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .reuses
    }

    pub fn resource_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .resources
            .len()
    }

    pub fn deprovision_calls(&self) -> Vec<DeploymentIdentity> {
        fake_calls(&self.deprovision_calls)
    }
}

#[async_trait]
impl ServiceProvisioner for FakeServiceProvisioner {
    async fn provision(
        &self,
        identity: &DeploymentIdentity,
        services: &[ServiceDeclaration],
    ) -> Result<crate::ports::ProvisionedServices> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut bindings = Vec::new();
        let mut resources = Vec::new();
        for service in services {
            let key = (identity.clone(), service.name.clone());
            let resource = if let Some(resource) = state.resources.get(&key).cloned() {
                state.reuses += 1;
                resource
            } else {
                state.creations += 1;
                let resource = crate::ports::ProvisionedResource {
                    service_name: service.name.clone(),
                    resource_id: format!("fake-resource-{}-{}", state.creations, service.name),
                    host: "services.test".into(),
                    port: 5432,
                };
                state.resources.insert(key, resource.clone());
                resource
            };
            bindings.extend(service.environment_bindings().into_iter().map(|binding| {
                RuntimeEnvironmentVariable {
                    name: binding.name,
                    value: format!(
                        "fake://{}/{}/{}",
                        resource.host, resource.port, resource.resource_id
                    ),
                }
            }));
            resources.push(resource);
        }
        Ok(crate::ports::ProvisionedServices {
            bindings,
            resources,
        })
    }

    async fn deprovision(
        &self,
        identity: &DeploymentIdentity,
        services: &[ServiceDeclaration],
    ) -> Result<()> {
        record_fake_call(&self.deprovision_calls, identity);
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        for service in services {
            state
                .resources
                .remove(&(identity.clone(), service.name.clone()));
        }
        Ok(())
    }
}

pub struct FakeSecretStore {
    values: Mutex<HashMap<(crate::SecretScope, String), String>>,
}

impl FakeSecretStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            values: Mutex::new(HashMap::new()),
        })
    }

    pub fn insert(
        &self,
        scope: crate::SecretScope,
        name: impl Into<String>,
        value: impl Into<String>,
    ) {
        self.values
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert((scope, name.into()), value.into());
    }
}

#[async_trait]
impl SecretStore for FakeSecretStore {
    async fn resolve_for_deployment(
        &self,
        _identity: &DeploymentIdentity,
        secrets: &[SecretReference],
    ) -> Result<Vec<RuntimeEnvironmentVariable>> {
        let values = self
            .values
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        secrets
            .iter()
            .map(|secret| {
                let value = values
                    .get(&(secret.scope, secret.name.clone()))
                    .ok_or_else(|| {
                        Error::InvalidRequest(format!(
                            "missing {} secret `{}`",
                            match secret.scope {
                                crate::SecretScope::Org => "org",
                                crate::SecretScope::Project => "project",
                            },
                            secret.name
                        ))
                    })?;
                Ok(RuntimeEnvironmentVariable {
                    name: secret.name.clone(),
                    value: value.clone(),
                })
            })
            .collect()
    }
}

struct FakeSandboxState {
    sessions: std::collections::HashMap<Uuid, FakeSandboxSession>,
    next_session: u128,
    lifecycle: Vec<(&'static str, Uuid)>,
    request: Option<SandboxRequest>,
    command: Option<SandboxCommand>,
    execute_error: Option<SandboxError>,
    execute_exit_code: i32,
    collect_error: Option<SandboxError>,
    transferred_files: Vec<SandboxFile>,
    output: Vec<SandboxFile>,
    failures: VecDeque<SandboxError>,
}

struct FakeSandboxSession {
    limits: SandboxLimits,
    phase: FakeSandboxPhase,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FakeSandboxPhase {
    Started,
    Transferred,
    Executed,
    Collected,
}

impl Default for FakeSandboxState {
    fn default() -> Self {
        Self {
            sessions: std::collections::HashMap::new(),
            next_session: 1,
            lifecycle: Vec::new(),
            request: None,
            command: None,
            execute_error: None,
            execute_exit_code: 0,
            collect_error: None,
            transferred_files: Vec::new(),
            output: Vec::new(),
            failures: VecDeque::new(),
        }
    }
}

/// Deterministic in-memory implementation of the sandbox boundary for core tests.
pub struct FakeSandbox {
    state: Mutex<FakeSandboxState>,
}

impl FakeSandbox {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeSandboxState::default()),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FakeSandboxState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn set_output(&self, files: Vec<SandboxFile>) {
        self.state().output = files;
    }

    /// Injects an error into the next Sandbox method call, regardless of method.
    pub fn fail_next(&self, error: SandboxError) {
        self.state().failures.push_back(error);
    }

    pub fn lifecycle(&self) -> Vec<(&'static str, Uuid)> {
        self.state().lifecycle.clone()
    }

    /// Returns the request passed to the most recently started session.
    pub fn start_request(&self) -> Option<SandboxRequest> {
        self.state().request.clone()
    }

    /// Returns the fixed command passed to the most recently executed session.
    pub fn command(&self) -> Option<SandboxCommand> {
        self.state().command.clone()
    }

    /// Returns files transferred into the most recently started session.
    pub fn transferred_files(&self) -> Vec<SandboxFile> {
        self.state().transferred_files.clone()
    }

    /// Makes the next execution fail with the supplied sandbox error.
    pub fn fail_execute(&self, error: SandboxError) {
        self.state().execute_error = Some(error);
    }

    pub fn set_execute_exit_code(&self, exit_code: i32) {
        self.state().execute_exit_code = exit_code;
    }

    pub fn fail_collect(&self, error: SandboxError) {
        self.state().collect_error = Some(error);
    }

    fn injected_failure(state: &mut FakeSandboxState) -> Option<SandboxError> {
        state.failures.pop_front()
    }
}

#[async_trait]
impl Sandbox for FakeSandbox {
    async fn start(&self, request: SandboxRequest) -> SandboxResult<SandboxSession> {
        let mut state = self.state();
        state.request = Some(request.clone());
        let session = SandboxSession {
            id: Uuid::from_u128(state.next_session),
        };
        state.lifecycle.push(("start", session.id));
        if let Some(error) = Self::injected_failure(&mut state) {
            return Err(error);
        }
        state.next_session += 1;
        state.sessions.insert(
            session.id,
            FakeSandboxSession {
                limits: request.limits().clone(),
                phase: FakeSandboxPhase::Started,
            },
        );
        Ok(session)
    }

    async fn transfer(&self, session: &SandboxSession, files: &[SandboxFile]) -> SandboxResult<()> {
        let mut state = self.state();
        state.lifecycle.push(("transfer", session.id));
        if let Some(error) = Self::injected_failure(&mut state) {
            return Err(error);
        }
        state.transferred_files = files.to_vec();
        let session_state = state
            .sessions
            .get_mut(&session.id)
            .ok_or_else(|| SandboxError::InvalidLifecycle("unknown session".into()))?;
        if session_state.phase != FakeSandboxPhase::Started {
            return Err(SandboxError::InvalidLifecycle(
                "transfer requires a newly started session".into(),
            ));
        }
        session_state.limits.validate_tree(files)?;
        session_state.phase = FakeSandboxPhase::Transferred;
        Ok(())
    }

    async fn execute(
        &self,
        session: &SandboxSession,
        command: SandboxCommand,
    ) -> SandboxResult<SandboxExecutionResult> {
        let mut state = self.state();
        state.lifecycle.push(("execute", session.id));
        if let Some(error) = Self::injected_failure(&mut state) {
            return Err(error);
        }
        state.command = Some(command);
        if let Some(error) = state.execute_error.take() {
            return Err(error);
        }
        let exit_code = state.execute_exit_code;
        let session_state = state
            .sessions
            .get_mut(&session.id)
            .ok_or_else(|| SandboxError::InvalidLifecycle("unknown session".into()))?;
        if session_state.phase != FakeSandboxPhase::Transferred {
            return Err(SandboxError::InvalidLifecycle(
                "execute requires transferred files".into(),
            ));
        }
        session_state.phase = FakeSandboxPhase::Executed;
        Ok(SandboxExecutionResult { exit_code })
    }

    async fn collect(&self, session: &SandboxSession) -> SandboxResult<SandboxOutput> {
        let mut state = self.state();
        state.lifecycle.push(("collect", session.id));
        if let Some(error) = state.collect_error.take() {
            return Err(error);
        }
        if let Some(error) = Self::injected_failure(&mut state) {
            return Err(error);
        }
        let output = state.output.clone();
        let session_state = state
            .sessions
            .get_mut(&session.id)
            .ok_or_else(|| SandboxError::InvalidLifecycle("unknown session".into()))?;
        if session_state.phase != FakeSandboxPhase::Executed {
            return Err(SandboxError::InvalidLifecycle(
                "collect requires a completed execution".into(),
            ));
        }
        session_state.limits.validate_tree(&output)?;
        session_state.phase = FakeSandboxPhase::Collected;
        Ok(SandboxOutput { files: output })
    }

    async fn destroy(&self, session: SandboxSession) -> SandboxResult<()> {
        let mut state = self.state();
        state.lifecycle.push(("destroy", session.id));
        if let Some(error) = Self::injected_failure(&mut state) {
            return Err(error);
        }
        state
            .sessions
            .remove(&session.id)
            .ok_or_else(|| SandboxError::InvalidLifecycle("unknown or destroyed session".into()))?;
        Ok(())
    }
}

#[derive(Default)]
struct RepositoryState {
    provisioned: Vec<String>,
    removed: Vec<String>,
    attached: Vec<String>,
    checkouts: Vec<(String, PathBuf)>,
    commits: Vec<(AttemptId, String)>,
    committed_specs: Vec<Option<String>>,
    published: Vec<(String, String)>,
    diff: RepoDiff,
    fail_provision: bool,
    checkout_failure: Option<String>,
    fail_push: bool,
}

pub struct FakeRepository {
    state: Mutex<RepositoryState>,
}

impl FakeRepository {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RepositoryState::default()),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, RepositoryState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn fail_provision(&self) {
        self.state().fail_provision = true;
    }

    pub fn fail_checkout(&self) {
        self.fail_checkout_with("clone rejected");
    }

    pub fn fail_checkout_with(&self, message: &str) {
        self.state().checkout_failure = Some(message.to_string());
    }

    pub fn fail_push(&self) {
        self.state().fail_push = true;
    }

    pub fn provisioned(&self) -> Vec<String> {
        self.state().provisioned.clone()
    }

    pub fn provisioned_url(&self) -> String {
        format!("file:///fake/{}.git", self.state().provisioned[0])
    }

    pub fn removed(&self) -> Vec<String> {
        self.state().removed.clone()
    }

    pub fn attached(&self) -> Vec<String> {
        self.state().attached.clone()
    }

    pub fn set_changes(&self, changed: bool) {
        let mut state = self.state();
        state.diff = RepoDiff {
            status: if changed {
                vec![" M src/main.rs".to_string()]
            } else {
                Vec::new()
            },
            diff: if changed {
                "diff --git a/src/main.rs b/src/main.rs\n".to_string()
            } else {
                String::new()
            },
            truncated: false,
        };
    }

    pub fn published_branches(&self) -> Vec<String> {
        self.state()
            .published
            .iter()
            .map(|(branch, _)| branch.clone())
            .collect()
    }

    pub fn commits(&self) -> usize {
        self.state().commits.len()
    }

    pub fn committed_specs(&self) -> Vec<Option<String>> {
        self.state().committed_specs.clone()
    }
}

#[async_trait]
impl Repository for FakeRepository {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn provision(&self, slug: &str) -> Result<String> {
        let mut state = self.state();
        if state.fail_provision {
            return Err(Error::Repository("provision rejected".into()));
        }
        if state.provisioned.iter().any(|existing| existing == slug) {
            return Err(Error::Repository("repository name already exists".into()));
        }
        state.provisioned.push(slug.to_string());
        Ok(format!("file:///fake/{slug}.git"))
    }

    fn validate_attached(&self, url: &str) -> Result<String> {
        if !url.starts_with("file://") {
            return Err(Error::InvalidRequest(
                "attached repository must be a file URL".into(),
            ));
        }
        self.state().attached.push(url.to_string());
        Ok(url.to_string())
    }

    async fn checkout(&self, project: &Project, dir: &Path) -> Result<()> {
        {
            let mut state = self.state();
            if let Some(message) = &state.checkout_failure {
                return Err(Error::Repository(message.clone()));
            }
            state
                .checkouts
                .push((project.slug.clone(), dir.to_path_buf()));
        }
        tokio::fs::create_dir_all(dir).await?;
        Ok(())
    }

    async fn head(&self, _dir: &Path) -> Result<String> {
        Ok("fake-base-commit".to_string())
    }

    async fn diff(&self, _dir: &Path) -> Result<RepoDiff> {
        Ok(self.state().diff.clone())
    }

    async fn publish_branch(
        &self,
        _project: &Project,
        _dir: &Path,
        branch: &str,
        message: &str,
    ) -> Result<()> {
        self.state()
            .published
            .push((branch.to_string(), message.to_string()));
        Ok(())
    }

    async fn commit_and_push(
        &self,
        _project: &Project,
        attempt: AttemptId,
        dir: &Path,
        summary: &str,
    ) -> Result<()> {
        let spec = tokio::fs::read_to_string(dir.join("SPEC.md")).await.ok();
        let mut state = self.state();
        if state.fail_push {
            return Err(Error::Repository("push rejected".into()));
        }
        state.commits.push((attempt, summary.to_string()));
        state.committed_specs.push(spec);
        Ok(())
    }

    async fn remove(&self, slug: &str) -> Result<()> {
        self.state().removed.push(slug.to_string());
        Ok(())
    }
}

#[derive(Default)]
struct AgentState {
    prompts: Vec<String>,
    result_contracts: Vec<String>,
    result: crate::domain::AgentResult,
    specs_seen: Vec<Option<String>>,
    commits_at_generate: Vec<usize>,
    scopes: Vec<crate::AttemptScope>,
    repository: Option<Arc<FakeRepository>>,
    gate: Option<Arc<Notify>>,
    barrier: Option<Arc<Barrier>>,
    hold: Option<Duration>,
}

pub struct FakeAgent {
    state: Mutex<AgentState>,
    app_spec_source: Mutex<String>,
    fail: AtomicBool,
    delete_spec: AtomicBool,
    calls: AtomicUsize,
    active: AtomicUsize,
    max_concurrent: AtomicUsize,
}

impl FakeAgent {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(AgentState::default()),
            app_spec_source: Mutex::new(
                "version = 1\nkind = \"static\"\nport = 8080\n\n[health_check]\nkind = \"http\"\npath = \"/\"\n".into(),
            ),
            fail: AtomicBool::new(false),
            delete_spec: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            max_concurrent: AtomicUsize::new(0),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, AgentState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn fail(&self) {
        self.fail.store(true, Ordering::SeqCst);
    }

    pub fn delete_spec_during_generation(&self) {
        self.delete_spec.store(true, Ordering::SeqCst);
    }

    pub fn observe_repository(&self, repository: Arc<FakeRepository>) {
        self.state().repository = Some(repository);
    }

    /// Blocks the first `generate` call until the returned permit is used.
    pub fn gate(&self) -> Arc<Notify> {
        let notify = Arc::new(Notify::new());
        self.state().gate = Some(Arc::clone(&notify));
        notify
    }

    pub fn barrier(&self, parties: usize) {
        self.state().barrier = Some(Arc::new(Barrier::new(parties)));
    }

    pub fn hold_for(&self, duration: Duration) {
        self.state().hold = Some(duration);
    }

    pub fn prompts(&self) -> Vec<String> {
        self.state().prompts.clone()
    }

    pub fn result_contracts(&self) -> Vec<String> {
        self.state().result_contracts.clone()
    }

    pub fn set_result(&self, result: crate::domain::AgentResult) {
        self.state().result = result;
    }

    pub fn specs_seen(&self) -> Vec<Option<String>> {
        self.state().specs_seen.clone()
    }

    pub fn commits_at_generate(&self) -> Vec<usize> {
        self.state().commits_at_generate.clone()
    }

    pub fn scopes(&self) -> Vec<crate::AttemptScope> {
        self.state().scopes.clone()
    }

    pub fn set_app_spec_source(&self, source: impl Into<String>) {
        *self
            .app_spec_source
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = source.into();
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent.load(Ordering::SeqCst)
    }

    pub async fn wait_until_generating(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.calls() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("agent never started");
    }
}

#[async_trait]
impl Agent for FakeAgent {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn generate(
        &self,
        request: &GenerationRequest,
        dir: &Path,
        scope: crate::AttemptScope,
    ) -> Result<GeneratedProject> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_concurrent.fetch_max(active, Ordering::SeqCst);

        let spec = tokio::fs::read_to_string(dir.join("SPEC.md")).await.ok();
        let (gate, barrier, hold, repository, result) = {
            let mut state = self.state();
            state.prompts.push(request.prompt.clone());
            state.result_contracts.push(request.result_contract.clone());
            state.specs_seen.push(spec);
            state.scopes.push(scope);
            self.calls.fetch_add(1, Ordering::SeqCst);
            let repository = state.repository.clone();
            (
                state.gate.take(),
                state.barrier.clone(),
                state.hold,
                repository,
                state.result.clone(),
            )
        };
        if let Some(repository) = repository {
            self.state().commits_at_generate.push(repository.commits());
        }
        if self.delete_spec.load(Ordering::SeqCst) {
            tokio::fs::remove_file(dir.join("SPEC.md")).await?;
        }
        if let Some(gate) = gate {
            gate.notified().await;
        }
        if let Some(barrier) = barrier {
            barrier.wait().await;
        }
        if let Some(hold) = hold {
            tokio::time::sleep(hold).await;
        }

        self.active.fetch_sub(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return Err(Error::Agent("generation rejected".into()));
        }

        tokio::fs::create_dir_all(dir).await?;
        tokio::fs::write(dir.join("index.html"), &request.prompt).await?;
        let app_spec_source = self
            .app_spec_source
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        tokio::fs::write(dir.join("workbench.app.toml"), app_spec_source).await?;
        Ok(GeneratedProject {
            dir: dir.to_path_buf(),
            result,
        })
    }
}

pub struct FakeSpecWriter {
    failure: AtomicBool,
    output: Mutex<Option<String>>,
}

impl FakeSpecWriter {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            failure: AtomicBool::new(false),
            output: Mutex::new(None),
        })
    }

    pub fn fail(&self) {
        self.failure.store(true, Ordering::SeqCst);
    }

    pub fn set_output(&self, output: impl Into<String>) {
        *self.output.lock().unwrap() = Some(output.into());
    }
}

#[async_trait]
impl SpecWriter for FakeSpecWriter {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn write_spec(
        &self,
        _revision: &DiscoveryRevision,
        request: &GenerationRequest,
    ) -> Result<String> {
        if self.failure.load(Ordering::SeqCst) {
            return Err(Error::Chat("model unavailable".into()));
        }
        if let Some(output) = self.output.lock().unwrap().clone() {
            return Ok(output);
        }
        Ok(request.prompt.clone())
    }
}

pub struct FakeBuilder {
    fail: AtomicBool,
    calls: AtomicUsize,
    images: Mutex<Vec<crate::OciImageDescriptor>>,
}

#[derive(Default)]
pub struct FakeRegistry {
    images: Mutex<std::collections::BTreeMap<(String, String), crate::OciImageDescriptor>>,
}

impl FakeRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

#[async_trait]
impl Registry for FakeRegistry {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn push(&self, _layout: &Path, image: &crate::OciImageDescriptor) -> Result<()> {
        self.images.lock().unwrap().insert(
            (image.repository.clone(), image.digest.as_str().to_string()),
            image.clone(),
        );
        Ok(())
    }

    async fn lookup(&self, repository: &str, digest: &crate::OciDigest) -> Result<bool> {
        Ok(self
            .images
            .lock()
            .unwrap()
            .contains_key(&(repository.to_string(), digest.as_str().to_string())))
    }

    async fn delete(
        &self,
        repository: &str,
        digest: &crate::OciDigest,
        references: ImageReferences,
    ) -> Result<bool> {
        if !references.may_delete() {
            return Ok(false);
        }
        Ok(self
            .images
            .lock()
            .unwrap()
            .remove(&(repository.to_string(), digest.as_str().to_string()))
            .is_some())
    }
}

impl FakeBuilder {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            fail: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
            images: Mutex::new(Vec::new()),
        })
    }

    pub fn fail(&self) {
        self.fail.store(true, Ordering::SeqCst);
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn images(&self) -> Vec<crate::OciImageDescriptor> {
        self.images
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

#[async_trait]
impl Builder for FakeBuilder {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn build(
        &self,
        project: &GeneratedProject,
        app_spec: &crate::AppSpec,
    ) -> Result<Artifact> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return Err(Error::Build("build rejected".into()));
        }
        let image = crate::OciImageDescriptor {
            repository: "fake/workbench".into(),
            digest: crate::OciDigest::parse(format!("sha256:{}", "a".repeat(64)))?,
            app_spec: app_spec.clone(),
        };
        self.images
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(image.clone());
        Ok(Artifact {
            dir: project.dir.clone(),
            image,
        })
    }
}

#[derive(Default)]
struct DeployerState {
    calls: Vec<String>,
    staged: Vec<AttemptId>,
    images: Vec<crate::OciImageDescriptor>,
    activated: Vec<AttemptId>,
    deactivated: Vec<ProjectId>,
    fail_stage: bool,
    fail_activate: bool,
    fail_ensure_running: Option<ProjectId>,
    reconciled: Vec<crate::domain::DesiredDeployment>,
    rollbacks: Vec<crate::domain::DeploymentRollback>,
}

pub struct FakeDeployer {
    state: Mutex<DeployerState>,
}

#[derive(Default)]
pub struct FakeIngress {
    routes: Mutex<HashMap<crate::Hostname, IngressRoute>>,
    tls_ready: std::sync::atomic::AtomicBool,
}

impl FakeIngress {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub fn routes(&self) -> Vec<IngressRoute> {
        self.routes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect()
    }

    pub fn set_tls_ready(&self, ready: bool) {
        self.tls_ready
            .store(ready, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait]
impl Ingress for FakeIngress {
    fn name(&self) -> &'static str {
        "fake-ingress"
    }
    async fn switch(&self, route: &IngressRoute) -> Result<crate::Hostname> {
        let mut routes = self.routes.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = routes.get(&route.hostname) {
            if existing.project_id != route.project_id {
                return Err(crate::Error::Conflict(format!(
                    "hostname {} is already routed by another project",
                    route.hostname
                )));
            }
            if existing.kind == crate::ports::IngressRouteKind::Preview
                && route.kind == crate::ports::IngressRouteKind::Preview
                && existing.attempt_id != route.attempt_id
            {
                return Err(crate::Error::Conflict(format!(
                    "preview hostname {} is already routed by another attempt",
                    route.hostname
                )));
            }
        }
        routes.insert(route.hostname.clone(), route.clone());
        Ok(route.hostname.clone())
    }
    async fn remove(&self, route: &IngressRoute) -> Result<()> {
        let mut routes = self.routes.lock().unwrap_or_else(|p| p.into_inner());
        if routes
            .get(&route.hostname)
            .is_some_and(|existing| existing.project_id == route.project_id)
        {
            routes.remove(&route.hostname);
        }
        Ok(())
    }
    async fn tls_ready(&self, _hostname: &str) -> Result<bool> {
        Ok(self.tls_ready.load(std::sync::atomic::Ordering::SeqCst))
    }
}

impl FakeDeployer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(DeployerState::default()),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, DeployerState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn fail_stage(&self) {
        self.state().fail_stage = true;
    }

    pub fn fail_activate(&self) {
        self.state().fail_activate = true;
    }

    pub fn fail_ensure_running_for(&self, project_id: ProjectId) {
        self.state().fail_ensure_running = Some(project_id);
    }

    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }

    pub fn staged(&self) -> Vec<AttemptId> {
        self.state().staged.clone()
    }

    pub fn images(&self) -> Vec<crate::OciImageDescriptor> {
        self.state().images.clone()
    }

    pub fn activated(&self) -> Vec<AttemptId> {
        self.state().activated.clone()
    }

    pub fn deactivated(&self) -> Vec<ProjectId> {
        self.state().deactivated.clone()
    }

    pub fn reconciled(&self) -> Vec<crate::domain::DesiredDeployment> {
        self.state().reconciled.clone()
    }

    pub fn rollbacks(&self) -> Vec<crate::domain::DeploymentRollback> {
        self.state().rollbacks.clone()
    }
}

#[async_trait]
impl Deployer for FakeDeployer {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn stage(
        &self,
        artifact: &Artifact,
        project: &Project,
        attempt: AttemptId,
    ) -> Result<Deployment> {
        let mut state = self.state();
        if state.fail_stage {
            return Err(Error::Deploy("stage rejected".into()));
        }
        state.calls.push(format!("stage:{attempt}"));
        state.staged.push(attempt);
        state.images.push(artifact.image.clone());
        Ok(Deployment {
            url: project.url.clone(),
            target: format!("/fake/{}", attempt),
            adapter: self.name().to_string(),
            candidate: None,
        })
    }

    async fn activate(
        &self,
        _project: &Project,
        attempt: AttemptId,
        _deployment: &Deployment,
    ) -> Result<()> {
        let mut state = self.state();
        state.calls.push(format!("activate:{attempt}"));
        if state.fail_activate {
            return Err(Error::Deploy("activate rejected".into()));
        }
        state.activated.push(attempt);
        Ok(())
    }

    async fn ensure_running(
        &self,
        project: &Project,
        attempt: AttemptId,
        _deployment: &Deployment,
    ) -> Result<()> {
        let mut state = self.state();
        state
            .calls
            .push(format!("ensure-running:{}:{attempt}", project.id));
        if state.fail_ensure_running == Some(project.id) {
            return Err(Error::Deploy("container recovery rejected".into()));
        }
        Ok(())
    }

    async fn deactivate(&self, project: &Project) -> Result<()> {
        let mut state = self.state();
        state.calls.push(format!("deactivate:{}", project.id));
        state.deactivated.push(project.id);
        Ok(())
    }

    async fn rollback(
        &self,
        _project: &Project,
        rollback: &crate::domain::DeploymentRollback,
    ) -> Result<()> {
        let mut state = self.state();
        state
            .calls
            .push(format!("rollback:{}", rollback.failed_attempt));
        if let Some(previous) = &rollback.previous {
            state.activated.push(previous.attempt_id);
        }
        state.rollbacks.push(rollback.clone());
        Ok(())
    }

    async fn reconcile(&self, desired: &[crate::domain::DesiredDeployment]) -> Result<()> {
        let mut state = self.state();
        state.calls.push(format!("reconcile:{}", desired.len()));
        state.reconciled = desired.to_vec();
        Ok(())
    }
}

/// Wraps a real store and suppresses the queue wakeup, so dispatch must fall
/// back to polling. A store that cannot notify is still correct by contract.
pub struct NoWakeupStore {
    pub inner: Arc<dyn Store>,
    pub answer_after_open: Option<String>,
    pub decision_kind_calls: Option<Arc<AtomicUsize>>,
    pub decision_answer_calls: Option<Arc<AtomicUsize>>,
}

#[async_trait]
impl Store for NoWakeupStore {
    async fn create_org(
        &self,
        name: Option<&str>,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Org> {
        self.inner.create_org(name, subject, username).await
    }
    async fn list_orgs(&self, subject: &str) -> Result<Vec<crate::domain::OrgWithRole>> {
        self.inner.list_orgs(subject).await
    }
    async fn get_org(&self, id: uuid::Uuid, subject: &str) -> Result<Option<crate::domain::Org>> {
        self.inner.get_org(id, subject).await
    }
    async fn rename_org(
        &self,
        id: uuid::Uuid,
        actor: &str,
        name: &str,
    ) -> Result<Option<crate::domain::Org>> {
        self.inner.rename_org(id, actor, name).await
    }
    async fn soft_delete_org(&self, id: uuid::Uuid, actor: &str) -> Result<bool> {
        self.inner.soft_delete_org(id, actor).await
    }
    async fn list_memberships(
        &self,
        id: uuid::Uuid,
        actor: &str,
    ) -> Result<Vec<crate::domain::Membership>> {
        self.inner.list_memberships(id, actor).await
    }
    async fn change_membership_role(
        &self,
        id: uuid::Uuid,
        actor: &str,
        subject: &str,
        role: crate::domain::Role,
    ) -> Result<Option<crate::domain::Membership>> {
        self.inner
            .change_membership_role(id, actor, subject, role)
            .await
    }
    async fn remove_membership(&self, id: uuid::Uuid, actor: &str, subject: &str) -> Result<bool> {
        self.inner.remove_membership(id, actor, subject).await
    }
    async fn create_invite(
        &self,
        org_id: uuid::Uuid,
        actor: &str,
        role: crate::domain::Role,
    ) -> Result<crate::domain::CreatedInvite> {
        self.inner.create_invite(org_id, actor, role).await
    }
    async fn list_invites(
        &self,
        org_id: uuid::Uuid,
        actor: &str,
    ) -> Result<Vec<crate::domain::Invite>> {
        self.inner.list_invites(org_id, actor).await
    }
    async fn revoke_invite(
        &self,
        org_id: uuid::Uuid,
        actor: &str,
        invite_id: uuid::Uuid,
    ) -> Result<bool> {
        self.inner.revoke_invite(org_id, actor, invite_id).await
    }
    async fn redeem_invite(
        &self,
        token: &str,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Membership> {
        self.inner.redeem_invite(token, subject, username).await
    }
    async fn create_api_token(
        &self,
        subject: &str,
        username: &str,
        name: &str,
    ) -> Result<crate::domain::CreatedApiToken> {
        self.inner.create_api_token(subject, username, name).await
    }
    async fn list_api_tokens(&self, subject: &str) -> Result<Vec<crate::domain::ApiToken>> {
        self.inner.list_api_tokens(subject).await
    }
    async fn revoke_api_token(&self, subject: &str, id: uuid::Uuid) -> Result<bool> {
        self.inner.revoke_api_token(subject, id).await
    }
    async fn lookup_api_token(&self, token_hash: &str) -> Result<Option<crate::domain::Actor>> {
        self.inner.lookup_api_token(token_hash).await
    }
    async fn actor_for_subject(
        &self,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Actor> {
        self.inner.actor_for_subject(subject, username).await
    }
    async fn get_workflow_policy(
        &self,
        org_id: uuid::Uuid,
    ) -> Result<Option<crate::domain::WorkflowPolicy>> {
        self.inner.get_workflow_policy(org_id).await
    }
    async fn patch_workflow_policy(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        patch: crate::domain::WorkflowPolicyPatch,
    ) -> Result<crate::domain::WorkflowPolicy> {
        self.inner
            .patch_workflow_policy(org_id, actor_subject, patch)
            .await
    }
    async fn get_project_workflow_overrides(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::domain::ProjectWorkflowOverrides>> {
        self.inner.get_project_workflow_overrides(project_id).await
    }
    async fn patch_project_workflow_overrides(
        &self,
        project_id: ProjectId,
        patch: crate::domain::ProjectWorkflowGatePatch,
    ) -> Result<()> {
        self.inner
            .patch_project_workflow_overrides(project_id, patch)
            .await
    }
    async fn get_workflow_settings(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::domain::WorkflowSettings>> {
        self.inner.get_workflow_settings(project_id).await
    }
    async fn insert_project(
        &self,
        project: Project,
        stages: Vec<crate::domain::BoardStage>,
    ) -> Result<()> {
        self.inner.insert_project(project, stages).await
    }
    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>> {
        self.inner.get_project(id).await
    }
    async fn get_project_by_org_slug(
        &self,
        org_id: uuid::Uuid,
        slug: &str,
    ) -> Result<Option<Project>> {
        self.inner.get_project_by_org_slug(org_id, slug).await
    }
    async fn get_project_by_org_and_slug(
        &self,
        org_slug: &str,
        project_slug: &str,
    ) -> Result<Option<Project>> {
        self.inner
            .get_project_by_org_and_slug(org_slug, project_slug)
            .await
    }
    async fn get_project_by_repository_url(&self, repository_url: &str) -> Result<Option<Project>> {
        self.inner
            .get_project_by_repository_url(repository_url)
            .await
    }
    async fn list_projects(&self) -> Result<Vec<Project>> {
        self.inner.list_projects().await
    }
    async fn update_project(&self, project: Project) -> Result<bool> {
        self.inner.update_project(project).await
    }
    async fn soft_delete_project(
        &self,
        id: ProjectId,
        deleted_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool> {
        self.inner.soft_delete_project(id, deleted_at).await
    }
    async fn touch_project(&self, id: ProjectId) -> Result<()> {
        self.inner.touch_project(id).await
    }
    async fn insert_workspace(&self, workspace: CodeWorkspace) -> Result<()> {
        self.inner.insert_workspace(workspace).await
    }
    async fn get_workspace(&self, id: CodeWorkspaceId) -> Result<Option<CodeWorkspace>> {
        self.inner.get_workspace(id).await
    }
    async fn get_open_workspace(&self, thread: ThreadId) -> Result<Option<CodeWorkspace>> {
        self.inner.get_open_workspace(thread).await
    }
    async fn update_workspace(&self, workspace: CodeWorkspace) -> Result<()> {
        self.inner.update_workspace(workspace).await
    }
    async fn insert_attempt(&self, attempt: Attempt) -> Result<()> {
        self.inner.insert_attempt(attempt).await
    }
    async fn file_decision(
        &self,
        draft: &crate::store::DecisionDraft,
    ) -> Result<crate::store::FileDecisionResult> {
        self.inner.file_decision(draft).await
    }
    async fn file_decisions(
        &self,
        drafts: &[crate::store::DecisionDraft],
    ) -> Result<Vec<crate::store::FileDecisionResult>> {
        self.inner.file_decisions(drafts).await
    }
    async fn open_gate_decision(
        &self,
        draft: &crate::store::DecisionDraft,
        gate: crate::domain::WorkflowGate,
        waiting_stage: crate::domain::Stage,
        checkpoint: crate::domain::GateCheckpoint,
    ) -> Result<crate::store::OpenGateDecisionResult> {
        let opened = self
            .inner
            .open_gate_decision(draft, gate, waiting_stage, checkpoint)
            .await?;
        if let Some(answer) = &self.answer_after_open {
            let project = self
                .inner
                .get_project(opened.attempt.project_id)
                .await?
                .ok_or(crate::Error::ProjectNotFound(opened.attempt.project_id))?;
            self.inner
                .answer_decision(
                    project.org_id,
                    "owner",
                    opened.decision.id,
                    &crate::domain::DecisionAnswerCommand::no_action(answer),
                    crate::domain::now(),
                )
                .await?;
        }
        Ok(opened)
    }
    async fn decision_inbox(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        mark_seen: bool,
    ) -> Result<crate::store::DecisionInbox> {
        self.inner.decision_inbox(org_id, subject, mark_seen).await
    }
    async fn answer_decision(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
        command: &crate::domain::DecisionAnswerCommand,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<crate::store::DecisionAnswerResult> {
        if let Some(calls) = &self.decision_answer_calls {
            calls.fetch_add(1, Ordering::SeqCst);
        }
        self.inner
            .answer_decision(org_id, subject, decision_id, command, at)
            .await
    }
    async fn answer_decisions(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_ids: &[uuid::Uuid],
        kind: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<crate::domain::DecisionAnswerEvent>> {
        self.inner
            .answer_decisions(org_id, subject, decision_ids, kind, at)
            .await
    }
    async fn decision_history(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
    ) -> Result<crate::store::DecisionHistory> {
        self.inner
            .decision_history(org_id, subject, decision_id)
            .await
    }
    async fn decision_project_id(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
    ) -> Result<uuid::Uuid> {
        self.inner
            .decision_project_id(org_id, subject, decision_id)
            .await
    }
    async fn decision_kind(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
    ) -> Result<String> {
        if let Some(calls) = &self.decision_kind_calls {
            calls.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.decision_kind(org_id, subject, decision_id).await
    }
    async fn insert_attempt_with_revision(
        &self,
        attempt: Attempt,
        created_by: &str,
    ) -> Result<Attempt> {
        self.inner
            .insert_attempt_with_revision(attempt, created_by)
            .await
    }
    async fn get_discovery_revision(
        &self,
        project: ProjectId,
        counter: i64,
    ) -> Result<Option<DiscoveryRevision>> {
        self.inner.get_discovery_revision(project, counter).await
    }
    async fn record_registry_image(&self, record: crate::store::RegistryImageRecord) -> Result<()> {
        self.inner.record_registry_image(record).await
    }
    async fn registry_cleanup_candidates(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<(String, crate::OciDigest)>> {
        self.inner.registry_cleanup_candidates(now, limit).await
    }
    async fn claim_registry_image_for_cleanup(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        self.inner
            .claim_registry_image_for_cleanup(now, repository, digest)
            .await
    }
    async fn forget_registry_image(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        self.inner
            .forget_registry_image(now, repository, digest)
            .await
    }
    async fn record_model_usage(&self, usage: crate::domain::ModelUsage) -> Result<bool> {
        self.inner.record_model_usage(usage).await
    }

    async fn reserve_model_tokens(&self, attempt_id: AttemptId, tokens: i64) -> Result<bool> {
        self.inner.reserve_model_tokens(attempt_id, tokens).await
    }

    async fn release_model_tokens(&self, attempt_id: AttemptId, tokens: i64) -> Result<bool> {
        self.inner.release_model_tokens(attempt_id, tokens).await
    }
    async fn model_usage_totals(
        &self,
        org_id: crate::domain::OrgId,
        project_id: Option<ProjectId>,
        month: chrono::NaiveDate,
    ) -> Result<crate::store::UsageTotals> {
        self.inner
            .model_usage_totals(org_id, project_id, month)
            .await
    }
    async fn get_model_reservation(
        &self,
        attempt_id: AttemptId,
    ) -> Result<Option<crate::domain::ModelReservation>> {
        self.inner.get_model_reservation(attempt_id).await
    }
    async fn reconcile_model_reservation(
        &self,
        attempt_id: AttemptId,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<crate::domain::ModelReservation>> {
        self.inner.reconcile_model_reservation(attempt_id, at).await
    }
    async fn release_model_reservation(
        &self,
        attempt_id: AttemptId,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool> {
        self.inner.release_model_reservation(attempt_id, at).await
    }
    async fn get_attempt(&self, id: AttemptId) -> Result<Option<Attempt>> {
        self.inner.get_attempt(id).await
    }
    async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>> {
        self.inner.list_attempts(project).await
    }
    async fn update_attempt(&self, attempt: Attempt) -> Result<()> {
        self.inner.update_attempt(attempt).await
    }
    async fn claim_next_attempt(&self) -> Result<Option<Attempt>> {
        self.inner.claim_next_attempt().await
    }
    fn wakeup(&self) -> Option<std::sync::Arc<tokio::sync::Notify>> {
        None
    }
    async fn fail_running_attempts(&self, reason: &str) -> Result<Vec<Attempt>> {
        self.inner.fail_running_attempts(reason).await
    }
    async fn counts(&self) -> Result<Counts> {
        self.inner.counts().await
    }
}

/// Wraps a real store and forces project inserts to fail, for rollback tests.
pub struct InsertFailingStore {
    pub inner: Arc<dyn Store>,
    pub message: String,
}

#[async_trait]
impl Store for InsertFailingStore {
    async fn create_org(
        &self,
        name: Option<&str>,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Org> {
        self.inner.create_org(name, subject, username).await
    }
    async fn list_orgs(&self, subject: &str) -> Result<Vec<crate::domain::OrgWithRole>> {
        self.inner.list_orgs(subject).await
    }
    async fn get_org(&self, id: uuid::Uuid, subject: &str) -> Result<Option<crate::domain::Org>> {
        self.inner.get_org(id, subject).await
    }
    async fn rename_org(
        &self,
        id: uuid::Uuid,
        actor: &str,
        name: &str,
    ) -> Result<Option<crate::domain::Org>> {
        self.inner.rename_org(id, actor, name).await
    }
    async fn soft_delete_org(&self, id: uuid::Uuid, actor: &str) -> Result<bool> {
        self.inner.soft_delete_org(id, actor).await
    }
    async fn list_memberships(
        &self,
        id: uuid::Uuid,
        actor: &str,
    ) -> Result<Vec<crate::domain::Membership>> {
        self.inner.list_memberships(id, actor).await
    }
    async fn change_membership_role(
        &self,
        id: uuid::Uuid,
        actor: &str,
        subject: &str,
        role: crate::domain::Role,
    ) -> Result<Option<crate::domain::Membership>> {
        self.inner
            .change_membership_role(id, actor, subject, role)
            .await
    }
    async fn remove_membership(&self, id: uuid::Uuid, actor: &str, subject: &str) -> Result<bool> {
        self.inner.remove_membership(id, actor, subject).await
    }
    async fn create_invite(
        &self,
        org_id: uuid::Uuid,
        actor: &str,
        role: crate::domain::Role,
    ) -> Result<crate::domain::CreatedInvite> {
        self.inner.create_invite(org_id, actor, role).await
    }
    async fn list_invites(
        &self,
        org_id: uuid::Uuid,
        actor: &str,
    ) -> Result<Vec<crate::domain::Invite>> {
        self.inner.list_invites(org_id, actor).await
    }
    async fn revoke_invite(
        &self,
        org_id: uuid::Uuid,
        actor: &str,
        invite_id: uuid::Uuid,
    ) -> Result<bool> {
        self.inner.revoke_invite(org_id, actor, invite_id).await
    }
    async fn redeem_invite(
        &self,
        token: &str,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Membership> {
        self.inner.redeem_invite(token, subject, username).await
    }
    async fn create_api_token(
        &self,
        subject: &str,
        username: &str,
        name: &str,
    ) -> Result<crate::domain::CreatedApiToken> {
        self.inner.create_api_token(subject, username, name).await
    }
    async fn list_api_tokens(&self, subject: &str) -> Result<Vec<crate::domain::ApiToken>> {
        self.inner.list_api_tokens(subject).await
    }
    async fn revoke_api_token(&self, subject: &str, id: uuid::Uuid) -> Result<bool> {
        self.inner.revoke_api_token(subject, id).await
    }
    async fn lookup_api_token(&self, token_hash: &str) -> Result<Option<crate::domain::Actor>> {
        self.inner.lookup_api_token(token_hash).await
    }
    async fn actor_for_subject(
        &self,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Actor> {
        self.inner.actor_for_subject(subject, username).await
    }
    async fn get_workflow_policy(
        &self,
        org_id: uuid::Uuid,
    ) -> Result<Option<crate::domain::WorkflowPolicy>> {
        self.inner.get_workflow_policy(org_id).await
    }
    async fn patch_workflow_policy(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        patch: crate::domain::WorkflowPolicyPatch,
    ) -> Result<crate::domain::WorkflowPolicy> {
        self.inner
            .patch_workflow_policy(org_id, actor_subject, patch)
            .await
    }
    async fn get_project_workflow_overrides(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::domain::ProjectWorkflowOverrides>> {
        self.inner.get_project_workflow_overrides(project_id).await
    }
    async fn patch_project_workflow_overrides(
        &self,
        project_id: ProjectId,
        patch: crate::domain::ProjectWorkflowGatePatch,
    ) -> Result<()> {
        self.inner
            .patch_project_workflow_overrides(project_id, patch)
            .await
    }
    async fn get_workflow_settings(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::domain::WorkflowSettings>> {
        self.inner.get_workflow_settings(project_id).await
    }
    async fn insert_project(
        &self,
        _project: Project,
        _stages: Vec<crate::domain::BoardStage>,
    ) -> Result<()> {
        Err(Error::Store(self.message.clone()))
    }

    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>> {
        self.inner.get_project(id).await
    }

    async fn get_project_by_org_slug(
        &self,
        org_id: uuid::Uuid,
        slug: &str,
    ) -> Result<Option<Project>> {
        self.inner.get_project_by_org_slug(org_id, slug).await
    }
    async fn get_project_by_org_and_slug(
        &self,
        org_slug: &str,
        project_slug: &str,
    ) -> Result<Option<Project>> {
        self.inner
            .get_project_by_org_and_slug(org_slug, project_slug)
            .await
    }
    async fn get_project_by_repository_url(&self, repository_url: &str) -> Result<Option<Project>> {
        self.inner
            .get_project_by_repository_url(repository_url)
            .await
    }

    async fn list_projects(&self) -> Result<Vec<Project>> {
        self.inner.list_projects().await
    }

    async fn update_project(&self, project: Project) -> Result<bool> {
        self.inner.update_project(project).await
    }

    async fn soft_delete_project(
        &self,
        id: ProjectId,
        deleted_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool> {
        self.inner.soft_delete_project(id, deleted_at).await
    }

    async fn touch_project(&self, id: ProjectId) -> Result<()> {
        self.inner.touch_project(id).await
    }
    async fn insert_workspace(&self, workspace: CodeWorkspace) -> Result<()> {
        self.inner.insert_workspace(workspace).await
    }
    async fn get_workspace(&self, id: CodeWorkspaceId) -> Result<Option<CodeWorkspace>> {
        self.inner.get_workspace(id).await
    }
    async fn get_open_workspace(&self, thread: ThreadId) -> Result<Option<CodeWorkspace>> {
        self.inner.get_open_workspace(thread).await
    }
    async fn update_workspace(&self, workspace: CodeWorkspace) -> Result<()> {
        self.inner.update_workspace(workspace).await
    }

    async fn insert_attempt(&self, attempt: Attempt) -> Result<()> {
        self.inner.insert_attempt(attempt).await
    }

    async fn file_decision(
        &self,
        draft: &crate::store::DecisionDraft,
    ) -> Result<crate::store::FileDecisionResult> {
        self.inner.file_decision(draft).await
    }

    async fn file_decisions(
        &self,
        drafts: &[crate::store::DecisionDraft],
    ) -> Result<Vec<crate::store::FileDecisionResult>> {
        self.inner.file_decisions(drafts).await
    }
    async fn open_gate_decision(
        &self,
        draft: &crate::store::DecisionDraft,
        gate: crate::domain::WorkflowGate,
        waiting_stage: crate::domain::Stage,
        checkpoint: crate::domain::GateCheckpoint,
    ) -> Result<crate::store::OpenGateDecisionResult> {
        self.inner
            .open_gate_decision(draft, gate, waiting_stage, checkpoint)
            .await
    }
    async fn decision_inbox(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        mark_seen: bool,
    ) -> Result<crate::store::DecisionInbox> {
        self.inner.decision_inbox(org_id, subject, mark_seen).await
    }
    async fn answer_decision(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
        command: &crate::domain::DecisionAnswerCommand,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<crate::store::DecisionAnswerResult> {
        self.inner
            .answer_decision(org_id, subject, decision_id, command, at)
            .await
    }
    async fn answer_decisions(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_ids: &[uuid::Uuid],
        kind: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<crate::domain::DecisionAnswerEvent>> {
        self.inner
            .answer_decisions(org_id, subject, decision_ids, kind, at)
            .await
    }
    async fn decision_history(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
    ) -> Result<crate::store::DecisionHistory> {
        self.inner
            .decision_history(org_id, subject, decision_id)
            .await
    }
    async fn decision_project_id(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
    ) -> Result<uuid::Uuid> {
        self.inner
            .decision_project_id(org_id, subject, decision_id)
            .await
    }
    async fn decision_kind(
        &self,
        org_id: uuid::Uuid,
        subject: &str,
        decision_id: uuid::Uuid,
    ) -> Result<String> {
        self.inner.decision_kind(org_id, subject, decision_id).await
    }
    async fn insert_attempt_with_revision(
        &self,
        attempt: Attempt,
        created_by: &str,
    ) -> Result<Attempt> {
        self.inner
            .insert_attempt_with_revision(attempt, created_by)
            .await
    }

    async fn record_registry_image(&self, record: crate::store::RegistryImageRecord) -> Result<()> {
        self.inner.record_registry_image(record).await
    }
    async fn registry_cleanup_candidates(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<(String, crate::OciDigest)>> {
        self.inner.registry_cleanup_candidates(now, limit).await
    }
    async fn claim_registry_image_for_cleanup(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        self.inner
            .claim_registry_image_for_cleanup(now, repository, digest)
            .await
    }
    async fn forget_registry_image(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        self.inner
            .forget_registry_image(now, repository, digest)
            .await
    }
    async fn record_model_usage(&self, usage: crate::domain::ModelUsage) -> Result<bool> {
        self.inner.record_model_usage(usage).await
    }

    async fn reserve_model_tokens(&self, _: AttemptId, _: i64) -> Result<bool> {
        Ok(false)
    }

    async fn release_model_tokens(&self, _: AttemptId, _: i64) -> Result<bool> {
        Ok(false)
    }
    async fn model_usage_totals(
        &self,
        org_id: crate::domain::OrgId,
        project_id: Option<ProjectId>,
        month: chrono::NaiveDate,
    ) -> Result<crate::store::UsageTotals> {
        self.inner
            .model_usage_totals(org_id, project_id, month)
            .await
    }
    async fn get_model_reservation(
        &self,
        attempt_id: AttemptId,
    ) -> Result<Option<crate::domain::ModelReservation>> {
        self.inner.get_model_reservation(attempt_id).await
    }
    async fn reconcile_model_reservation(
        &self,
        attempt_id: AttemptId,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<crate::domain::ModelReservation>> {
        self.inner.reconcile_model_reservation(attempt_id, at).await
    }
    async fn release_model_reservation(
        &self,
        attempt_id: AttemptId,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool> {
        self.inner.release_model_reservation(attempt_id, at).await
    }
    async fn get_attempt(&self, id: AttemptId) -> Result<Option<Attempt>> {
        self.inner.get_attempt(id).await
    }

    async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>> {
        self.inner.list_attempts(project).await
    }

    async fn update_attempt(&self, attempt: Attempt) -> Result<()> {
        self.inner.update_attempt(attempt).await
    }

    async fn claim_next_attempt(&self) -> Result<Option<Attempt>> {
        self.inner.claim_next_attempt().await
    }

    fn wakeup(&self) -> Option<std::sync::Arc<tokio::sync::Notify>> {
        // No wakeup: dispatch falls back to polling, which is what the queue
        // spec requires to be sufficient on its own.
        None
    }

    async fn fail_running_attempts(&self, reason: &str) -> Result<Vec<Attempt>> {
        self.inner.fail_running_attempts(reason).await
    }

    async fn counts(&self) -> Result<Counts> {
        self.inner.counts().await
    }
}

/// One pre-recorded assistant turn for [`ScriptedChatModel`].
pub struct ScriptedTurn {
    pub text: String,
    pub tool_calls: Vec<ChatToolCall>,
}

impl ScriptedTurn {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tool_calls: Vec::new(),
        }
    }

    pub fn with_tools(text: impl Into<String>, tool_calls: Vec<ChatToolCall>) -> Self {
        Self {
            text: text.into(),
            tool_calls,
        }
    }
}

/// Replays turns in order and streams text one character at a time, so tests
/// exercise the same delta path as a real provider.
pub struct ScriptedChatModel {
    turns: Mutex<VecDeque<ScriptedTurn>>,
    calls: AtomicUsize,
}

impl ScriptedChatModel {
    pub fn new(turns: Vec<ScriptedTurn>) -> Arc<Self> {
        Arc::new(Self {
            turns: Mutex::new(turns.into()),
            calls: AtomicUsize::new(0),
        })
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn next_turn(&self) -> ScriptedTurn {
        self.turns
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pop_front()
            .unwrap_or_else(|| ScriptedTurn::text(""))
    }
}

#[async_trait]
impl ChatModel for ScriptedChatModel {
    fn name(&self) -> &'static str {
        "scripted"
    }

    async fn chat(
        &self,
        _messages: Vec<ChatMessage>,
        _tools: Vec<ToolDefinition>,
        deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let turn = self.next_turn();
        for character in turn.text.chars() {
            if deltas
                .send(ChatDelta::Text(character.to_string()))
                .await
                .is_err()
            {
                break;
            }
        }
        Ok(ChatTurn {
            text: turn.text,
            reasoning: String::new(),
            tool_calls: turn.tool_calls,
        })
    }
}

/// In-memory session store for surface tests. Production uses `SqliteStore`.
pub struct MemorySessionStore {
    sessions: Mutex<std::collections::HashMap<String, Session>>,
}

impl MemorySessionStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            sessions: Mutex::new(std::collections::HashMap::new()),
        })
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

#[async_trait]
impl SessionStore for MemorySessionStore {
    async fn insert_session(&self, session: Session) -> Result<()> {
        self.lock().insert(session.token_hash.clone(), session);
        Ok(())
    }

    async fn get_session(&self, token_hash: &str) -> Result<Option<Session>> {
        Ok(self.lock().get(token_hash).cloned())
    }

    async fn delete_session(&self, token_hash: &str) -> Result<()> {
        self.lock().remove(token_hash);
        Ok(())
    }

    async fn prune_expired_sessions(&self, now: chrono::DateTime<chrono::Utc>) -> Result<usize> {
        let mut sessions = self.lock();
        let before = sessions.len();
        sessions.retain(|_, session| session.expires_at > now);
        Ok(before - sessions.len())
    }
}

/// A provider that always returns the same identity and a predictable login
/// URL, so surface tests never need a live identity provider.
pub struct ScriptedAuthProvider {
    identity: Identity,
    starts: AtomicUsize,
    fail_complete: AtomicBool,
}

impl ScriptedAuthProvider {
    pub fn new(identity: Identity) -> Arc<Self> {
        Arc::new(Self {
            identity,
            starts: AtomicUsize::new(0),
            fail_complete: AtomicBool::new(false),
        })
    }

    pub fn fail_complete(&self) {
        self.fail_complete.store(true, Ordering::SeqCst);
    }

    pub fn starts(&self) -> usize {
        self.starts.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl AuthProvider for ScriptedAuthProvider {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn issuer(&self) -> Option<&str> {
        Some("https://idp.example.test")
    }

    async fn begin(&self) -> Result<AuthorizationStart> {
        let index = self.starts.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(AuthorizationStart {
            url: format!("https://idp.example.test/authorize?state=state-{index}"),
            state: format!("state-{index}"),
            nonce: format!("nonce-{index}"),
            code_verifier: format!("verifier-{index}"),
        })
    }

    async fn complete(&self, _code: &str, _pending: &PendingLogin) -> Result<CompletedLogin> {
        if self.fail_complete.load(Ordering::SeqCst) {
            return Err(Error::Auth("provider rejected the code".into()));
        }
        Ok(CompletedLogin {
            identity: self.identity.clone(),
            id_token: Some("scripted-id-token".into()),
        })
    }

    async fn logout_url(&self, _id_token: Option<&str>) -> Option<String> {
        Some("https://idp.example.test/logout".into())
    }
}

/// Deterministic check runner: every check succeeds without a toolchain.
pub struct FakeCheckRunner;

#[async_trait]
impl crate::ports::CheckRunner for FakeCheckRunner {
    async fn run(
        &self,
        _dir: &Path,
        check: crate::domain::CheckKind,
        _target_dir: &Path,
    ) -> Result<crate::domain::CheckResult> {
        Ok(crate::domain::CheckResult {
            check,
            exit_code: 0,
            output: format!("{} ok", check.as_str()),
            truncated: false,
            timed_out: false,
            duration_ms: 1,
        })
    }
}

/// Records pull requests and returns one stable URL.
pub struct FakePullRequests {
    state: Mutex<Vec<NewPullRequest>>,
}

impl FakePullRequests {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(Vec::new()),
        })
    }

    pub fn requests(&self) -> Vec<NewPullRequest> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

impl Default for FakePullRequests {
    fn default() -> Self {
        Self {
            state: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl crate::ports::PullRequests for FakePullRequests {
    fn supports(&self) -> bool {
        true
    }

    async fn open(&self, _project: &Project, request: NewPullRequest) -> Result<PullRequest> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(request);
        Ok(PullRequest {
            number: 1,
            url: "https://forge.test/cedricziel/workbench/pulls/1".to_string(),
        })
    }

    async fn find(&self, _project: &Project, _branch: &str) -> Result<Option<PullRequest>> {
        Ok(Some(PullRequest {
            number: 1,
            url: "https://forge.test/cedricziel/workbench/pulls/1".to_string(),
        }))
    }
}

#[cfg(test)]
mod fake_ingress_tests {
    use super::*;

    #[tokio::test]
    async fn routes_are_idempotent_removable_and_isolated_by_project_and_attempt() {
        let ingress = FakeIngress::new();
        let first = uuid::Uuid::from_u128(1);
        let second = uuid::Uuid::from_u128(2);
        let attempt = uuid::Uuid::from_u128(3);
        let route = |project_id, host: &str, kind, attempt_id, target: &str| IngressRoute {
            project_id,
            hostname: crate::Hostname::parse(host).unwrap(),
            kind,
            attempt_id,
            target: target.into(),
        };
        let production = route(
            first,
            "shop--acme.apps.example.net",
            crate::ports::IngressRouteKind::Production,
            None,
            "http://10.0.0.1:8080",
        );
        assert_eq!(
            ingress.switch(&production).await.unwrap(),
            production.hostname
        );
        ingress.switch(&production).await.unwrap();
        assert_eq!(ingress.routes().len(), 1);
        ingress
            .switch(&route(
                first,
                "000000000003--shop--acme.apps.example.net",
                crate::ports::IngressRouteKind::Preview,
                Some(attempt),
                "http://10.0.0.2:8080",
            ))
            .await
            .unwrap();
        let preview_collision = route(
            first,
            "000000000003--shop--acme.apps.example.net",
            crate::ports::IngressRouteKind::Preview,
            Some(Uuid::from_u128(4)),
            "http://10.0.0.9:8080",
        );
        assert!(matches!(
            ingress.switch(&preview_collision).await,
            Err(crate::Error::Conflict(_))
        ));
        assert!(ingress.routes().iter().any(|existing| {
            existing.hostname == preview_collision.hostname
                && existing.attempt_id == Some(attempt)
                && existing.target == "http://10.0.0.2:8080"
        }));
        ingress
            .switch(&route(
                second,
                "shop--other.apps.example.net",
                crate::ports::IngressRouteKind::Production,
                None,
                "http://10.0.0.3:8080",
            ))
            .await
            .unwrap();
        ingress
            .remove(&route(
                first,
                "000000000003--shop--acme.apps.example.net",
                crate::ports::IngressRouteKind::Preview,
                Some(attempt),
                "http://10.0.0.2:8080",
            ))
            .await
            .unwrap();
        assert_eq!(ingress.routes().len(), 2);
        ingress.remove(&production).await.unwrap();
        assert_eq!(
            ingress
                .routes()
                .iter()
                .map(|r| r.project_id)
                .collect::<Vec<_>>(),
            vec![second]
        );
        let collision = route(
            first,
            "shop--other.apps.example.net",
            crate::ports::IngressRouteKind::Production,
            None,
            "http://10.0.0.4:8080",
        );
        assert!(ingress.switch(&collision).await.is_err());
        ingress
            .remove(&route(
                first,
                "shop--other.apps.example.net",
                crate::ports::IngressRouteKind::Production,
                None,
                "http://10.0.0.4:8080",
            ))
            .await
            .unwrap();
        assert_eq!(ingress.routes().len(), 1);
        ingress.set_tls_ready(false);
        assert!(!ingress
            .tls_ready("shop--other.apps.example.net")
            .await
            .unwrap());
        ingress.set_tls_ready(true);
        assert!(ingress
            .tls_ready("shop--other.apps.example.net")
            .await
            .unwrap());
    }
}

#[cfg(test)]
mod chat_model_tests {
    use super::*;

    #[tokio::test]
    async fn scripted_model_streams_text_and_returns_tool_calls() {
        let call = ChatToolCall {
            id: "call-1".into(),
            name: "list_projects".into(),
            arguments: serde_json::json!({}),
        };
        let model =
            ScriptedChatModel::new(vec![ScriptedTurn::with_tools("done", vec![call.clone()])]);
        let (tx, mut rx) = mpsc::channel(32);
        let turn = model.chat(Vec::new(), Vec::new(), tx).await.unwrap();

        let mut streamed = String::new();
        while let Some(delta) = rx.recv().await {
            if let ChatDelta::Text(text) = delta {
                streamed.push_str(&text);
            }
        }
        assert_eq!(streamed, "done");
        assert_eq!(turn.text, "done");
        assert_eq!(turn.tool_calls, vec![call]);
        assert_eq!(model.calls(), 1);
    }
}

#[cfg(test)]
mod sandbox_tests {
    use super::*;
    use crate::ports::{
        SandboxCommand, SandboxError, SandboxFile, SandboxLimits, SandboxRequest,
        SandboxRuntimeConfig, SandboxRuntimeMode,
    };
    use std::collections::BTreeMap;

    fn limits() -> SandboxLimits {
        SandboxLimits::new(
            500,
            128 * 1024 * 1024,
            1024 * 1024 * 1024,
            32,
            Duration::from_secs(30),
            1024 * 1024,
            100,
        )
        .unwrap()
    }

    fn request() -> SandboxRequest {
        SandboxRequest::new(
            limits(),
            [("MODEL_URL".to_string(), "http://gateway".to_string())].into(),
        )
        .unwrap()
    }

    fn input() -> Vec<SandboxFile> {
        vec![SandboxFile::new("src/main.rs", b"fn main() {}".to_vec()).unwrap()]
    }

    #[tokio::test]
    async fn fake_sandbox_runs_and_destroys_a_bounded_session() {
        let fake = FakeSandbox::new();
        fake.set_output(vec![
            SandboxFile::new("dist/index.html", b"ok".to_vec()).unwrap()
        ]);
        let session = fake.start(request()).await.unwrap();
        fake.transfer(&session, &input()).await.unwrap();
        let result = fake
            .execute(
                &session,
                SandboxCommand::new("opencode", ["run", "--prompt-file", "/input/prompt.txt"])
                    .unwrap(),
            )
            .await
            .unwrap();
        let output = fake.collect(&session).await.unwrap();
        fake.destroy(session.clone()).await.unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(output.files[0].path().to_string_lossy(), "dist/index.html");
        assert_eq!(
            fake.lifecycle(),
            vec![
                ("start", session.id),
                ("transfer", session.id),
                ("execute", session.id),
                ("collect", session.id),
                ("destroy", session.id)
            ]
        );
    }

    #[tokio::test]
    async fn fake_sandbox_cleans_up_after_an_injected_execution_failure() {
        let fake = FakeSandbox::new();
        let session = fake.start(request()).await.unwrap();
        fake.transfer(&session, &input()).await.unwrap();
        fake.fail_next(SandboxError::Timeout);
        let result = fake
            .execute(&session, SandboxCommand::new("opencode", ["run"]).unwrap())
            .await;
        assert_eq!(result, Err(SandboxError::Timeout));
        fake.destroy(session).await.unwrap();
        assert_eq!(
            fake.lifecycle()
                .iter()
                .map(|(call, _)| *call)
                .collect::<Vec<_>>(),
            vec!["start", "transfer", "execute", "destroy"]
        );
    }

    #[tokio::test]
    async fn fake_sandbox_reports_nonzero_exit_as_an_error() {
        let fake = FakeSandbox::new();
        let session = fake.start(request()).await.unwrap();
        fake.transfer(&session, &input()).await.unwrap();
        fake.fail_next(SandboxError::NonZeroExit { code: 7 });
        assert_eq!(
            fake.execute(&session, SandboxCommand::new("opencode", ["run"]).unwrap())
                .await,
            Err(SandboxError::NonZeroExit { code: 7 })
        );
    }

    #[test]
    fn runtime_config_trims_name_and_requires_runsc_in_production() {
        let config = SandboxRuntimeConfig::new(" runsc ", SandboxRuntimeMode::Production).unwrap();
        assert_eq!(config.runtime_name(), "runsc");
        assert!(SandboxRuntimeConfig::new("runc", SandboxRuntimeMode::Production).is_err());
        assert!(SandboxRuntimeConfig::new("runc", SandboxRuntimeMode::Development).is_ok());
        assert!(SandboxRuntimeConfig::new("  ", SandboxRuntimeMode::Development).is_err());
    }

    #[test]
    fn subsecond_wall_clock_limit_is_valid() {
        let limits = SandboxLimits::new(500, 1, 1, 1, Duration::from_millis(1), 1, 1).unwrap();
        assert_eq!(limits.wall_clock(), Duration::from_millis(1));
        assert_eq!(limits.millicpus(), 500);
    }

    #[test]
    fn sandbox_rejects_unsafe_paths() {
        for path in ["", "/absolute", "a\\b", ".GIT/config"] {
            assert!(
                matches!(
                    SandboxFile::new(path, vec![]),
                    Err(SandboxError::TransferRejected(_))
                ),
                "{path:?}"
            );
        }
    }

    #[test]
    fn sandbox_rejects_duplicate_and_prefix_conflicting_paths() {
        let limits = limits();
        let duplicate = [
            SandboxFile::new("a", vec![]).unwrap(),
            SandboxFile::new("a", vec![]).unwrap(),
        ];
        assert!(matches!(
            limits.validate_tree(&duplicate),
            Err(SandboxError::TransferRejected(_))
        ));
        let conflict = [
            SandboxFile::new("a", vec![]).unwrap(),
            SandboxFile::new("a/b", vec![]).unwrap(),
        ];
        assert!(matches!(
            limits.validate_tree(&conflict),
            Err(SandboxError::TransferRejected(_))
        ));
    }

    #[test]
    fn sandbox_rejects_nul_in_argv_as_invalid_command() {
        assert!(matches!(
            SandboxCommand::new("tool", ["ok", "bad\0arg"]),
            Err(SandboxError::InvalidCommand(_))
        ));
    }

    #[test]
    fn sandbox_rejects_invalid_environment_keys() {
        for key in ["", "BAD=KEY", "BAD\0KEY"] {
            let environment = BTreeMap::from([(key.to_string(), "value".to_string())]);
            assert!(
                matches!(
                    SandboxRequest::new(limits(), environment),
                    Err(SandboxError::InvalidConfiguration(_))
                ),
                "{key:?}"
            );
        }
    }

    #[tokio::test]
    async fn fake_sandbox_rejects_transfer_after_destroy() {
        let fake = FakeSandbox::new();
        let session = fake.start(request()).await.unwrap();
        fake.destroy(session.clone()).await.unwrap();
        assert!(matches!(
            fake.transfer(&session, &input()).await,
            Err(SandboxError::InvalidLifecycle(_))
        ));
    }

    #[tokio::test]
    async fn fake_sandbox_rejects_double_destroy() {
        let fake = FakeSandbox::new();
        let session = fake.start(request()).await.unwrap();
        fake.destroy(session.clone()).await.unwrap();
        assert!(matches!(
            fake.destroy(session).await,
            Err(SandboxError::InvalidLifecycle(_))
        ));
    }

    #[tokio::test]
    async fn fake_sandbox_rejects_unknown_session() {
        let fake = FakeSandbox::new();
        let unknown = SandboxSession {
            id: Uuid::from_u128(999),
        };
        assert!(matches!(
            fake.transfer(&unknown, &[]).await,
            Err(SandboxError::InvalidLifecycle(_))
        ));
    }

    #[tokio::test]
    async fn fake_sandbox_rejects_collect_over_output_limit() {
        let fake = FakeSandbox::new();
        fake.set_output(vec![
            SandboxFile::new("out", vec![0; 1024 * 1024 + 1]).unwrap()
        ]);
        let req = SandboxRequest::new(
            SandboxLimits::new(1, 1, 1, 1, Duration::from_secs(1), 1024 * 1024, 1).unwrap(),
            BTreeMap::new(),
        )
        .unwrap();
        let session = fake.start(req).await.unwrap();
        fake.transfer(&session, &[]).await.unwrap();
        fake.execute(
            &session,
            SandboxCommand::new("tool", Vec::<String>::new()).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(
            fake.collect(&session).await,
            Err(SandboxError::LimitExceeded(
                crate::ports::SandboxLimitKind::ArchiveBytes
            ))
        );
    }

    #[test]
    fn sandbox_rejects_archive_file_count_over_limit() {
        let files = [
            SandboxFile::new("a", vec![]).unwrap(),
            SandboxFile::new("b", vec![]).unwrap(),
        ];
        let limits = SandboxLimits::new(1, 1, 1, 1, Duration::from_secs(1), 10, 1).unwrap();
        assert_eq!(
            limits.validate_tree(&files),
            Err(SandboxError::LimitExceeded(
                crate::ports::SandboxLimitKind::ArchiveFiles
            ))
        );
    }

    #[tokio::test]
    async fn fake_sandbox_can_fail_start() {
        let fake = FakeSandbox::new();
        fake.fail_next(SandboxError::Unavailable("offline".into()));
        assert_eq!(
            fake.start(request()).await,
            Err(SandboxError::Unavailable("offline".into()))
        );
    }

    #[tokio::test]
    async fn fake_sandbox_can_fail_destroy() {
        let fake = FakeSandbox::new();
        let session = fake.start(request()).await.unwrap();
        fake.fail_next(SandboxError::Unavailable("offline".into()));
        assert_eq!(
            fake.destroy(session.clone()).await,
            Err(SandboxError::Unavailable("offline".into()))
        );
        fake.destroy(session).await.unwrap();
    }

    #[tokio::test]
    async fn fake_sandbox_gives_each_run_a_distinct_session() {
        let fake = FakeSandbox::new();
        let first = fake.start(request()).await.unwrap();
        let second = fake.start(request()).await.unwrap();
        assert_ne!(first.id, second.id);
        let starts = fake
            .lifecycle()
            .into_iter()
            .filter(|(call, _)| *call == "start")
            .map(|(_, id)| id)
            .collect::<Vec<_>>();
        assert_eq!(starts, vec![first.id, second.id]);
    }

    #[tokio::test]
    async fn fake_sandbox_enforces_call_order_and_rejects_repeated_calls() {
        let fake = FakeSandbox::new();
        let session = fake.start(request()).await.unwrap();
        let command = || SandboxCommand::new("tool", Vec::<String>::new()).unwrap();
        assert!(matches!(
            fake.execute(&session, command()).await,
            Err(SandboxError::InvalidLifecycle(_))
        ));
        fake.transfer(&session, &input()).await.unwrap();
        assert!(matches!(
            fake.transfer(&session, &input()).await,
            Err(SandboxError::InvalidLifecycle(_))
        ));
        fake.execute(&session, command()).await.unwrap();
        assert!(matches!(
            fake.execute(&session, command()).await,
            Err(SandboxError::InvalidLifecycle(_))
        ));
        fake.collect(&session).await.unwrap();
        assert!(matches!(
            fake.collect(&session).await,
            Err(SandboxError::InvalidLifecycle(_))
        ));
    }
}

#[cfg(test)]
mod registry_contract_tests {
    use super::*;
    use crate::{AppSpec, HealthCheck, HealthCheckKind, ImageReferences, RuntimeKind};

    #[tokio::test]
    async fn fake_registry_refuses_to_delete_active_preview_or_retained_images() {
        let registry = FakeRegistry::new();
        let image = crate::OciImageDescriptor {
            repository: "team/app".into(),
            digest: crate::OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap(),
            app_spec: AppSpec {
                version: 1,
                kind: RuntimeKind::Web,
                port: 3000,
                health_check: HealthCheck {
                    kind: HealthCheckKind::Http,
                    path: Some("/".into()),
                },
                env: Vec::new(),
                services: Vec::new(),
                secrets: Vec::new(),
                resources: Default::default(),
            },
        };
        registry.push(Path::new("unused"), &image).await.unwrap();
        for references in [
            ImageReferences {
                active: true,
                ..Default::default()
            },
            ImageReferences {
                preview: true,
                ..Default::default()
            },
            ImageReferences {
                retained: true,
                ..Default::default()
            },
        ] {
            assert!(!registry
                .delete(&image.repository, &image.digest, references)
                .await
                .unwrap());
            assert!(registry
                .lookup(&image.repository, &image.digest)
                .await
                .unwrap());
        }
        assert!(registry
            .delete(&image.repository, &image.digest, Default::default())
            .await
            .unwrap());
        assert!(!registry
            .lookup(&image.repository, &image.digest)
            .await
            .unwrap());
    }
}
