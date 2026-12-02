pub mod api;
pub mod auth;
pub mod config;
pub mod domain;
pub mod error;
pub mod event;
mod factory;
pub mod ports;
pub mod recovery;
pub mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod util;

pub use auth::{
    cookie_value, hash_session_token, random_session_token, sanitize_return_to, ApiToken,
    AuthProvider, AuthService, Authenticator, AuthorizationStart, BearerAuthenticator,
    CompletedLogin, Identity, LoginCompletion, PendingLogin, RequestCredentials, Session,
    SessionAuthenticator, SessionStore, SESSION_COOKIE,
};
pub use config::{
    check_git_available, check_git_available_with_path, AuthConfig, Config, ForgejoConfig,
    ModelConfig, OidcConfig, Paths, AUTH_API_TOKENS_ENV, AUTH_CLIENT_ID_ENV,
    AUTH_CLIENT_SECRET_ENV, AUTH_COOKIE_SECURE_ENV, AUTH_ISSUER_ENV, AUTH_MODE_ENV,
    AUTH_POST_LOGOUT_REDIRECT_URL_ENV, AUTH_REDIRECT_URL_ENV, AUTH_SCOPES_ENV,
    AUTH_SESSION_TTL_ENV, DEFAULT_AUTH_SCOPES, DEFAULT_AUTH_SESSION_TTL_SECS, DEFAULT_DATA_DIR,
    DEFAULT_MODEL_TIMEOUT_SECS, DEFAULT_REPO_PREFIX, MODEL_API_KEY_ENV, MODEL_BASE_URL_ENV,
    MODEL_NAME_ENV, MODEL_TIMEOUT_ENV,
};
pub use domain::{
    allocate_slug, app_url, default_board_stages, normalize_labels, slugify, AppKind, Artifact,
    Attempt, AttemptId, Board, BoardItem, BoardStage, BoardStageColumn, BoardStageId, ChatApproval,
    ChatDelta, ChatMessage, ChatPart, ChatRole, ChatStatus, ChatToolCall, ChatToolResult,
    ChatTranscript, ChatTurn, Counts, Deployment, GeneratedProject, GenerationRequest, LogLine,
    Manifest, MessageStatus, NewThreadMessage, Overview, Priority, Project, ProjectId,
    ProjectOverview, Stage, StageCount, StagePatch, Thread, ThreadDetail, ThreadId, ThreadMessage,
    ToolDefinition, WorkItem, WorkItemDetail, WorkItemId, WorkItemInput, WorkItemPatch,
    MAX_SLUG_LEN,
};
pub use error::{Error, Result};
pub use event::{Event, PublishedEvent};
pub use factory::Factory;
pub use ports::{
    Agent, BoardStore, Builder, ChatModel, ConversationStore, Deployer, Repository, Store,
};
pub use recovery::{reconcile_deployments, recover, RESTART_REASON};
pub use store::PostgresStore;
