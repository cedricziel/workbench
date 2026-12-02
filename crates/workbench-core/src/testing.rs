//! Deterministic adapters shared by core unit tests. Production code never
//! sees this module.

use crate::domain::{
    AppKind, Artifact, Attempt, AttemptId, Counts, Deployment, GeneratedProject, GenerationRequest,
    Manifest, Project, ProjectId,
};
use crate::ports::{Agent, Builder, Deployer, Repository, Store};
use crate::{Error, Result};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Barrier, Notify};

#[derive(Default)]
struct RepositoryState {
    provisioned: Vec<String>,
    removed: Vec<String>,
    checkouts: Vec<(String, PathBuf)>,
    commits: Vec<(AttemptId, String)>,
    fail_provision: bool,
    fail_checkout: bool,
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
        self.state().fail_checkout = true;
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

    pub fn commits(&self) -> usize {
        self.state().commits.len()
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
        state.provisioned.push(slug.to_string());
        Ok(format!("file:///fake/{slug}.git"))
    }

    async fn checkout(&self, project: &Project, dir: &Path) -> Result<()> {
        {
            let mut state = self.state();
            if state.fail_checkout {
                return Err(Error::Repository("clone rejected".into()));
            }
            state
                .checkouts
                .push((project.slug.clone(), dir.to_path_buf()));
        }
        tokio::fs::create_dir_all(dir).await?;
        Ok(())
    }

    async fn commit_and_push(
        &self,
        _project: &Project,
        attempt: AttemptId,
        _dir: &Path,
        summary: &str,
    ) -> Result<()> {
        let mut state = self.state();
        if state.fail_push {
            return Err(Error::Repository("push rejected".into()));
        }
        state.commits.push((attempt, summary.to_string()));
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
    gate: Option<Arc<Notify>>,
    barrier: Option<Arc<Barrier>>,
    hold: Option<Duration>,
}

pub struct FakeAgent {
    state: Mutex<AgentState>,
    fail: AtomicBool,
    calls: AtomicUsize,
    active: AtomicUsize,
    max_concurrent: AtomicUsize,
}

impl FakeAgent {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(AgentState::default()),
            fail: AtomicBool::new(false),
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

    async fn generate(&self, request: &GenerationRequest, dir: &Path) -> Result<GeneratedProject> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_concurrent.fetch_max(active, Ordering::SeqCst);
        self.calls.fetch_add(1, Ordering::SeqCst);

        let (gate, barrier, hold) = {
            let mut state = self.state();
            state.prompts.push(request.prompt.clone());
            (state.gate.take(), state.barrier.clone(), state.hold)
        };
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
        Ok(GeneratedProject {
            dir: dir.to_path_buf(),
            manifest: Manifest {
                name: request.name.clone().unwrap_or_else(|| "fake".into()),
                kind: AppKind::Static,
                entry: "index.html".into(),
                description: Some(request.prompt.clone()),
            },
        })
    }
}

pub struct FakeBuilder {
    fail: AtomicBool,
    calls: AtomicUsize,
}

impl FakeBuilder {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            fail: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        })
    }

    pub fn fail(&self) {
        self.fail.store(true, Ordering::SeqCst);
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl Builder for FakeBuilder {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn build(&self, project: &GeneratedProject) -> Result<Artifact> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return Err(Error::Build("build rejected".into()));
        }
        Ok(Artifact {
            dir: project.dir.clone(),
            manifest: project.manifest.clone(),
        })
    }
}

#[derive(Default)]
struct DeployerState {
    staged: Vec<AttemptId>,
    activated: Vec<AttemptId>,
    deactivated: Vec<ProjectId>,
    fail_stage: bool,
}

pub struct FakeDeployer {
    state: Mutex<DeployerState>,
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

    pub fn staged(&self) -> Vec<AttemptId> {
        self.state().staged.clone()
    }

    pub fn activated(&self) -> Vec<AttemptId> {
        self.state().activated.clone()
    }

    pub fn deactivated(&self) -> Vec<ProjectId> {
        self.state().deactivated.clone()
    }
}

#[async_trait]
impl Deployer for FakeDeployer {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn stage(
        &self,
        _artifact: &Artifact,
        project: &Project,
        attempt: AttemptId,
    ) -> Result<Deployment> {
        let mut state = self.state();
        if state.fail_stage {
            return Err(Error::Deploy("stage rejected".into()));
        }
        state.staged.push(attempt);
        Ok(Deployment {
            url: project.url.clone(),
            target: format!("/fake/{}", attempt),
            adapter: self.name().to_string(),
        })
    }

    async fn activate(
        &self,
        _project: &Project,
        attempt: AttemptId,
        _deployment: &Deployment,
    ) -> Result<()> {
        self.state().activated.push(attempt);
        Ok(())
    }

    async fn deactivate(&self, project: &Project) -> Result<()> {
        self.state().deactivated.push(project.id);
        Ok(())
    }
}

/// Wraps a real store and forces project inserts to fail, for rollback tests.
pub struct InsertFailingStore {
    pub inner: Arc<dyn Store>,
    pub message: String,
}

#[async_trait]
impl Store for InsertFailingStore {
    async fn insert_project(&self, _project: Project) -> Result<()> {
        Err(Error::Store(self.message.clone()))
    }

    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>> {
        self.inner.get_project(id).await
    }

    async fn get_project_by_slug(&self, slug: &str) -> Result<Option<Project>> {
        self.inner.get_project_by_slug(slug).await
    }

    async fn list_projects(&self) -> Result<Vec<Project>> {
        self.inner.list_projects().await
    }

    async fn touch_project(&self, id: ProjectId) -> Result<()> {
        self.inner.touch_project(id).await
    }

    async fn insert_attempt(&self, attempt: Attempt) -> Result<()> {
        self.inner.insert_attempt(attempt).await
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

    async fn fail_non_terminal_attempts(&self, reason: &str) -> Result<usize> {
        self.inner.fail_non_terminal_attempts(reason).await
    }

    async fn counts(&self) -> Result<Counts> {
        self.inner.counts().await
    }
}
