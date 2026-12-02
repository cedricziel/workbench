pub mod api;
pub mod config;
pub mod domain;
pub mod error;
mod factory;
pub mod ports;
pub mod recovery;
pub mod store;
#[cfg(test)]
pub(crate) mod testing;
pub mod util;

pub use config::{
    check_git_available, check_git_available_with_path, Config, ForgejoConfig, ModelConfig, Paths,
    DEFAULT_DATA_DIR, DEFAULT_MODEL_TIMEOUT_SECS, DEFAULT_REPO_PREFIX, MODEL_API_KEY_ENV,
    MODEL_BASE_URL_ENV, MODEL_NAME_ENV, MODEL_TIMEOUT_ENV,
};
pub use domain::{
    allocate_slug, app_url, slugify, AppKind, Artifact, Attempt, AttemptId, ChatApproval,
    ChatDelta, ChatMessage, ChatPart, ChatRole, ChatStatus, ChatToolCall, ChatToolResult,
    ChatTranscript, ChatTurn, Counts, Deployment, GeneratedProject, GenerationRequest, LogLine,
    Manifest, Project, ProjectId, Stage, ToolDefinition, MAX_SLUG_LEN,
};
pub use error::{Error, Result};
pub use factory::Factory;
pub use ports::{Agent, Builder, ChatModel, Deployer, Repository, Store};
pub use recovery::{reconcile_deployments, recover, RESTART_REASON};
pub use store::SqliteStore;
