use crate::domain::{
    Artifact, Attempt, AttemptId, Board, BoardStage, BoardStageId, ChatDelta, ChatMessage,
    ChatTurn, Counts, Deployment, GeneratedProject, GenerationRequest, NewThreadMessage, Overview,
    Project, ProjectId, Thread, ThreadDetail, ThreadId, ToolDefinition, WorkItem, WorkItemDetail,
    WorkItemId,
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
    /// Writes a project and its initial board stages in one transaction.
    async fn insert_project(&self, project: Project, stages: Vec<BoardStage>) -> Result<()>;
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
    /// Claims the oldest queued attempt whose project has no running attempt,
    /// moving it to `generating` in the same statement so a claim cannot leave
    /// an attempt stuck between queued and running. Returns `None` when nothing
    /// is claimable, including when a racing worker won the project.
    async fn claim_next_attempt(&self) -> Result<Option<Attempt>>;
    /// Wakes idle dispatchers when work is queued. Correctness never depends on
    /// it: a missed notification is recovered by the poll.
    fn wakeup(&self) -> Option<std::sync::Arc<tokio::sync::Notify>>;
    /// Marks attempts interrupted mid-pipeline as failed after a restart.
    /// Queued attempts are left alone: they are owned by dispatch, not recovery.
    /// Returns the attempts that were changed so the board can settle them.
    async fn fail_running_attempts(&self, reason: &str) -> Result<Vec<Attempt>>;

    async fn counts(&self) -> Result<Counts>;
}

/// Persistence boundary for board state. Implemented by the same store as
/// [`Store`], but kept separate so the project/attempt contract stays narrow.
#[async_trait]
pub trait BoardStore: Send + Sync {
    async fn list_stages(&self, project: ProjectId) -> Result<Vec<BoardStage>>;
    /// Inserts a stage at its `position`, renumbering the project's stages.
    async fn insert_stage(&self, stage: BoardStage) -> Result<BoardStage>;
    /// Updates a stage and its position, rejecting a success-route cycle.
    async fn update_stage(&self, stage: BoardStage) -> Result<BoardStage>;
    async fn delete_stage(&self, project: ProjectId, stage: BoardStageId) -> Result<()>;

    async fn board(&self, project: ProjectId) -> Result<Board>;
    async fn work_item(
        &self,
        project: ProjectId,
        item: WorkItemId,
    ) -> Result<Option<WorkItemDetail>>;
    /// Inserts an item at its `position`, renumbering the target stage.
    async fn create_work_item(&self, item: WorkItem) -> Result<WorkItem>;
    async fn update_work_item(&self, item: WorkItem) -> Result<WorkItem>;
    async fn delete_work_item(&self, project: ProjectId, item: WorkItemId) -> Result<()>;
    /// Moves an item to `stage` at `position`, or the end when `None`.
    async fn move_work_item(
        &self,
        project: ProjectId,
        item: WorkItemId,
        stage: BoardStageId,
        position: Option<i32>,
    ) -> Result<WorkItem>;
    async fn set_retry_count(&self, project: ProjectId, item: WorkItemId, count: i32)
        -> Result<()>;
    async fn active_attempt(&self, item: WorkItemId) -> Result<Option<Attempt>>;
    async fn overview(&self) -> Result<Overview>;
}

/// Durable conversation history. Threads can be scoped to one project; a scoped
/// thread never moves to another project.
#[async_trait]
pub trait ConversationStore: Send + Sync {
    async fn create_thread(&self, title: &str, project_id: Option<ProjectId>) -> Result<Thread>;
    /// Lists threads newest first. `None` returns every thread; callers that
    /// want the unscoped view filter by `project_id` themselves.
    async fn list_threads(&self, project_id: Option<ProjectId>) -> Result<Vec<Thread>>;
    async fn get_thread(&self, id: ThreadId) -> Result<Option<Thread>>;
    async fn get_thread_detail(&self, id: ThreadId) -> Result<Option<ThreadDetail>>;
    /// Renames a thread and optionally adopts a project for an unscoped thread.
    /// Returns `Error::Conflict` when the thread already belongs to a different
    /// project, and `Error::ThreadNotFound` when it does not exist.
    async fn update_thread(
        &self,
        id: ThreadId,
        title: Option<&str>,
        project_id: Option<ProjectId>,
    ) -> Result<Thread>;
    async fn delete_thread(&self, id: ThreadId) -> Result<bool>;
    /// Replaces the thread's active message path. Used after each chat turn.
    async fn replace_messages(&self, id: ThreadId, messages: Vec<NewThreadMessage>) -> Result<()>;
}
