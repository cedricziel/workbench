use crate::agents::{AgentDefinition, Run, Skill, Trigger};
use crate::app_spec::AppSpec;
use crate::domain::{
    Actor, ApiToken, Approval, Artifact, Attempt, AttemptId, Board, BoardStage, BoardStageId,
    ChatDelta, ChatMessage, ChatTurn, CheckKind, CheckResult, CodeWorkspace, CodeWorkspaceId,
    Counts, CreatedApiToken, CreatedInvite, Deployment, DiscoveryRevision, DiscoveryWorkingSet,
    GeneratedProject, GenerationRequest, ImplementationSignal, Invite, Job, JobContent, JobId,
    Membership, NewPullRequest, NewThreadMessage, Org, OrgId, Overview, Persona, PersonaContent,
    PersonaId, PersonaVersion, Project, ProjectId, PullRequest, ReconciliationConflict, RepoDiff,
    Role, RosterEntry, SpecSignal, Thread, ThreadDetail, ThreadId, ToolDefinition, UserStory,
    UserStoryContent, UserStoryId, WorkItem, WorkItemDetail, WorkItemId,
};
use crate::gateway::AttemptScope;
use crate::gateway::VerifiedScope;
use crate::webhook::{Delivery, DeliveryStatus, Forge, RepoRef, WebhookEventKind};
use crate::Result;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Distinguishes durable production bindings from attempt-isolated previews.
pub enum DeploymentEnvironment {
    Production,
    Preview,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
/// Scope for provider operations; production bindings stay stable across attempts.
pub enum DeploymentIdentity {
    Production {
        org_id: Uuid,
        project_id: crate::ProjectId,
    },
    Preview {
        org_id: Uuid,
        project_id: crate::ProjectId,
        attempt_id: crate::AttemptId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionedResource {
    pub service_name: String,
    pub resource_id: String,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionedServices {
    pub bindings: Vec<RuntimeEnvironmentVariable>,
    pub resources: Vec<ProvisionedResource>,
}

#[derive(Clone, PartialEq, Eq)]
/// A plaintext value passed only through deployment-time runtime configuration.
pub struct RuntimeEnvironmentVariable {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for RuntimeEnvironmentVariable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RuntimeEnvironmentVariable")
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

#[async_trait]
/// Creates and removes declared services. Repeated operations for one binding must be safe.
pub trait ServiceProvisioner: Send + Sync {
    async fn provision(
        &self,
        identity: &DeploymentIdentity,
        services: &[crate::ServiceDeclaration],
    ) -> Result<ProvisionedServices>;

    async fn deprovision(
        &self,
        identity: &DeploymentIdentity,
        services: &[crate::ServiceDeclaration],
    ) -> Result<()>;
}

#[async_trait]
/// Resolves only app-declared secrets for one deployment identity.
pub trait SecretStore: Send + Sync {
    async fn resolve_for_deployment(
        &self,
        identity: &DeploymentIdentity,
        secrets: &[crate::SecretReference],
    ) -> Result<Vec<RuntimeEnvironmentVariable>>;
}

#[async_trait]
/// Translates customer-facing strings and reports the language actually returned.
pub trait CustomerTranslator: Send + Sync {
    async fn translate(
        &self,
        strings: &[String],
        source_language: &str,
        target_language: &str,
    ) -> Result<crate::customer::CustomerTranslation>;
}

/// Compares specification facts with implementation facts.
#[async_trait]
pub trait Reconciler: Send + Sync {
    fn name(&self) -> &'static str;

    async fn reconcile(
        &self,
        specification: &[SpecSignal],
        implementation: &[ImplementationSignal],
    ) -> Result<Vec<ReconciliationConflict>>;
}

#[async_trait]
pub trait ModelGateway: Send + Sync {
    /// Completes one non-streaming request for a scope produced by credential authorization.
    async fn complete(
        &self,
        scope: VerifiedScope,
        max_tokens: i64,
        request: Value,
    ) -> Result<Value>;
}

pub type SandboxResult<T> = std::result::Result<T, SandboxError>;

/// Resource ceilings applied to one disposable sandbox session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxLimits {
    millicpus: u64,
    memory_bytes: u64,
    disk_bytes: u64,
    process_count: u32,
    wall_clock: Duration,
    archive_bytes: u64,
    archive_files: usize,
}

impl SandboxLimits {
    /// Builds positive resource limits. `millicpus` is measured in one-thousandth of a CPU.
    pub fn new(
        millicpus: u64,
        memory_bytes: u64,
        disk_bytes: u64,
        process_count: u32,
        wall_clock: Duration,
        archive_bytes: u64,
        archive_files: usize,
    ) -> SandboxResult<Self> {
        for (name, value) in [
            ("millicpus", millicpus),
            ("memory_bytes", memory_bytes),
            ("disk_bytes", disk_bytes),
            ("process_count", process_count as u64),
            ("archive_bytes", archive_bytes),
            ("archive_files", archive_files as u64),
        ] {
            if value == 0 {
                return Err(SandboxError::InvalidConfiguration(format!(
                    "{name} must be positive"
                )));
            }
        }
        if wall_clock.is_zero() {
            return Err(SandboxError::InvalidConfiguration(
                "wall_clock must be positive".into(),
            ));
        }
        Ok(Self {
            millicpus,
            memory_bytes,
            disk_bytes,
            process_count,
            wall_clock,
            archive_bytes,
            archive_files,
        })
    }

    pub fn millicpus(&self) -> u64 {
        self.millicpus
    }
    pub fn memory_bytes(&self) -> u64 {
        self.memory_bytes
    }
    pub fn disk_bytes(&self) -> u64 {
        self.disk_bytes
    }
    pub fn process_count(&self) -> u32 {
        self.process_count
    }
    pub fn wall_clock(&self) -> Duration {
        self.wall_clock
    }
    pub fn archive_bytes(&self) -> u64 {
        self.archive_bytes
    }
    pub fn archive_files(&self) -> usize {
        self.archive_files
    }

    pub fn validate_tree(&self, files: &[SandboxFile]) -> SandboxResult<()> {
        let mut paths = BTreeSet::new();
        for file in files {
            file.validate()?;
            let path = file.path.to_string_lossy().into_owned();
            if !paths.insert(path.clone()) {
                return Err(SandboxError::TransferRejected(format!(
                    "duplicate sandbox path: {path}"
                )));
            }
        }
        for path in &paths {
            let mut prefix = String::new();
            let components = path.split('/').collect::<Vec<_>>();
            for component in &components[..components.len().saturating_sub(1)] {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(component);
                if paths.contains(&prefix) {
                    return Err(SandboxError::TransferRejected(format!(
                        "conflicting sandbox paths: {prefix} and {path}"
                    )));
                }
            }
        }
        if files.len() > self.archive_files {
            return Err(SandboxError::LimitExceeded(SandboxLimitKind::ArchiveFiles));
        }
        let bytes = files
            .iter()
            .try_fold(0_u64, |sum, file| {
                sum.checked_add(file.contents.len() as u64)
            })
            .ok_or(SandboxError::LimitExceeded(SandboxLimitKind::ArchiveBytes))?;
        if bytes > self.archive_bytes {
            return Err(SandboxError::LimitExceeded(SandboxLimitKind::ArchiveBytes));
        }
        Ok(())
    }
}

/// Runtime policy validated before a sandbox adapter is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxRuntimeConfig {
    runtime_name: String,
    mode: SandboxRuntimeMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxRuntimeMode {
    Production,
    Development,
}

impl SandboxRuntimeConfig {
    pub fn new(runtime_name: impl Into<String>, mode: SandboxRuntimeMode) -> SandboxResult<Self> {
        let runtime_name = runtime_name.into().trim().to_owned();
        if runtime_name.trim().is_empty() {
            return Err(SandboxError::InvalidConfiguration(
                "sandbox runtime name is required".into(),
            ));
        }
        if mode == SandboxRuntimeMode::Production && runtime_name != "runsc" {
            return Err(SandboxError::InvalidConfiguration(
                "production sandbox runtime must be runsc".into(),
            ));
        }
        Ok(Self { runtime_name, mode })
    }

    pub fn runtime_name(&self) -> &str {
        &self.runtime_name
    }
    pub fn mode(&self) -> SandboxRuntimeMode {
        self.mode
    }
}

/// A regular file in a transferred tree, addressed by a safe relative path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxFile {
    path: PathBuf,
    contents: Vec<u8>,
    mode: u32,
}

impl SandboxFile {
    pub fn new(path: impl Into<PathBuf>, contents: Vec<u8>) -> SandboxResult<Self> {
        let file = Self {
            path: path.into(),
            contents,
            mode: 0o644,
        };
        file.validate()?;
        Ok(file)
    }

    /// Sets the Unix permission bits used when transferring this file.
    pub fn with_mode(mut self, mode: u32) -> Self {
        self.mode = mode & 0o777;
        self
    }

    pub fn validate(&self) -> SandboxResult<()> {
        if self.path.as_os_str().is_empty()
            || self.path.is_absolute()
            || self
                .path
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
            || self.path.to_string_lossy().contains('\\')
        {
            return Err(SandboxError::TransferRejected(format!(
                "unsafe sandbox path: {}",
                self.path.display()
            )));
        }
        if self.path.components().any(|part| {
            matches!(part, std::path::Component::Normal(name) if name.to_string_lossy().eq_ignore_ascii_case(".git"))
        }) {
            return Err(SandboxError::TransferRejected(format!(
                "git metadata paths are not allowed: {}",
                self.path.display()
            )));
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn contents(&self) -> &[u8] {
        &self.contents
    }
    pub fn mode(&self) -> u32 {
        self.mode
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SandboxRequest {
    limits: SandboxLimits,
    environment: BTreeMap<String, String>,
}

impl fmt::Debug for SandboxRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SandboxRequest")
            .field("limits", &self.limits)
            .field("environment", &"<redacted>")
            .finish()
    }
}

impl SandboxRequest {
    pub fn new(
        limits: SandboxLimits,
        environment: BTreeMap<String, String>,
    ) -> SandboxResult<Self> {
        validate_environment(&environment)?;
        Ok(Self {
            limits,
            environment,
        })
    }

    pub fn limits(&self) -> &SandboxLimits {
        &self.limits
    }
    pub fn environment(&self) -> &BTreeMap<String, String> {
        &self.environment
    }
}

fn validate_environment(environment: &BTreeMap<String, String>) -> SandboxResult<()> {
    if environment
        .keys()
        .any(|key| key.is_empty() || key.contains('\0') || key.contains('='))
    {
        return Err(SandboxError::InvalidConfiguration(
            "environment keys must be nonempty and contain neither NUL nor '='".into(),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxSession {
    pub id: Uuid,
}

/// A fixed executable and argv; shell parsing is never performed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxCommand {
    program: String,
    args: Vec<String>,
}

impl SandboxCommand {
    pub fn new<I, S>(program: impl Into<String>, args: I) -> SandboxResult<Self>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let program = program.into();
        let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
        if program.is_empty() || program.contains('\0') || args.iter().any(|arg| arg.contains('\0'))
        {
            return Err(SandboxError::InvalidCommand(
                "command and argv must be nonempty NUL-free values".into(),
            ));
        }
        Ok(Self { program, args })
    }

    pub fn program(&self) -> &str {
        &self.program
    }
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxLimitKind {
    Cpu,
    Memory,
    Disk,
    Processes,
    WallClock,
    ArchiveBytes,
    ArchiveFiles,
}

impl fmt::Display for SandboxLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Cpu => "CPU",
            Self::Memory => "memory",
            Self::Disk => "disk",
            Self::Processes => "process count",
            Self::WallClock => "wall clock",
            Self::ArchiveBytes => "archive bytes",
            Self::ArchiveFiles => "archive files",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SandboxError {
    #[error("sandbox limit exceeded: {0}")]
    LimitExceeded(SandboxLimitKind),
    #[error("sandbox execution timed out")]
    Timeout,
    #[error("sandbox command exited with status {code}")]
    NonZeroExit { code: i32 },
    #[error("sandbox transfer rejected: {0}")]
    TransferRejected(String),
    #[error("invalid sandbox command: {0}")]
    InvalidCommand(String),
    #[error("invalid sandbox configuration: {0}")]
    InvalidConfiguration(String),
    #[error("invalid sandbox lifecycle: {0}")]
    InvalidLifecycle(String),
    #[error("sandbox unavailable: {0}")]
    Unavailable(String),
    #[error("sandbox runtime unavailable: {name}")]
    RuntimeUnavailable { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxExecutionResult {
    pub exit_code: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxOutput {
    pub files: Vec<SandboxFile>,
}

/// Runs a fixed command in a disposable, bounded environment with no host path mounts.
#[async_trait]
pub trait Sandbox: Send + Sync {
    async fn start(&self, request: SandboxRequest) -> SandboxResult<SandboxSession>;
    async fn transfer(&self, session: &SandboxSession, files: &[SandboxFile]) -> SandboxResult<()>;
    async fn execute(
        &self,
        session: &SandboxSession,
        command: SandboxCommand,
    ) -> SandboxResult<SandboxExecutionResult>;
    async fn collect(&self, session: &SandboxSession) -> SandboxResult<SandboxOutput>;
    async fn destroy(&self, session: SandboxSession) -> SandboxResult<()>;
}

/// Turns a natural-language request into files in a project working tree.
#[async_trait]
pub trait Agent: Send + Sync {
    fn name(&self) -> &'static str;
    /// Generates app files and a structured result that follows the supplied contract.
    async fn generate(
        &self,
        request: &GenerationRequest,
        dir: &Path,
        scope: AttemptScope,
    ) -> Result<GeneratedProject>;
}

/// Writes the requirements that follow the deterministic product-intent block
/// in an attempt's `SPEC.md`.
#[async_trait]
pub trait SpecWriter: Send + Sync {
    fn name(&self) -> &'static str;
    async fn write_spec(
        &self,
        revision: &DiscoveryRevision,
        request: &GenerationRequest,
    ) -> Result<String>;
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
    async fn build(&self, project: &GeneratedProject, app_spec: &AppSpec) -> Result<Artifact>;
}

/// Keeps OCI image publication and lookup in the control plane.
#[async_trait]
pub trait Registry: Send + Sync {
    fn name(&self) -> &'static str;
    /// Uploads the OCI layout and verifies the registry's manifest digest.
    async fn push(&self, layout: &Path, image: &crate::OciImageDescriptor) -> Result<()>;
    /// Checks whether the immutable manifest digest exists in the repository.
    async fn lookup(&self, repository: &str, digest: &crate::OciDigest) -> Result<bool>;
    /// Deletes the manifest only when no active, preview, or retained deployment uses it.
    async fn delete(
        &self,
        repository: &str,
        digest: &crate::OciDigest,
        references: ImageReferences,
    ) -> Result<bool>;
}

/// Deployments that still need an image prevent registry deletion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImageReferences {
    /// The digest currently serving production traffic.
    pub active: bool,
    /// The digest belongs to a preview whose expiry has not passed.
    pub preview: bool,
    /// The digest is within the project's successful deployment retention window.
    pub retained: bool,
}

impl ImageReferences {
    /// Returns true only when every deployment reference has expired or been released.
    pub fn may_delete(self) -> bool {
        !self.active && !self.preview && !self.retained
    }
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
    /// Ensures a retained deployment process is running before startup adopts it.
    async fn ensure_running(
        &self,
        _project: &Project,
        _attempt: AttemptId,
        _deployment: &Deployment,
    ) -> Result<()> {
        Ok(())
    }
    /// Removes the project's current pointer, if any. Used by startup
    /// reconciliation when no attempt is deployed.
    async fn deactivate(&self, project: &Project) -> Result<()>;
    /// Restores the previous deployment after a candidate activation failure.
    async fn rollback(
        &self,
        project: &Project,
        rollback: &crate::domain::DeploymentRollback,
    ) -> Result<()> {
        match &rollback.previous {
            Some(previous) => {
                self.activate(project, previous.attempt_id, &previous.deployment)
                    .await
            }
            None => self.deactivate(project).await,
        }
    }
    /// Adopts desired deployments and removes stale containers owned by this adapter.
    async fn reconcile(&self, _desired: &[crate::domain::DesiredDeployment]) -> Result<()> {
        Ok(())
    }
}

/// A hostname binding to one healthy deployment target. Production bindings
/// are stable per project; previews are additionally scoped to one attempt.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IngressRoute {
    pub project_id: crate::ProjectId,
    pub hostname: crate::Hostname,
    pub kind: IngressRouteKind,
    pub attempt_id: Option<crate::AttemptId>,
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IngressRouteKind {
    Production,
    Preview,
    Custom,
}

/// Manages external app hostnames independently of deployment orchestration.
#[async_trait]
pub trait Ingress: Send + Sync {
    fn name(&self) -> &'static str;
    /// The caller resolves the hostname before routing so it can persist and
    /// return the same URL that every ingress adapter receives. Project and
    /// attempt ownership must be checked by `Factory` before this call.
    async fn switch(&self, route: &IngressRoute) -> Result<crate::Hostname>;
    async fn remove(&self, route: &IngressRoute) -> Result<()>;
    async fn tls_ready(&self, hostname: &str) -> Result<bool>;
}

/// Provisions and writes the git repository a project owns.
#[async_trait]
pub trait Repository: Send + Sync {
    fn name(&self) -> &'static str;
    /// Creates the repository and returns the clone URL stored on the project.
    async fn provision(&self, slug: &str) -> Result<String>;
    /// Validates and normalizes a URL for a project that attaches an existing
    /// repository instead of provisioning one.
    fn validate_attached(&self, url: &str) -> Result<String>;
    /// Clones the project repository into a fresh directory.
    async fn checkout(&self, project: &Project, dir: &Path) -> Result<()>;
    /// Builds a bounded worker input snapshot for an attempt. The snapshot
    /// contains source files and attempt input, never repository metadata.
    async fn source_snapshot(&self, _project: &Project, _attempt: &Attempt) -> Result<Vec<u8>> {
        Err(crate::Error::Repository(
            "source snapshots are not supported by this repository adapter".into(),
        ))
    }
    /// Commits generated source received from a worker to `attempt/<id>`.
    /// The control plane calls this method after validating and storing the
    /// uploaded archive; worker processes never receive repository credentials.
    async fn commit_generated_source(
        &self,
        _project: &Project,
        _attempt: &Attempt,
        _archive: &[u8],
        _max_bytes: usize,
    ) -> Result<()> {
        Err(crate::Error::Repository(
            "generated source commits are not supported by this repository adapter".into(),
        ))
    }
    /// Current commit of a checkout.
    async fn head(&self, dir: &Path) -> Result<String>;
    /// Working-tree status and unified diff against the checkout's base.
    async fn diff(&self, dir: &Path) -> Result<RepoDiff>;
    /// Commits the working tree and pushes `HEAD` to a branch. Implementations
    /// SHALL reject `main` and SHALL NOT force-push.
    async fn publish_branch(
        &self,
        project: &Project,
        dir: &Path,
        branch: &str,
        message: &str,
    ) -> Result<()>;
    /// Commits the working tree once and pushes it to `attempt/<id>`.
    /// Implementations SHALL NOT write the repository's default branch and SHALL
    /// NOT force-push.
    async fn commit_and_push(
        &self,
        project: &Project,
        attempt: AttemptId,
        dir: &Path,
        summary: &str,
    ) -> Result<()>;
    /// Commits an attempt source artifact and force-updates only its
    /// factory-owned `attempt/<id>` ref.
    async fn replace_attempt_branch(
        &self,
        _project: &Project,
        _attempt: AttemptId,
        _dir: &Path,
        _summary: &str,
    ) -> Result<()> {
        Err(crate::Error::Repository(
            "attempt branch replacement is not supported by this repository adapter".into(),
        ))
    }
    /// Deletes the repository. Used to roll back a failed project insert.
    async fn remove(&self, slug: &str) -> Result<()>;
}

/// Stores and validates worker artifact archives outside the control-plane
/// HTTP surface. Implementations own durable archive paths and temporary
/// restored build directories.
#[async_trait]
pub trait ArtifactStore: Send + Sync {
    async fn validate_archive(&self, archive: &[u8], max_bytes: usize) -> Result<()>;
    async fn put_archive(
        &self,
        attempt_id: crate::domain::AttemptId,
        digest: &str,
        archive: &[u8],
        max_bytes: usize,
    ) -> Result<()>;
    async fn get_archive(
        &self,
        attempt_id: crate::domain::AttemptId,
        digest: &str,
    ) -> Result<Vec<u8>>;
    async fn restore_build(
        &self,
        attempt_id: crate::domain::AttemptId,
        digest: &str,
        max_bytes: usize,
    ) -> Result<(crate::Artifact, tempfile::TempDir)>;
    async fn remove_archive(
        &self,
        attempt_id: crate::domain::AttemptId,
        digest: &str,
    ) -> Result<()>;
}

/// Persistence boundary for projects and attempts.
#[async_trait]
pub trait Store: Send + Sync {
    async fn get_managed_postgres_binding(
        &self,
        _: &DeploymentIdentity,
        _: &str,
    ) -> Result<Option<crate::store::ManagedPostgresBinding>> {
        Err(crate::Error::Store(
            "managed service storage unavailable".into(),
        ))
    }
    async fn prepare_managed_postgres_binding(
        &self,
        _: &DeploymentIdentity,
        _: &str,
        _: Uuid,
        _: crate::SecretValue,
    ) -> Result<crate::store::ManagedPostgresBinding> {
        Err(crate::Error::Store(
            "managed service storage unavailable".into(),
        ))
    }
    async fn mark_managed_postgres_binding_ready(
        &self,
        _: &DeploymentIdentity,
        _: &str,
        _: &str,
        _: &str,
        _: u16,
    ) -> Result<()> {
        Err(crate::Error::Store(
            "managed service storage unavailable".into(),
        ))
    }
    async fn delete_managed_postgres_binding(&self, _: &DeploymentIdentity, _: &str) -> Result<()> {
        Err(crate::Error::Store(
            "managed service storage unavailable".into(),
        ))
    }
    async fn put_secret(
        &self,
        _: crate::store::SecretScopeIdentity,
        _: &str,
        _: crate::SecretValue,
    ) -> Result<crate::store::SecretMetadata> {
        Err(crate::Error::Store("secret storage unavailable".into()))
    }
    async fn list_secrets(
        &self,
        _: crate::store::SecretScopeIdentity,
    ) -> Result<Vec<crate::store::SecretMetadata>> {
        Err(crate::Error::Store("secret storage unavailable".into()))
    }
    async fn delete_secret(&self, _: crate::store::SecretScopeIdentity, _: &str) -> Result<bool> {
        Err(crate::Error::Store("secret storage unavailable".into()))
    }
    /// Lists customer contacts scoped to a project.
    async fn list_customer_contacts(
        &self,
        _: ProjectId,
    ) -> Result<Vec<crate::store::CustomerContact>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    /// Replaces a contact's label and language when it belongs to the project.
    async fn update_customer_contact(
        &self,
        _: ProjectId,
        _: Uuid,
        _: Option<String>,
        _: String,
    ) -> Result<Option<crate::store::CustomerContact>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn create_customer_contact(&self, _: crate::store::CustomerContact) -> Result<()> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn get_customer_contact(
        &self,
        _: ProjectId,
        _: Uuid,
    ) -> Result<Option<crate::store::CustomerContact>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn create_customer_sheet(&self, _: crate::store::CustomerSheet) -> Result<()> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn get_customer_sheet(
        &self,
        _: ProjectId,
        _: Uuid,
    ) -> Result<Option<crate::store::CustomerSheet>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn list_customer_sheets(&self, _: ProjectId) -> Result<Vec<crate::store::CustomerSheet>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn issue_customer_sheet_link(
        &self,
        _: ProjectId,
        _: Uuid,
        _: &str,
        _: chrono::DateTime<chrono::Utc>,
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<()> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn customer_sheet_for_link(
        &self,
        _: &str,
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<crate::store::CustomerSheetLinkLookup> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn answer_customer_decision(
        &self,
        _: &str,
        _: Uuid,
        _: &str,
    ) -> Result<crate::store::DecisionAnswerResult> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn revoke_customer_sheet_link(
        &self,
        _: ProjectId,
        _: Uuid,
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn put_customer_intake_profile(
        &self,
        _: crate::store::CustomerIntakeProfile,
    ) -> Result<()> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn get_customer_intake_profile(
        &self,
        _: ProjectId,
    ) -> Result<Option<crate::store::CustomerIntakeProfile>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn file_customer_intake(
        &self,
        _: &crate::store::CustomerIntakeSubmission,
        _: Uuid,
        _: &[crate::store::CustomerDataGapDraft],
    ) -> Result<crate::store::CustomerIntakeResult> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn get_customer_intake_summary(
        &self,
        _: ProjectId,
        _: Uuid,
    ) -> Result<Option<crate::store::CustomerIntakeResult>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    async fn list_customer_intake_summaries(
        &self,
        _: ProjectId,
    ) -> Result<Vec<crate::store::CustomerIntakeResult>> {
        Err(crate::Error::Store("customer storage unavailable".into()))
    }
    /// Creates an org and its first owner membership atomically.
    async fn create_org(
        &self,
        name: Option<&str>,
        creator_subject: &str,
        creator_username: &str,
    ) -> Result<Org>;
    /// Lists live orgs where the subject has a membership, newest first.
    async fn list_orgs(&self, subject: &str) -> Result<Vec<crate::domain::OrgWithRole>>;
    /// Reads a live org only when the subject is a member.
    async fn get_org(&self, id: Uuid, subject: &str) -> Result<Option<Org>>;
    /// Renames an org for an admin or owner and returns the updated value.
    async fn rename_org(&self, id: Uuid, actor_subject: &str, name: &str) -> Result<Option<Org>>;
    /// Soft deletes an org for an owner, returning a conflict when it has live projects.
    async fn soft_delete_org(&self, id: Uuid, actor_subject: &str) -> Result<bool>;
    /// Lists an org's members for an admin or owner.
    async fn list_memberships(&self, org_id: Uuid, actor_subject: &str) -> Result<Vec<Membership>>;
    /// Changes a membership role for an owner, refusing to demote the last owner.
    async fn change_membership_role(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        subject: &str,
        role: Role,
    ) -> Result<Option<Membership>>;
    /// Removes a member under the role rules and preserves an owner at all times.
    async fn remove_membership(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        subject: &str,
    ) -> Result<bool>;

    /// Creates a single-use invite and returns its raw token only in this result.
    async fn create_invite(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        role: Role,
    ) -> Result<CreatedInvite>;
    /// Lists invite metadata without exposing credential material.
    async fn list_invites(&self, org_id: Uuid, actor_subject: &str) -> Result<Vec<Invite>>;
    /// Revokes an unredeemed invite, returning whether it changed.
    async fn revoke_invite(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        invite_id: Uuid,
    ) -> Result<bool>;
    /// Redeems a valid invite for a subject, atomically adding their membership.
    async fn redeem_invite(&self, token: &str, subject: &str, username: &str)
        -> Result<Membership>;

    /// Creates a token and returns its raw value exactly once.
    async fn create_api_token(
        &self,
        subject: &str,
        username: &str,
        name: &str,
    ) -> Result<CreatedApiToken>;
    /// Lists token metadata without exposing credential material.
    async fn list_api_tokens(&self, subject: &str) -> Result<Vec<ApiToken>>;
    /// Revokes a token owned by the subject, returning whether it changed.
    async fn revoke_api_token(&self, subject: &str, id: Uuid) -> Result<bool>;
    /// Looks up an active bearer token by its SHA-256 hash and resolves its actor.
    async fn lookup_api_token(&self, token_hash: &str) -> Result<Option<Actor>>;
    /// Resolves the memberships for a subject authenticated by a session.
    async fn actor_for_subject(&self, subject: &str, username: &str) -> Result<Actor>;

    /// Reads the persisted gate policy for a live organization.
    async fn get_workflow_policy(
        &self,
        org_id: Uuid,
    ) -> Result<Option<crate::domain::WorkflowPolicy>> {
        let _ = org_id;
        Err(crate::Error::Store("workflow gates unavailable".into()))
    }
    /// Applies named policy fields after checking the caller's role under the organization lock.
    async fn patch_workflow_policy(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        patch: crate::domain::WorkflowPolicyPatch,
    ) -> Result<crate::domain::WorkflowPolicy> {
        let _ = (org_id, actor_subject, patch);
        Err(crate::Error::Store("workflow gates unavailable".into()))
    }
    /// Reads nullable gate overrides for a live project.
    async fn get_project_workflow_overrides(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::domain::ProjectWorkflowOverrides>> {
        let _ = project_id;
        Err(crate::Error::Store("workflow gates unavailable".into()))
    }
    /// Applies only named project overrides against the current locked row.
    async fn patch_project_workflow_overrides(
        &self,
        project_id: ProjectId,
        patch: crate::domain::ProjectWorkflowGatePatch,
    ) -> Result<()> {
        let _ = (project_id, patch);
        Err(crate::Error::Store("workflow gates unavailable".into()))
    }
    /// Resolves policy and overrides for a live project.
    async fn get_workflow_settings(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::domain::WorkflowSettings>> {
        let _ = project_id;
        Err(crate::Error::Store("workflow gates unavailable".into()))
    }

    async fn get_discovery(&self, _: ProjectId) -> Result<DiscoveryWorkingSet> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn create_discovery_revision(&self, _: ProjectId, _: &str) -> Result<DiscoveryRevision> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn approve_discovery_revision(
        &self,
        _: ProjectId,
        _: &str,
    ) -> Result<(DiscoveryRevision, bool)> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn get_discovery_revision(
        &self,
        _: ProjectId,
        _: i64,
    ) -> Result<Option<DiscoveryRevision>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn list_discovery_revisions(&self, _: ProjectId) -> Result<Vec<DiscoveryRevision>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn create_persona(
        &self,
        _: Uuid,
        _: PersonaContent,
        _: &str,
        _: crate::domain::Origin,
    ) -> Result<Persona> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn get_persona(&self, _: Uuid, _: PersonaId) -> Result<Option<Persona>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn list_personas(&self, _: Uuid) -> Result<Vec<Persona>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn search_personas(
        &self,
        _: Uuid,
        _: Option<&str>,
        _: bool,
        _: i64,
    ) -> Result<Vec<Persona>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn get_persona_version(
        &self,
        _: Uuid,
        _: PersonaId,
        _: i32,
    ) -> Result<Option<PersonaVersion>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn update_persona(
        &self,
        _: Uuid,
        _: PersonaId,
        _: i32,
        _: PersonaContent,
        _: &str,
    ) -> Result<Persona> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn archive_persona(&self, _: Uuid, _: PersonaId, _: &str) -> Result<Persona> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn attach_persona(
        &self,
        _: ProjectId,
        _: PersonaId,
        _: Option<i32>,
    ) -> Result<(RosterEntry, bool)> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn get_roster_entry(&self, _: ProjectId, _: PersonaId) -> Result<Option<RosterEntry>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn list_project_roster(&self, _: ProjectId) -> Result<Vec<RosterEntry>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn detach_persona(&self, _: ProjectId, _: PersonaId) -> Result<()> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn create_user_story(
        &self,
        _: ProjectId,
        _: UserStoryContent,
        _: &str,
    ) -> Result<UserStory> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn list_user_stories(&self, _: ProjectId) -> Result<Vec<UserStory>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn update_user_story(
        &self,
        _: ProjectId,
        _: UserStoryId,
        _: UserStoryContent,
        _: &str,
    ) -> Result<UserStory> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn archive_user_story(&self, _: ProjectId, _: UserStoryId, _: &str) -> Result<()> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn create_job(&self, _: ProjectId, _: JobContent, _: &str) -> Result<Job> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn list_jobs(&self, _: ProjectId) -> Result<Vec<Job>> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn update_job(&self, _: ProjectId, _: JobId, _: JobContent, _: &str) -> Result<Job> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn archive_job(&self, _: ProjectId, _: JobId, _: &str) -> Result<()> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }
    async fn apply_discovery_batch(
        &self,
        _: &[crate::store::DiscoveryBatchOperation],
    ) -> Result<()> {
        Err(crate::Error::Store("discovery storage unavailable".into()))
    }

    /// Writes a project and its initial board stages in one transaction.
    async fn insert_project(&self, project: Project, stages: Vec<BoardStage>) -> Result<()>;
    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>>;
    async fn get_project_by_org_slug(&self, org_id: Uuid, slug: &str) -> Result<Option<Project>>;
    async fn get_project_by_org_and_slug(
        &self,
        org_slug: &str,
        project_slug: &str,
    ) -> Result<Option<Project>>;
    /// Looks up a project by repository URL, including soft-deleted rows, so a
    /// repository cannot be attached twice.
    async fn get_project_by_repository_url(&self, repository_url: &str) -> Result<Option<Project>>;
    async fn list_projects(&self) -> Result<Vec<Project>>;
    async fn list_projects_for_org(&self, org_id: Uuid) -> Result<Vec<Project>> {
        Ok(self
            .list_projects()
            .await?
            .into_iter()
            .filter(|project| project.org_id == org_id)
            .collect())
    }
    /// Updates a live project's name and `updated_at`. Slug, repository URL,
    /// deployment URL, and the deletion marker are immutable here. Returns
    /// whether a live row changed.
    async fn update_project(&self, project: Project) -> Result<bool>;
    /// Inserts an open workspace. A second open workspace for the same thread
    /// is a conflict.
    async fn insert_workspace(&self, workspace: CodeWorkspace) -> Result<()>;
    async fn get_workspace(&self, id: CodeWorkspaceId) -> Result<Option<CodeWorkspace>>;
    async fn get_open_workspace(&self, thread: ThreadId) -> Result<Option<CodeWorkspace>>;
    /// Replaces the mutable workspace fields: base commit, branch,
    /// pull-request URL, status, and `updated_at`.
    async fn update_workspace(&self, workspace: CodeWorkspace) -> Result<()>;
    /// Sets `deleted_at` when the project is still live. Returns whether a row
    /// changed.
    async fn soft_delete_project(
        &self,
        id: ProjectId,
        deleted_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool>;
    async fn touch_project(&self, id: ProjectId) -> Result<()>;

    async fn insert_attempt(&self, attempt: Attempt) -> Result<()>;
    /// Files one validated agent decision and its attempt evidence atomically.
    async fn file_decision(
        &self,
        draft: &crate::store::DecisionDraft,
    ) -> Result<crate::store::FileDecisionResult>;
    /// Files all entries in one transaction after validating their project references.
    async fn file_decisions(
        &self,
        drafts: &[crate::store::DecisionDraft],
    ) -> Result<Vec<crate::store::FileDecisionResult>>;
    /// Creates a gate decision and moves its attempt to the matching wait state atomically.
    async fn open_gate_decision(
        &self,
        draft: &crate::store::DecisionDraft,
        gate: crate::domain::WorkflowGate,
        waiting_stage: crate::domain::Stage,
        checkpoint: crate::domain::GateCheckpoint,
    ) -> Result<crate::store::OpenGateDecisionResult>;
    /// Reads open and newly answered decisions. When `mark_seen` is true, the
    /// store records the versions returned by this read for this member.
    async fn decision_inbox(
        &self,
        org_id: Uuid,
        subject: &str,
        mark_seen: bool,
    ) -> Result<crate::store::DecisionInbox>;
    async fn answer_decision(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
        command: &crate::domain::DecisionAnswerCommand,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<crate::store::DecisionAnswerResult>;
    async fn answer_decisions(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_ids: &[Uuid],
        kind: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<crate::domain::DecisionAnswerEvent>>;
    async fn decision_history(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<crate::store::DecisionHistory>;
    async fn decision_project_id(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<Uuid>;
    /// Returns only the decision kind, or not-found when the member cannot read it.
    async fn decision_kind(&self, org_id: Uuid, subject: &str, decision_id: Uuid)
        -> Result<String>;
    /// Pins the current discovery snapshot and inserts the attempt atomically.
    async fn insert_attempt_with_revision(
        &self,
        attempt: Attempt,
        created_by: &str,
    ) -> Result<Attempt>;
    /// Records a provider-reported response once per provider request id.
    async fn record_model_usage(&self, usage: crate::domain::ModelUsage) -> Result<bool>;
    async fn record_registry_image(&self, record: crate::store::RegistryImageRecord) -> Result<()>;
    async fn registry_cleanup_candidates(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<(String, crate::OciDigest)>>;
    async fn claim_registry_image_for_cleanup(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool>;
    async fn forget_registry_image(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool>;
    async fn reserve_model_tokens(&self, attempt_id: AttemptId, tokens: i64) -> Result<bool>;
    async fn release_model_tokens(&self, attempt_id: AttemptId, tokens: i64) -> Result<bool>;
    async fn model_usage_totals(
        &self,
        _: OrgId,
        _: Option<ProjectId>,
        _: chrono::NaiveDate,
    ) -> Result<crate::store::UsageTotals>;
    async fn get_model_reservation(
        &self,
        _: AttemptId,
    ) -> Result<Option<crate::domain::ModelReservation>>;
    async fn reconcile_model_reservation(
        &self,
        _: AttemptId,
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<crate::domain::ModelReservation>>;
    async fn release_model_reservation(
        &self,
        _: AttemptId,
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool>;
    async fn get_attempt(&self, id: AttemptId) -> Result<Option<Attempt>>;
    async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>>;
    async fn update_attempt(&self, attempt: Attempt) -> Result<()>;
    async fn create_worker(&self, _: crate::domain::WorkerIdentity) -> Result<()> {
        Err(crate::Error::Store("worker storage unavailable".into()))
    }
    async fn list_workers(&self) -> Result<Vec<crate::domain::WorkerRecord>> {
        Err(crate::Error::Store("worker storage unavailable".into()))
    }
    async fn issue_worker_token(
        &self,
        _worker_id: crate::domain::WorkerId,
    ) -> Result<Option<crate::domain::CreatedWorkerToken>> {
        Err(crate::Error::Store(
            "worker token storage unavailable".into(),
        ))
    }
    async fn revoke_worker_token(
        &self,
        _worker_id: crate::domain::WorkerId,
        _token_id: Uuid,
    ) -> Result<bool> {
        Err(crate::Error::Store(
            "worker token storage unavailable".into(),
        ))
    }
    async fn authenticate_worker_token(
        &self,
        _token: &str,
    ) -> Result<Option<crate::domain::WorkerIdentity>> {
        Err(crate::Error::Store(
            "worker token storage unavailable".into(),
        ))
    }
    async fn lease_next_attempt(
        &self,
        _worker_id: crate::domain::WorkerId,
        _ttl_secs: i64,
        _max_concurrency: i64,
    ) -> Result<Option<(Attempt, crate::domain::AttemptLease)>> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
    async fn validate_worker_lease(&self, _claim: &crate::domain::LeaseClaim) -> Result<bool> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
    async fn heartbeat_lease(
        &self,
        _claim: &crate::domain::LeaseClaim,
        _ttl_secs: i64,
    ) -> Result<Option<crate::domain::AttemptLease>> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
    async fn update_attempt_for_lease(
        &self,
        _claim: &crate::domain::LeaseClaim,
        _attempt: Attempt,
    ) -> Result<bool> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
    async fn report_for_lease(
        &self,
        _claim: &crate::domain::LeaseClaim,
        _stage: crate::domain::Stage,
        _log_line: String,
        _agent_result: Option<crate::domain::AgentResult>,
        _error: Option<String>,
    ) -> Result<Option<Attempt>> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
    async fn release_lease(&self, _claim: &crate::domain::LeaseClaim) -> Result<bool> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
    async fn release_worker_lease(
        &self,
        _claim: &crate::domain::LeaseClaim,
    ) -> Result<Option<Attempt>> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
    async fn put_artifact_metadata_for_lease(
        &self,
        _claim: &crate::domain::LeaseClaim,
        _kind: &str,
        _digest: &str,
        _byte_size: i64,
        _storage_key: &str,
    ) -> Result<bool> {
        Err(crate::Error::Store(
            "worker artifact storage unavailable".into(),
        ))
    }
    async fn get_artifact_metadata_for_lease(
        &self,
        _claim: &crate::domain::LeaseClaim,
        _kind: &str,
    ) -> Result<Option<crate::domain::AttemptArtifactMetadata>> {
        Err(crate::Error::Store(
            "worker artifact storage unavailable".into(),
        ))
    }
    async fn expire_terminal_artifacts(
        &self,
        _cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<crate::domain::AttemptArtifactMetadata>> {
        Err(crate::Error::Store(
            "worker artifact storage unavailable".into(),
        ))
    }
    async fn recover_expired_leases(
        &self,
        _at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<Attempt>> {
        Err(crate::Error::Store(
            "worker lease storage unavailable".into(),
        ))
    }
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

    /// Records a pending approval for one tool call. Repeating the same call
    /// returns the existing row instead of creating a second decision.
    async fn create_approval(
        &self,
        thread_id: ThreadId,
        tool_call_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
        turns_used: u32,
    ) -> Result<Approval>;
    async fn get_approval(
        &self,
        thread_id: ThreadId,
        tool_call_id: &str,
    ) -> Result<Option<Approval>>;
    /// Decides a pending approval. Returns `None` when it was already decided.
    async fn decide_approval(
        &self,
        thread_id: ThreadId,
        tool_call_id: &str,
        approved: bool,
    ) -> Result<Option<Approval>>;
}

/// Webhook deliveries, agent definitions, triggers, and runs. Implemented by
/// the same store as [`Store`], but kept separate so the project/attempt
/// contract stays narrow.
#[async_trait]
pub trait EventStore: Send + Sync {
    /// Inserts a delivery. Returns `Some(existing)` when the provider already
    /// delivered this id, otherwise `None` on a fresh insert.
    async fn insert_delivery(&self, delivery: Delivery, payload: &str) -> Result<Option<Delivery>>;
    /// Records the dispatch outcome. Returns whether the row changed.
    async fn set_delivery_outcome(
        &self,
        id: Uuid,
        status: DeliveryStatus,
        reason: Option<&str>,
        run_id: Option<Uuid>,
    ) -> Result<bool>;
    async fn get_delivery(&self, id: Uuid) -> Result<Option<Delivery>>;
    async fn list_deliveries(&self) -> Result<Vec<Delivery>>;

    async fn insert_agent(&self, agent: AgentDefinition) -> Result<()>;
    async fn get_agent(&self, name: &str) -> Result<Option<AgentDefinition>>;
    async fn list_agents(&self) -> Result<Vec<AgentDefinition>>;
    async fn update_agent(&self, agent: AgentDefinition) -> Result<bool>;
    async fn delete_agent(&self, name: &str) -> Result<bool>;

    async fn insert_skill(&self, skill: Skill) -> Result<()>;
    async fn get_skill(&self, name: &str) -> Result<Option<Skill>>;
    async fn list_skills(&self) -> Result<Vec<Skill>>;
    async fn update_skill(&self, skill: Skill) -> Result<bool>;
    async fn delete_skill(&self, name: &str) -> Result<bool>;

    async fn insert_trigger(&self, trigger: Trigger) -> Result<()>;
    async fn get_trigger(&self, id: Uuid) -> Result<Option<Trigger>>;
    async fn list_triggers(&self) -> Result<Vec<Trigger>>;
    async fn update_trigger(&self, trigger: Trigger) -> Result<bool>;
    async fn delete_trigger(&self, id: Uuid) -> Result<bool>;

    async fn insert_run(&self, run: Run) -> Result<()>;
    async fn get_run(&self, id: Uuid) -> Result<Option<Run>>;
    async fn list_runs(&self) -> Result<Vec<Run>>;
    async fn update_run(&self, run: Run) -> Result<()>;
    /// Marks every queued or running run failed after a restart.
    async fn fail_non_terminal_runs(&self, reason: &str) -> Result<usize>;
}

/// What a run needs checked out before the model starts.
#[derive(Debug, Clone)]
pub struct CheckoutRequest {
    pub forge: Forge,
    pub repository: RepoRef,
    pub number: Option<u64>,
    pub head_sha: Option<String>,
    pub base_ref: Option<String>,
    pub reference: Option<String>,
    pub kind: WebhookEventKind,
}

/// A prepared working tree plus the capped base-to-head patch.
#[derive(Debug, Clone)]
pub struct Checkout {
    pub head_sha: String,
    pub diff: String,
}

/// Clones the triggering repository at the event's revision.
#[async_trait]
pub trait Workspace: Send + Sync {
    async fn prepare(&self, request: &CheckoutRequest, dir: &Path) -> Result<Checkout>;
}

/// Writes to the forge on behalf of a run.
#[async_trait]
pub trait ForgeClient: Send + Sync {
    fn forge(&self) -> Forge;
    async fn comment(&self, repository: &RepoRef, number: u64, body: &str) -> Result<()>;
}

/// Opens pull requests on the project's forge.
#[async_trait]
pub trait PullRequests: Send + Sync {
    fn supports(&self) -> bool;
    async fn open(&self, project: &Project, request: NewPullRequest) -> Result<PullRequest>;
    async fn find(&self, project: &Project, branch: &str) -> Result<Option<PullRequest>>;
}

/// Runs one bounded check in a workspace checkout.
#[async_trait]
pub trait CheckRunner: Send + Sync {
    /// `target_dir` lives outside the checkout so build output never becomes a
    /// diff or a commit.
    async fn run(&self, dir: &Path, check: CheckKind, target_dir: &Path) -> Result<CheckResult>;
}

#[cfg(test)]
mod sandbox_request_tests {
    use super::*;

    #[test]
    fn sandbox_request_debug_redacts_environment_values() {
        let limits = SandboxLimits::new(1, 1, 1, 1, Duration::from_secs(1), 1, 1).unwrap();
        let request = SandboxRequest::new(
            limits,
            BTreeMap::from([("OPENAI_API_KEY".into(), "secret-token".into())]),
        )
        .unwrap();
        let debug = format!("{request:?}");
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains("secret-token"));
    }
}
