use crate::domain::{Artifact, BuildRequest, Deployment, GeneratedProject, Job, JobId};
use crate::Result;
use async_trait::async_trait;
use std::path::Path;

/// Turns a natural-language request into a project on disk.
#[async_trait]
pub trait Agent: Send + Sync {
    fn name(&self) -> &'static str;
    async fn generate(&self, request: &BuildRequest, dir: &Path) -> Result<GeneratedProject>;
}

/// Turns a generated project into a deployable artifact.
#[async_trait]
pub trait Builder: Send + Sync {
    fn name(&self) -> &'static str;
    async fn build(&self, project: &GeneratedProject) -> Result<Artifact>;
}

/// Ships an artifact to a runtime and reports where it lives.
#[async_trait]
pub trait Deployer: Send + Sync {
    fn name(&self) -> &'static str;
    async fn deploy(&self, artifact: &Artifact, job: JobId) -> Result<Deployment>;
}

/// Persistence boundary for jobs. The skeleton ships with an in-memory store.
#[async_trait]
pub trait JobStore: Send + Sync {
    async fn insert(&self, job: Job) -> Result<()>;
    async fn get(&self, id: JobId) -> Result<Option<Job>>;
    async fn list(&self) -> Result<Vec<Job>>;
    async fn update(&self, job: Job) -> Result<()>;
}
