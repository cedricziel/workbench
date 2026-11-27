use crate::domain::{BuildRequest, Job, JobId, Stage};
use crate::ports::{Agent, Builder, Deployer, JobStore};
use crate::{Error, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Orchestrates the standard pipeline: generate -> build -> deploy.
///
/// Every surface (HTTP, MCP, CLI) talks to this type, so all builds follow the
/// same path regardless of how the request arrived.
pub struct Factory {
    store: Arc<dyn JobStore>,
    agent: Arc<dyn Agent>,
    builder: Arc<dyn Builder>,
    deployer: Arc<dyn Deployer>,
    workspace_root: PathBuf,
}

impl Factory {
    pub fn new(
        store: Arc<dyn JobStore>,
        agent: Arc<dyn Agent>,
        builder: Arc<dyn Builder>,
        deployer: Arc<dyn Deployer>,
        workspace_root: PathBuf,
    ) -> Self {
        Self {
            store,
            agent,
            builder,
            deployer,
            workspace_root,
        }
    }

    pub fn store(&self) -> Arc<dyn JobStore> {
        Arc::clone(&self.store)
    }

    /// Validates, records, and starts a job. Returns as soon as the job is
    /// queued; callers poll the job for progress.
    pub async fn submit(self: &Arc<Self>, request: BuildRequest) -> Result<Job> {
        if request.prompt.trim().is_empty() {
            return Err(Error::InvalidRequest("prompt must not be empty".into()));
        }
        let job = Job::new(&request);
        self.store.insert(job.clone()).await?;
        tracing::info!(job = %job.id, name = %job.name, "job queued");

        let factory = Arc::clone(self);
        let id = job.id;
        tokio::spawn(async move {
            if let Err(err) = factory.run_job(id).await {
                tracing::error!(job = %id, error = %err, "job failed");
            }
        });
        Ok(job)
    }

    /// Runs the pipeline synchronously. `submit` calls this from a task; it is
    /// public so tests and future workers can drive a job directly.
    pub async fn run_job(&self, id: JobId) -> Result<()> {
        let mut job = self.store.get(id).await?.ok_or(Error::NotFound(id))?;
        let app_dir = self
            .workspace_root
            .join("jobs")
            .join(id.to_string())
            .join("app");
        tokio::fs::create_dir_all(&app_dir).await?;

        match self.execute(&mut job, &app_dir).await {
            Ok(()) => Ok(()),
            Err(err) => {
                job.stage = Stage::Failed;
                job.error = Some(err.to_string());
                job.log(format!("failed: {err}"));
                self.store.update(job).await?;
                Err(err)
            }
        }
    }

    async fn execute(&self, job: &mut Job, app_dir: &Path) -> Result<()> {
        self.transition(
            job,
            Stage::Generating,
            format!("generating with `{}` agent", self.agent.name()),
        )
        .await?;
        let project = self.agent.generate(&job.to_request(), app_dir).await?;
        job.log(format!(
            "generated {:?} project at {}",
            project.manifest.kind,
            project.dir.display()
        ));
        self.store.update(job.clone()).await?;

        self.transition(
            job,
            Stage::Building,
            format!("building with `{}`", self.builder.name()),
        )
        .await?;
        let artifact = self.builder.build(&project).await?;
        job.log(format!("artifact ready at {}", artifact.dir.display()));
        self.store.update(job.clone()).await?;

        self.transition(
            job,
            Stage::Deploying,
            format!("deploying with `{}`", self.deployer.name()),
        )
        .await?;
        let deployment = self.deployer.deploy(&artifact, job.id).await?;
        job.log(format!(
            "deployed via `{}` to {}",
            deployment.adapter, deployment.url
        ));
        job.deployment = Some(deployment);

        self.transition(job, Stage::Deployed, "job deployed".to_string())
            .await
    }

    async fn transition(&self, job: &mut Job, stage: Stage, message: String) -> Result<()> {
        job.stage = stage;
        job.log(message);
        self.store.update(job.clone()).await
    }
}
