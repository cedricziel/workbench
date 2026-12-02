use crate::domain::{
    Artifact, Attempt, AttemptId, ChatDelta, ChatMessage, ChatTurn, Counts, Deployment,
    GeneratedProject, GenerationRequest, Project, ProjectId, ToolDefinition,
};
use crate::Result;
use async_trait::async_trait;
use std::path::Path;
use tokio::sync::mpsc;

/// Turns a natural-language request into files in a project working tree.
#[async_trait]
pub trait Agent: Send + Sync {
    fn name(&self) -> &'static str;
    async fn generate(&self, request: &GenerationRequest, dir: &Path) -> Result<GeneratedProject>;
}

/// Drives the conversational control plane: one streaming model turn against
/// the MCP tool definitions. Text deltas are sent on `deltas` as they arrive;
/// the complete turn (text plus any tool calls) is returned at the end.
#[async_trait]
pub trait ChatModel: Send + Sync {
    fn name(&self) -> &'static str;
    async fn chat(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
        deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn>;
}

/// Turns a generated project into a deployable artifact.
#[async_trait]
pub trait Builder: Send + Sync {
    fn name(&self) -> &'static str;
    async fn build(&self, project: &GeneratedProject) -> Result<Artifact>;
}

/// Publishes artifacts in two phases: `stage` materializes an immutable version,
/// `activate` makes it the project's current content. Nothing staged is served
/// before `activate` (see the factory's deploy ordering).
#[async_trait]
pub trait Deployer: Send + Sync {
    fn name(&self) -> &'static str;
    async fn stage(
        &self,
        artifact: &Artifact,
        project: &Project,
        attempt: AttemptId,
    ) -> Result<Deployment>;
    async fn activate(
        &self,
        project: &Project,
        attempt: AttemptId,
        deployment: &Deployment,
    ) -> Result<()>;
    /// Removes the project's current pointer, if any. Used by startup
    /// reconciliation when no attempt is deployed.
    async fn deactivate(&self, project: &Project) -> Result<()>;
}

/// Provisions and writes the git repository a project owns.
#[async_trait]
pub trait Repository: Send + Sync {
    fn name(&self) -> &'static str;
    /// Creates the repository and returns the clone URL stored on the project.
    async fn provision(&self, slug: &str) -> Result<String>;
    /// Clones the project repository into a fresh directory.
    async fn checkout(&self, project: &Project, dir: &Path) -> Result<()>;
    /// Commits the working tree once and pushes it to `main`.
    async fn commit_and_push(
        &self,
        project: &Project,
        attempt: AttemptId,
        dir: &Path,
        summary: &str,
    ) -> Result<()>;
    /// Deletes the repository. Used to roll back a failed project insert.
    async fn remove(&self, slug: &str) -> Result<()>;
}

/// Persistence boundary for projects and attempts.
#[async_trait]
pub trait Store: Send + Sync {
    async fn insert_project(&self, project: Project) -> Result<()>;
    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>>;
    async fn get_project_by_slug(&self, slug: &str) -> Result<Option<Project>>;
    async fn list_projects(&self) -> Result<Vec<Project>>;
    /// Updates a live project's name and `updated_at`. Slug, repository URL,
    /// deployment URL, and the deletion marker are immutable here. Returns
    /// whether a live row changed.
    async fn update_project(&self, project: Project) -> Result<bool>;
    /// Sets `deleted_at` when the project is still live. Returns whether a row
    /// changed.
    async fn soft_delete_project(
        &self,
        id: ProjectId,
        deleted_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool>;
    async fn touch_project(&self, id: ProjectId) -> Result<()>;

    async fn insert_attempt(&self, attempt: Attempt) -> Result<()>;
    async fn get_attempt(&self, id: AttemptId) -> Result<Option<Attempt>>;
    async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>>;
    async fn update_attempt(&self, attempt: Attempt) -> Result<()>;
    /// Marks attempts interrupted mid-pipeline as failed after a restart.
    /// Queued attempts are left alone: they are owned by dispatch, not recovery.
    async fn fail_running_attempts(&self, reason: &str) -> Result<usize>;

    async fn counts(&self) -> Result<Counts>;
}
