#![recursion_limit = "512"]

pub mod agents;
pub mod api;
pub mod app_spec;
pub mod auth;
pub mod config;
pub mod customer;
pub mod domain;
pub mod error;
pub mod event;
mod event_store;
mod factory;
pub mod gateway;
pub mod ports;
mod public_view;
pub mod recovery;
pub mod runner;
pub mod secret_encryption;
pub mod skills;
pub mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod util;
pub mod webhook;
pub mod workspaces;

pub use agents::{
    glob_matches, render_prompt, repository_matches, validate_agent, validate_name, validate_skill,
    validate_trigger, AgentDefinition, AgentPatch, Run, RunStatus, Skill, SkillFile, SkillPatch,
    Trigger, TriggerPatch, AGENT_TOOLS, DEFAULT_MAX_TURNS, MAX_AGENT_PROMPT_LEN,
    MAX_DESCRIPTION_LEN, MAX_NAME_LEN, MAX_REPOSITORY_PATTERNS, MAX_REPOSITORY_PATTERN_LEN,
    MAX_SKILLS_PER_AGENT, MAX_SKILL_BODY_LEN, MAX_TRIGGER_PROMPT_LEN, MAX_TURNS, PLACEHOLDERS,
};
pub use app_spec::{
    AppSpec, EnvValueType, EnvVar, EnvironmentBinding, EnvironmentBindingSource, HealthCheck,
    HealthCheckKind, ResourceBounds, ResourceLimits, ResourceRequests, RuntimeKind,
    SecretReference, SecretScope, ServiceBindingField, ServiceDeclaration, ServiceKind,
};
pub use auth::{
    cookie_value, hash_session_token, random_session_token, sanitize_return_to, AuthProvider,
    AuthService, Authenticator, AuthorizationStart, CompletedLogin, Identity, LoginCompletion,
    PendingLogin, RequestCredentials, Session, SessionAuthenticator, SessionStore, SESSION_COOKIE,
};
pub use config::{
    check_git_available, check_git_available_with_path, normalize_repository_ref, AuthConfig,
    Config, ForgejoConfig, ForgejoWebhookConfig, GithubConfig, ModelConfig, ModelGatewayConfig,
    OidcConfig, Paths, WebhooksConfig, ARTIFACT_MAX_BYTES_ENV, ARTIFACT_RETENTION_DAYS_ENV,
    AUTH_CLIENT_ID_ENV, AUTH_CLIENT_SECRET_ENV, AUTH_COOKIE_SECURE_ENV, AUTH_ISSUER_ENV,
    AUTH_MODE_ENV, AUTH_POST_LOGOUT_REDIRECT_URL_ENV, AUTH_REDIRECT_URL_ENV, AUTH_SCOPES_ENV,
    AUTH_SESSION_TTL_ENV, CODING_AGENT_MODE_ENV, DATABASE_URL_ENV, DEFAULT_ARTIFACT_MAX_BYTES,
    DEFAULT_ARTIFACT_RETENTION_DAYS, DEFAULT_AUTH_SCOPES, DEFAULT_AUTH_SESSION_TTL_SECS,
    DEFAULT_DATA_DIR, DEFAULT_GITHUB_API_URL, DEFAULT_GITHUB_CLONE_URL,
    DEFAULT_MODEL_GATEWAY_TIMEOUT_SECS, DEFAULT_MODEL_TIMEOUT_SECS, DEFAULT_REPO_PREFIX,
    DEFAULT_RUN_TIMEOUT_SECS, DEFAULT_SANDBOX_WALL_CLOCK_SECS, DOCKER_API_URL_ENV,
    FACTORY_REPOSITORY_ENV, FORGEJO_WEBHOOK_SECRET_ENV, GITHUB_API_URL_ENV, GITHUB_CLONE_URL_ENV,
    GITHUB_OWNER_ENV, GITHUB_TOKEN_ENV, GITHUB_WEBHOOK_SECRET_ENV,
    MANAGED_SERVICES_POSTGRES_ADMIN_URL_ENV, MODEL_API_KEY_ENV, MODEL_BASE_URL_ENV,
    MODEL_GATEWAY_AGENT_URL_ENV, MODEL_GATEWAY_API_KEY_ENV, MODEL_GATEWAY_BASE_URL_ENV,
    MODEL_GATEWAY_ENABLED_ENV, MODEL_GATEWAY_MODEL_ENV, MODEL_GATEWAY_PROVIDER_ENV,
    MODEL_GATEWAY_SIGNING_SECRET_ENV, MODEL_GATEWAY_TIMEOUT_SECS_ENV, MODEL_NAME_ENV,
    MODEL_TIMEOUT_ENV, OPERATOR_GROUP_ENV, RUN_TIMEOUT_ENV, SANDBOX_ALLOWED_DESTINATIONS_ENV,
    SANDBOX_CREDENTIAL_LIFETIME_SECS, SANDBOX_CREDENTIAL_STARTUP_MARGIN_SECS, SANDBOX_IMAGE_ENV,
    SANDBOX_MODE_ENV, SANDBOX_NETWORK_ENV, SANDBOX_RUNTIME_ENV, SECRET_ENCRYPTION_KEY_ENV,
};
pub use config::{
    DiscoveryLimits, ModelBudgetLimits, DEFAULT_MAX_JOBS_PER_PROJECT, DEFAULT_MAX_PERSONAS_PER_ORG,
    DEFAULT_MAX_STORIES_PER_PROJECT, MAX_JOBS_PER_PROJECT_ENV, MAX_PERSONAS_PER_ORG_ENV,
    MAX_STORIES_PER_PROJECT_ENV, MODEL_MAX_TOKENS_PER_ATTEMPT_ENV,
    MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV, MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV,
};
pub use domain::{
    allocate_slug, app_url, attempt_branch, default_board_stages, normalize_labels, slugify, Actor,
    AgentDecision, AgentResult, ApiToken as StoredApiToken, Approval, ApprovalStatus, Artifact,
    Attempt, AttemptArtifactMetadata, AttemptId, AttemptLease, Board, BoardItem, BoardStage,
    BoardStageColumn, BoardStageId, ChatApproval, ChatDelta, ChatMessage, ChatPart, ChatRole,
    ChatStatus, ChatToolCall, ChatToolResult, ChatTranscript, ChatTurn, CheckKind, CheckResult,
    CodeWorkspace, CodeWorkspaceDeletion, CodeWorkspaceEntry, CodeWorkspaceEntryKind,
    CodeWorkspaceFile, CodeWorkspaceId, CodeWorkspaceListing, CodeWorkspaceStatus,
    CodeWorkspaceWriteResult, Counts, CreatedApiToken, CreatedInvite, CreatedWorkerToken,
    DecisionAnswer, DecisionAnswerActorContext, DecisionAnswerEvent, DecisionAnswerState,
    DecisionAudience, DecisionBlockingLevel, DecisionEvidence, DecisionKind, DecisionOption,
    Deployment, DeploymentCandidate, DeploymentRollback, DesiredDeployment, DiscoveryRevision,
    DiscoveryRevisionId, DiscoveryWorkingSet, EffectiveGateSetting, GateCheckpoint, GateSetting,
    GeneratedProject, GenerationRequest, Hostname, ImplementationSignal, Invite, Job, JobId,
    LeaseClaim, LogLine, Membership, MessageStatus, ModelReservation, ModelUsage, NewPullRequest,
    NewThreadMessage, OciDigest, OciImageDescriptor, Org, OrgWithRole, Origin, Overview, Persona,
    PersonaContent, PersonaId, PersonaVersion, Priority, Project, ProjectId, ProjectOverview,
    ProjectWorkflowGatePatch, ProjectWorkflowOverrides, PublishedWorkspace, PullRequest,
    ReconciliationConflict, RepoDiff, RepositoryOrigin, Role, RosterEntry, RuntimeResources,
    SnapshotDigest, SpecSignal, Stage, StageCount, StagePatch, Thread, ThreadDetail, ThreadId,
    ThreadMessage, ToolDefinition, UserStory, UserStoryId, WorkItem, WorkItemDetail, WorkItemId,
    WorkItemInput, WorkItemPatch, WorkerId, WorkerIdentity, WorkerRecord, WorkerToken,
    WorkflowGate, WorkflowPolicy, WorkflowPolicyPatch, WorkflowSettings, AGENT_RESULT_CONTRACT,
    DEFAULT_BRANCH, DEPLOYMENT_RETENTION_PER_PROJECT, MAX_SLUG_LEN,
};
pub use domain::{JobContent, UserStoryContent};
pub use error::{DecisionBulkFailure, Error, Result};
pub use event::{Event, PublishedEvent};
pub use factory::Factory;
pub use gateway::{
    AttemptCredentialClaims, AttemptCredentialVerifier, AttemptScope,
    HmacAttemptCredentialVerifier, VerifiedScope,
};
pub use ports::{
    Agent, ArtifactStore, BoardStore, Builder, ChatModel, CheckRunner, Checkout, CheckoutRequest,
    ConversationStore, Deployer, DeploymentEnvironment, DeploymentIdentity, EventStore,
    ForgeClient, ImageReferences, Ingress, IngressRoute, IngressRouteKind, ModelGateway,
    PullRequests, Reconciler, Registry, Repository, RuntimeEnvironmentVariable, Sandbox,
    SandboxCommand, SandboxError, SandboxExecutionResult, SandboxFile, SandboxLimitKind,
    SandboxLimits, SandboxOutput, SandboxRequest, SandboxResult, SandboxRuntimeConfig,
    SandboxRuntimeMode, SandboxSession, SecretStore, ServiceProvisioner, SpecWriter, Store,
    Workspace,
};
pub use ports::{ProvisionedResource, ProvisionedServices};
pub use public_view::PublicView;
pub use recovery::{reconcile_deployments, recover, RESTART_REASON};
pub use runner::{AgentRunner, RunInput};
pub use secret_encryption::{SecretEncryptionKey, SecretValue};
pub use skills::SkillFileContent;
pub use store::PostgresStore;
pub use store::{SecretMetadata, SecretScopeIdentity};
pub use webhook::{
    hmac_sha256_hex, sha256_hex, verify_hmac_sha256_hex, Delivery, DeliveryStatus, Forge, RepoRef,
    WebhookEvent, WebhookEventKind, WebhookProvider, WebhookReceipt, WebhookRequest,
};
