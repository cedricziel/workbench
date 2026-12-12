use crate::agents::{
    render_prompt, validate_agent, validate_skill, validate_trigger, AgentDefinition, AgentPatch,
    Run, RunStatus, Skill, SkillPatch, Trigger, TriggerPatch,
};
use crate::config::Paths;
use crate::domain::{
    allocate_slug, decision_dedupe_key, default_board_stages, normalize_labels, AgentResult,
    ApiToken, Attempt, AttemptId, Board, BoardStage, BoardStageId, CheckKind, CodeWorkspace,
    CodeWorkspaceDeletion, CodeWorkspaceFile, CodeWorkspaceId, CodeWorkspaceListing,
    CodeWorkspaceStatus, CodeWorkspaceWriteResult, Counts, CreatedApiToken, CreatedInvite,
    DecisionAudience, DecisionEvidence, DecisionKind, DecisionOption, Deployment, GateCheckpoint,
    GenerationRequest, ImplementationSignal, Invite, Membership, NewPullRequest, Org, Project,
    ProjectId, PublishedWorkspace, ReconciliationConflict, RepositoryOrigin, Role, SpecSignal,
    Stage, StagePatch, ThreadId, WorkItem, WorkItemDetail, WorkItemId, WorkItemInput,
    WorkItemPatch, WorkflowGate, AGENT_RESULT_CONTRACT,
};
use crate::event::{Event, PublishedEvent};
use crate::gateway::HmacAttemptCredentialVerifier;
use crate::ports::{
    Agent, BoardStore, Builder, CheckRunner, ConversationStore, CustomerTranslator, Deployer,
    EventStore, ModelGateway, PullRequests, Reconciler, Repository, SpecWriter, Store,
};
use crate::public_view::PublicView;
use crate::runner::{AgentRunner, RunInput};
use crate::skills::{self, SkillFileContent};
use crate::store::DecisionDraft;
use crate::webhook::{Delivery, DeliveryStatus, WebhookEvent, WebhookReceipt};
use crate::workspaces;
use crate::{Actor, Error, Result};
use opentelemetry::metrics::{Histogram, Meter};
use opentelemetry::KeyValue;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, Notify};
use tracing::Instrument;
use uuid::Uuid;

fn normalize_decision_discovery_operations(
    operations: &[crate::domain::DiscoveryBatchOperation],
    actor: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<crate::domain::DiscoveryBatchOperation> {
    use crate::domain::DiscoveryBatchOperation as Operation;
    operations
        .iter()
        .map(|operation| match operation {
            Operation::CreatePersona(persona) => {
                let mut persona = persona.clone();
                persona.id = Uuid::new_v4();
                persona.version = 1;
                persona.origin = crate::domain::Origin::Human;
                persona.created_by = actor.to_owned();
                persona.updated_by = actor.to_owned();
                persona.created_at = now;
                persona.updated_at = now;
                persona.archived_at = None;
                Operation::CreatePersona(persona)
            }
            Operation::UpdatePersona {
                org_id,
                persona_id,
                base_version,
                content,
                ..
            } => Operation::UpdatePersona {
                org_id: *org_id,
                persona_id: *persona_id,
                base_version: *base_version,
                content: content.clone(),
                updated_by: actor.to_owned(),
            },
            Operation::ArchivePersona {
                org_id, persona_id, ..
            } => Operation::ArchivePersona {
                org_id: *org_id,
                persona_id: *persona_id,
                archived_by: actor.to_owned(),
            },
            Operation::AttachPersona {
                project_id,
                persona_id,
                version,
            } => Operation::AttachPersona {
                project_id: *project_id,
                persona_id: *persona_id,
                version: *version,
            },
            Operation::DetachPersona {
                project_id,
                persona_id,
            } => Operation::DetachPersona {
                project_id: *project_id,
                persona_id: *persona_id,
            },
            Operation::CreateStory {
                project_id,
                content,
                ..
            } => Operation::CreateStory {
                project_id: *project_id,
                content: content.clone(),
                created_by: actor.to_owned(),
            },
            Operation::UpdateStory {
                project_id,
                story_id,
                content,
                ..
            } => Operation::UpdateStory {
                project_id: *project_id,
                story_id: *story_id,
                content: content.clone(),
                updated_by: actor.to_owned(),
            },
            Operation::ArchiveStory {
                project_id,
                story_id,
                ..
            } => Operation::ArchiveStory {
                project_id: *project_id,
                story_id: *story_id,
                archived_by: actor.to_owned(),
            },
            Operation::CreateJob {
                project_id,
                content,
                ..
            } => Operation::CreateJob {
                project_id: *project_id,
                content: content.clone(),
                created_by: actor.to_owned(),
            },
            Operation::UpdateJob {
                project_id,
                job_id,
                content,
                ..
            } => Operation::UpdateJob {
                project_id: *project_id,
                job_id: *job_id,
                content: content.clone(),
                updated_by: actor.to_owned(),
            },
            Operation::ArchiveJob {
                project_id, job_id, ..
            } => Operation::ArchiveJob {
                project_id: *project_id,
                job_id: *job_id,
                archived_by: actor.to_owned(),
            },
        })
        .collect()
}

/// Orchestrates the standard pipeline: checkout + generate -> commit -> build
/// -> stage deploy -> persist `deployed` -> activate.
///
/// Every surface (HTTP, MCP, CLI) talks to this type, so all attempts follow the
/// same path regardless of how the request arrived.
pub struct Factory {
    store: Arc<dyn Store>,
    customer_links: Option<crate::customer::CustomerLinkService>,
    customer_translator: Arc<dyn CustomerTranslator>,
    board: Arc<dyn BoardStore>,
    conversations: Arc<dyn ConversationStore>,
    repository: Arc<dyn Repository>,
    artifact_store: Option<Arc<dyn crate::ArtifactStore>>,
    agent: Arc<dyn Agent>,
    spec_writer: Arc<dyn SpecWriter>,
    reconciler: Option<Arc<dyn Reconciler>>,
    builder: Arc<dyn Builder>,
    deployer: Arc<dyn Deployer>,
    model_gateway: Option<Arc<dyn ModelGateway>>,
    model_gateway_verifier: Option<Arc<HmacAttemptCredentialVerifier>>,
    checker: Arc<dyn CheckRunner>,
    pull_requests: Option<Arc<dyn PullRequests>>,
    paths: Paths,
    public: PublicView,
    creation: tokio::sync::Mutex<()>,
    /// Wakes idle workers after an in-process enqueue.
    notify: Arc<Notify>,
    in_flight: AtomicUsize,
    concurrency: usize,
    dispatch_started: AtomicBool,
    events: broadcast::Sender<PublishedEvent>,
    sequence: AtomicU64,
    event_store: Option<Arc<dyn EventStore>>,
    agent_runner: Option<Arc<AgentRunner>>,
    run_queue: RunQueue,
    attempt_duration: Histogram<f64>,
}

/// How long a worker sleeps when nothing woke it. A missed notification costs
/// at most this much latency; correctness never depends on the notification.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

const RECONCILIATION_TIMEOUT: Duration = Duration::from_secs(5);

struct AttemptExecution {
    deployed: bool,
    specification: Option<String>,
}

fn render_spec_document(intent: &str, remainder: &str) -> String {
    let remainder = crate::domain::sanitize_spec_remainder(remainder);
    let mut spec = format!("{}\n\n## Requirements", intent.trim_end());
    if !remainder.is_empty() {
        spec.push_str("\n\n");
        spec.push_str(&remainder);
    }
    spec.push('\n');
    spec
}

fn normalize_reconciliation_path(path: &str) -> Option<String> {
    if path.chars().count() > 200 {
        return None;
    }
    let mut path = path;
    while let Some(stripped) = path.strip_prefix("./") {
        path = stripped;
    }
    let path = Path::new(path);
    if path.is_absolute() {
        return None;
    }
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(component) => components.push(component),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    if components.is_empty() {
        return None;
    }
    Some(
        components
            .iter()
            .map(|component| component.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

fn parse_required_file_markers(specification: &str) -> (Vec<String>, Vec<String>) {
    let mut paths = Vec::new();
    let mut rejected = Vec::new();
    let mut in_fence = false;
    for line in specification.lines() {
        let line = line.trim_start();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let Some(index) = line.find(char::is_whitespace) else {
            continue;
        };
        if &line[..index] != "workbench:required-file" {
            continue;
        }
        let path = line[index..]
            .split_once('#')
            .map_or(&line[index..], |(path, _)| path)
            .trim();
        if let Some(path) = normalize_reconciliation_path(path) {
            paths.push(path);
        } else {
            rejected.push(path.to_string());
        }
    }
    (paths, rejected)
}

fn reconciliation_draft(
    attempt: &Attempt,
    project: &Project,
    stage: &BoardStage,
    conflict: ReconciliationConflict,
) -> Result<crate::store::DecisionDraft> {
    let evidence = serde_json::to_value(conflict.evidence).map_err(|error| {
        Error::Store(format!("could not encode reconciliation evidence: {error}"))
    })?;
    Ok(crate::store::DecisionDraft {
        id: Uuid::new_v4(),
        project_id: project.id,
        board_stage_id: stage.id,
        question: conflict.question.clone(),
        kind: DecisionKind::SpecConflict.as_str().into(),
        evidence,
        attempt_id: attempt.id,
        options: Vec::new(),
        default_applied: None,
        blocking: "informational".into(),
        audience: DecisionAudience::Member.as_str().into(),
        dedupe_key: decision_dedupe_key(
            DecisionKind::SpecConflict,
            Some(&conflict.subject),
            None,
            &conflict.question,
        ),
        affected_work_item_ids: Vec::new(),
        created_at: crate::domain::now(),
    })
}

async fn collect_generated_files(
    root: &Path,
    current: &Path,
    files: &mut Vec<String>,
) -> Result<()> {
    let mut entries = tokio::fs::read_dir(current).await?;
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let file_name = entry.file_name();
        if current == root && file_name == ".git" {
            continue;
        }
        let file_type = entry.file_type().await?;
        if file_type.is_dir() {
            Box::pin(collect_generated_files(root, &path, files)).await?;
        } else if file_type.is_file()
            || (file_type.is_symlink() && tokio::fs::metadata(&path).await?.is_file())
        {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| Error::Store(error.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            files.push(relative);
        }
    }
    Ok(())
}

struct DecisionDraftInput<'a> {
    kind: DecisionKind,
    question: &'a str,
    evidence: &'a [DecisionEvidence],
    options: &'a [DecisionOption],
    default_applied: Option<&'a str>,
    blocking: &'a str,
    audience: DecisionAudience,
    scenario_id: Option<&'a str>,
    discovery_record_id: Option<&'a str>,
    affected_work_item_ids: &'a [WorkItemId],
}

fn decision_draft(
    attempt: &Attempt,
    project: &Project,
    stage: &BoardStage,
    input: DecisionDraftInput<'_>,
) -> Result<DecisionDraft> {
    let evidence = serde_json::to_value(input.evidence)
        .map_err(|error| Error::Agent(format!("invalid evidence: {error}")))?;
    let options = serde_json::to_value(input.options)
        .map_err(|error| Error::Agent(format!("invalid options: {error}")))?;
    Ok(DecisionDraft {
        id: Uuid::new_v4(),
        project_id: project.id,
        board_stage_id: stage.id,
        question: input.question.into(),
        kind: input.kind.as_str().into(),
        evidence,
        attempt_id: attempt.id,
        options: options.as_array().cloned().unwrap_or_default(),
        default_applied: input.default_applied.map(str::to_string),
        blocking: input.blocking.into(),
        audience: input.audience.as_str().into(),
        dedupe_key: decision_dedupe_key(
            input.kind,
            input.scenario_id,
            input.discovery_record_id,
            input.question,
        ),
        affected_work_item_ids: input.affected_work_item_ids.to_vec(),
        created_at: crate::domain::now(),
    })
}

fn classify_answer_action(
    kind: DecisionKind,
    requested: Option<crate::domain::DecisionAnswerAction>,
) -> Result<crate::domain::DecisionAnswerAction> {
    use crate::domain::DecisionAnswerAction as Action;

    if kind == DecisionKind::Direction {
        return match requested {
            None | Some(Action::None) => Ok(Action::None),
            _ => Err(Error::InvalidRequest(
                "direction decisions do not accept propagation actions".into(),
            )),
        };
    }
    match requested {
        None => Ok(Action::Clarification),
        Some(Action::None) => Ok(Action::None),
        Some(Action::SpecChange)
            if matches!(
                kind,
                DecisionKind::WordingDrift
                    | DecisionKind::SpecMismatch
                    | DecisionKind::SpecConflict
            ) =>
        {
            Ok(Action::SpecChange)
        }
        Some(Action::CodeFix) => Ok(Action::CodeFix),
        Some(Action::DiscoveryBatch) => Ok(Action::DiscoveryBatch),
        Some(Action::Clarification | Action::SpecChange) => Err(Error::InvalidRequest(
            "answer action is not valid for this decision kind".into(),
        )),
    }
}

fn validate_answer_action_input(
    requested: Option<crate::domain::DecisionAnswerAction>,
    work_items: &[crate::domain::DecisionWorkItemDraft],
) -> Result<()> {
    use crate::domain::DecisionAnswerAction as Action;

    if matches!(requested, Some(Action::Clarification)) {
        return Err(Error::InvalidRequest(
            "answer action is not supported for member submissions".into(),
        ));
    }
    if !work_items.is_empty() && requested != Some(Action::CodeFix) {
        return Err(Error::InvalidRequest(
            "custom work items require the code_fix action".into(),
        ));
    }
    Ok(())
}

fn decision_output_draft(
    kind: DecisionKind,
    decision_id: Uuid,
    answer: &str,
    action: crate::domain::DecisionAnswerAction,
) -> Result<crate::domain::DecisionWorkItemDraft> {
    let (label, instruction) = match action {
        crate::domain::DecisionAnswerAction::SpecChange => (
            "Spec change",
            "Review the requested specification correction and propose a spec delta.",
        ),
        crate::domain::DecisionAnswerAction::CodeFix => (
            "Code fix",
            "Review the decision and implement the requested code correction.",
        ),
        crate::domain::DecisionAnswerAction::Clarification => (
            "Clarify",
            "Clarify the intended product change before writing a specification or code.",
        ),
        crate::domain::DecisionAnswerAction::DiscoveryBatch
        | crate::domain::DecisionAnswerAction::None => {
            return Err(Error::InvalidRequest(
                "answer action does not produce a board item".into(),
            ));
        }
    };
    Ok(crate::domain::DecisionWorkItemDraft {
        title: format!("{label}: {} decision", kind.as_str()),
        description: format!(
            "{instruction}\n\nDecision id: {decision_id}\nDecision kind: {}\nMember answer: {}",
            kind.as_str(),
            answer.trim()
        ),
    })
}

impl Factory {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<dyn Store>,
        board: Arc<dyn BoardStore>,
        repository: Arc<dyn Repository>,
        agent: Arc<dyn Agent>,
        spec_writer: Arc<dyn SpecWriter>,
        builder: Arc<dyn Builder>,
        deployer: Arc<dyn Deployer>,
        conversations: Arc<dyn ConversationStore>,
        checker: Arc<dyn CheckRunner>,
        pull_requests: Option<Arc<dyn PullRequests>>,
        paths: Paths,
        customer_translator: Arc<dyn CustomerTranslator>,
    ) -> Self {
        Self {
            store,
            customer_links: None,
            customer_translator,
            board,
            conversations,
            repository,
            artifact_store: None,
            agent,
            spec_writer,
            reconciler: None,
            builder,
            deployer,
            model_gateway: None,
            model_gateway_verifier: None,
            checker,
            pull_requests,
            paths,
            public: PublicView::default(),
            creation: tokio::sync::Mutex::new(()),
            notify: Arc::new(Notify::new()),
            in_flight: AtomicUsize::new(0),
            concurrency: DEFAULT_CONCURRENCY,
            dispatch_started: AtomicBool::new(false),
            events: broadcast::channel(EVENT_BUFFER).0,
            sequence: AtomicU64::new(0),
            event_store: None,
            agent_runner: None,
            run_queue: RunQueue::new(),
            attempt_duration: attempt_duration(&opentelemetry::global::meter("workbench")),
        }
    }

    /// Configures signed customer links with a secret supplied by application wiring.
    pub fn with_customer_link_secret(mut self, secret: impl AsRef<[u8]>) -> Result<Self> {
        self.customer_links = Some(crate::customer::CustomerLinkService::from_secret(secret)?);
        Ok(self)
    }

    /// Creates a project contact after validating and normalizing its language tag.
    pub async fn create_customer_contact(
        &self,
        project_id: ProjectId,
        label: Option<String>,
        language_tag: Option<&str>,
    ) -> Result<crate::store::CustomerContact> {
        let language_tag = language_tag.unwrap_or("en");
        let now = crate::domain::now();
        let contact = crate::store::CustomerContact {
            id: Uuid::new_v4(),
            project_id,
            label,
            language_tag: language_tag.to_owned(),
            created_at: now,
            updated_at: now,
        };
        self.store.create_customer_contact(contact.clone()).await?;
        self.store
            .get_customer_contact(project_id, contact.id)
            .await?
            .ok_or(Error::CustomerContactNotFound(contact.id))
    }

    /// Lists contacts that belong to one project.
    pub async fn list_customer_contacts(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<crate::store::CustomerContact>> {
        self.store.list_customer_contacts(project_id).await
    }

    /// Reads one project contact, returning `None` when it is outside the project.
    pub async fn customer_contact(
        &self,
        project_id: ProjectId,
        contact_id: Uuid,
    ) -> Result<Option<crate::store::CustomerContact>> {
        self.store
            .get_customer_contact(project_id, contact_id)
            .await
    }

    /// Updates a project contact and returns its not-found error when absent.
    pub async fn update_customer_contact(
        &self,
        project_id: ProjectId,
        contact_id: Uuid,
        label: Option<String>,
        language_tag: &str,
    ) -> Result<crate::store::CustomerContact> {
        self.store
            .update_customer_contact(project_id, contact_id, label, language_tag.to_owned())
            .await?
            .ok_or(Error::CustomerContactNotFound(contact_id))
    }

    /// Creates a snapshot from open customer decisions and returns its one-time link token.
    pub async fn create_customer_sheet(
        &self,
        project_id: ProjectId,
        contact_id: Uuid,
        decision_ids: &[Uuid],
        intake_profile_id: Option<Uuid>,
    ) -> Result<(
        crate::store::CustomerSheet,
        crate::customer::CustomerLinkToken,
    )> {
        let contact = self
            .store
            .get_customer_contact(project_id, contact_id)
            .await?
            .ok_or(Error::CustomerContactNotFound(contact_id))?;
        let service = self.customer_link_service()?;
        let now = crate::domain::now();
        let expires_at = now + chrono::Duration::days(7);
        let sheet = crate::store::CustomerSheet {
            id: Uuid::new_v4(),
            project_id,
            contact_id,
            language_tag: contact.language_tag,
            decisions: decision_ids
                .iter()
                .map(|decision_id| crate::store::CustomerSheetDecision {
                    decision_id: *decision_id,
                    question: String::new(),
                    options: Vec::new(),
                    default_applied: None,
                    answer_state: None,
                })
                .collect(),
            intake_profile_id,
            created_at: now,
            expires_at,
            link_status: crate::store::CustomerSheetLinkStatus::Unissued,
        };
        self.store.create_customer_sheet(sheet.clone()).await?;
        let token = service.issue(sheet.id, expires_at);
        self.store
            .issue_customer_sheet_link(
                project_id,
                sheet.id,
                &crate::customer::CustomerLinkService::digest(token.as_str()),
                expires_at,
                now,
            )
            .await?;
        let sheet = self
            .store
            .get_customer_sheet(project_id, sheet.id)
            .await?
            .ok_or(Error::WorkItemNotFound(sheet.id))?;
        Ok((sheet, token))
    }

    /// Resolves a valid link and consumes one request from its rolling-hour limit.
    pub async fn customer_sheet_for_link(
        &self,
        token: &str,
    ) -> Result<crate::store::CustomerSheet> {
        let service = self.customer_link_service()?;
        let (sheet_id, _) = service.verify(token, crate::domain::now())?;
        match self
            .store
            .customer_sheet_for_link(
                &crate::customer::CustomerLinkService::digest(token),
                crate::domain::now(),
            )
            .await?
        {
            crate::store::CustomerSheetLinkLookup::Found(sheet) if sheet.id == sheet_id => {
                Ok(sheet)
            }
            crate::store::CustomerSheetLinkLookup::RateLimited { retry_after } => {
                Err(Error::RateLimited { retry_after })
            }
            crate::store::CustomerSheetLinkLookup::NotFound
            | crate::store::CustomerSheetLinkLookup::Found(_) => {
                Err(Error::WorkItemNotFound(Uuid::nil()))
            }
        }
    }

    /// Reads a stored sheet snapshot under its project scope.
    pub async fn read_customer_sheet(
        &self,
        project_id: ProjectId,
        sheet_id: Uuid,
    ) -> Result<Option<crate::store::CustomerSheet>> {
        self.store.get_customer_sheet(project_id, sheet_id).await
    }

    /// Lists customer sheet metadata, including link status, without returning credentials.
    pub async fn list_customer_sheets(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<crate::store::CustomerSheet>> {
        self.store.list_customer_sheets(project_id).await
    }

    /// Answers one captured decision after consuming the link's request allowance.
    pub async fn answer_customer_decision(
        &self,
        token: &str,
        decision_id: Uuid,
        answer: &str,
    ) -> Result<crate::store::DecisionAnswerResult> {
        self.customer_link_service()?
            .verify(token, crate::domain::now())?;
        self.store
            .answer_customer_decision(
                &crate::customer::CustomerLinkService::digest(token),
                decision_id,
                answer,
            )
            .await
    }

    /// Revokes the active link for a sheet in the supplied project.
    pub async fn revoke_customer_sheet_link(
        &self,
        project_id: ProjectId,
        sheet_id: Uuid,
    ) -> Result<bool> {
        self.store
            .revoke_customer_sheet_link(project_id, sheet_id, crate::domain::now())
            .await
    }

    /// Issues a new token and revokes the previous link for the sheet.
    pub async fn replace_customer_sheet_link(
        &self,
        project_id: ProjectId,
        sheet_id: Uuid,
    ) -> Result<crate::customer::CustomerLinkToken> {
        let sheet = self
            .store
            .get_customer_sheet(project_id, sheet_id)
            .await?
            .ok_or(Error::WorkItemNotFound(sheet_id))?;
        let service = self.customer_link_service()?;
        let now = crate::domain::now();
        let token = service.issue(sheet.id, sheet.expires_at);
        self.store
            .issue_customer_sheet_link(
                project_id,
                sheet_id,
                &crate::customer::CustomerLinkService::digest(token.as_str()),
                sheet.expires_at,
                now,
            )
            .await?;
        Ok(token)
    }

    /// Stores normalized required field names after enforcing profile bounds.
    pub async fn set_customer_intake_profile(
        &self,
        project_id: ProjectId,
        required_fields: Vec<String>,
    ) -> Result<crate::store::CustomerIntakeProfile> {
        let profile = crate::store::CustomerIntakeProfile {
            id: Uuid::new_v4(),
            project_id,
            required_fields,
            updated_at: crate::domain::now(),
        };
        self.store
            .put_customer_intake_profile(profile.clone())
            .await?;
        self.store
            .get_customer_intake_profile(project_id)
            .await?
            .ok_or_else(|| Error::Store("customer intake profile was not stored".into()))
    }

    /// Reads the optional intake profile scoped to one project.
    pub async fn customer_intake_profile(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::store::CustomerIntakeProfile>> {
        self.store.get_customer_intake_profile(project_id).await
    }

    /// Reads an intake summary scoped to its project.
    pub async fn customer_intake_status(
        &self,
        project_id: ProjectId,
        intake_id: Uuid,
    ) -> Result<Option<crate::store::CustomerIntakeResult>> {
        self.store
            .get_customer_intake_summary(project_id, intake_id)
            .await
    }

    /// Lists customer intake summaries for members to review without file contents.
    pub async fn list_customer_intakes(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<crate::store::CustomerIntakeResult>> {
        self.store.list_customer_intake_summaries(project_id).await
    }

    /// Inspects one CSV header and files deterministic decisions for missing fields.
    pub async fn submit_customer_intake(
        &self,
        token: &str,
        bytes: &[u8],
    ) -> Result<crate::store::CustomerIntakeResult> {
        let authorization = self.authorize_customer_intake(token).await?;
        self.submit_customer_intake_authorized(authorization, bytes)
            .await
    }

    /// Validates a customer link before the HTTP layer reads the CSV body.
    pub async fn authorize_customer_intake(
        &self,
        token: &str,
    ) -> Result<crate::customer::CustomerIntakeAuthorization> {
        self.customer_sheet_for_link(token)
            .await
            .map(crate::customer::CustomerIntakeAuthorization)
    }

    /// Inspects CSV using a one-use authorization created by `authorize_customer_intake`.
    pub async fn submit_customer_intake_authorized(
        &self,
        authorization: crate::customer::CustomerIntakeAuthorization,
        bytes: &[u8],
    ) -> Result<crate::store::CustomerIntakeResult> {
        let sheet = &authorization.0;
        let profile_id = sheet
            .intake_profile_id
            .ok_or(Error::WorkItemNotFound(sheet.id))?;
        let profile = self
            .store
            .get_customer_intake_profile(sheet.project_id)
            .await?
            .filter(|profile| profile.id == profile_id)
            .ok_or(Error::WorkItemNotFound(profile_id))?;
        let inspection = inspect_customer_csv(bytes)?;
        let headers = inspection.header.iter().cloned().collect::<HashSet<_>>();
        let gaps = profile
            .required_fields
            .iter()
            .filter(|field| !headers.contains(*field))
            .map(|field| crate::store::CustomerDataGapDraft {
                field: field.clone(),
                question: format!("Please provide the missing field: {field}"),
            })
            .collect::<Vec<_>>();
        let stage = self
            .board
            .list_stages(sheet.project_id)
            .await?
            .into_iter()
            .min_by_key(|stage| stage.position)
            .ok_or_else(|| Error::Conflict("project has no board stage for data gaps".into()))?;
        let intake = crate::store::CustomerIntakeSubmission {
            id: Uuid::new_v4(),
            project_id: sheet.project_id,
            sheet_id: Some(sheet.id),
            profile_id,
            submitted_at: crate::domain::now(),
            content_digest: crate::webhook::sha256_hex(bytes),
            header: inspection.header,
            row_count: inspection.row_count as i32,
        };
        self.store
            .file_customer_intake(&intake, stage.id, &gaps)
            .await
    }

    /// Translates sheet text or returns unchanged source text labeled as English.
    pub async fn translate_customer_strings(
        &self,
        strings: &[String],
        target_language: &str,
    ) -> Result<crate::customer::CustomerTranslation> {
        self.customer_translator
            .translate(strings, "en", target_language)
            .await
    }

    fn customer_link_service(&self) -> Result<&crate::customer::CustomerLinkService> {
        self.customer_links
            .as_ref()
            .ok_or_else(|| Error::Config("WORKBENCH_CUSTOMER_LINK_SECRET is required".into()))
    }

    /// Records metrics on `meter` instead of the global meter provider.
    pub fn set_meter(&mut self, meter: &Meter) {
        self.attempt_duration = attempt_duration(meter);
    }

    /// Injects the webhook/agent store and executor. Tests and the local
    /// skeleton can omit them; dispatch then records a configuration failure.
    pub fn with_events(
        mut self,
        event_store: Arc<dyn EventStore>,
        runner: Option<Arc<AgentRunner>>,
    ) -> Self {
        self.event_store = Some(event_store);
        self.agent_runner = runner;
        self
    }

    /// Sets the reconciliation adapter used after successful attempts.
    pub fn with_reconciler(mut self, reconciler: Arc<dyn Reconciler>) -> Self {
        self.reconciler = Some(reconciler);
        self
    }

    pub fn with_artifact_store(mut self, artifact_store: Arc<dyn crate::ArtifactStore>) -> Self {
        self.artifact_store = Some(artifact_store);
        self
    }

    /// Files deterministic conflicts through the project's open-decision dedupe key.
    /// Files conflicts found between the supplied specification and implementation signals.
    ///
    /// `attempt` must be deployed and belong to `project`. Repeated findings use the
    /// project's existing decision deduplication rules.
    pub async fn reconcile_signals(
        &self,
        attempt: &Attempt,
        project: &Project,
        specification: &[SpecSignal],
        implementation: &[ImplementationSignal],
    ) -> Result<Vec<crate::store::FileDecisionResult>> {
        if attempt.project_id != project.id || attempt.stage != Stage::Deployed {
            return Err(Error::InvalidRequest(
                "reconciliation requires a deployed attempt in the project".into(),
            ));
        }
        let Some(reconciler) = &self.reconciler else {
            return Ok(Vec::new());
        };
        let conflicts = reconciler.reconcile(specification, implementation).await?;
        if conflicts.is_empty() {
            return Ok(Vec::new());
        }
        let stage = self
            .board
            .list_stages(project.id)
            .await?
            .into_iter()
            .find(|stage| !stage.auto_start)
            .ok_or_else(|| Error::Store("project has no decision stage".into()))?;
        let drafts = conflicts
            .into_iter()
            .map(|conflict| reconciliation_draft(attempt, project, &stage, conflict))
            .collect::<Result<Vec<_>>>()?;
        Ok(self
            .store
            .file_decisions(&drafts)
            .await?
            .into_iter()
            .filter(|result| result.decision.answer_state == "open")
            .collect())
    }

    async fn reconcile_generated_worktree(
        &self,
        attempt: &Attempt,
        project: &Project,
        specification: &str,
    ) -> Result<()> {
        if self.reconciler.is_none() {
            return Ok(());
        }
        let worktree = self.paths.worktrees_dir().join(attempt.id.to_string());
        let (paths, mut rejected) = parse_required_file_markers(specification);
        let specification_signals = paths
            .into_iter()
            .map(|path| SpecSignal::RequiredFile { path })
            .collect::<Vec<_>>();
        let mut files = Vec::new();
        collect_generated_files(&worktree, &worktree, &mut files).await?;
        files.sort();
        files.dedup();
        let mut accepted_signals = Vec::with_capacity(specification_signals.len());
        for signal in specification_signals {
            let SpecSignal::RequiredFile { path } = &signal else {
                accepted_signals.push(signal);
                continue;
            };
            let points_to_directory = files
                .iter()
                .any(|file| file.starts_with(&format!("{path}/")))
                || tokio::fs::metadata(worktree.join(path))
                    .await
                    .is_ok_and(|metadata| metadata.is_dir());
            if points_to_directory {
                rejected.push(path.clone());
            } else {
                accepted_signals.push(signal);
            }
        }
        let specification_signals = accepted_signals;
        for path in rejected {
            tracing::warn!(attempt = %attempt.id, marker = %path, "rejected required-file marker");
        }
        tracing::info!(
            attempt = %attempt.id,
            required_file_signals = specification_signals.len(),
            generated_file_signals = files.len(),
            signal_types_evaluated = "required-file,generated-file",
            semantic_signals_supported = false,
            "evaluated deterministic reconciliation signals"
        );
        let implementation_signals = files
            .into_iter()
            .map(|path| ImplementationSignal::File { path })
            .collect::<Vec<_>>();
        self.reconcile_signals(
            attempt,
            project,
            &specification_signals,
            &implementation_signals,
        )
        .await?;
        Ok(())
    }

    /// Sets how repositories are shown to clients. The default shows stored
    /// repository URLs unchanged, which is right when there is no forge.
    pub fn set_public_view(&mut self, public: PublicView) {
        self.public = public;
    }

    /// What clients may see of the forge. Surfaces apply it to everything
    /// they serialize.
    pub fn public(&self) -> &PublicView {
        &self.public
    }

    pub fn store(&self) -> Arc<dyn Store> {
        Arc::clone(&self.store)
    }

    /// Configures the model gateway and attempt-credential verifier used by HTTP.
    pub fn with_model_gateway(
        mut self,
        gateway: Arc<dyn ModelGateway>,
        verifier: Arc<HmacAttemptCredentialVerifier>,
    ) -> Self {
        self.model_gateway = Some(gateway);
        self.model_gateway_verifier = Some(verifier);
        self
    }

    /// Reports whether the gateway and its verifier are both configured.
    pub fn model_gateway_enabled(&self) -> bool {
        self.model_gateway.is_some() && self.model_gateway_verifier.is_some()
    }

    /// Authenticates an attempt token and forwards a non-streaming model request.
    ///
    /// `now` is the current Unix timestamp in seconds. Invalid credentials return
    /// an authentication error; malformed request limits return an invalid-request
    /// error. Gateway and storage failures are returned unchanged.
    pub async fn complete_model_request(
        &self,
        token: &str,
        now: i64,
        request: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let verifier = self
            .model_gateway_verifier
            .as_ref()
            .ok_or_else(|| Error::Config("model gateway is disabled".into()))?;
        let gateway = self
            .model_gateway
            .as_ref()
            .ok_or_else(|| Error::Config("model gateway is disabled".into()))?;
        let scope = verifier.authorize(token, now, self.store.as_ref()).await?;
        let max_tokens = request
            .get("max_tokens")
            .or_else(|| request.get("max_completion_tokens"))
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| Error::InvalidRequest("max_tokens is required".into()))?;
        gateway.complete(scope, max_tokens, request).await
    }

    fn event_store(&self) -> Result<&Arc<dyn EventStore>> {
        self.event_store
            .as_ref()
            .ok_or_else(|| Error::Store("event store is not configured".to_string()))
    }

    /// Handle for tests and fixtures that seed deliveries or runs directly.
    pub fn event_store_handle(&self) -> Option<Arc<dyn EventStore>> {
        self.event_store.clone()
    }
}

fn ensure_not_builtin(name: &str) -> Result<()> {
    if skills::is_builtin(name) {
        return Err(Error::Conflict(format!(
            "skill `{name}` is built in and read-only"
        )));
    }
    Ok(())
}

fn attempt_duration(meter: &Meter) -> Histogram<f64> {
    meter
        .f64_histogram("workbench.attempt.duration")
        .with_unit("s")
        .with_description("Duration of attempt runs, from generating to a terminal stage.")
        .build()
}

const MAX_CUSTOMER_CSV_BYTES: usize = 2 * 1024 * 1024;
const MAX_CUSTOMER_CSV_ROWS: usize = 10_000;
const MAX_CUSTOMER_CSV_COLUMNS: usize = 128;
const MAX_CUSTOMER_CSV_HEADER_BYTES: usize = 100;

struct CustomerCsvInspection {
    header: Vec<String>,
    row_count: usize,
}

fn inspect_customer_csv(bytes: &[u8]) -> Result<CustomerCsvInspection> {
    if bytes.is_empty() || bytes.len() > MAX_CUSTOMER_CSV_BYTES {
        return Err(Error::InvalidRequest(
            "customer CSV must contain 1 to 2097152 bytes".into(),
        ));
    }
    let mut reader = csv::ReaderBuilder::new().flexible(false).from_reader(bytes);
    let header = reader
        .headers()
        .map_err(|_| Error::InvalidRequest("malformed customer CSV".into()))?
        .iter()
        .map(|field| field.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    if header.is_empty() || header.len() > MAX_CUSTOMER_CSV_COLUMNS {
        return Err(Error::InvalidRequest(
            "customer CSV must have 1 to 128 columns".into(),
        ));
    }
    if header
        .iter()
        .any(|name| name.is_empty() || name.len() > MAX_CUSTOMER_CSV_HEADER_BYTES)
    {
        return Err(Error::InvalidRequest(
            "customer CSV header names must contain 1 to 100 bytes".into(),
        ));
    }
    if header.iter().collect::<HashSet<_>>().len() != header.len() {
        return Err(Error::InvalidRequest(
            "customer CSV header names must be unique after normalization".into(),
        ));
    }
    let mut row_count = 0;
    for record in reader.records() {
        record.map_err(|_| Error::InvalidRequest("malformed customer CSV".into()))?;
        row_count += 1;
        if row_count > MAX_CUSTOMER_CSV_ROWS {
            return Err(Error::InvalidRequest(
                "customer CSV must have at most 10000 data rows".into(),
            ));
        }
    }
    Ok(CustomerCsvInspection { header, row_count })
}

#[cfg(test)]
mod customer_csv_tests {
    use super::inspect_customer_csv;

    #[test]
    fn csv_header_inspection_rejects_invalid_and_unbounded_uploads() {
        assert!(inspect_customer_csv(b"").is_err());
        assert!(inspect_customer_csv(&[0xff]).is_err());
        assert!(inspect_customer_csv(b"name\n\xff\n").is_err());
        let longest = "a".repeat(100);
        assert!(inspect_customer_csv(longest.as_bytes()).is_ok());
        assert!(inspect_customer_csv("a".repeat(101).as_bytes()).is_err());
        assert!(inspect_customer_csv(b"name,,email\n").is_err());
        assert!(inspect_customer_csv(b"name,email\n\"unterminated").is_err());
        assert!(inspect_customer_csv(b"Name,name\nAda,other\n").is_err());
        assert!(inspect_customer_csv(&vec![b'a'; 2 * 1024 * 1024 + 1]).is_err());

        let too_many_rows = format!("name\n{}", "value\n".repeat(10_001));
        assert!(inspect_customer_csv(too_many_rows.as_bytes()).is_err());

        let too_many_columns = (0..129)
            .map(|column| format!("field{column}"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(inspect_customer_csv(too_many_columns.as_bytes()).is_err());
    }
}

/// Slow subscribers are told to resync rather than growing an unbounded queue.
const EVENT_BUFFER: usize = 256;

/// Attempts that may run at once before the store is asked for more.
pub const DEFAULT_CONCURRENCY: usize = 4;

impl Factory {
    /// Receives every change published after this call. The channel is
    /// process-local; a future out-of-process publisher can feed it.
    pub fn subscribe(&self) -> broadcast::Receiver<PublishedEvent> {
        self.events.subscribe()
    }

    /// Sequence of the most recently published event, or 0 before the first.
    pub fn current_sequence(&self) -> u64 {
        self.sequence.load(Ordering::Relaxed)
    }

    fn publish(&self, event: Event) {
        let seq = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        // No subscriber is a normal state, not a failure.
        let _ = self.events.send(PublishedEvent { seq, event });
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub async fn create_org(
        &self,
        name: Option<&str>,
        subject: &str,
        username: &str,
    ) -> Result<Org> {
        self.store.create_org(name, subject, username).await
    }

    pub async fn list_orgs(&self, subject: &str) -> Result<Vec<crate::domain::OrgWithRole>> {
        self.store.list_orgs(subject).await
    }

    pub async fn get_org(&self, id: Uuid, subject: &str) -> Result<Option<Org>> {
        self.store.get_org(id, subject).await
    }

    /// Reads an org inbox and optionally records the returned decision versions
    /// as seen by this subject.
    pub async fn decision_inbox(
        &self,
        org_id: Uuid,
        subject: &str,
        mark_seen: bool,
    ) -> Result<crate::store::DecisionInbox> {
        self.store.decision_inbox(org_id, subject, mark_seen).await
    }

    pub async fn decision_history(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<crate::store::DecisionHistory> {
        self.store
            .decision_history(org_id, subject, decision_id)
            .await
    }

    pub async fn decision_project_id(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<crate::domain::ProjectId> {
        self.store
            .decision_project_id(org_id, subject, decision_id)
            .await
    }

    pub async fn answer_decision(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
        answer: &str,
        action: Option<crate::domain::DecisionAnswerAction>,
        work_items: &[crate::domain::DecisionWorkItemDraft],
    ) -> Result<crate::store::DecisionAnswerResult> {
        self.answer_decision_with_discovery_operations(
            org_id,
            subject,
            decision_id,
            answer,
            action,
            work_items,
            &[],
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn answer_decision_with_discovery_operations(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
        answer: &str,
        action: Option<crate::domain::DecisionAnswerAction>,
        work_items: &[crate::domain::DecisionWorkItemDraft],
        discovery_operations: &[crate::store::DiscoveryBatchOperation],
    ) -> Result<crate::store::DecisionAnswerResult> {
        validate_answer_action_input(action, work_items)?;
        if (action == Some(crate::domain::DecisionAnswerAction::DiscoveryBatch))
            != !discovery_operations.is_empty()
        {
            return Err(Error::InvalidRequest(
                "discovery_batch answers require typed discovery operations".into(),
            ));
        }
        let supplied_work_items = work_items;
        let kind = self
            .store
            .decision_kind(org_id, subject, decision_id)
            .await?;
        let kind = DecisionKind::parse(&kind)
            .ok_or_else(|| Error::InvalidRequest("unsupported decision kind".into()))?;
        let action = classify_answer_action(kind, action)?;
        let work_items = if action == crate::domain::DecisionAnswerAction::None
            || action == crate::domain::DecisionAnswerAction::DiscoveryBatch
        {
            Vec::new()
        } else if work_items.is_empty() {
            vec![decision_output_draft(kind, decision_id, answer, action)?]
        } else {
            work_items.to_vec()
        };
        let discovery_operations = normalize_decision_discovery_operations(
            discovery_operations,
            subject,
            crate::domain::now(),
        );
        let normalized_input = if discovery_operations.is_empty() {
            serde_json::json!({"action": action, "work_items": supplied_work_items})
        } else {
            serde_json::json!({
                "action": action,
                "work_items": supplied_work_items,
                "discovery_operations": discovery_operations
                    .iter()
                    .map(crate::domain::DiscoveryBatchOperation::normalized_input)
                    .collect::<Vec<_>>(),
            })
        };
        let command = crate::domain::DecisionAnswerCommand {
            answer: answer.to_owned(),
            action,
            normalized_input,
            work_items,
            discovery_references: Vec::new(),
            discovery_operations,
            actor_context: None,
        };
        let result = self
            .store
            .answer_decision(org_id, subject, decision_id, &command, crate::domain::now())
            .await?;
        if let Some(attempt) = result.attempt.clone() {
            self.publish(Event::AttemptUpdated(attempt));
        }
        self.touch_project(result.project_id).await?;
        self.publish(Event::BoardUpdated {
            project_id: result.project_id,
        });
        self.notify.notify_one();
        Ok(result)
    }

    pub async fn workflow_policy(
        &self,
        org_id: Uuid,
        subject: &str,
    ) -> Result<Option<crate::domain::WorkflowPolicy>> {
        if self.store.get_org(org_id, subject).await?.is_none() {
            return Ok(None);
        }
        self.store.get_workflow_policy(org_id).await
    }

    pub async fn update_workflow_policy(
        &self,
        org_id: Uuid,
        actor: &Actor,
        patch: crate::domain::WorkflowPolicyPatch,
    ) -> Result<crate::domain::WorkflowPolicy> {
        if self.store.get_org(org_id, &actor.subject).await?.is_none() {
            return Err(Error::OrgNotFound(org_id));
        }
        self.store
            .patch_workflow_policy(org_id, &actor.subject, patch)
            .await
    }

    pub async fn update_project_workflow_overrides(
        &self,
        project_id: ProjectId,
        actor: &Actor,
        patch: crate::domain::ProjectWorkflowGatePatch,
    ) -> Result<crate::domain::WorkflowSettings> {
        self.get_project_for_subject(project_id, &actor.subject)
            .await?;
        self.store
            .patch_project_workflow_overrides(project_id, patch)
            .await?;
        self.store
            .get_workflow_settings(project_id)
            .await?
            .ok_or(Error::ProjectNotFound(project_id))
    }

    pub async fn workflow_settings_for_subject(
        &self,
        project_id: ProjectId,
        subject: &str,
    ) -> Result<crate::domain::WorkflowSettings> {
        self.get_project_for_subject(project_id, subject).await?;
        self.store
            .get_workflow_settings(project_id)
            .await?
            .ok_or(Error::ProjectNotFound(project_id))
    }

    /// Resolves the organization policy and project overrides for one live project.
    pub async fn get_workflow_settings(
        &self,
        project_id: ProjectId,
    ) -> Result<Option<crate::domain::WorkflowSettings>> {
        self.store.get_workflow_settings(project_id).await
    }

    pub async fn answer_decisions(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_ids: &[Uuid],
        kind: &str,
    ) -> Result<Vec<crate::domain::DecisionAnswerEvent>> {
        self.store
            .answer_decisions(org_id, subject, decision_ids, kind, crate::domain::now())
            .await
    }

    pub async fn rename_org(&self, id: Uuid, subject: &str, name: &str) -> Result<Option<Org>> {
        self.store.rename_org(id, subject, name).await
    }

    pub async fn soft_delete_org(&self, id: Uuid, subject: &str) -> Result<bool> {
        self.store.soft_delete_org(id, subject).await
    }

    pub async fn list_memberships(&self, id: Uuid, subject: &str) -> Result<Vec<Membership>> {
        self.store.list_memberships(id, subject).await
    }

    pub async fn get_discovery(
        &self,
        project: ProjectId,
    ) -> Result<crate::domain::DiscoveryWorkingSet> {
        self.store.get_discovery(project).await
    }
    pub async fn create_discovery_revision(
        &self,
        project: ProjectId,
        subject: &str,
    ) -> Result<crate::domain::DiscoveryRevision> {
        self.store.create_discovery_revision(project, subject).await
    }
    pub async fn approve_discovery_revision(
        &self,
        project: ProjectId,
        subject: &str,
    ) -> Result<(crate::domain::DiscoveryRevision, bool)> {
        self.store
            .approve_discovery_revision(project, subject)
            .await
    }
    pub async fn get_discovery_revision(
        &self,
        project: ProjectId,
        counter: i64,
    ) -> Result<Option<crate::domain::DiscoveryRevision>> {
        self.store.get_discovery_revision(project, counter).await
    }
    pub async fn list_discovery_revisions(
        &self,
        project: ProjectId,
    ) -> Result<Vec<crate::domain::DiscoveryRevision>> {
        self.store.list_discovery_revisions(project).await
    }
    pub async fn create_persona(
        &self,
        org: Uuid,
        content: crate::domain::PersonaContent,
        subject: &str,
        origin: crate::domain::Origin,
    ) -> Result<crate::domain::Persona> {
        self.store
            .create_persona(org, content, subject, origin)
            .await
    }
    pub async fn get_persona(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
    ) -> Result<Option<crate::domain::Persona>> {
        self.store.get_persona(org, persona).await
    }
    pub async fn list_personas(&self, org: Uuid) -> Result<Vec<crate::domain::Persona>> {
        self.store.list_personas(org).await
    }
    pub async fn search_personas(
        &self,
        org: Uuid,
        query: Option<&str>,
        include_archived: bool,
        limit: i64,
    ) -> Result<Vec<crate::domain::Persona>> {
        self.store
            .search_personas(org, query, include_archived, limit)
            .await
    }
    pub async fn get_persona_version(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
        version: i32,
    ) -> Result<Option<crate::domain::PersonaVersion>> {
        self.store.get_persona_version(org, persona, version).await
    }
    pub async fn update_persona(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
        base_version: i32,
        content: crate::domain::PersonaContent,
        subject: &str,
    ) -> Result<crate::domain::Persona> {
        self.store
            .update_persona(org, persona, base_version, content, subject)
            .await
    }
    pub async fn archive_persona(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
        subject: &str,
    ) -> Result<crate::domain::Persona> {
        self.store.archive_persona(org, persona, subject).await
    }
    pub async fn attach_persona(
        &self,
        project: ProjectId,
        persona: crate::domain::PersonaId,
        version: Option<i32>,
    ) -> Result<(crate::domain::RosterEntry, bool)> {
        self.store.attach_persona(project, persona, version).await
    }
    pub async fn get_roster_entry(
        &self,
        project: ProjectId,
        persona: crate::domain::PersonaId,
    ) -> Result<Option<crate::domain::RosterEntry>> {
        self.store.get_roster_entry(project, persona).await
    }
    pub async fn list_project_roster(
        &self,
        project: ProjectId,
    ) -> Result<Vec<crate::domain::RosterEntry>> {
        self.store.list_project_roster(project).await
    }
    pub async fn detach_persona(
        &self,
        project: ProjectId,
        persona: crate::domain::PersonaId,
    ) -> Result<()> {
        self.store.detach_persona(project, persona).await
    }
    pub async fn create_user_story(
        &self,
        project: ProjectId,
        content: crate::domain::UserStoryContent,
        subject: &str,
    ) -> Result<crate::domain::UserStory> {
        self.store
            .create_user_story(project, content, subject)
            .await
    }
    pub async fn list_user_stories(
        &self,
        project: ProjectId,
    ) -> Result<Vec<crate::domain::UserStory>> {
        self.store.list_user_stories(project).await
    }
    pub async fn update_user_story(
        &self,
        project: ProjectId,
        story: crate::domain::UserStoryId,
        content: crate::domain::UserStoryContent,
        subject: &str,
    ) -> Result<crate::domain::UserStory> {
        self.store
            .update_user_story(project, story, content, subject)
            .await
    }
    pub async fn archive_user_story(
        &self,
        project: ProjectId,
        story: crate::domain::UserStoryId,
        subject: &str,
    ) -> Result<()> {
        self.store.archive_user_story(project, story, subject).await
    }
    pub async fn create_job(
        &self,
        project: ProjectId,
        content: crate::domain::JobContent,
        subject: &str,
    ) -> Result<crate::domain::Job> {
        self.store.create_job(project, content, subject).await
    }
    pub async fn list_jobs(&self, project: ProjectId) -> Result<Vec<crate::domain::Job>> {
        self.store.list_jobs(project).await
    }
    pub async fn update_job(
        &self,
        project: ProjectId,
        job: crate::domain::JobId,
        content: crate::domain::JobContent,
        subject: &str,
    ) -> Result<crate::domain::Job> {
        self.store.update_job(project, job, content, subject).await
    }
    pub async fn archive_job(
        &self,
        project: ProjectId,
        job: crate::domain::JobId,
        subject: &str,
    ) -> Result<()> {
        self.store.archive_job(project, job, subject).await
    }
    pub async fn apply_discovery_batch(
        &self,
        operations: &[crate::store::DiscoveryBatchOperation],
    ) -> Result<()> {
        self.store.apply_discovery_batch(operations).await
    }

    pub async fn change_membership_role(
        &self,
        id: Uuid,
        actor: &str,
        subject: &str,
        role: Role,
    ) -> Result<Option<Membership>> {
        self.store
            .change_membership_role(id, actor, subject, role)
            .await
    }

    pub async fn remove_membership(&self, id: Uuid, actor: &str, subject: &str) -> Result<bool> {
        self.store.remove_membership(id, actor, subject).await
    }

    pub async fn create_invite(
        &self,
        org_id: Uuid,
        actor: &str,
        role: Role,
    ) -> Result<CreatedInvite> {
        self.store.create_invite(org_id, actor, role).await
    }

    pub async fn list_invites(&self, org_id: Uuid, actor: &str) -> Result<Vec<Invite>> {
        self.store.list_invites(org_id, actor).await
    }

    pub async fn revoke_invite(&self, org_id: Uuid, actor: &str, invite_id: Uuid) -> Result<bool> {
        self.store.revoke_invite(org_id, actor, invite_id).await
    }

    pub async fn redeem_invite(
        &self,
        token: &str,
        subject: &str,
        username: &str,
    ) -> Result<Membership> {
        self.store.redeem_invite(token, subject, username).await
    }

    pub async fn create_api_token(
        &self,
        subject: &str,
        username: &str,
        name: &str,
    ) -> Result<CreatedApiToken> {
        self.store.create_api_token(subject, username, name).await
    }

    pub async fn list_api_tokens(&self, subject: &str) -> Result<Vec<ApiToken>> {
        self.store.list_api_tokens(subject).await
    }

    pub async fn revoke_api_token(&self, subject: &str, id: Uuid) -> Result<bool> {
        self.store.revoke_api_token(subject, id).await
    }

    pub async fn list_workers(&self) -> Result<Vec<crate::domain::WorkerRecord>> {
        self.store.list_workers().await
    }

    pub async fn create_worker(&self, name: &str) -> Result<crate::domain::WorkerIdentity> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidRequest(
                "worker name must not be empty".into(),
            ));
        }
        let worker = crate::domain::WorkerIdentity {
            id: Uuid::new_v4(),
            name: name.to_string(),
            created_at: crate::domain::now(),
            disabled_at: None,
        };
        self.store.create_worker(worker.clone()).await?;
        Ok(worker)
    }

    pub async fn issue_worker_token(
        &self,
        worker_id: Uuid,
    ) -> Result<Option<crate::domain::CreatedWorkerToken>> {
        self.store.issue_worker_token(worker_id).await
    }

    pub async fn revoke_worker_token(&self, worker_id: Uuid, token_id: Uuid) -> Result<bool> {
        self.store.revoke_worker_token(worker_id, token_id).await
    }

    pub async fn lease_next_attempt(
        &self,
        worker_id: crate::domain::WorkerId,
        ttl_secs: i64,
    ) -> Result<Option<(Attempt, crate::domain::AttemptLease)>> {
        self.store
            .lease_next_attempt(worker_id, ttl_secs, self.concurrency as i64)
            .await
    }

    pub async fn validate_worker_lease(&self, claim: &crate::domain::LeaseClaim) -> Result<bool> {
        self.store.validate_worker_lease(claim).await
    }

    pub async fn heartbeat_lease(
        &self,
        claim: &crate::domain::LeaseClaim,
        ttl_secs: i64,
    ) -> Result<Option<crate::domain::AttemptLease>> {
        self.store.heartbeat_lease(claim, ttl_secs).await
    }

    pub async fn update_attempt_for_lease(
        &self,
        claim: &crate::domain::LeaseClaim,
        attempt: Attempt,
    ) -> Result<bool> {
        self.store.update_attempt_for_lease(claim, attempt).await
    }

    pub async fn report_for_lease(
        &self,
        claim: &crate::domain::LeaseClaim,
        stage: Stage,
        log_line: String,
        agent_result: Option<crate::domain::AgentResult>,
        error: Option<String>,
    ) -> Result<Option<Attempt>> {
        self.store
            .report_for_lease(claim, stage, log_line, agent_result, error)
            .await
    }

    pub async fn release_lease(&self, claim: &crate::domain::LeaseClaim) -> Result<bool> {
        self.store.release_lease(claim).await
    }

    pub async fn release_worker_lease(
        self: &Arc<Self>,
        claim: &crate::domain::LeaseClaim,
        max_bytes: usize,
    ) -> Result<bool> {
        let build_metadata = self
            .store
            .get_artifact_metadata_for_lease(claim, "build")
            .await?;
        let (artifact, artifact_error) = if let Some(metadata) = build_metadata {
            let result = self
                .artifact_store()?
                .restore_build(claim.attempt_id, &metadata.digest, max_bytes)
                .await;
            match result {
                Ok(restored) => (Some(restored), None),
                Err(error) => (
                    None,
                    Some(format!(
                        "accepted build artifact could not be restored: {error}"
                    )),
                ),
            }
        } else {
            (None, None)
        };
        let Some(attempt) = self.store.release_worker_lease(claim).await? else {
            return Ok(false);
        };
        if attempt.stage == Stage::Deploying {
            let factory = Arc::clone(self);
            tokio::spawn(async move {
                let result = match (artifact, artifact_error) {
                    (Some((artifact, _temp_dir)), None) => {
                        factory.deploy_worker_artifact(attempt.id, artifact).await
                    }
                    (_, Some(error)) => Err(Error::Build(error)),
                    (None, None) => Err(Error::Build(
                        "accepted build artifact was unavailable during release".into(),
                    )),
                };
                match result {
                    Ok(true) => {
                        if let Err(error) = factory.touch_project(attempt.project_id).await {
                            tracing::error!(
                                project = %attempt.project_id,
                                error = %error,
                                "failed to touch project after successful worker deployment"
                            );
                        }
                        match factory.get_attempt(attempt.id).await {
                            Ok(deployed) => {
                                if let Err(error) = factory.settle_attempt(&deployed).await {
                                    tracing::error!(
                                        attempt = %attempt.id,
                                        error = %error,
                                        "failed to settle work item after successful worker deployment"
                                    );
                                }
                            }
                            Err(error) => tracing::error!(
                                attempt = %attempt.id,
                                error = %error,
                                "failed to read deployed worker attempt for work item settlement"
                            ),
                        }
                    }
                    Ok(false) => {}
                    Err(error) => {
                        if let Err(failure) = factory
                            .fail_worker_deployment(attempt.id, error.to_string())
                            .await
                        {
                            tracing::error!(attempt = %attempt.id, error = %failure, "failed to settle worker deployment failure");
                        }
                    }
                }
            });
        }
        Ok(true)
    }

    pub async fn put_artifact_metadata_for_lease(
        &self,
        claim: &crate::domain::LeaseClaim,
        kind: &str,
        digest: &str,
        byte_size: i64,
        storage_key: &str,
    ) -> Result<bool> {
        self.store
            .put_artifact_metadata_for_lease(claim, kind, digest, byte_size, storage_key)
            .await
    }

    fn artifact_store(&self) -> Result<&Arc<dyn crate::ArtifactStore>> {
        self.artifact_store
            .as_ref()
            .ok_or_else(|| Error::Build("worker artifact storage is not configured".into()))
    }

    pub async fn validate_worker_archive(&self, archive: &[u8], max_bytes: usize) -> Result<()> {
        self.artifact_store()?
            .validate_archive(archive, max_bytes)
            .await
    }

    pub async fn accept_worker_artifact(
        &self,
        claim: &crate::domain::LeaseClaim,
        kind: &str,
        digest: &str,
        archive: &[u8],
        max_bytes: usize,
    ) -> Result<bool> {
        self.artifact_store()?
            .put_archive(claim.attempt_id, digest, archive, max_bytes)
            .await?;
        let storage_key = format!("artifacts/{}/{digest}.tar.gz", claim.attempt_id);
        if !self
            .store
            .put_artifact_metadata_for_lease(
                claim,
                kind,
                digest,
                archive.len() as i64,
                &storage_key,
            )
            .await?
        {
            return Ok(false);
        }
        if kind == "source" {
            self.commit_worker_source(claim.attempt_id, archive, max_bytes)
                .await?;
        }
        Ok(true)
    }

    pub async fn get_artifact_metadata_for_lease(
        &self,
        claim: &crate::domain::LeaseClaim,
        kind: &str,
    ) -> Result<Option<crate::domain::AttemptArtifactMetadata>> {
        self.store
            .get_artifact_metadata_for_lease(claim, kind)
            .await
    }

    pub async fn expire_terminal_artifacts(
        &self,
        cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<crate::domain::AttemptArtifactMetadata>> {
        let expired = self.store.expire_terminal_artifacts(cutoff).await?;
        if !expired.is_empty() {
            remove_expired_artifact_archives(self.artifact_store()?.as_ref(), &expired).await;
        }
        Ok(expired)
    }

    /// Marks in-flight attempts failed and repairs deployment pointers. Startup
    /// calls this once before serving traffic.
    pub async fn recover(self: &Arc<Self>) -> Result<usize> {
        let failed = crate::recovery::recover(self.store.as_ref(), self.deployer.as_ref()).await?;
        for attempt in &failed {
            if let Err(err) = self.settle_attempt(attempt).await {
                tracing::error!(
                    attempt = %attempt.id,
                    error = %err,
                    "failed to settle a recovered work item"
                );
            }
        }
        if let Some(event_store) = &self.event_store {
            event_store
                .fail_non_terminal_runs(crate::recovery::RESTART_REASON)
                .await?;
        }
        Ok(failed.len())
    }

    /// Validates the name, allocates a slug, provisions the repository, and
    /// records the project under a member org. Creation is serialized so two
    /// projects cannot race for the same slug; a failed insert deletes the
    /// provisioned repository.
    pub async fn create_project(
        &self,
        org_id: Uuid,
        subject: &str,
        name: Option<&str>,
    ) -> Result<Project> {
        let org = self
            .store
            .get_org(org_id, subject)
            .await?
            .ok_or(Error::OrgNotFound(org_id))?;
        self.create_project_inner(org.id, &org.slug, name, None)
            .await
    }

    /// Creates a project under a member org and binds it to an existing
    /// repository. The active adapter validates the URL; it is not provisioned
    /// or deleted by this factory.
    pub async fn create_project_from_repository(
        &self,
        org_id: Uuid,
        subject: &str,
        name: Option<&str>,
        repository_url: &str,
    ) -> Result<Project> {
        let org = self
            .store
            .get_org(org_id, subject)
            .await?
            .ok_or(Error::OrgNotFound(org_id))?;
        self.create_project_inner(org.id, &org.slug, name, Some(repository_url))
            .await
    }

    async fn create_project_inner(
        &self,
        org_id: Uuid,
        org_slug: &str,
        name: Option<&str>,
        attached_repository: Option<&str>,
    ) -> Result<Project> {
        let _guard = self.creation.lock().await;
        let taken: HashSet<String> = self
            .store
            .list_projects_for_org(org_id)
            .await?
            .into_iter()
            .map(|project| project.slug)
            .collect();
        let slug = allocate_slug(name, &taken);

        let managed = attached_repository.is_none();
        let repository_slug = format!("{org_slug}-{slug}");
        let (repository_url, repository_origin) = match attached_repository {
            Some(raw) => {
                let url = self.repository.validate_attached(raw)?;
                if self
                    .store
                    .get_project_by_repository_url(&url)
                    .await?
                    .is_some()
                {
                    return Err(Error::Conflict(format!(
                        "repository is already attached to a project: {url}"
                    )));
                }
                (url, RepositoryOrigin::Attached)
            }
            None => (
                self.repository.provision(&repository_slug).await?,
                RepositoryOrigin::Managed,
            ),
        };
        let display_name = name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| slug.clone());
        let project = Project::with_org(
            org_id,
            org_slug,
            slug.clone(),
            display_name,
            repository_url,
            repository_origin,
        );
        let stages = default_board_stages(project.id);

        if let Err(err) = self.store.insert_project(project.clone(), stages).await {
            if managed {
                if let Err(rollback) = self.repository.remove(&repository_slug).await {
                    tracing::error!(
                        slug = %slug,
                        error = %rollback,
                        "repository rollback after failed project insert failed"
                    );
                }
            }
            return Err(err);
        }

        tracing::info!(project = %project.id, slug = %project.slug, "project created");
        self.publish(Event::ProjectCreated(project.clone()));
        Ok(project)
    }

    /// Opens the thread's checkout, or returns the open one unchanged. The
    /// thread must be scoped to a live project.
    pub async fn open_workspace(&self, thread_id: ThreadId) -> Result<CodeWorkspace> {
        let thread = self
            .conversations
            .get_thread(thread_id)
            .await?
            .ok_or(Error::ThreadNotFound(thread_id))?;
        let project_id = thread.project_id.ok_or_else(|| {
            Error::Conflict("thread has no project; scope it before opening a workspace".into())
        })?;
        let project = self
            .store
            .get_project(project_id)
            .await?
            .ok_or(Error::ProjectNotFound(project_id))?;

        if let Some(existing) = self.store.get_open_workspace(thread_id).await? {
            return self.ensure_workspace_checkout(existing, &project).await;
        }

        let workspace = CodeWorkspace::open(thread_id, project_id, "");
        let dir = self.paths.workspace_dir(workspace.id);
        self.repository.checkout(&project, &dir).await?;
        let mut workspace = workspace;
        workspace.base_sha = self.repository.head(&dir).await?;

        match self.store.insert_workspace(workspace.clone()).await {
            Ok(()) => Ok(workspace),
            Err(Error::Conflict(_)) => {
                // Another opener won the race; prefer its checkout.
                let _ = tokio::fs::remove_dir_all(&dir).await;
                let existing = self
                    .store
                    .get_open_workspace(thread_id)
                    .await?
                    .ok_or_else(|| Error::Conflict("workspace closed during open".into()))?;
                self.ensure_workspace_checkout(existing, &project).await
            }
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(&dir).await;
                Err(err)
            }
        }
    }

    /// Closes a workspace and removes its checkout. Closing twice is a no-op.
    pub async fn close_workspace(&self, id: CodeWorkspaceId) -> Result<CodeWorkspace> {
        let mut workspace = self
            .store
            .get_workspace(id)
            .await?
            .ok_or(Error::WorkspaceNotFound(id))?;
        if workspace.status == CodeWorkspaceStatus::Closed {
            return Ok(workspace);
        }
        let dir = self.paths.workspace_dir(workspace.id);
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        workspace.status = CodeWorkspaceStatus::Closed;
        workspace.updated_at = crate::domain::now();
        self.store.update_workspace(workspace.clone()).await?;
        Ok(workspace)
    }

    /// Closes the open workspace of a thread, if any. Thread deletion calls
    /// this so a checkout cannot outlive its conversation.
    pub async fn close_workspace_for_thread(&self, thread_id: ThreadId) -> Result<()> {
        if let Some(workspace) = self.store.get_open_workspace(thread_id).await? {
            self.close_workspace(workspace.id).await?;
        }
        Ok(())
    }

    pub async fn list_workspace_files(
        &self,
        id: CodeWorkspaceId,
        path: &str,
    ) -> Result<CodeWorkspaceListing> {
        let (_, dir) = self.workspace_checkout(id).await?;
        workspaces::list(&dir, path).await
    }

    pub async fn read_workspace_file(
        &self,
        id: CodeWorkspaceId,
        path: &str,
    ) -> Result<CodeWorkspaceFile> {
        let (_, dir) = self.workspace_checkout(id).await?;
        workspaces::read(&dir, path).await
    }

    pub async fn write_workspace_file(
        &self,
        id: CodeWorkspaceId,
        path: &str,
        content: &str,
    ) -> Result<CodeWorkspaceWriteResult> {
        let (_, dir) = self.workspace_checkout(id).await?;
        workspaces::write(&dir, path, content).await
    }

    pub async fn delete_workspace_file(
        &self,
        id: CodeWorkspaceId,
        path: &str,
    ) -> Result<CodeWorkspaceDeletion> {
        let (_, dir) = self.workspace_checkout(id).await?;
        workspaces::delete(&dir, path).await
    }

    pub async fn workspace_diff(&self, id: CodeWorkspaceId) -> Result<crate::domain::RepoDiff> {
        let (_, dir) = self.workspace_checkout(id).await?;
        let diff = self.repository.diff(&dir).await?;
        Ok(workspaces::cap_diff(diff))
    }

    /// Commits the workspace, pushes a `workbench/` branch, and opens (or
    /// reuses) a pull request against `main`.
    pub async fn publish_workspace(
        &self,
        id: CodeWorkspaceId,
        title: &str,
        body: &str,
    ) -> Result<PublishedWorkspace> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::InvalidRequest(
                "a publish title must not be empty".into(),
            ));
        }
        let (project, dir) = self.workspace_checkout(id).await?;
        let mut workspace = self
            .store
            .get_workspace(id)
            .await?
            .ok_or(Error::WorkspaceNotFound(id))?;

        let diff = self.repository.diff(&dir).await?;
        let has_changes = !diff.status.is_empty();
        if !has_changes && workspace.branch.is_none() {
            return Err(Error::InvalidRequest(
                "nothing to publish: the workspace has no changes".into(),
            ));
        }

        let branch = workspace
            .branch
            .clone()
            .unwrap_or_else(|| format!("workbench/ws-{}", &workspace.id.simple().to_string()[..8]));

        if has_changes {
            if workspace.pull_request_url.is_none() && self.pull_requests.is_none() {
                return Err(Error::InvalidRequest(
                    "the active repository adapter does not support pull requests".into(),
                ));
            }
            self.repository
                .publish_branch(&project, &dir, &branch, title)
                .await?;
            workspace.branch = Some(branch.clone());
            workspace.updated_at = crate::domain::now();
            self.store.update_workspace(workspace.clone()).await?;
        }

        if let Some(url) = workspace.pull_request_url.clone() {
            return Ok(PublishedWorkspace {
                branch,
                pull_request_url: url,
            });
        }

        let pull_requests = self.pull_requests.as_ref().ok_or_else(|| {
            Error::InvalidRequest(
                "the active repository adapter does not support pull requests".into(),
            )
        })?;
        let request = NewPullRequest {
            branch: branch.clone(),
            base: crate::domain::DEFAULT_BRANCH.into(),
            title: title.to_string(),
            body: body.to_string(),
        };
        let opened = match pull_requests.open(&project, request).await {
            Ok(opened) => opened,
            Err(Error::Conflict(_)) => pull_requests
                .find(&project, &branch)
                .await?
                .ok_or_else(|| Error::Conflict("pull request was not found".into()))?,
            Err(err) => return Err(err),
        };

        workspace.pull_request_url = Some(opened.url.clone());
        workspace.updated_at = crate::domain::now();
        self.store.update_workspace(workspace).await?;
        Ok(PublishedWorkspace {
            branch,
            pull_request_url: opened.url,
        })
    }

    /// Runs one named check in the workspace. Build output goes to the checks
    /// directory, outside the checkout.
    pub async fn run_workspace_check(
        &self,
        id: CodeWorkspaceId,
        check: &str,
    ) -> Result<crate::domain::CheckResult> {
        let check = CheckKind::parse(check).ok_or_else(|| {
            Error::InvalidRequest(format!(
                "unknown check {check:?}; expected one of fmt, clippy, test"
            ))
        })?;
        let (_, dir) = self.workspace_checkout(id).await?;
        let target = self.paths.checks_dir(id);
        self.checker.run(&dir, check, &target).await
    }

    /// Returns the live project and checkout directory for an open workspace,
    /// recreating a checkout that disappeared.
    async fn workspace_checkout(
        &self,
        id: CodeWorkspaceId,
    ) -> Result<(Project, std::path::PathBuf)> {
        let workspace = self
            .store
            .get_workspace(id)
            .await?
            .ok_or(Error::WorkspaceNotFound(id))?;
        if workspace.status != CodeWorkspaceStatus::Open {
            return Err(Error::Conflict(format!("workspace {id} is closed")));
        }
        let project = self
            .store
            .get_project(workspace.project_id)
            .await?
            .ok_or(Error::ProjectNotFound(workspace.project_id))?;
        let workspace = self.ensure_workspace_checkout(workspace, &project).await?;
        Ok((project, self.paths.workspace_dir(workspace.id)))
    }

    async fn ensure_workspace_checkout(
        &self,
        mut workspace: CodeWorkspace,
        project: &Project,
    ) -> Result<CodeWorkspace> {
        let dir = self.paths.workspace_dir(workspace.id);
        if !dir.exists() {
            self.repository.checkout(project, &dir).await?;
            let head = self.repository.head(&dir).await?;
            if workspace.base_sha != head {
                workspace.base_sha = head;
                workspace.updated_at = crate::domain::now();
                self.store.update_workspace(workspace.clone()).await?;
            }
        }
        Ok(workspace)
    }

    /// Records an attempt as queued and hands it to the project's FIFO worker.
    /// Returns before the attempt starts generating.
    pub async fn submit_attempt(
        self: &Arc<Self>,
        project_id: ProjectId,
        prompt: &str,
    ) -> Result<Attempt> {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err(Error::InvalidRequest("prompt must not be empty".into()));
        }
        let project = self.get_project(project_id).await?;
        let attempt = self
            .store
            .insert_attempt_with_revision(Attempt::new(&project, prompt), "system")
            .await?;
        self.publish(Event::AttemptQueued(attempt.clone()));
        tracing::info!(attempt = %attempt.id, project = %project_id, "attempt queued");
        // Idempotent: a surface that submits before the server starts dispatch
        // still gets its work picked up.
        self.start_dispatch();
        self.notify.notify_waiters();
        Ok(attempt)
    }

    pub async fn list_projects(&self) -> Result<Vec<Project>> {
        self.store.list_projects().await
    }

    pub async fn list_projects_in_org(&self, org_id: Uuid, subject: &str) -> Result<Vec<Project>> {
        if self.store.get_org(org_id, subject).await?.is_none() {
            return Err(Error::OrgNotFound(org_id));
        }
        self.store.list_projects_for_org(org_id).await
    }

    pub async fn get_project(&self, id: ProjectId) -> Result<Project> {
        self.store
            .get_project(id)
            .await?
            .ok_or(Error::ProjectNotFound(id))
    }

    pub async fn get_project_by_org_slug(
        &self,
        org_id: Uuid,
        subject: &str,
        slug: &str,
    ) -> Result<Project> {
        if self.store.get_org(org_id, subject).await?.is_none() {
            return Err(Error::OrgNotFound(org_id));
        }
        self.store
            .get_project_by_org_slug(org_id, slug)
            .await?
            .ok_or_else(|| Error::ProjectSlugNotFound(slug.to_string()))
    }

    /// Resolves a live project from its org and project slugs.
    pub async fn get_project_by_org_and_slug(
        &self,
        org_slug: &str,
        project_slug: &str,
    ) -> Result<Option<Project>> {
        self.store
            .get_project_by_org_and_slug(org_slug, project_slug)
            .await
    }

    pub async fn get_project_for_subject(&self, id: ProjectId, subject: &str) -> Result<Project> {
        let project = self.get_project(id).await?;
        if self.store.get_org(project.org_id, subject).await?.is_none() {
            return Err(Error::ProjectNotFound(id));
        }
        Ok(project)
    }

    /// Changes a live project's display name. The slug and deployment URL are
    /// derived at creation and never move.
    pub async fn rename_project(&self, id: ProjectId, name: &str) -> Result<Project> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidRequest("name must not be empty".into()));
        }
        let mut project = self.get_project(id).await?;
        project.name = name.to_string();
        project.updated_at = crate::domain::now();
        if !self.store.update_project(project.clone()).await? {
            return Err(Error::ProjectNotFound(id));
        }
        self.publish(Event::ProjectUpdated(project.clone()));
        Ok(project)
    }

    /// Soft-deletes a live project. Records, repositories, and deployments stay
    /// on disk; every read path hides the project and its attempts.
    pub async fn delete_project(&self, id: ProjectId) -> Result<Project> {
        let mut project = self.get_project(id).await?;
        let deleted_at = crate::domain::now();
        if !self.store.soft_delete_project(id, deleted_at).await? {
            return Err(Error::ProjectNotFound(id));
        }
        project.deleted_at = Some(deleted_at);
        project.updated_at = deleted_at;
        self.publish(Event::ProjectDeleted(project.clone()));
        Ok(project)
    }

    pub async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>> {
        self.get_project(project).await?;
        self.store.list_attempts(project).await
    }

    pub async fn get_attempt(&self, id: AttemptId) -> Result<Attempt> {
        self.store
            .get_attempt(id)
            .await?
            .ok_or(Error::AttemptNotFound(id))
    }

    pub async fn worker_source_snapshot(&self, id: AttemptId, max_bytes: usize) -> Result<Vec<u8>> {
        let attempt = self.get_attempt(id).await?;
        let project = self.get_project(attempt.project_id).await?;
        let archive = self.repository.source_snapshot(&project, &attempt).await?;
        self.validate_worker_archive(&archive, max_bytes).await?;
        Ok(archive)
    }

    /// Commits source produced by a worker through the control-plane
    /// repository adapter. Worker services only upload archives and never
    /// hold repository credentials.
    pub async fn commit_worker_source(
        &self,
        id: AttemptId,
        archive: &[u8],
        max_bytes: usize,
    ) -> Result<()> {
        let attempt = self.get_attempt(id).await?;
        let project = self.get_project(attempt.project_id).await?;
        self.repository
            .commit_generated_source(&project, &attempt, archive, max_bytes)
            .await
    }

    /// Takes control of an accepted worker build after the lease is released
    /// and sends it through the configured control-plane deployer.
    pub async fn deploy_worker_artifact(
        &self,
        id: AttemptId,
        artifact: crate::Artifact,
    ) -> Result<bool> {
        let mut attempt = self.get_attempt(id).await?;
        if attempt.stage != Stage::Deploying {
            return Err(Error::Conflict(
                "worker build is not in the deploying stage".into(),
            ));
        }
        let project = self.get_project(attempt.project_id).await?;
        let settings = self.get_workflow_settings(project.id).await?;
        let deployment = self.deployer.stage(&artifact, &project, attempt.id).await?;
        self.continue_staged_candidate(
            &mut attempt,
            &project,
            deployment,
            Stage::Deploying,
            None,
            settings.as_ref(),
        )
        .await
    }

    async fn fail_worker_deployment(
        self: &Arc<Self>,
        id: AttemptId,
        message: String,
    ) -> Result<()> {
        let mut attempt = self.get_attempt(id).await?;
        if attempt.stage.is_terminal() {
            return Ok(());
        }
        attempt.stage = Stage::Failed;
        attempt.error = Some(message.clone());
        attempt.deployment = None;
        attempt.gate_decision_id = None;
        attempt.gate_checkpoint = None;
        attempt.log(format!("deployment failed: {message}"));
        self.persist_attempt(&attempt).await?;
        self.touch_project(attempt.project_id).await?;
        self.settle_attempt(&attempt).await
    }

    pub async fn fail_worker_source_snapshot(
        self: &Arc<Self>,
        claim: &crate::domain::LeaseClaim,
        message: String,
    ) -> Result<bool> {
        let error = format!("source snapshot failed: {message}");
        let Some(attempt) = self
            .store
            .report_for_lease(claim, Stage::Failed, error.clone(), None, Some(error))
            .await?
        else {
            return Ok(false);
        };
        self.store.release_lease(claim).await?;
        self.settle_attempt(&attempt).await?;
        self.touch_project(attempt.project_id).await?;
        Ok(true)
    }

    pub async fn get_attempt_for_subject(&self, id: AttemptId, subject: &str) -> Result<Attempt> {
        let attempt = self.get_attempt(id).await?;
        self.get_project_for_subject(attempt.project_id, subject)
            .await?;
        Ok(attempt)
    }

    pub async fn counts(&self) -> Result<Counts> {
        self.store.counts().await
    }

    /// Records a verified webhook delivery. The owner scope and trigger match
    /// are decided here so every surface gets the same policy. Returns the
    /// receipt and whether the provider delivery was already known.
    pub async fn receive_webhook(
        self: &Arc<Self>,
        event: WebhookEvent,
        owner: &str,
        payload: &str,
    ) -> Result<(WebhookReceipt, bool)> {
        let store = self.event_store()?;
        let mut delivery = Delivery::new(&event);
        if !event.repository.owner.eq_ignore_ascii_case(owner) {
            delivery.status = DeliveryStatus::Ignored;
            delivery.reason = Some("repository outside configured owner".to_string());
        }
        let receipt = WebhookReceipt::from(&delivery);

        if let Some(existing) = store.insert_delivery(delivery.clone(), payload).await? {
            return Ok((WebhookReceipt::from(&existing), true));
        }

        if delivery.status == DeliveryStatus::Ignored {
            tracing::info!(
                delivery = %receipt.id,
                provider = event.provider.as_str(),
                event = %event.event,
                status = receipt.status.as_str(),
                "webhook delivery ignored"
            );
            return Ok((receipt, false));
        }

        match self.dispatch(&event, delivery.id).await {
            Ok(Some(run)) => {
                store
                    .set_delivery_outcome(delivery.id, DeliveryStatus::Queued, None, Some(run.id))
                    .await?;
                delivery.status = DeliveryStatus::Queued;
                delivery.run_id = Some(run.id);
            }
            Ok(None) => {
                let reason = "no matching trigger";
                store
                    .set_delivery_outcome(delivery.id, DeliveryStatus::Ignored, Some(reason), None)
                    .await?;
                delivery.status = DeliveryStatus::Ignored;
                delivery.reason = Some(reason.to_string());
            }
            Err(err) => {
                let reason = err.to_string();
                store
                    .set_delivery_outcome(delivery.id, DeliveryStatus::Failed, Some(&reason), None)
                    .await?;
                delivery.status = DeliveryStatus::Failed;
                delivery.reason = Some(reason);
            }
        }

        let receipt = WebhookReceipt::from(&delivery);
        tracing::info!(
            delivery = %receipt.id,
            provider = event.provider.as_str(),
            event = %event.event,
            status = receipt.status.as_str(),
            "webhook delivery recorded"
        );
        Ok((receipt, false))
    }

    async fn dispatch(
        self: &Arc<Self>,
        event: &WebhookEvent,
        delivery_id: Uuid,
    ) -> Result<Option<Run>> {
        let store = self.event_store()?;
        let Some(trigger) = store
            .list_triggers()
            .await?
            .into_iter()
            .find(|trigger| trigger.matches(event))
        else {
            return Ok(None);
        };
        if self.agent_runner.is_none() {
            return Err(Error::Run("model is not configured".to_string()));
        }
        let prompt = render_prompt(&trigger.prompt, event)?;
        let run = Run::new(
            delivery_id,
            trigger.agent.clone(),
            trigger.name.clone(),
            event.repository.full_name.clone(),
            event.number,
            event.head_sha.clone(),
            prompt,
        );
        store.insert_run(run.clone()).await?;
        self.run_queue
            .enqueue(Arc::clone(self), run.agent.clone(), run.id, event.clone());
        Ok(Some(run))
    }

    async fn process_run(&self, run_id: Uuid, event: WebhookEvent) {
        let store = match self.event_store() {
            Ok(store) => store,
            Err(err) => {
                tracing::error!(run = %run_id, error = %err, "event store is not configured");
                return;
            }
        };
        let mut run = match store.get_run(run_id).await {
            Ok(Some(run)) => run,
            Ok(None) => {
                tracing::error!(run = %run_id, "queued run disappeared");
                return;
            }
            Err(err) => {
                tracing::error!(run = %run_id, error = %err, "queued run is unreadable");
                return;
            }
        };
        if run.status.is_terminal() {
            return;
        }
        run.status = RunStatus::Running;
        run.log("run started");
        if let Err(err) = store.update_run(run.clone()).await {
            tracing::error!(run = %run_id, error = %err, "could not mark run running");
            return;
        }

        let mut logs = Vec::new();
        let result = match self.agent_runner.as_ref() {
            None => Err(Error::Run("model is not configured".to_string())),
            Some(runner) => match self.load_run_input(store, run.clone(), event).await {
                Ok(input) => runner.execute(&input, &mut logs).await,
                Err(err) => Err(err),
            },
        };

        for line in logs {
            run.log(line);
        }
        match result {
            Ok(output) => {
                run.status = RunStatus::Succeeded;
                run.output = Some(output);
                run.log("run succeeded");
            }
            Err(err) => {
                run.status = RunStatus::Failed;
                run.error = Some(err.to_string());
                run.log(format!("failed: {err}"));
            }
        }
        if let Err(err) = store.update_run(run).await {
            tracing::error!(run = %run_id, error = %err, "could not persist run outcome");
        }
    }

    async fn load_run_input(
        &self,
        store: &Arc<dyn EventStore>,
        run: Run,
        event: WebhookEvent,
    ) -> Result<RunInput> {
        let agent = store
            .get_agent(&run.agent)
            .await?
            .ok_or_else(|| Error::AgentNotFound(run.agent.clone()))?;
        let mut skills = Vec::with_capacity(agent.skills.len());
        for name in &agent.skills {
            skills.push(
                store
                    .get_skill(name)
                    .await?
                    .ok_or_else(|| Error::SkillNotFound(name.clone()))?,
            );
        }
        Ok(RunInput {
            run_id: run.id,
            agent,
            skills,
            event,
            prompt: run.prompt,
        })
    }

    pub async fn get_delivery(&self, id: Uuid) -> Result<Delivery> {
        self.event_store()?
            .get_delivery(id)
            .await?
            .ok_or(Error::DeliveryNotFound(id))
    }

    pub async fn list_deliveries(&self) -> Result<Vec<Delivery>> {
        self.event_store()?.list_deliveries().await
    }

    pub async fn create_agent(&self, agent: AgentDefinition) -> Result<AgentDefinition> {
        validate_agent(&agent)?;
        let store = self.event_store()?;
        if store.get_agent(&agent.name).await?.is_some() {
            return Err(Error::Conflict(format!(
                "agent `{}` already exists",
                agent.name
            )));
        }
        self.ensure_skills_exist(&agent.skills).await?;
        store.insert_agent(agent.clone()).await?;
        Ok(agent)
    }

    pub async fn get_agent(&self, name: &str) -> Result<AgentDefinition> {
        self.event_store()?
            .get_agent(name)
            .await?
            .ok_or_else(|| Error::AgentNotFound(name.to_string()))
    }

    pub async fn list_agents(&self) -> Result<Vec<AgentDefinition>> {
        self.event_store()?.list_agents().await
    }

    pub async fn update_agent(&self, name: &str, patch: AgentPatch) -> Result<AgentDefinition> {
        let store = self.event_store()?;
        let mut agent = store
            .get_agent(name)
            .await?
            .ok_or_else(|| Error::AgentNotFound(name.to_string()))?;
        agent.apply(patch);
        validate_agent(&agent)?;
        self.ensure_skills_exist(&agent.skills).await?;
        if !store.update_agent(agent.clone()).await? {
            return Err(Error::AgentNotFound(name.to_string()));
        }
        Ok(agent)
    }

    pub async fn delete_agent(&self, name: &str) -> Result<AgentDefinition> {
        let store = self.event_store()?;
        let agent = store
            .get_agent(name)
            .await?
            .ok_or_else(|| Error::AgentNotFound(name.to_string()))?;
        if store
            .list_triggers()
            .await?
            .iter()
            .any(|trigger| trigger.agent == name)
        {
            return Err(Error::Conflict(format!(
                "agent `{name}` is referenced by a trigger"
            )));
        }
        if !store.delete_agent(name).await? {
            return Err(Error::AgentNotFound(name.to_string()));
        }
        Ok(agent)
    }

    pub async fn create_skill(&self, skill: Skill) -> Result<Skill> {
        validate_skill(&skill)?;
        ensure_not_builtin(&skill.name)?;
        let store = self.event_store()?;
        if store.get_skill(&skill.name).await?.is_some() {
            return Err(Error::Conflict(format!(
                "skill `{}` already exists",
                skill.name
            )));
        }
        store.insert_skill(skill.clone()).await?;
        Ok(skill)
    }

    /// Built-in skills first, then stored skills newest first. Built-ins need
    /// no event store.
    pub async fn list_skills(&self) -> Result<Vec<Skill>> {
        let mut skills = skills::builtin_skills();
        if let Some(store) = &self.event_store {
            skills.extend(store.list_skills().await?);
        }
        Ok(skills)
    }

    pub async fn get_skill(&self, name: &str) -> Result<Skill> {
        if let Some(skill) = skills::builtin_skill(name) {
            return Ok(skill);
        }
        match &self.event_store {
            Some(store) => store.get_skill(name).await?,
            None => None,
        }
        .ok_or_else(|| Error::SkillNotFound(name.to_string()))
    }

    /// Reads one file of a skill. Paths follow the workspace rules: relative,
    /// without `..`. A stored skill has only `SKILL.md`.
    pub async fn read_skill_file(&self, name: &str, path: &str) -> Result<SkillFileContent> {
        let path = workspaces::relative(path)?
            .components()
            .filter_map(|part| match part {
                Component::Normal(part) => part.to_str(),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        let text = if skills::is_builtin(name) {
            skills::builtin_file(name, &path)
        } else {
            let skill = self.get_skill(name).await?;
            (path == skills::SKILL_FILE).then(|| skill.skill_md())
        };
        let text = text.ok_or_else(|| Error::SkillFileNotFound {
            skill: name.to_string(),
            path: path.clone(),
        })?;
        Ok(SkillFileContent {
            media_type: skills::media_type(&path),
            path,
            text,
        })
    }

    pub async fn update_skill(&self, name: &str, patch: SkillPatch) -> Result<Skill> {
        ensure_not_builtin(name)?;
        let store = self.event_store()?;
        let mut skill = store
            .get_skill(name)
            .await?
            .ok_or_else(|| Error::SkillNotFound(name.to_string()))?;
        skill.apply(patch);
        validate_skill(&skill)?;
        if !store.update_skill(skill.clone()).await? {
            return Err(Error::SkillNotFound(name.to_string()));
        }
        Ok(skill)
    }

    pub async fn delete_skill(&self, name: &str) -> Result<Skill> {
        ensure_not_builtin(name)?;
        let store = self.event_store()?;
        let skill = store
            .get_skill(name)
            .await?
            .ok_or_else(|| Error::SkillNotFound(name.to_string()))?;
        if store
            .list_agents()
            .await?
            .iter()
            .any(|agent| agent.skills.iter().any(|used| used == name))
        {
            return Err(Error::Conflict(format!(
                "skill `{name}` is referenced by an agent"
            )));
        }
        if !store.delete_skill(name).await? {
            return Err(Error::SkillNotFound(name.to_string()));
        }
        Ok(skill)
    }

    pub async fn create_trigger(&self, trigger: Trigger) -> Result<Trigger> {
        validate_trigger(&trigger)?;
        let store = self.event_store()?;
        self.ensure_agent_exists(&trigger.agent).await?;
        if store
            .list_triggers()
            .await?
            .iter()
            .any(|existing| existing.name == trigger.name)
        {
            return Err(Error::Conflict(format!(
                "trigger `{}` already exists",
                trigger.name
            )));
        }
        store.insert_trigger(trigger.clone()).await?;
        Ok(trigger)
    }

    pub async fn get_trigger(&self, id: Uuid) -> Result<Trigger> {
        self.event_store()?
            .get_trigger(id)
            .await?
            .ok_or(Error::TriggerNotFound(id))
    }

    pub async fn list_triggers(&self) -> Result<Vec<Trigger>> {
        self.event_store()?.list_triggers().await
    }

    pub async fn update_trigger(&self, id: Uuid, patch: TriggerPatch) -> Result<Trigger> {
        let store = self.event_store()?;
        let mut trigger = store
            .get_trigger(id)
            .await?
            .ok_or(Error::TriggerNotFound(id))?;
        trigger.apply(patch);
        validate_trigger(&trigger)?;
        self.ensure_agent_exists(&trigger.agent).await?;
        if store
            .list_triggers()
            .await?
            .iter()
            .any(|existing| existing.name == trigger.name && existing.id != id)
        {
            return Err(Error::Conflict(format!(
                "trigger `{}` already exists",
                trigger.name
            )));
        }
        if !store.update_trigger(trigger.clone()).await? {
            return Err(Error::TriggerNotFound(id));
        }
        Ok(trigger)
    }

    pub async fn delete_trigger(&self, id: Uuid) -> Result<Trigger> {
        let store = self.event_store()?;
        let trigger = store
            .get_trigger(id)
            .await?
            .ok_or(Error::TriggerNotFound(id))?;
        if !store.delete_trigger(id).await? {
            return Err(Error::TriggerNotFound(id));
        }
        Ok(trigger)
    }

    pub async fn get_run(&self, id: Uuid) -> Result<Run> {
        self.event_store()?
            .get_run(id)
            .await?
            .ok_or(Error::RunNotFound(id))
    }

    pub async fn list_runs(&self) -> Result<Vec<Run>> {
        self.event_store()?.list_runs().await
    }

    async fn ensure_agent_exists(&self, name: &str) -> Result<()> {
        if self.event_store()?.get_agent(name).await?.is_none() {
            return Err(Error::InvalidRequest(format!("agent not found: {name}")));
        }
        Ok(())
    }

    async fn ensure_skills_exist(&self, names: &[String]) -> Result<()> {
        for name in names {
            if self.event_store()?.get_skill(name).await?.is_none() {
                return Err(Error::InvalidRequest(format!("skill not found: {name}")));
            }
        }
        Ok(())
    }

    pub async fn board(&self, project: ProjectId) -> Result<Board> {
        self.get_project(project).await?;
        self.board.board(project).await
    }

    pub async fn list_stages(&self, project: ProjectId) -> Result<Vec<BoardStage>> {
        self.get_project(project).await?;
        self.board.list_stages(project).await
    }

    pub async fn create_stage(
        &self,
        project: ProjectId,
        name: &str,
        auto_start: bool,
        on_success_stage_id: Option<BoardStageId>,
        max_retries: i32,
        position: Option<i32>,
    ) -> Result<BoardStage> {
        self.get_project(project).await?;
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidRequest("stage name must not be empty".into()));
        }
        if max_retries < 0 {
            return Err(Error::InvalidRequest(
                "max_retries must not be negative".into(),
            ));
        }
        let mut stage = BoardStage::new(project, name, position.unwrap_or(i32::MAX));
        stage.auto_start = auto_start;
        stage.on_success_stage_id = on_success_stage_id;
        stage.max_retries = max_retries;
        let stage = self.board.insert_stage(stage).await?;
        self.publish(Event::BoardUpdated {
            project_id: project,
        });
        Ok(stage)
    }

    pub async fn update_stage(
        &self,
        project: ProjectId,
        stage_id: BoardStageId,
        patch: StagePatch,
    ) -> Result<BoardStage> {
        self.get_project(project).await?;
        let stages = self.board.list_stages(project).await?;
        let mut stage = stages
            .into_iter()
            .find(|stage| stage.id == stage_id)
            .ok_or(Error::BoardStageNotFound(stage_id))?;
        if let Some(name) = patch.name {
            let name = name.trim().to_string();
            if name.is_empty() {
                return Err(Error::InvalidRequest("stage name must not be empty".into()));
            }
            stage.name = name;
        }
        if let Some(position) = patch.position {
            stage.position = position;
        }
        if let Some(auto_start) = patch.auto_start {
            stage.auto_start = auto_start;
        }
        if let Some(target) = patch.on_success_stage_id {
            stage.on_success_stage_id = target;
        }
        if let Some(max_retries) = patch.max_retries {
            if max_retries < 0 {
                return Err(Error::InvalidRequest(
                    "max_retries must not be negative".into(),
                ));
            }
            stage.max_retries = max_retries;
        }
        stage.updated_at = crate::domain::now();
        let stage = self.board.update_stage(stage).await?;
        self.publish(Event::BoardUpdated {
            project_id: project,
        });
        Ok(stage)
    }

    pub async fn delete_stage(&self, project: ProjectId, stage_id: BoardStageId) -> Result<()> {
        self.get_project(project).await?;
        self.board.delete_stage(project, stage_id).await?;
        self.publish(Event::BoardUpdated {
            project_id: project,
        });
        Ok(())
    }

    pub async fn work_item(&self, project: ProjectId, item: WorkItemId) -> Result<WorkItemDetail> {
        self.get_project(project).await?;
        self.board
            .work_item(project, item)
            .await?
            .ok_or(Error::WorkItemNotFound(item))
    }

    pub async fn create_work_item(
        self: &Arc<Self>,
        project: ProjectId,
        input: WorkItemInput,
    ) -> Result<WorkItem> {
        self.get_project(project).await?;
        let stages = self.board.list_stages(project).await?;
        let stage = stages
            .iter()
            .find(|stage| stage.id == input.board_stage_id)
            .ok_or(Error::BoardStageNotFound(input.board_stage_id))?
            .clone();
        let title = input.title.trim();
        if title.is_empty() {
            return Err(Error::InvalidRequest("title must not be empty".into()));
        }
        let now = crate::domain::now();
        let item = WorkItem {
            id: uuid::Uuid::new_v4(),
            project_id: project,
            board_stage_id: stage.id,
            title: title.to_string(),
            description: input.description.trim().to_string(),
            priority: input.priority,
            labels: normalize_labels(input.labels),
            assignee: input
                .assignee
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            position: input.position.unwrap_or(i32::MAX),
            retry_count: 0,
            decision: None,
            created_at: now,
            updated_at: now,
        };
        let item = self.board.create_work_item(item).await?;
        self.publish(Event::BoardUpdated {
            project_id: project,
        });
        if stage.auto_start {
            let project = self.get_project(project).await?;
            self.start_item(&project, &item, false).await?;
        }
        Ok(item)
    }

    pub async fn update_work_item(
        &self,
        project: ProjectId,
        item_id: WorkItemId,
        patch: WorkItemPatch,
    ) -> Result<WorkItem> {
        let detail = self.work_item(project, item_id).await?;
        let mut item = detail.item;
        if let Some(title) = patch.title {
            let title = title.trim().to_string();
            if title.is_empty() {
                return Err(Error::InvalidRequest("title must not be empty".into()));
            }
            item.title = title;
        }
        if let Some(description) = patch.description {
            item.description = description.trim().to_string();
        }
        if let Some(priority) = patch.priority {
            item.priority = priority;
        }
        if let Some(labels) = patch.labels {
            item.labels = normalize_labels(labels);
        }
        if let Some(assignee) = patch.assignee {
            item.assignee = assignee
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
        }
        item.updated_at = crate::domain::now();
        let item = self.board.update_work_item(item).await?;
        self.publish(Event::BoardUpdated {
            project_id: project,
        });
        Ok(item)
    }

    pub async fn move_work_item(
        self: &Arc<Self>,
        project: ProjectId,
        item_id: WorkItemId,
        stage_id: BoardStageId,
        position: Option<i32>,
    ) -> Result<WorkItem> {
        self.get_project(project).await?;
        let stages = self.board.list_stages(project).await?;
        let stage = stages
            .iter()
            .find(|stage| stage.id == stage_id)
            .ok_or(Error::BoardStageNotFound(stage_id))?
            .clone();
        let moved = self
            .board
            .move_work_item(project, item_id, stage.id, position)
            .await?;
        self.board.set_retry_count(project, item_id, 0).await?;
        self.publish(Event::BoardUpdated {
            project_id: project,
        });
        if stage.auto_start {
            let project = self.get_project(project).await?;
            self.start_item(&project, &moved, false).await?;
        }
        Ok(moved)
    }

    pub async fn delete_work_item(&self, project: ProjectId, item_id: WorkItemId) -> Result<()> {
        self.get_project(project).await?;
        self.board.delete_work_item(project, item_id).await?;
        self.publish(Event::BoardUpdated {
            project_id: project,
        });
        Ok(())
    }

    pub async fn start_work_item(
        self: &Arc<Self>,
        project: ProjectId,
        item_id: WorkItemId,
    ) -> Result<Attempt> {
        let detail = self.work_item(project, item_id).await?;
        let project = self.get_project(project).await?;
        self.start_item(&project, &detail.item, true)
            .await?
            .ok_or_else(|| Error::Conflict("work item already has an active attempt".into()))
    }

    pub async fn overview(&self) -> Result<crate::domain::Overview> {
        self.board.overview().await
    }

    async fn start_item(
        self: &Arc<Self>,
        project: &Project,
        item: &WorkItem,
        reset_retry: bool,
    ) -> Result<Option<Attempt>> {
        if item.decision.is_some() {
            return Err(Error::Conflict(
                "decisions cannot start factory work".into(),
            ));
        }
        if self.board.active_attempt(item.id).await?.is_some() {
            return Ok(None);
        }
        if reset_retry {
            self.board.set_retry_count(project.id, item.id, 0).await?;
        }
        let prompt = if item.description.trim().is_empty() {
            item.title.clone()
        } else {
            item.description.clone()
        };
        let mut attempt = Attempt::new(project, prompt);
        attempt.work_item_id = Some(item.id);
        attempt.origin_stage_id = Some(item.board_stage_id);
        let attempt = match self
            .store
            .insert_attempt_with_revision(attempt, "system")
            .await
        {
            Ok(attempt) => attempt,
            Err(err) => {
                return match err {
                    Error::Store(message) if message.contains("constraint") => Err(
                        Error::Conflict("work item already has an active attempt".into()),
                    ),
                    other => Err(other),
                };
            }
        };
        self.publish(Event::AttemptQueued(attempt.clone()));
        self.start_dispatch();
        self.notify.notify_waiters();
        Ok(Some(attempt))
    }

    async fn settle_attempt(self: &Arc<Self>, attempt: &Attempt) -> Result<()> {
        let Some(item_id) = attempt.work_item_id else {
            return Ok(());
        };
        let Some(detail) = self.board.work_item(attempt.project_id, item_id).await? else {
            return Ok(());
        };
        if detail.item.decision.is_some() {
            return Ok(());
        }
        let Some(origin_id) = attempt.origin_stage_id else {
            return Ok(());
        };
        let stages = self.board.list_stages(attempt.project_id).await?;
        let Some(origin) = stages.iter().find(|stage| stage.id == origin_id) else {
            return Ok(());
        };
        // A manual move wins over in-flight routing.
        if detail.item.board_stage_id != origin.id {
            return Ok(());
        }
        match attempt.stage {
            Stage::Deployed => {
                self.board
                    .set_retry_count(attempt.project_id, item_id, 0)
                    .await?;
                self.publish(Event::BoardUpdated {
                    project_id: attempt.project_id,
                });
                if let Some(target_id) = origin.on_success_stage_id {
                    if let Some(target) = stages.iter().find(|stage| stage.id == target_id) {
                        let moved = self
                            .board
                            .move_work_item(attempt.project_id, item_id, target.id, None)
                            .await?;
                        self.board
                            .set_retry_count(attempt.project_id, item_id, 0)
                            .await?;
                        self.publish(Event::BoardUpdated {
                            project_id: attempt.project_id,
                        });
                        if target.auto_start {
                            let project = self.get_project(attempt.project_id).await?;
                            self.start_item(&project, &moved, false).await?;
                        }
                    }
                }
            }
            Stage::Failed if origin.auto_start && detail.item.retry_count < origin.max_retries => {
                let next = detail.item.retry_count + 1;
                self.board
                    .set_retry_count(attempt.project_id, item_id, next)
                    .await?;
                self.publish(Event::BoardUpdated {
                    project_id: attempt.project_id,
                });
                let project = self.get_project(attempt.project_id).await?;
                let item = self
                    .board
                    .work_item(attempt.project_id, item_id)
                    .await?
                    .map(|detail| detail.item)
                    .unwrap_or(detail.item);
                self.start_item(&project, &item, false).await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Runs one attempt until it deploys, fails, or reaches a workflow gate.
    /// Failures are recorded on the attempt and returned to the queue worker.
    #[tracing::instrument(
        name = "attempt",
        skip_all,
        fields(
            workbench.attempt.id = %id,
            workbench.project.id = tracing::field::Empty,
            workbench.org.id = tracing::field::Empty,
            workbench.outcome = tracing::field::Empty,
            workbench.duration = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        )
    )]
    pub async fn run_attempt(self: &Arc<Self>, id: AttemptId) -> Result<()> {
        let mut attempt = self.get_attempt(id).await?;
        if attempt.stage.is_terminal() {
            return Ok(());
        }
        let project = self.get_project(attempt.project_id).await?;
        tracing::Span::current()
            .record("workbench.project.id", tracing::field::display(project.id));
        tracing::Span::current()
            .record("workbench.org.id", tracing::field::display(project.org_id));

        let started = Instant::now();
        let result = self.execute(&mut attempt, &project).await;
        let outcome = match &result {
            Ok(execution) if execution.deployed => "deployed",
            Ok(_) => "awaiting-gate",
            Err(_) => "failed",
        };
        tracing::Span::current().record("workbench.outcome", outcome);
        tracing::Span::current().record("workbench.duration", started.elapsed().as_secs_f64());
        self.attempt_duration.record(
            started.elapsed().as_secs_f64(),
            &[KeyValue::new("workbench.attempt.outcome", outcome)],
        );
        match result {
            Ok(execution) if execution.deployed => {
                self.touch_project(project.id).await?;
                if let Err(err) = self.settle_attempt(&attempt).await {
                    tracing::error!(
                        attempt = %attempt.id,
                        error = %err,
                        "failed to settle work item after successful attempt"
                    );
                }
                if let Some(specification) = execution.specification {
                    match tokio::time::timeout(
                        RECONCILIATION_TIMEOUT,
                        self.reconcile_generated_worktree(&attempt, &project, &specification),
                    )
                    .await
                    {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => tracing::warn!(
                            attempt = %attempt.id,
                            error = %error,
                            "reconciliation failed after successful attempt"
                        ),
                        Err(_) => tracing::warn!(
                            attempt = %attempt.id,
                            timeout_seconds = RECONCILIATION_TIMEOUT.as_secs(),
                            "reconciliation timed out after successful attempt"
                        ),
                    }
                } else {
                    tracing::warn!(attempt = %attempt.id, "reconciliation skipped without committed specification snapshot");
                }
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(err) => {
                tracing::Span::current().record("otel.status_code", "error");
                attempt.stage = Stage::Failed;
                attempt.error = Some(err.to_string());
                attempt.deployment = None;
                attempt.gate_decision_id = None;
                attempt.gate_checkpoint = None;
                attempt.log(format!("failed: {err}"));
                if let Err(store_err) = self.persist_attempt(&attempt).await {
                    tracing::error!(
                        attempt = %attempt.id,
                        error = %store_err,
                        "failed to persist attempt failure"
                    );
                }
                if let Err(touch_err) = self.touch_project(project.id).await {
                    tracing::error!(
                        project = %project.id,
                        error = %touch_err,
                        "failed to touch project after attempt failure"
                    );
                }
                if let Err(settle_err) = self.settle_attempt(&attempt).await {
                    tracing::error!(
                        attempt = %attempt.id,
                        error = %settle_err,
                        "failed to settle work item after failed attempt"
                    );
                }
                Err(err)
            }
        }
    }

    async fn touch_project(&self, id: ProjectId) -> Result<()> {
        self.store.touch_project(id).await
    }

    async fn file_agent_result(
        &self,
        result: &AgentResult,
        attempt: &Attempt,
        project: &Project,
    ) -> Vec<String> {
        let mut errors = result.validation_errors();
        if result.decisions.is_empty() && result.spec_mismatches.is_empty() {
            return errors;
        }
        for (array, index, ids) in result
            .decisions
            .iter()
            .enumerate()
            .map(|(index, entry)| ("decisions", index, entry.affected_work_item_ids.as_slice()))
            .chain(
                result
                    .spec_mismatches
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        (
                            "spec_mismatches",
                            index,
                            entry.affected_work_item_ids.as_slice(),
                        )
                    }),
            )
        {
            let mut seen = HashSet::with_capacity(ids.len());
            for id in ids {
                if !seen.insert(id) {
                    errors.push(format!(
                        "{array}[{index}]: affected_work_item_ids contains a duplicate id"
                    ));
                    continue;
                }
                match self.board.work_item(project.id, *id).await {
                    Ok(Some(_)) => {}
                    Ok(None) => errors.push(format!(
                        "{array}[{index}]: affected_work_item_ids references an unknown or foreign-project item"
                    )),
                    Err(error) => errors.push(format!(
                        "{array}[{index}]: could not validate affected_work_item_ids: {error}"
                    )),
                }
            }
        }
        let stage = match self.board.list_stages(project.id).await {
            Ok(stages) => stages.into_iter().find(|stage| !stage.auto_start),
            Err(error) => {
                let path = if result.decisions.is_empty() {
                    "spec_mismatches[0]"
                } else {
                    "decisions[0]"
                };
                errors.push(format!("{path}: could not validate target stage: {error}"));
                None
            }
        };
        if stage.is_none() {
            for index in 0..result.decisions.len() {
                errors.push(format!(
                    "decisions[{index}]: project has no non-auto-start decision stage"
                ));
            }
            for index in 0..result.spec_mismatches.len() {
                errors.push(format!(
                    "spec_mismatches[{index}]: project has no non-auto-start decision stage"
                ));
            }
        }
        if !errors.is_empty() {
            return errors;
        }
        let stage = stage.expect("stage availability was validated");
        let mut drafts = Vec::with_capacity(result.decisions.len() + result.spec_mismatches.len());
        for (index, entry) in result.decisions.iter().enumerate() {
            match decision_draft(
                attempt,
                project,
                &stage,
                DecisionDraftInput {
                    kind: entry.kind,
                    question: &entry.question,
                    evidence: &entry.evidence,
                    options: &entry.options,
                    default_applied: entry.default_applied.as_deref(),
                    blocking: entry.blocking.as_str(),
                    audience: entry.audience,
                    scenario_id: entry.scenario_id.as_deref(),
                    discovery_record_id: entry.discovery_record_id.as_deref(),
                    affected_work_item_ids: &entry.affected_work_item_ids,
                },
            ) {
                Ok(draft) => drafts.push(draft),
                Err(error) => errors.push(format!(
                    "decisions[{index}]: could not validate decision fields: {error}"
                )),
            }
        }
        for (index, entry) in result.spec_mismatches.iter().enumerate() {
            match decision_draft(
                attempt,
                project,
                &stage,
                DecisionDraftInput {
                    kind: DecisionKind::SpecMismatch,
                    question: &entry.question,
                    evidence: &entry.evidence,
                    options: &[],
                    default_applied: None,
                    blocking: entry.blocking.as_str(),
                    audience: entry.audience,
                    scenario_id: entry.scenario_id.as_deref(),
                    discovery_record_id: entry.discovery_record_id.as_deref(),
                    affected_work_item_ids: &entry.affected_work_item_ids,
                },
            ) {
                Ok(draft) => drafts.push(draft),
                Err(error) => errors.push(format!(
                    "spec_mismatches[{index}]: could not validate decision fields: {error}"
                )),
            }
        }
        if !errors.is_empty() {
            return errors;
        }
        if let Err(error) = self.store.file_decisions(&drafts).await {
            let path = if result.decisions.is_empty() {
                "spec_mismatches[0]"
            } else {
                "decisions[0]"
            };
            errors.push(format!("{path}: could not file agent result: {error}"));
        }
        errors
    }

    async fn execute(&self, attempt: &mut Attempt, project: &Project) -> Result<AttemptExecution> {
        let worktree = self.paths.worktrees_dir().join(attempt.id.to_string());
        let workflow_settings = self.get_workflow_settings(project.id).await?;
        let request = GenerationRequest {
            prompt: attempt.prompt.clone(),
            name: Some(attempt.name.clone()),
            result_contract: AGENT_RESULT_CONTRACT.into(),
        };
        let checkpoint = attempt.gate_checkpoint.clone();
        if let Some(checkpoint) = &checkpoint {
            if let Some(deployment) = &checkpoint.deployment {
                return self
                    .continue_staged_candidate(
                        attempt,
                        project,
                        deployment.clone(),
                        checkpoint.resume_stage,
                        checkpoint.spec_snapshot.clone(),
                        workflow_settings.as_ref(),
                    )
                    .await
                    .map(|deployed| AttemptExecution {
                        deployed,
                        specification: checkpoint.spec_snapshot.clone(),
                    });
            }
        }

        let resume_generation = checkpoint
            .as_ref()
            .is_some_and(|checkpoint| checkpoint.resume_stage == Stage::Generating);
        if resume_generation && !worktree.exists() {
            return Err(Error::Repository(format!(
                "attempt worktree is missing while resuming spec gate: {}",
                attempt.id
            )));
        }
        let mut specification = checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.spec_snapshot.clone());
        if !resume_generation {
            if worktree.exists() {
                tokio::fs::remove_dir_all(&worktree).await?;
            }
            async {
                self.transition(
                    attempt,
                    Stage::Specifying,
                    format!("specifying with `{}` spec writer", self.spec_writer.name()),
                )
                .await?;
                self.repository.checkout(project, &worktree).await?;
                let revision = self
                    .store
                    .get_discovery_revision(project.id, attempt.discovery_revision)
                    .await?
                    .ok_or_else(|| {
                        Error::Store(format!(
                            "attempt {} references missing discovery revision {}",
                            attempt.id, attempt.discovery_revision
                        ))
                    })?;
                let intent = crate::domain::render_product_intent(&revision);
                let remainder = self
                    .spec_writer
                    .write_spec(&revision, &request)
                    .await
                    .map_err(|error| match error {
                        error @ Error::Spec(_) => error,
                        error => Error::Spec(error.to_string()),
                    })?;
                let spec = render_spec_document(&intent, &remainder);
                tokio::fs::write(worktree.join("SPEC.md"), &spec).await?;
                specification = Some(spec);
                self.repository
                    .commit_and_push(project, attempt.id, &worktree, "write SPEC.md")
                    .await?;
                attempt.log(format!(
                    "committed SPEC.md to {}",
                    crate::domain::attempt_branch(attempt.id)
                ));
                self.persist_attempt(attempt).await?;
                Ok::<_, Error>(())
            }
            .instrument(tracing::info_span!("specifying"))
            .await?;

            if self
                .pause_at_gate(
                    attempt,
                    project,
                    WorkflowGate::Spec,
                    Stage::AwaitingSpec,
                    GateCheckpoint {
                        resume_stage: Stage::Generating,
                        deployment: None,
                        spec_snapshot: specification.clone(),
                    },
                    workflow_settings.as_ref(),
                )
                .await?
            {
                return Ok(AttemptExecution {
                    deployed: false,
                    specification,
                });
            }
        }
        if specification.is_none() && resume_generation {
            specification = Some(tokio::fs::read_to_string(worktree.join("SPEC.md")).await?);
        }

        let generated = async {
            self.transition(
                attempt,
                Stage::Generating,
                format!("generating with `{}` agent", self.agent.name()),
            )
            .await?;
            let generated = self
                .agent
                .generate(
                    &request,
                    &worktree,
                    crate::AttemptScope {
                        attempt_id: attempt.id,
                        project_id: project.id,
                        org_id: project.org_id,
                    },
                )
                .await?;
            if generated.dir != worktree {
                return Err(Error::Agent(
                    "agent output directory does not match the attempt checkout".into(),
                ));
            }
            let app_spec = crate::AppSpec::read_from(&worktree)?;
            attempt.agent_result = Some(generated.result.clone());
            self.persist_attempt(attempt).await?;
            for error in self
                .file_agent_result(&generated.result, attempt, project)
                .await
            {
                attempt.log(error);
            }
            let summary = attempt.prompt.lines().next().unwrap_or_default().trim();
            self.repository
                .commit_and_push(project, attempt.id, &worktree, summary)
                .await?;
            attempt.log(format!(
                "committed and pushed {} to {}",
                crate::domain::attempt_branch(attempt.id),
                self.public.repository_name(&project.repository_url)
            ));
            self.persist_attempt(attempt).await?;
            Ok::<_, Error>((generated, app_spec))
        }
        .instrument(tracing::info_span!("generating"))
        .await?;

        let (generated, app_spec) = generated;
        let artifact = async {
            self.transition(
                attempt,
                Stage::Building,
                format!("building with `{}`", self.builder.name()),
            )
            .await?;
            self.builder.build(&generated, &app_spec).await
        }
        .instrument(tracing::info_span!("building"))
        .await?;

        let deployment = async {
            self.transition(
                attempt,
                Stage::Deploying,
                format!("deploying with `{}`", self.deployer.name()),
            )
            .await?;
            self.deployer.stage(&artifact, project, attempt.id).await
        }
        .instrument(tracing::info_span!("deploying"))
        .await?;

        self.continue_staged_candidate(
            attempt,
            project,
            deployment,
            Stage::Deploying,
            specification.clone(),
            workflow_settings.as_ref(),
        )
        .await
        .map(|deployed| AttemptExecution {
            deployed,
            specification,
        })
    }

    async fn continue_staged_candidate(
        &self,
        attempt: &mut Attempt,
        project: &Project,
        mut deployment: Deployment,
        previous_gate: Stage,
        spec_snapshot: Option<String>,
        settings: Option<&crate::domain::WorkflowSettings>,
    ) -> Result<bool> {
        let gates = [
            (WorkflowGate::Preview, Stage::AwaitingPreview),
            (WorkflowGate::OperatorReview, Stage::AwaitingOperatorReview),
            (WorkflowGate::Promote, Stage::AwaitingPromote),
        ];
        let resume_after = match previous_gate {
            Stage::AwaitingPreview => Some(WorkflowGate::Preview),
            Stage::AwaitingOperatorReview => Some(WorkflowGate::OperatorReview),
            Stage::AwaitingPromote => Some(WorkflowGate::Promote),
            _ => None,
        };
        let mut after_resume_point = resume_after.is_none();
        for (gate, waiting_stage) in gates {
            if !after_resume_point {
                if Some(gate) == resume_after {
                    after_resume_point = true;
                }
                continue;
            }
            if self
                .pause_at_gate(
                    attempt,
                    project,
                    gate,
                    waiting_stage,
                    GateCheckpoint {
                        resume_stage: waiting_stage,
                        deployment: Some(deployment.clone()),
                        spec_snapshot: spec_snapshot.clone(),
                    },
                    settings,
                )
                .await?
            {
                return Ok(false);
            }
        }

        // Persist `deployed` before the pointer moves: content must never be
        // served before the attempt reports itself deployed.
        if let Some(candidate) = deployment.candidate.as_mut() {
            candidate.activated_at = Some(crate::domain::now());
        }
        attempt.deployment = Some(deployment.clone());
        attempt.gate_checkpoint = None;
        self.transition(attempt, Stage::Deployed, "attempt deployed")
            .await?;

        if let Err(err) = self
            .deployer
            .activate(project, attempt.id, &deployment)
            .await
        {
            let previous = self
                .store
                .list_attempts(project.id)
                .await?
                .into_iter()
                .filter(|candidate| {
                    candidate.id != attempt.id && candidate.stage == Stage::Deployed
                })
                .filter_map(|candidate| {
                    candidate.deployment.map(|deployment| {
                        let activated_at = deployment
                            .candidate
                            .as_ref()
                            .and_then(|candidate| candidate.activated_at)
                            .unwrap_or(candidate.created_at);
                        (activated_at, candidate.id, deployment)
                    })
                })
                .max_by_key(|(activated_at, attempt_id, _)| (*activated_at, *attempt_id))
                .map(
                    |(_, attempt_id, deployment)| crate::domain::DesiredDeployment {
                        project_id: project.id,
                        attempt_id,
                        deployment,
                        active: true,
                    },
                );
            if let Err(rollback_error) = self
                .deployer
                .rollback(
                    project,
                    &crate::domain::DeploymentRollback {
                        failed_attempt: attempt.id,
                        failed_candidate: deployment,
                        previous,
                    },
                )
                .await
            {
                tracing::error!(attempt = %attempt.id, error = %rollback_error, "deployment rollback failed");
            }
            tracing::error!(
                attempt = %attempt.id,
                project = %project.id,
                error = %err,
                "deployment activation failed; previous candidate restored"
            );
            return Err(Error::Deploy(format!(
                "deployment activation failed: {err}"
            )));
        } else {
            self.publish(Event::DeploymentActivated {
                project_id: project.id,
                attempt_id: attempt.id,
                url: deployment.url.clone(),
            });
        }
        Ok(true)
    }

    async fn pause_at_gate(
        &self,
        attempt: &mut Attempt,
        project: &Project,
        gate: WorkflowGate,
        waiting_stage: Stage,
        checkpoint: GateCheckpoint,
        settings: Option<&crate::domain::WorkflowSettings>,
    ) -> Result<bool> {
        let Some(settings) = settings else {
            return Ok(false);
        };
        let enabled = match gate {
            WorkflowGate::Spec => settings.spec.enabled,
            WorkflowGate::Preview => settings.preview.enabled,
            WorkflowGate::OperatorReview => settings.operator_review.enabled,
            WorkflowGate::Promote => settings.promote.enabled,
        };
        if !enabled {
            return Ok(false);
        }
        let stage = self
            .board
            .list_stages(project.id)
            .await?
            .into_iter()
            .find(|stage| !stage.auto_start)
            .ok_or_else(|| Error::Store("project has no decision stage".into()))?;
        let audience = if gate == WorkflowGate::OperatorReview {
            "operator"
        } else {
            "member"
        };
        let blocking = if gate == WorkflowGate::Spec {
            "blocks-work"
        } else {
            "blocks-release"
        };
        let deployment_detail = checkpoint
            .deployment
            .as_ref()
            .map(|deployment| {
                format!(
                    "The staged candidate uses adapter {} for attempt {}. No separate preview URL is available.",
                    deployment.adapter, attempt.id
                )
            })
            .unwrap_or_else(|| "SPEC.md is committed and generation has not started.".into());
        let draft = DecisionDraft {
            id: Uuid::new_v4(),
            project_id: project.id,
            board_stage_id: stage.id,
            question: format!("Proceed past the {} workflow gate?", gate.as_str()),
            kind: "direction".into(),
            evidence: serde_json::json!([{
                "source": "workflow-gate",
                "detail": format!("Attempt {} reached the {} gate. {deployment_detail}", attempt.id, gate.as_str())
            }]),
            attempt_id: attempt.id,
            options: vec![
                serde_json::json!({"value": "proceed", "label": "Proceed"}),
                serde_json::json!({"value": "stop", "label": "Stop"}),
            ],
            default_applied: None,
            blocking: blocking.into(),
            audience: audience.into(),
            dedupe_key: crate::domain::decision_dedupe_key(
                DecisionKind::Direction,
                Some(&format!("gate:{}:{}", attempt.id, gate.as_str())),
                None,
                "",
            ),
            affected_work_item_ids: Vec::new(),
            created_at: crate::domain::now(),
        };
        let result = self
            .store
            .open_gate_decision(&draft, gate, waiting_stage, checkpoint.clone())
            .await?;
        *attempt = result.attempt.clone();
        self.publish(Event::AttemptUpdated(result.attempt));
        Ok(true)
    }

    async fn transition(
        &self,
        attempt: &mut Attempt,
        stage: Stage,
        message: impl Into<String>,
    ) -> Result<()> {
        if attempt.stage.is_terminal() {
            return Err(Error::InvalidRequest(format!(
                "attempt is already {}; cannot move to {}",
                attempt.stage.as_str(),
                stage.as_str()
            )));
        }
        attempt.stage = stage;
        attempt.log(message);
        self.persist_attempt(attempt).await
    }

    /// Writes the attempt, then publishes it. Every attempt write goes through
    /// here so a new stage cannot silently skip the event.
    async fn persist_attempt(&self, attempt: &Attempt) -> Result<()> {
        self.store.update_attempt(attempt.clone()).await?;
        self.publish(Event::AttemptUpdated(attempt.clone()));
        Ok(())
    }

    /// Attempts currently executing. The workers are long-lived, so tests wait
    /// on this instead of on worker retirement.
    #[cfg(test)]
    pub(crate) fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::SeqCst)
    }
}

async fn remove_expired_artifact_archives(
    artifact_store: &dyn crate::ArtifactStore,
    expired: &[crate::domain::AttemptArtifactMetadata],
) {
    for metadata in expired {
        if let Err(error) = artifact_store
            .remove_archive(metadata.attempt_id, &metadata.digest)
            .await
        {
            tracing::error!(
                attempt = %metadata.attempt_id,
                digest = %metadata.digest,
                error = %error,
                "failed to remove expired worker artifact archive"
            );
        }
    }
}

/// One job queued for an agent run.
struct RunJob {
    run_id: Uuid,
    event: WebhookEvent,
}

/// One unbounded channel per agent. Runs on one agent are FIFO; different
/// agents run in parallel. The event travels in memory because a restart fails
/// every non-terminal run instead of resuming it.
struct RunQueue {
    workers: Mutex<HashMap<String, mpsc::UnboundedSender<RunJob>>>,
}

impl RunQueue {
    fn new() -> Self {
        Self {
            workers: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, mpsc::UnboundedSender<RunJob>>> {
        self.workers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn enqueue(&self, factory: Arc<Factory>, agent: String, run_id: Uuid, event: WebhookEvent) {
        let mut workers = self.lock();
        if let Some(sender) = workers.get(&agent) {
            if sender
                .send(RunJob {
                    run_id,
                    event: event.clone(),
                })
                .is_ok()
            {
                return;
            }
        }

        let (sender, mut receiver) = mpsc::unbounded_channel();
        workers.insert(agent, sender.clone());
        let _ = sender.send(RunJob { run_id, event });
        drop(workers);

        tokio::spawn(async move {
            while let Some(job) = receiver.recv().await {
                factory.process_run(job.run_id, job.event).await;
            }
        });
    }
}

impl Factory {
    /// Starts the worker pool. Idempotent, and safe to call after recovery so a
    /// queued attempt left by a restart runs without a new submission.
    pub fn start_dispatch(self: &Arc<Self>) {
        if self.dispatch_started.swap(true, Ordering::SeqCst) {
            return;
        }
        for _ in 0..self.concurrency {
            tokio::spawn(run_worker(Arc::clone(self)));
        }
        tracing::info!(workers = self.concurrency, "attempt dispatch started");
    }

    /// Sets how many attempts may run at once. Only meaningful before dispatch
    /// starts; the composition root sets it from configuration.
    pub fn set_concurrency(&mut self, concurrency: usize) {
        self.concurrency = concurrency.max(1);
    }
}

/// Claims one attempt at a time and runs it. The pool size is the concurrency
/// bound, so no semaphore is needed and backpressure is inherent: work that
/// cannot be claimed stays queued in the database.
async fn run_worker(factory: Arc<Factory>) {
    loop {
        match factory.store.claim_next_attempt().await {
            Ok(Some(claimed)) => {
                factory.in_flight.fetch_add(1, Ordering::SeqCst);
                if let Err(err) = factory.run_attempt(claimed.id).await {
                    tracing::error!(attempt = %claimed.id, error = %err, "attempt failed");
                }
                factory.in_flight.fetch_sub(1, Ordering::SeqCst);
            }
            Ok(None) => wait_for_work(&factory).await,
            Err(err) => {
                tracing::error!(error = %err, "claim failed");
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        }
    }
}

/// Waits for an enqueue, a store notification, or the poll interval. All three
/// are wakeups, never guarantees.
async fn wait_for_work(factory: &Factory) {
    let poll = tokio::time::sleep(POLL_INTERVAL);
    match factory.store.wakeup() {
        Some(store) => tokio::select! {
            _ = factory.notify.notified() => {}
            _ = store.notified() => {}
            _ = poll => {}
        },
        None => tokio::select! {
            _ = factory.notify.notified() => {}
            _ = poll => {}
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{AgentDefinition, Skill, Trigger};
    use crate::domain::WorkflowGate;
    use crate::ports::CustomerTranslator;
    use crate::ports::{Checkout, CheckoutRequest, ForgeClient, Workspace};
    use crate::runner::AgentRunner;
    use crate::test_support::TestDatabase;
    use crate::testing::{
        FakeAgent, FakeBuilder, FakeCheckRunner, FakeDeployer, FakePullRequests, FakeRepository,
        FakeSpecWriter, InsertFailingStore, NoWakeupStore, ScriptedChatModel, ScriptedTurn,
    };
    use crate::webhook::{Forge, RepoRef, WebhookEvent, WebhookEventKind};
    use crate::{ChatToolCall, DeliveryStatus, PostgresStore};
    use serde_json::json;
    use std::path::Path;
    use std::time::Duration;

    struct TestArtifactStore;

    #[async_trait::async_trait]
    impl crate::ArtifactStore for TestArtifactStore {
        async fn validate_archive(&self, _: &[u8], _: usize) -> Result<()> {
            Ok(())
        }

        async fn put_archive(
            &self,
            _: crate::AttemptId,
            _: &str,
            _: &[u8],
            _: usize,
        ) -> Result<()> {
            Ok(())
        }

        async fn get_archive(&self, _: crate::AttemptId, _: &str) -> Result<Vec<u8>> {
            Ok(Vec::new())
        }

        async fn restore_build(
            &self,
            _: crate::AttemptId,
            _: &str,
            _: usize,
        ) -> Result<(crate::Artifact, tempfile::TempDir)> {
            let directory = tempfile::tempdir()?;
            let app_spec = crate::AppSpec::parse(
                "version = 1\nkind = \"web\"\nport = 8080\n[health_check]\nkind = \"http\"\npath = \"/health\"\n",
            )?;
            Ok((
                crate::Artifact {
                    dir: directory.path().to_path_buf(),
                    image: crate::OciImageDescriptor {
                        repository: "worker/generated".into(),
                        digest: crate::OciDigest::parse(format!("sha256:{}", "d".repeat(64)))?,
                        app_spec,
                    },
                },
                directory,
            ))
        }

        async fn remove_archive(&self, _: crate::AttemptId, _: &str) -> Result<()> {
            Ok(())
        }
    }

    struct ArchiveRemovalRecorder {
        calls: std::sync::Mutex<Vec<crate::AttemptId>>,
        fail_on: crate::AttemptId,
    }

    #[async_trait::async_trait]
    impl crate::ArtifactStore for ArchiveRemovalRecorder {
        async fn validate_archive(&self, _: &[u8], _: usize) -> Result<()> {
            Ok(())
        }

        async fn put_archive(
            &self,
            _: crate::AttemptId,
            _: &str,
            _: &[u8],
            _: usize,
        ) -> Result<()> {
            Ok(())
        }

        async fn get_archive(&self, _: crate::AttemptId, _: &str) -> Result<Vec<u8>> {
            Ok(Vec::new())
        }

        async fn restore_build(
            &self,
            _: crate::AttemptId,
            _: &str,
            _: usize,
        ) -> Result<(crate::Artifact, tempfile::TempDir)> {
            Err(Error::Build("restore is unused in this test".into()))
        }

        async fn remove_archive(&self, attempt_id: crate::AttemptId, _: &str) -> Result<()> {
            self.calls.lock().unwrap().push(attempt_id);
            if attempt_id == self.fail_on {
                Err(Error::Build("injected file removal failure".into()))
            } else {
                Ok(())
            }
        }
    }

    struct PassthroughTranslator;

    #[async_trait::async_trait]
    impl CustomerTranslator for PassthroughTranslator {
        async fn translate(
            &self,
            strings: &[String],
            source_language: &str,
            _target_language: &str,
        ) -> Result<crate::customer::CustomerTranslation> {
            Ok(crate::customer::CustomerTranslation {
                strings: strings.to_vec(),
                language_tag: source_language.to_owned(),
                passthrough: true,
            })
        }
    }

    struct TestReconciler {
        fail: Arc<AtomicBool>,
    }

    #[async_trait::async_trait]
    impl crate::ports::Reconciler for TestReconciler {
        fn name(&self) -> &'static str {
            "test"
        }

        async fn reconcile(
            &self,
            specification: &[SpecSignal],
            implementation: &[ImplementationSignal],
        ) -> Result<Vec<ReconciliationConflict>> {
            if self.fail.load(Ordering::SeqCst) {
                return Err(Error::Store("test reconciliation failure".into()));
            }
            let files = implementation
                .iter()
                .filter_map(|signal| match signal {
                    ImplementationSignal::File { path } => Some(path.as_str()),
                    ImplementationSignal::Semantic { .. } => None,
                })
                .collect::<HashSet<_>>();
            Ok(specification
                .iter()
                .filter_map(|signal| match signal {
                    SpecSignal::RequiredFile { path } if !files.contains(path.as_str()) => {
                        Some(ReconciliationConflict {
                            subject: format!("required-file:{path}"),
                            question: format!(
                                "The specification requires `{path}`, but it is missing."
                            ),
                            evidence: vec![DecisionEvidence {
                                source: "specification".into(),
                                detail: format!("workbench:required-file {path}"),
                                location: Some("SPEC.md".into()),
                            }],
                        })
                    }
                    _ => None,
                })
                .collect())
        }
    }

    struct Harness {
        _dir: tempfile::TempDir,
        _db: TestDatabase,
        store: Arc<PostgresStore>,
        repository: Arc<FakeRepository>,
        agent: Arc<FakeAgent>,
        spec_writer: Arc<FakeSpecWriter>,
        builder: Arc<FakeBuilder>,
        deployer: Arc<FakeDeployer>,
        pull_requests: Arc<FakePullRequests>,
        reconciler_failure: Arc<AtomicBool>,
        factory: Arc<Factory>,
        project_org_id: Uuid,
    }

    impl Harness {
        async fn create_project(&self, name: Option<&str>) -> Result<Project> {
            self.factory
                .create_project(self.project_org_id, "owner", name)
                .await
        }

        async fn create_project_from_repository(
            &self,
            name: Option<&str>,
            repository_url: &str,
        ) -> Result<Project> {
            self.factory
                .create_project_from_repository(self.project_org_id, "owner", name, repository_url)
                .await
        }
    }

    async fn harness() -> Harness {
        harness_with_store(|store| store).await
    }

    async fn harness_with_store<F>(wrap: F) -> Harness
    where
        F: FnOnce(Arc<PostgresStore>) -> Arc<dyn Store>,
    {
        harness_with(crate::factory::DEFAULT_CONCURRENCY, wrap).await
    }

    async fn harness_concurrent(concurrency: usize) -> Harness {
        harness_with(concurrency, |store| store).await
    }

    async fn harness_without_pull_requests() -> Harness {
        harness_full(
            crate::factory::DEFAULT_CONCURRENCY,
            |store| store,
            None,
            None,
        )
        .await
    }

    async fn harness_with<F>(concurrency: usize, wrap: F) -> Harness
    where
        F: FnOnce(Arc<PostgresStore>) -> Arc<dyn Store>,
    {
        harness_full(concurrency, wrap, Some(FakePullRequests::new()), None).await
    }

    async fn harness_full<F>(
        concurrency: usize,
        wrap: F,
        pull_requests: Option<Arc<FakePullRequests>>,
        meter: Option<&Meter>,
    ) -> Harness
    where
        F: FnOnce(Arc<PostgresStore>) -> Arc<dyn Store>,
    {
        harness_full_with_budgets(
            concurrency,
            wrap,
            pull_requests,
            meter,
            crate::config::ModelBudgetLimits::default(),
        )
        .await
    }

    async fn harness_full_with_budgets<F>(
        concurrency: usize,
        wrap: F,
        pull_requests: Option<Arc<FakePullRequests>>,
        meter: Option<&Meter>,
        model_budgets: crate::config::ModelBudgetLimits,
    ) -> Harness
    where
        F: FnOnce(Arc<PostgresStore>) -> Arc<dyn Store>,
    {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("data"));
        paths.create_all().unwrap();
        let db = TestDatabase::start().await;
        let store = Arc::new(
            PostgresStore::connect_with_limits(
                db.url(),
                crate::config::DiscoveryLimits::default(),
                model_budgets,
            )
            .await
            .unwrap(),
        );
        let repository = FakeRepository::new();
        let agent = FakeAgent::new();
        agent.observe_repository(repository.clone());
        let spec_writer = FakeSpecWriter::new();
        let builder = FakeBuilder::new();
        let deployer = FakeDeployer::new();
        let pull_requests_for_factory = pull_requests.clone();
        let pull_requests = pull_requests.unwrap_or_default();
        let board: Arc<dyn BoardStore> = store.clone();
        let reconciler_failure = Arc::new(AtomicBool::new(false));
        let mut factory = Factory::new(
            wrap(Arc::clone(&store)),
            board,
            repository.clone(),
            agent.clone(),
            spec_writer.clone(),
            builder.clone(),
            deployer.clone(),
            store.clone(),
            Arc::new(FakeCheckRunner),
            pull_requests_for_factory.map(|pull_requests| pull_requests as Arc<dyn PullRequests>),
            paths,
            Arc::new(PassthroughTranslator),
        )
        .with_customer_link_secret([42; 32])
        .unwrap()
        .with_artifact_store(Arc::new(TestArtifactStore))
        .with_reconciler(Arc::new(TestReconciler {
            fail: Arc::clone(&reconciler_failure),
        }));
        factory.set_concurrency(concurrency);
        if let Some(meter) = meter {
            factory.set_meter(meter);
        }
        let factory = Arc::new(factory);
        let project_org_id = factory
            .create_org(Some("Test Org"), "owner", "owner")
            .await
            .unwrap()
            .id;
        Harness {
            _dir: dir,
            _db: db,
            store,
            repository,
            agent,
            spec_writer,
            builder,
            deployer,
            pull_requests,
            reconciler_failure,
            factory,
            project_org_id,
        }
    }

    async fn create_open_decision(
        h: &Harness,
        project: &Project,
        kind: &str,
    ) -> crate::store::StoredDecision {
        let board = h.factory.board(project.id).await.unwrap();
        let stage = board
            .stages
            .iter()
            .map(|column| &column.stage)
            .find(|stage| !stage.auto_start)
            .unwrap();
        let attempt = Attempt::new(project, "decision source");
        h.store.insert_attempt(attempt.clone()).await.unwrap();
        let id = Uuid::new_v4();
        let decision = DecisionDraft {
            id,
            project_id: project.id,
            board_stage_id: stage.id,
            question: "The signup flow needs a clearer validation rule".into(),
            kind: kind.into(),
            evidence: json!([{"source":"spec", "detail":"The rule is unclear"}]),
            attempt_id: attempt.id,
            options: if matches!(kind, "direction" | "default-applied") {
                vec![json!({"value":"proceed", "label":"Proceed"})]
            } else {
                Vec::new()
            },
            default_applied: (kind == "default-applied").then(|| "proceed".into()),
            blocking: "informational".into(),
            audience: "member".into(),
            dedupe_key: format!(
                "scenario:{kind}:{}",
                crate::webhook::sha256_hex(format!("{kind}:scenario:{id}").as_bytes())
            ),
            affected_work_item_ids: Vec::new(),
            created_at: crate::domain::now(),
        };
        h.store.file_decision(&decision).await.unwrap().decision
    }

    #[tokio::test]
    async fn customer_factory_snapshots_attributes_answers_and_rate_limits_them() {
        let h = harness().await;
        let source = vec!["Hello <b>customer</b>".to_owned()];
        let translated = h
            .factory
            .translate_customer_strings(&source, "de")
            .await
            .unwrap();
        assert_eq!(translated.strings, source);
        assert_eq!(translated.language_tag, "en");
        assert!(translated.passthrough);
        let project = h.create_project(Some("Customer sheet")).await.unwrap();
        let decision = create_open_decision(&h, &project, "customer-question").await;
        let gate_decision = create_open_decision(&h, &project, "direction").await;
        sqlx::query("UPDATE work_items SET audience='customer' WHERE id=$1")
            .bind(decision.id)
            .execute(h.store.pool())
            .await
            .unwrap();
        let contact = h
            .factory
            .create_customer_contact(project.id, Some("Acme".into()), Some("en-US"))
            .await
            .unwrap();
        assert_eq!(contact.language_tag, "en-us");
        assert_eq!(
            h.factory
                .create_customer_contact(project.id, None, None)
                .await
                .unwrap()
                .language_tag,
            "en"
        );
        let member_decision = create_open_decision(&h, &project, "customer-question").await;
        assert!(matches!(
            h.factory
                .create_customer_sheet(project.id, contact.id, &[member_decision.id], None)
                .await,
            Err(Error::InvalidRequest(_))
        ));
        let (sheet, token) = h
            .factory
            .create_customer_sheet(project.id, contact.id, &[decision.id], None)
            .await
            .unwrap();
        let replacement = h
            .factory
            .replace_customer_sheet_link(project.id, sheet.id)
            .await
            .unwrap();
        assert!(h
            .factory
            .customer_sheet_for_link(token.as_str())
            .await
            .is_err());
        assert_eq!(sheet.decisions[0].question, decision.question);
        assert_eq!(
            h.factory
                .read_customer_sheet(project.id, sheet.id)
                .await
                .unwrap()
                .unwrap()
                .decisions[0]
                .question,
            decision.question
        );
        sqlx::query("UPDATE work_items SET question='Changed later' WHERE id=$1")
            .bind(decision.id)
            .execute(h.store.pool())
            .await
            .unwrap();
        let answer = h
            .factory
            .answer_customer_decision(replacement.as_str(), decision.id, "<customer>")
            .await
            .unwrap();
        let gate_state: String =
            sqlx::query_scalar("SELECT answer_state FROM work_items WHERE id=$1")
                .bind(gate_decision.id)
                .fetch_one(h.store.pool())
                .await
                .unwrap();
        assert_eq!(gate_state, "open");
        assert_eq!(answer.event.answer, "<customer>");
        assert_eq!(
            answer.event.action,
            crate::domain::DecisionAnswerAction::None
        );
        assert_eq!(
            answer.event.produced,
            vec![crate::domain::DecisionProducedReference::NoAction]
        );
        assert_eq!(
            answer.event.actor_context.as_ref().unwrap().contact_id,
            contact.id
        );
        assert_eq!(
            answer.event.actor_context.as_ref().unwrap().sheet_id,
            sheet.id
        );
        let digest = crate::customer::CustomerLinkService::digest(replacement.as_str());
        let requests: i32 = sqlx::query_scalar(
            "SELECT cardinality(request_times) FROM customer_sheet_links WHERE digest=$1",
        )
        .bind(&digest)
        .fetch_one(h.store.pool())
        .await
        .unwrap();
        assert_eq!(requests, 1);
        assert!(matches!(
            h.store
                .answer_customer_decision(&digest, decision.id, "again")
                .await,
            Err(Error::Conflict(_))
        ));
        sqlx::query("UPDATE customer_sheet_links SET request_times=array_fill($2::timestamptz, ARRAY[60]) WHERE digest=$1")
            .bind(&digest).bind(crate::domain::now()).execute(h.store.pool()).await.unwrap();
        assert!(matches!(
            h.store
                .answer_customer_decision(&digest, decision.id, "again")
                .await,
            Err(Error::RateLimited { retry_after }) if (1..=3600).contains(&retry_after)
        ));
    }

    #[tokio::test]
    async fn customer_csv_intake_files_gaps_and_keeps_only_the_summary() {
        let h = harness().await;
        let project = h.create_project(Some("Customer intake")).await.unwrap();
        let decision = create_open_decision(&h, &project, "customer-question").await;
        sqlx::query("UPDATE work_items SET audience='customer' WHERE id=$1")
            .bind(decision.id)
            .execute(h.store.pool())
            .await
            .unwrap();
        let contact = h
            .factory
            .create_customer_contact(project.id, None, None)
            .await
            .unwrap();
        let profile = h
            .factory
            .set_customer_intake_profile(project.id, vec!["name".into(), "email".into()])
            .await
            .unwrap();
        let (_, token) = h
            .factory
            .create_customer_sheet(project.id, contact.id, &[decision.id], Some(profile.id))
            .await
            .unwrap();
        assert!(matches!(
            h.factory
                .submit_customer_intake(token.as_str(), &[0xff])
                .await,
            Err(Error::InvalidRequest(_))
        ));
        let summaries: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM customer_intake_summaries WHERE project_id=$1",
        )
        .bind(project.id)
        .fetch_one(h.store.pool())
        .await
        .unwrap();
        assert_eq!(summaries, 0);

        let result = h
            .factory
            .submit_customer_intake(token.as_str(), b"Name\nAda\n")
            .await
            .unwrap();
        assert_eq!(result.submission.header, vec!["name"]);
        assert_eq!(result.submission.row_count, 1);
        assert_eq!(result.gaps.len(), 1);
        let question: String = sqlx::query_scalar(
            "SELECT question FROM work_items WHERE id=$1 AND kind='decision' AND audience='customer'",
        )
        .bind(result.gaps[0].decision_id)
        .fetch_one(h.store.pool())
        .await
        .unwrap();
        assert!(question.contains("email"));
        let evidence: serde_json::Value = sqlx::query_scalar(
            "SELECT evidence FROM decision_evidence WHERE decision_id=$1 ORDER BY seq LIMIT 1",
        )
        .bind(result.gaps[0].decision_id)
        .fetch_one(h.store.pool())
        .await
        .unwrap();
        assert_eq!(evidence["field"], "email");
    }

    #[tokio::test]
    async fn repeated_reconciliation_appends_evidence_to_one_open_conflict() {
        let h = harness().await;
        let project = h.create_project(Some("Reconciliation")).await.unwrap();
        let mut attempt = Attempt::new(&project, "reconcile spec");
        attempt.stage = Stage::Deployed;
        h.store.insert_attempt(attempt.clone()).await.unwrap();
        let spec_signals = [crate::domain::SpecSignal::RequiredFile {
            path: "privacy.html".into(),
        }];
        let implementation_signals = [crate::domain::ImplementationSignal::File {
            path: "index.html".into(),
        }];

        let first = h
            .factory
            .reconcile_signals(&attempt, &project, &spec_signals, &implementation_signals)
            .await
            .unwrap();
        let second = h
            .factory
            .reconcile_signals(&attempt, &project, &spec_signals, &implementation_signals)
            .await
            .unwrap();

        assert_eq!(first.len(), 1);
        assert!(first[0].created);
        assert_eq!(second.len(), 1);
        assert!(!second[0].created);
        assert_eq!(first[0].decision.id, second[0].decision.id);
        assert_eq!(first[0].decision.updated_at, second[0].decision.updated_at);
        let inbox = h
            .store
            .decision_inbox(project.org_id, "owner", false)
            .await
            .unwrap();
        let decision = &inbox.groups[0].decisions[0];
        assert_eq!(decision.kind, "spec-conflict");
        assert_eq!(decision.evidence.len(), 1);
    }

    #[test]
    fn required_file_marker_parser_skips_fences_and_normalizes_marker_lines() {
        let specification = "### Required files\nworkbench:required-file\tx # required\nworkbench:required-file ./pages/privacy.html # note\n```text\nworkbench:required-file hidden.html\n```\nworkbench:required-file ../bad.html\nworkbench:required-file /absolute.html\nworkbench:required-file\t\n";

        let (paths, rejected) = parse_required_file_markers(specification);

        assert_eq!(paths, ["x", "pages/privacy.html"]);
        assert_eq!(rejected, ["../bad.html", "/absolute.html", ""]);
    }

    #[tokio::test]
    async fn a_fixed_required_file_does_not_file_another_conflict() {
        let h = harness().await;
        let project = h
            .create_project(Some("Fixed reconciliation"))
            .await
            .unwrap();
        let mut first_attempt = Attempt::new(&project, "missing file");
        first_attempt.stage = Stage::Deployed;
        h.store.insert_attempt(first_attempt.clone()).await.unwrap();
        let spec = [SpecSignal::RequiredFile {
            path: "privacy.html".into(),
        }];
        let missing = [ImplementationSignal::File {
            path: "index.html".into(),
        }];
        let filed = h
            .factory
            .reconcile_signals(&first_attempt, &project, &spec, &missing)
            .await
            .unwrap();

        let mut fixed_attempt = Attempt::new(&project, "add required file");
        fixed_attempt.stage = Stage::Deployed;
        h.store.insert_attempt(fixed_attempt.clone()).await.unwrap();
        let fixed = [
            ImplementationSignal::File {
                path: "index.html".into(),
            },
            ImplementationSignal::File {
                path: "privacy.html".into(),
            },
        ];
        let result = h
            .factory
            .reconcile_signals(&fixed_attempt, &project, &spec, &fixed)
            .await
            .unwrap();

        assert!(filed[0].created);
        assert!(result.is_empty());
        let inbox = h
            .store
            .decision_inbox(project.org_id, "owner", false)
            .await
            .unwrap();
        assert_eq!(inbox.groups[0].decisions.len(), 1);
    }

    #[tokio::test]
    async fn answering_none_suppresses_a_still_missing_spec_conflict() {
        let h = harness().await;
        let project = h
            .create_project(Some("Accepted reconciliation"))
            .await
            .unwrap();
        let spec = [SpecSignal::RequiredFile {
            path: "privacy.html".into(),
        }];
        let implementation = [ImplementationSignal::File {
            path: "index.html".into(),
        }];
        let mut attempt = Attempt::new(&project, "missing file");
        attempt.stage = Stage::Deployed;
        h.store.insert_attempt(attempt.clone()).await.unwrap();
        let filed = h
            .factory
            .reconcile_signals(&attempt, &project, &spec, &implementation)
            .await
            .unwrap();
        h.factory
            .answer_decision(
                h.project_org_id,
                "owner",
                filed[0].decision.id,
                "Keep this requirement accepted",
                Some(crate::domain::DecisionAnswerAction::None),
                &[],
            )
            .await
            .unwrap();

        let mut later_attempt = Attempt::new(&project, "still missing file");
        later_attempt.stage = Stage::Deployed;
        h.store.insert_attempt(later_attempt.clone()).await.unwrap();
        let result = h
            .factory
            .reconcile_signals(&later_attempt, &project, &spec, &implementation)
            .await
            .unwrap();

        assert!(result.is_empty());
        let inbox = h
            .store
            .decision_inbox(project.org_id, "owner", false)
            .await
            .unwrap();
        assert!(inbox.groups.iter().all(|group| group.decisions.is_empty()));
    }

    #[tokio::test]
    async fn spec_change_allows_a_still_missing_conflict_to_be_filed_again() {
        let h = harness().await;
        let project = h
            .create_project(Some("Refile reconciliation"))
            .await
            .unwrap();
        let spec = [SpecSignal::RequiredFile {
            path: "privacy.html".into(),
        }];
        let implementation = [ImplementationSignal::File {
            path: "index.html".into(),
        }];
        let mut attempt = Attempt::new(&project, "missing file");
        attempt.stage = Stage::Deployed;
        h.store.insert_attempt(attempt.clone()).await.unwrap();
        let filed = h
            .factory
            .reconcile_signals(&attempt, &project, &spec, &implementation)
            .await
            .unwrap();
        h.factory
            .answer_decision(
                h.project_org_id,
                "owner",
                filed[0].decision.id,
                "Change the requirement",
                Some(crate::domain::DecisionAnswerAction::SpecChange),
                &[],
            )
            .await
            .unwrap();

        let mut later_attempt = Attempt::new(&project, "still missing file");
        later_attempt.stage = Stage::Deployed;
        h.store.insert_attempt(later_attempt.clone()).await.unwrap();
        let result = h
            .factory
            .reconcile_signals(&later_attempt, &project, &spec, &implementation)
            .await
            .unwrap();

        assert_eq!(result.len(), 1);
        assert!(result[0].created);
        assert_ne!(result[0].decision.id, filed[0].decision.id);
        let history = h
            .factory
            .decision_history(h.project_org_id, "owner", result[0].decision.id)
            .await
            .unwrap();
        assert_eq!(
            history.decision.previous_decision_id,
            Some(filed[0].decision.id)
        );
    }

    #[tokio::test]
    async fn successful_attempt_reconciles_required_files_from_its_spec() {
        let h = harness().await;
        let project = h
            .create_project(Some("Automatic reconciliation"))
            .await
            .unwrap();
        h.spec_writer
            .set_output("workbench:required-file privacy.html");
        h.agent.delete_spec_during_generation();
        let attempt = h
            .store
            .insert_attempt_with_revision(Attempt::new(&project, "generate the page"), "system")
            .await
            .unwrap();

        h.factory.run_attempt(attempt.id).await.unwrap();

        let stored = h.store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(stored.stage, Stage::Deployed);
        let inbox = h
            .store
            .decision_inbox(project.org_id, "owner", false)
            .await
            .unwrap();
        let decision = inbox
            .groups
            .iter()
            .flat_map(|group| &group.decisions)
            .find(|decision| decision.kind == "spec-conflict")
            .expect("the missing required file is filed after deployment");
        assert!(decision.evidence[0][0]["detail"]
            .as_str()
            .unwrap()
            .contains("workbench:required-file privacy.html"));
    }

    #[tokio::test]
    async fn answer_classification_creates_reviewable_work_or_clarification() {
        let h = harness().await;
        let project = h
            .create_project(Some("Answer classification"))
            .await
            .unwrap();
        for (kind, action, expected_action, title_prefix) in [
            (
                "spec-mismatch",
                Some(crate::domain::DecisionAnswerAction::SpecChange),
                crate::domain::DecisionAnswerAction::SpecChange,
                "Spec change:",
            ),
            (
                "spec-conflict",
                Some(crate::domain::DecisionAnswerAction::SpecChange),
                crate::domain::DecisionAnswerAction::SpecChange,
                "Spec change:",
            ),
            (
                "wording-drift",
                Some(crate::domain::DecisionAnswerAction::CodeFix),
                crate::domain::DecisionAnswerAction::CodeFix,
                "Code fix:",
            ),
            (
                "wording-drift",
                None,
                crate::domain::DecisionAnswerAction::Clarification,
                "Clarify:",
            ),
            (
                "default-applied",
                None,
                crate::domain::DecisionAnswerAction::Clarification,
                "Clarify:",
            ),
        ] {
            let decision = create_open_decision(&h, &project, kind).await;
            let attempts_before_answer = h.store.list_attempts(project.id).await.unwrap().len();
            let result = h
                .factory
                .answer_decision(
                    h.project_org_id,
                    "owner",
                    decision.id,
                    "Please resolve the ambiguity",
                    action,
                    &[],
                )
                .await
                .unwrap();
            assert_eq!(result.event.action, expected_action);
            assert_eq!(result.event.produced.len(), 1);
            let crate::domain::DecisionProducedReference::BoardItem { id } =
                result.event.produced[0]
            else {
                panic!("expected a board item reference");
            };
            let board = h.factory.board(project.id).await.unwrap();
            let item = board
                .stages
                .iter()
                .find_map(|column| column.items.iter().find(|item| item.item.id == id))
                .expect("propagated item is on the board");
            assert!(item.item.title.starts_with(title_prefix));
            assert!(
                !board
                    .stages
                    .iter()
                    .find(|column| column.items.iter().any(|item| item.item.id == id))
                    .unwrap()
                    .stage
                    .auto_start
            );
            assert!(item
                .item
                .description
                .contains(&format!("Source decision: {}", decision.id)));
            assert!(item
                .item
                .description
                .contains(&format!("Answer event: {}", result.event.id)));
            assert!(item.latest_attempt.is_none());
            assert_eq!(
                h.store.list_attempts(project.id).await.unwrap().len(),
                attempts_before_answer
            );
            let history = h
                .factory
                .decision_history(h.project_org_id, "owner", decision.id)
                .await
                .unwrap();
            assert_eq!(history.events[0].produced, result.event.produced);
        }

        let decision = create_open_decision(&h, &project, "wording-drift").await;
        let supplied = vec![crate::domain::DecisionWorkItemDraft {
            title: "Review custom correction".into(),
            description: "Use the member's specific correction.".into(),
        }];
        let result = h
            .factory
            .answer_decision(
                h.project_org_id,
                "owner",
                decision.id,
                "Please make this correction",
                Some(crate::domain::DecisionAnswerAction::CodeFix),
                &supplied,
            )
            .await
            .unwrap();
        assert_eq!(
            result.event.normalized_input,
            json!({"action":"code_fix", "work_items":supplied})
        );
    }

    #[tokio::test]
    async fn factory_accepts_typed_discovery_batch_for_product_decisions() {
        let h = harness().await;
        let project = h.create_project(Some("Discovery answer")).await.unwrap();
        let decision = create_open_decision(&h, &project, "spec-mismatch").await;
        let persona_id = Uuid::new_v4();
        let operations = [crate::store::DiscoveryBatchOperation::CreatePersona(
            crate::domain::Persona {
                id: persona_id,
                org_id: h.project_org_id,
                name: "Customer".into(),
                role: "Uses the product".into(),
                goals: vec![],
                pains: vec![],
                constraints: vec![],
                version: 1,
                origin: crate::domain::Origin::Human,
                created_by: "untrusted".into(),
                updated_by: "untrusted".into(),
                created_at: crate::domain::now(),
                updated_at: crate::domain::now(),
                archived_at: None,
            },
        )];

        let result = h
            .factory
            .answer_decision_with_discovery_operations(
                h.project_org_id,
                "owner",
                decision.id,
                "Record the customer persona",
                Some(crate::domain::DecisionAnswerAction::DiscoveryBatch),
                &[],
                &operations,
            )
            .await
            .unwrap();

        let mut retry_persona = match &operations[0] {
            crate::store::DiscoveryBatchOperation::CreatePersona(persona) => persona.clone(),
            _ => unreachable!(),
        };
        retry_persona.id = Uuid::new_v4();
        retry_persona.origin = crate::domain::Origin::Assistant;
        retry_persona.created_by = "another-untrusted-value".into();
        retry_persona.updated_by = "another-untrusted-value".into();
        retry_persona.created_at += chrono::Duration::days(1);
        retry_persona.updated_at += chrono::Duration::days(1);
        let retry = h
            .factory
            .answer_decision_with_discovery_operations(
                h.project_org_id,
                "owner",
                decision.id,
                "Record the customer persona",
                Some(crate::domain::DecisionAnswerAction::DiscoveryBatch),
                &[],
                &[crate::store::DiscoveryBatchOperation::CreatePersona(
                    retry_persona,
                )],
            )
            .await
            .unwrap();
        assert_eq!(retry.event.id, result.event.id);
        let crate::domain::DecisionProducedReference::DiscoveryEntity {
            id: produced_persona_id,
            ..
        } = &result.event.produced[0]
        else {
            panic!("expected persona output")
        };
        assert_eq!(result.event.subject, "owner");
        assert_eq!(
            result.event.action,
            crate::domain::DecisionAnswerAction::DiscoveryBatch
        );
        assert_eq!(
            result.event.produced,
            [crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Persona,
                id: *produced_persona_id,
            }]
        );
        assert_ne!(*produced_persona_id, persona_id);
        let persona = h
            .store
            .get_persona(h.project_org_id, *produced_persona_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(persona.created_by, "owner");
        assert_eq!(persona.updated_by, "owner");
        assert_eq!(persona.origin, crate::domain::Origin::Human);
    }

    #[tokio::test]
    async fn answer_classification_rejects_direction_propagation_before_answer_write() {
        let h = harness().await;
        let project = h.create_project(Some("Direction decision")).await.unwrap();
        let decision = create_open_decision(&h, &project, "direction").await;
        let error = h
            .factory
            .answer_decision(
                h.project_org_id,
                "owner",
                decision.id,
                "Change the code",
                Some(crate::domain::DecisionAnswerAction::CodeFix),
                &[],
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
        let history = h
            .factory
            .decision_history(h.project_org_id, "owner", decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "open");
        assert!(history.events.is_empty());

        let result = h
            .factory
            .answer_decision(h.project_org_id, "owner", decision.id, "proceed", None, &[])
            .await
            .unwrap();
        assert_eq!(
            result.event.action,
            crate::domain::DecisionAnswerAction::None
        );
        assert_eq!(
            result.event.produced,
            [crate::domain::DecisionProducedReference::NoAction]
        );
    }

    #[tokio::test]
    async fn invalid_answer_actions_do_not_write_and_early_invalid_inputs_do_not_read() {
        let decision_kind_calls = Arc::new(AtomicUsize::new(0));
        let decision_answer_calls = Arc::new(AtomicUsize::new(0));
        let store_kind_calls = Arc::clone(&decision_kind_calls);
        let store_answer_calls = Arc::clone(&decision_answer_calls);
        let h = harness_with_store(move |store| {
            Arc::new(NoWakeupStore {
                inner: store,
                answer_after_open: None,
                decision_kind_calls: Some(store_kind_calls),
                decision_answer_calls: Some(store_answer_calls),
            })
        })
        .await;
        let project = h.create_project(Some("Invalid actions")).await.unwrap();
        let custom = [crate::domain::DecisionWorkItemDraft {
            title: "Custom item".into(),
            description: "Custom description".into(),
        }];
        let cases = [
            (
                "direction",
                Some(crate::domain::DecisionAnswerAction::CodeFix),
                false,
            ),
            (
                "default-applied",
                Some(crate::domain::DecisionAnswerAction::SpecChange),
                false,
            ),
            (
                "wording-drift",
                Some(crate::domain::DecisionAnswerAction::DiscoveryBatch),
                false,
            ),
            (
                "wording-drift",
                Some(crate::domain::DecisionAnswerAction::Clarification),
                false,
            ),
            (
                "wording-drift",
                Some(crate::domain::DecisionAnswerAction::SpecChange),
                true,
            ),
        ];
        for (kind, action, custom_items) in cases {
            let decision = create_open_decision(&h, &project, kind).await;
            let reads_before = decision_kind_calls.load(Ordering::SeqCst);
            let writes_before = decision_answer_calls.load(Ordering::SeqCst);
            let supplied_items = if custom_items { &custom[..] } else { &[] };
            let error = h
                .factory
                .answer_decision(
                    h.project_org_id,
                    "owner",
                    decision.id,
                    "Answer",
                    action,
                    supplied_items,
                )
                .await
                .unwrap_err();
            assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
            let expected_reads = if matches!(kind, "direction" | "default-applied") {
                1
            } else {
                0
            };
            assert_eq!(
                decision_kind_calls.load(Ordering::SeqCst) - reads_before,
                expected_reads
            );
            assert_eq!(decision_answer_calls.load(Ordering::SeqCst), writes_before);
            let history = h
                .store
                .decision_history(h.project_org_id, "owner", decision.id)
                .await
                .unwrap();
            assert_eq!(history.decision.answer_state, "open");
            assert!(history.events.is_empty());
        }
    }

    #[tokio::test]
    async fn default_applied_single_none_matches_bulk_no_action() {
        let h = harness().await;
        let project = h.create_project(Some("No action answers")).await.unwrap();
        let single = create_open_decision(&h, &project, "default-applied").await;
        let bulk = create_open_decision(&h, &project, "default-applied").await;

        let single_result = h
            .factory
            .answer_decision(
                h.project_org_id,
                "owner",
                single.id,
                "No change needed",
                Some(crate::domain::DecisionAnswerAction::None),
                &[],
            )
            .await
            .unwrap();
        let bulk_result = h
            .factory
            .answer_decisions(h.project_org_id, "owner", &[bulk.id], "default-applied")
            .await
            .unwrap();

        assert_eq!(single_result.event.action, bulk_result[0].action);
        assert_eq!(single_result.event.produced, bulk_result[0].produced);
        assert_eq!(
            single_result.event.action,
            crate::domain::DecisionAnswerAction::None
        );
        assert_eq!(
            single_result.event.produced,
            [crate::domain::DecisionProducedReference::NoAction]
        );
    }

    async fn wait_terminal(store: &dyn Store, id: AttemptId) -> Attempt {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let attempt = store.get_attempt(id).await.unwrap().unwrap();
                if attempt.stage.is_terminal() {
                    return attempt;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("attempt did not reach a terminal stage")
    }

    async fn wait_stage(store: &dyn Store, id: AttemptId, stage: Stage) -> Attempt {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let attempt = store.get_attempt(id).await.unwrap().unwrap();
                if attempt.stage == stage {
                    return attempt;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("attempt {id} did not reach {stage:?}"))
    }

    async fn enable_gates(h: &Harness, gates: &[WorkflowGate]) {
        let enabled = crate::domain::GateSetting {
            enabled: true,
            locked: false,
        };
        let mut patch = crate::domain::WorkflowPolicyPatch::default();
        for gate in gates {
            match gate {
                WorkflowGate::Spec => patch.spec = Some(enabled),
                WorkflowGate::Preview => patch.preview = Some(enabled),
                WorkflowGate::OperatorReview => patch.operator_review = Some(enabled),
                WorkflowGate::Promote => patch.promote = Some(enabled),
            }
        }
        h.store
            .patch_workflow_policy(h.project_org_id, "owner", patch)
            .await
            .unwrap();
    }

    async fn gate_decision(h: &Harness, stage: Stage) -> crate::store::DecisionInboxItem {
        let project_id = h
            .store
            .list_projects_for_org(h.project_org_id)
            .await
            .unwrap()[0]
            .id;
        let attempt = h.store.list_attempts(project_id).await.unwrap();
        let attempt_id = attempt
            .iter()
            .find(|attempt| attempt.stage == stage)
            .map(|attempt| attempt.id)
            .unwrap();
        let inbox = h
            .factory
            .decision_inbox(h.project_org_id, "owner", false)
            .await
            .unwrap();
        inbox
            .groups
            .into_iter()
            .flat_map(|group| group.decisions)
            .find(|decision| decision.source_attempt_ids.contains(&attempt_id))
            .unwrap()
    }

    async fn wait_workers_idle(factory: &Factory) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while factory.in_flight() > 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("workers did not retire");
    }

    #[tokio::test]
    async fn built_in_skills_need_no_event_store() {
        let h = harness().await;
        let skills = h.factory.list_skills().await.unwrap();
        assert_eq!(skills.len(), 6);
        assert_eq!(skills[0].name, "workbench-factory");
        assert!(skills.iter().all(|skill| skill.builtin));

        let skill = h.factory.get_skill("changing-code").await.unwrap();
        assert!(skill.builtin);
        assert!(matches!(
            h.factory.get_skill("rust").await,
            Err(Error::SkillNotFound(name)) if name == "rust"
        ));
    }

    #[tokio::test]
    async fn built_in_skills_are_read_only() {
        let h = harness().await;
        let created = h
            .factory
            .create_skill(Skill::new("shipping-attempts", "Mine", "Body."))
            .await;
        assert!(matches!(created, Err(Error::Conflict(_))), "{created:?}");
        let updated = h
            .factory
            .update_skill(
                "shipping-attempts",
                SkillPatch {
                    description: Some("Mine".to_string()),
                    body: None,
                },
            )
            .await;
        assert!(matches!(updated, Err(Error::Conflict(_))), "{updated:?}");
        let deleted = h.factory.delete_skill("shipping-attempts").await;
        assert!(matches!(deleted, Err(Error::Conflict(_))), "{deleted:?}");
    }

    #[tokio::test]
    async fn built_in_skill_files_are_readable_without_an_event_store() {
        let h = harness().await;
        let entry = h
            .factory
            .read_skill_file("changing-code", "./SKILL.md")
            .await
            .unwrap();
        assert_eq!(entry.path, "SKILL.md");
        assert_eq!(entry.media_type, "text/markdown");
        assert!(entry.text.starts_with("---\nname: changing-code\n"));

        let tools = h
            .factory
            .read_skill_file("workbench-factory", "references/tools.md")
            .await
            .unwrap();
        assert!(tools.text.contains("`create_project`"));
        assert!(tools.text.contains("`read_skill_file`"));
    }

    #[tokio::test]
    async fn skill_file_paths_are_validated_and_looked_up() {
        let h = harness().await;
        for path in ["../workbench-factory/SKILL.md", "/etc/passwd"] {
            let err = h.factory.read_skill_file("changing-code", path).await;
            assert!(
                matches!(err, Err(Error::InvalidRequest(_))),
                "{path}: {err:?}"
            );
        }
        let err = h
            .factory
            .read_skill_file("changing-code", "missing.md")
            .await;
        assert!(
            matches!(err, Err(Error::SkillFileNotFound { .. })),
            "{err:?}"
        );
        let err = h.factory.read_skill_file("rust", "SKILL.md").await;
        assert!(matches!(err, Err(Error::SkillNotFound(_))), "{err:?}");
    }

    #[tokio::test]
    async fn agents_cannot_use_built_in_skills() {
        let h = harness().await;
        let agent = AgentDefinition::new(
            "reviewer",
            "Reviews",
            "Review the change.",
            vec!["read_file".to_string()],
            vec!["changing-code".to_string()],
            None,
        );
        let created = h.factory.create_agent(agent).await;
        assert!(
            matches!(created, Err(Error::InvalidRequest(_))),
            "{created:?}"
        );
    }

    #[tokio::test]
    async fn create_project_allocates_a_slug_and_provisions() {
        let h = harness().await;
        let project = h.create_project(Some("Coffee Shop")).await.unwrap();
        assert_eq!(project.slug, "coffee-shop");
        assert_eq!(project.name, "Coffee Shop");
        assert_eq!(project.url, "/apps/test-org/coffee-shop/");
        assert_eq!(project.repository_origin, RepositoryOrigin::Managed);
        assert_eq!(
            h.repository.provisioned(),
            vec!["test-org-coffee-shop".to_string()]
        );
        assert!(h.repository.provisioned_url().starts_with("file://"));
        assert_eq!(h.factory.list_projects().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn same_project_slug_in_two_orgs_gets_distinct_repository_names() {
        let h = harness().await;
        let first = h
            .factory
            .create_org(Some("Acme"), "owner", "owner")
            .await
            .unwrap();
        let second = h
            .factory
            .create_org(Some("Beta"), "owner", "owner")
            .await
            .unwrap();

        let a = h
            .factory
            .create_project(first.id, "owner", Some("notes"))
            .await
            .unwrap();
        let b = h
            .factory
            .create_project(second.id, "owner", Some("notes"))
            .await
            .unwrap();

        assert_eq!(a.slug, "notes");
        assert_eq!(b.slug, "notes");
        assert_eq!(a.url, "/apps/acme/notes/");
        assert_eq!(b.url, "/apps/beta/notes/");
        assert_eq!(
            h.factory
                .get_project_by_org_and_slug("acme", "notes")
                .await
                .unwrap()
                .unwrap()
                .id,
            a.id
        );
        assert_eq!(
            h.factory
                .get_project_by_org_and_slug("beta", "notes")
                .await
                .unwrap()
                .unwrap()
                .id,
            b.id
        );
        assert_ne!(a.repository_url, b.repository_url);
        assert_eq!(
            h.repository.provisioned(),
            vec!["acme-notes".to_string(), "beta-notes".to_string()]
        );
    }

    #[tokio::test]
    async fn colliding_repository_names_fail_without_an_orphan_or_rollback_delete() {
        let h = harness().await;
        let hyphenated_org = h
            .factory
            .create_org(Some("A B"), "owner", "owner")
            .await
            .unwrap();
        let short_org = h
            .factory
            .create_org(Some("A"), "owner", "owner")
            .await
            .unwrap();
        let first = h
            .factory
            .create_project(hyphenated_org.id, "owner", Some("C"))
            .await
            .unwrap();

        let error = h
            .factory
            .create_project(short_org.id, "owner", Some("B C"))
            .await
            .unwrap_err();

        assert!(matches!(error, Error::Repository(_)), "{error:?}");
        let projects = h.factory.list_projects().await.unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].id, first.id);
        assert_eq!(h.repository.provisioned(), vec!["a-b-c".to_string()]);
        assert!(h.repository.removed().is_empty());
    }

    #[tokio::test]
    async fn attaching_a_repository_skips_provisioning() {
        let h = harness().await;
        let project = h
            .create_project_from_repository(Some("Workbench"), "file:///repos/workbench.git")
            .await
            .unwrap();

        assert_eq!(project.slug, "workbench");
        assert_eq!(project.repository_origin, RepositoryOrigin::Attached);
        assert_eq!(project.repository_url, "file:///repos/workbench.git");
        assert!(h.repository.provisioned().is_empty());
        assert_eq!(
            h.repository.attached(),
            vec!["file:///repos/workbench.git".to_string()]
        );
        assert!(h.repository.removed().is_empty());
    }

    #[tokio::test]
    async fn attaching_the_same_repository_twice_conflicts() {
        let h = harness().await;
        h.create_project_from_repository(Some("Workbench"), "file:///repos/workbench.git")
            .await
            .unwrap();

        let err = h
            .create_project_from_repository(Some("Again"), "file:///repos/workbench.git")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Conflict(_)), "{err:?}");
        assert_eq!(h.factory.list_projects().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_invalid_attachment_creates_no_project() {
        let h = harness().await;
        let err = h
            .create_project_from_repository(Some("Workbench"), "https://example.com/repo.git")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err:?}");
        assert!(h.factory.list_projects().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failed_insert_does_not_delete_an_attached_repository() {
        let h = harness_with_store(|store| {
            Arc::new(InsertFailingStore {
                inner: store,
                message: "insert rejected".into(),
            })
        })
        .await;

        let err = h
            .create_project_from_repository(Some("Workbench"), "file:///repos/workbench.git")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Store(_)), "{err:?}");
        assert!(h.repository.removed().is_empty());
    }

    #[tokio::test]
    async fn opening_a_workspace_checks_out_the_thread_project() {
        let h = harness().await;
        let project = h.create_project(Some("Workbench")).await.unwrap();
        let thread = h
            .store
            .create_thread("Work", Some(project.id))
            .await
            .unwrap();

        let workspace = h.factory.open_workspace(thread.id).await.unwrap();
        assert_eq!(workspace.thread_id, thread.id);
        assert_eq!(workspace.project_id, project.id);
        assert_eq!(workspace.base_sha, "fake-base-commit");
        assert_eq!(workspace.status, CodeWorkspaceStatus::Open);
        assert!(h.factory.paths().workspace_dir(workspace.id).exists());

        let again = h.factory.open_workspace(thread.id).await.unwrap();
        assert_eq!(again.id, workspace.id);
    }

    #[tokio::test]
    async fn an_unscoped_thread_cannot_open_a_workspace() {
        let h = harness().await;
        let thread = h.store.create_thread("Loose", None).await.unwrap();
        let err = h.factory.open_workspace(thread.id).await.unwrap_err();
        assert!(matches!(err, Error::Conflict(_)), "{err:?}");
    }

    #[tokio::test]
    async fn workspace_files_are_edited_and_closed() {
        let h = harness().await;
        let project = h.create_project(Some("Workbench")).await.unwrap();
        let thread = h
            .store
            .create_thread("Work", Some(project.id))
            .await
            .unwrap();
        let workspace = h.factory.open_workspace(thread.id).await.unwrap();

        let written = h
            .factory
            .write_workspace_file(workspace.id, "src/main.rs", "fn main() {}\n")
            .await
            .unwrap();
        assert_eq!(written.bytes, 13);

        let listing = h
            .factory
            .list_workspace_files(workspace.id, "")
            .await
            .unwrap();
        assert!(listing
            .entries
            .iter()
            .any(|entry| entry.path == "src/main.rs"));

        let file = h
            .factory
            .read_workspace_file(workspace.id, "src/main.rs")
            .await
            .unwrap();
        assert_eq!(file.content, "fn main() {}\n");

        let diff = h.factory.workspace_diff(workspace.id).await.unwrap();
        assert!(diff.diff.is_empty());
        assert!(!diff.truncated);

        let result = h
            .factory
            .run_workspace_check(workspace.id, "fmt")
            .await
            .unwrap();
        assert_eq!(result.exit_code, 0);
        let err = h
            .factory
            .run_workspace_check(workspace.id, "shell")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err:?}");

        h.factory.close_workspace(workspace.id).await.unwrap();
        assert!(!h.factory.paths().workspace_dir(workspace.id).exists());
        let err = h
            .factory
            .read_workspace_file(workspace.id, "src/main.rs")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Conflict(_)), "{err:?}");
    }

    #[tokio::test]
    async fn publishing_commits_a_branch_and_opens_one_pull_request() {
        let h = harness().await;
        let project = h.create_project(Some("Workbench")).await.unwrap();
        let thread = h
            .store
            .create_thread("Work", Some(project.id))
            .await
            .unwrap();
        let workspace = h.factory.open_workspace(thread.id).await.unwrap();
        h.repository.set_changes(true);

        let published = h
            .factory
            .publish_workspace(workspace.id, "Change things", "Body")
            .await
            .unwrap();
        assert!(published.branch.starts_with("workbench/ws-"));
        assert_eq!(
            published.pull_request_url,
            "https://forge.test/cedricziel/workbench/pulls/1"
        );
        assert_eq!(
            h.repository.published_branches(),
            vec![published.branch.clone()]
        );
        let requests = h.pull_requests.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].title, "Change things");
        assert_eq!(requests[0].base, "main");

        let stored = h.store.get_workspace(workspace.id).await.unwrap().unwrap();
        assert_eq!(stored.branch.as_deref(), Some(published.branch.as_str()));
        assert_eq!(
            stored.pull_request_url.as_deref(),
            Some(published.pull_request_url.as_str())
        );

        h.repository.set_changes(true);
        let again = h
            .factory
            .publish_workspace(workspace.id, "Change more", "")
            .await
            .unwrap();
        assert_eq!(again.pull_request_url, published.pull_request_url);
        assert_eq!(h.pull_requests.requests().len(), 1);
    }

    #[tokio::test]
    async fn publishing_an_unchanged_workspace_is_refused() {
        let h = harness().await;
        let project = h.create_project(Some("Workbench")).await.unwrap();
        let thread = h
            .store
            .create_thread("Work", Some(project.id))
            .await
            .unwrap();
        let workspace = h.factory.open_workspace(thread.id).await.unwrap();

        let err = h
            .factory
            .publish_workspace(workspace.id, "Nothing", "")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err:?}");
        assert!(h.repository.published_branches().is_empty());
        assert!(h.pull_requests.requests().is_empty());
    }

    #[tokio::test]
    async fn publishing_without_a_forge_pushes_nothing() {
        let h = harness_without_pull_requests().await;
        let project = h.create_project(Some("Workbench")).await.unwrap();
        let thread = h
            .store
            .create_thread("Work", Some(project.id))
            .await
            .unwrap();
        let workspace = h.factory.open_workspace(thread.id).await.unwrap();
        h.repository.set_changes(true);

        let err = h
            .factory
            .publish_workspace(workspace.id, "Change", "")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err:?}");
        assert!(h.repository.published_branches().is_empty());
    }

    #[tokio::test]
    async fn a_missing_checkout_is_recreated() {
        let h = harness().await;
        let project = h.create_project(Some("Workbench")).await.unwrap();
        let thread = h
            .store
            .create_thread("Work", Some(project.id))
            .await
            .unwrap();
        let workspace = h.factory.open_workspace(thread.id).await.unwrap();
        let dir = h.factory.paths().workspace_dir(workspace.id);
        tokio::fs::remove_dir_all(&dir).await.unwrap();

        let listing = h
            .factory
            .list_workspace_files(workspace.id, "")
            .await
            .unwrap();
        assert!(listing.entries.is_empty());
        assert!(dir.exists());
    }

    #[tokio::test]
    async fn create_project_defaults_the_slug_to_project() {
        let h = harness().await;
        let first = h.create_project(None).await.unwrap();
        assert_eq!(first.slug, "project");
        assert_eq!(first.name, "project");

        let second = h.create_project(Some("   ")).await.unwrap();
        assert_eq!(second.slug, "project-2");
        assert_eq!(second.url, "/apps/test-org/project-2/");
    }

    #[tokio::test]
    async fn duplicate_names_get_numeric_suffixes() {
        let h = harness().await;
        let first = h.create_project(Some("notes")).await.unwrap();
        let second = h.create_project(Some("notes")).await.unwrap();
        assert_eq!(first.slug, "notes");
        assert_eq!(second.slug, "notes-2");
        assert_ne!(first.id, second.id);
    }

    #[tokio::test]
    async fn attempt_checkout_scope_and_repository_publication_remain_factory_owned() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.agent.set_app_spec_source(
            "version = 1\nkind = \"web\"\nport = 3000\n\n[health_check]\nkind = \"http\"\npath = \"/ready\"\n\n[resources.limits]\ncpu_millis = 2000\n",
        );
        let queued = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let finished = wait_terminal(h.store.as_ref(), queued.id).await;

        assert_eq!(finished.stage, Stage::Deployed);
        assert_eq!(
            h.agent.scopes(),
            [crate::AttemptScope {
                attempt_id: queued.id,
                project_id: project.id,
                org_id: project.org_id,
            }]
        );
        assert_eq!(h.agent.commits_at_generate(), [1]);
        assert_eq!(h.repository.commits(), 2);
        assert_eq!(h.builder.calls(), 1);
        let image = h.builder.images().pop().unwrap();
        assert_eq!(image.digest.as_str(), format!("sha256:{}", "a".repeat(64)));
        assert_eq!(image.app_spec.kind, crate::RuntimeKind::Web);
        assert_eq!(image.app_spec.port, 3000);
        assert_eq!(image.app_spec.health_check.path.as_deref(), Some("/ready"));
        assert_eq!(image.app_spec.resources.limits.cpu_millis, 2_000);
        assert_eq!(h.deployer.images(), [image]);
    }

    #[tokio::test]
    async fn app_spec_is_the_runtime_contract_without_an_app_json_manifest() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let queued = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let finished = wait_terminal(h.store.as_ref(), queued.id).await;

        assert_eq!(finished.stage, Stage::Deployed);
        assert_eq!(h.repository.commits(), 2);
        assert_eq!(h.builder.calls(), 1);
        assert_eq!(
            h.builder.images()[0].app_spec.kind,
            crate::RuntimeKind::Static
        );
    }

    #[tokio::test]
    async fn invalid_app_spec_fails_before_build_or_deployment() {
        let h = harness().await;
        let project = h.create_project(Some("invalid app spec")).await.unwrap();
        for (source, reason) in [
            (
                "version = 1\nkind = \"web\"\nport = 8080\nextra = true\n\n[health_check]\nkind = \"http\"\npath = \"/\"\n",
                "extra",
            ),
            (
                "version = 1\nkind = \"web\"\nport = 8080\n\n[health_check]\nkind = \"http\"\npath = \"/../secret\"\n",
                "safe absolute path",
            ),
            (
                "version = 1\nkind = \"web\"\nport = 1023\n\n[health_check]\nkind = \"http\"\npath = \"/\"\n",
                "port must be between 1024 and 65535",
            ),
            (
                "version = 1\nkind = \"web\"\nport = 8080\n\n[health_check]\nkind = \"http\"\npath = \"/\"\n\n[[env]]\nname = \"TOKEN\"\ntype = \"string\"\n\n[[env]]\nname = \"TOKEN\"\ntype = \"string\"\n",
                "duplicate environment variable `TOKEN`",
            ),
            (
                "version = 1\nkind = \"web\"\nport = 8080\n\n[health_check]\nkind = \"http\"\npath = \"/\"\n\n[resources.limits]\ncpu_millis = 4001\n",
                "CPU limit exceeds hard cap of 4000",
            ),
        ] {
            h.agent.set_app_spec_source(source);
            let queued = h
                .factory
                .submit_attempt(project.id, "generate an app")
                .await
                .unwrap();
            let finished = wait_terminal(h.store.as_ref(), queued.id).await;
            assert_eq!(finished.stage, Stage::Failed);
            assert!(
                finished.error.as_deref().unwrap_or_default().contains(reason),
                "expected `{reason}` in {:?}",
                finished.error
            );
        }
        assert_eq!(h.builder.calls(), 0);
        assert!(h.deployer.staged().is_empty());
    }

    #[tokio::test]
    async fn failed_insert_rolls_back_the_repository() {
        let h = harness_with_store(|store| {
            Arc::new(InsertFailingStore {
                inner: store,
                message: "injected insert failure".into(),
            })
        })
        .await;
        let err = h.create_project(Some("notes")).await.unwrap_err();
        assert!(matches!(err, Error::Store(_)), "{err:?}");
        assert_eq!(h.repository.removed(), vec!["test-org-notes".to_string()]);
        assert!(h.factory.list_projects().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn provisioning_failure_records_no_project() {
        let h = harness().await;
        h.repository.fail_provision();
        let err = h.create_project(Some("notes")).await.unwrap_err();
        assert!(matches!(err, Error::Repository(_)), "{err:?}");
        assert!(h.factory.list_projects().await.unwrap().is_empty());
        assert!(h.repository.removed().is_empty());
    }

    #[tokio::test]
    async fn push_failure_fails_the_attempt_without_deploying() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.repository.fail_push();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Failed);
        assert!(attempt.deployment.is_none());
        assert!(attempt.error.as_deref().unwrap().contains("push"));
        assert_eq!(h.builder.calls(), 0);
        assert!(h.deployer.staged().is_empty());
    }

    #[tokio::test]
    async fn attempt_files_valid_agent_decisions_after_receiving_the_contract() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.agent.set_result(AgentResult {
            decisions: vec![crate::domain::AgentDecision {
                kind: DecisionKind::Direction,
                question: "Which route should the app use?".into(),
                evidence: vec![crate::domain::DecisionEvidence {
                    source: "agent observation".into(),
                    detail: "The request names two possible routes.".into(),
                    location: None,
                }],
                options: vec![DecisionOption {
                    value: "map".into(),
                    label: "Map".into(),
                }],
                default_applied: None,
                blocking: crate::domain::DecisionBlockingLevel::BlocksWork,
                audience: DecisionAudience::Member,
                scenario_id: Some("route-choice".into()),
                discovery_record_id: None,
                affected_work_item_ids: Vec::new(),
            }],
            spec_mismatches: vec![crate::domain::SpecMismatch {
                question: "Does the generated route match the spec?".into(),
                evidence: vec![crate::domain::DecisionEvidence {
                    source: "SPEC.md".into(),
                    detail: "The implementation uses a different route.".into(),
                    location: Some("Routes".into()),
                }],
                blocking: crate::domain::DecisionBlockingLevel::Informational,
                audience: DecisionAudience::Member,
                scenario_id: None,
                discovery_record_id: Some("route-requirement".into()),
                affected_work_item_ids: Vec::new(),
            }],
        });
        let attempt = h
            .factory
            .submit_attempt(project.id, "build a map app")
            .await
            .unwrap();
        assert_eq!(
            wait_terminal(h.store.as_ref(), attempt.id).await.stage,
            Stage::Deployed
        );
        assert!(h.agent.result_contracts()[0].contains("`decisions` and `spec_mismatches`"));

        let board = h.store.board(project.id).await.unwrap();
        let decisions: Vec<_> = board
            .stages
            .iter()
            .flat_map(|stage| &stage.items)
            .filter_map(|item| item.item.decision.as_ref())
            .collect();
        assert_eq!(decisions.len(), 2);
        assert!(decisions
            .iter()
            .any(|decision| decision.kind == "direction"));
        assert!(decisions
            .iter()
            .any(|decision| decision.kind == "spec-mismatch"));
        let persisted = h.store.get_attempt(attempt.id).await.unwrap().unwrap();
        let persisted_result = persisted.agent_result.unwrap();
        assert_eq!(persisted_result.decisions.len(), 1);
        assert_eq!(persisted_result.spec_mismatches.len(), 1);
    }

    #[tokio::test]
    async fn malformed_agent_decision_is_logged_without_failing_or_filing() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.agent.set_result(AgentResult {
            decisions: vec![crate::domain::AgentDecision {
                kind: DecisionKind::Direction,
                question: "Which route should the app use?".into(),
                evidence: vec![crate::domain::DecisionEvidence {
                    source: "request".into(),
                    detail: "The request names two routes.".into(),
                    location: None,
                }],
                options: Vec::new(),
                default_applied: None,
                blocking: crate::domain::DecisionBlockingLevel::BlocksWork,
                audience: DecisionAudience::Member,
                scenario_id: Some("route-choice".into()),
                discovery_record_id: None,
                affected_work_item_ids: Vec::new(),
            }],
            spec_mismatches: Vec::new(),
        });

        let submitted = h
            .factory
            .submit_attempt(project.id, "build a map app")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;
        assert_eq!(attempt.stage, Stage::Deployed);
        assert!(attempt
            .logs
            .iter()
            .any(|line| line.message.contains("decisions[0]:")));
        assert_eq!(
            attempt.agent_result.unwrap().decisions.len(),
            1,
            "the original structured result stays on the attempt"
        );
        let board = h.store.board(project.id).await.unwrap();
        assert!(board
            .stages
            .iter()
            .flat_map(|stage| &stage.items)
            .all(|item| item.item.decision.is_none()));
    }

    #[tokio::test]
    async fn filed_agent_decisions_survive_a_later_build_failure() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.agent.set_result(AgentResult {
            decisions: vec![crate::domain::AgentDecision {
                kind: DecisionKind::Direction,
                question: "Which route should the app use?".into(),
                evidence: vec![crate::domain::DecisionEvidence {
                    source: "request".into(),
                    detail: "The request names two routes.".into(),
                    location: None,
                }],
                options: vec![DecisionOption {
                    value: "map".into(),
                    label: "Map".into(),
                }],
                default_applied: None,
                blocking: crate::domain::DecisionBlockingLevel::BlocksWork,
                audience: DecisionAudience::Member,
                scenario_id: Some("route-choice".into()),
                discovery_record_id: None,
                affected_work_item_ids: Vec::new(),
            }],
            spec_mismatches: Vec::new(),
        });
        h.builder.fail();

        let submitted = h
            .factory
            .submit_attempt(project.id, "build a map app")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;
        assert_eq!(attempt.stage, Stage::Failed);
        assert_eq!(attempt.agent_result.unwrap().decisions.len(), 1);
        let board = h.store.board(project.id).await.unwrap();
        assert_eq!(
            board
                .stages
                .iter()
                .flat_map(|stage| &stage.items)
                .filter(|item| item.item.decision.is_some())
                .count(),
            1
        );
    }

    #[test]
    fn agent_result_rejects_answer_fields() {
        let result = r#"{"decisions":[{"kind":"direction","question":"Choose","evidence":[{"source":"request","detail":"Two choices."}],"options":[{"value":"a","label":"A"}],"blocking":"blocks-work","audience":"member","answer":"a"}],"spec_mismatches":[]}"#;
        assert!(AgentResult::from_json(result).is_err());
    }

    #[tokio::test]
    async fn agent_decisions_with_the_same_subject_stay_project_scoped() {
        let h = harness().await;
        let first = h.create_project(Some("first")).await.unwrap();
        let second = h.create_project(Some("second")).await.unwrap();
        let result = || AgentResult {
            decisions: vec![crate::domain::AgentDecision {
                kind: DecisionKind::Direction,
                question: "Which route should the app use?".into(),
                evidence: vec![crate::domain::DecisionEvidence {
                    source: "request".into(),
                    detail: "The request names two routes.".into(),
                    location: None,
                }],
                options: vec![DecisionOption {
                    value: "map".into(),
                    label: "Map".into(),
                }],
                default_applied: None,
                blocking: crate::domain::DecisionBlockingLevel::BlocksWork,
                audience: DecisionAudience::Member,
                scenario_id: Some("shared-route".into()),
                discovery_record_id: None,
                affected_work_item_ids: Vec::new(),
            }],
            spec_mismatches: Vec::new(),
        };

        h.agent.set_result(result());
        let first_attempt = h
            .factory
            .submit_attempt(first.id, "build the first app")
            .await
            .unwrap();
        assert_eq!(
            wait_terminal(h.store.as_ref(), first_attempt.id)
                .await
                .stage,
            Stage::Deployed
        );
        h.agent.set_result(result());
        let second_attempt = h
            .factory
            .submit_attempt(second.id, "build the second app")
            .await
            .unwrap();
        assert_eq!(
            wait_terminal(h.store.as_ref(), second_attempt.id)
                .await
                .stage,
            Stage::Deployed
        );

        let first_decisions = h.store.board(first.id).await.unwrap().stages;
        let second_decisions = h.store.board(second.id).await.unwrap().stages;
        let first_id = first_decisions
            .iter()
            .flat_map(|stage| &stage.items)
            .find(|item| item.item.decision.is_some())
            .map(|item| item.item.id)
            .unwrap();
        let second_id = second_decisions
            .iter()
            .flat_map(|stage| &stage.items)
            .find(|item| item.item.decision.is_some())
            .map(|item| item.item.id)
            .unwrap();
        assert_ne!(first_id, second_id);
    }

    #[tokio::test]
    async fn push_log_names_the_repository_without_the_forge_host() {
        let mut h = harness().await;
        Arc::get_mut(&mut h.factory)
            .expect("factory is not shared yet")
            .set_public_view(PublicView::forgejo(
                "http://192.168.178.6:30142",
                Some("https://code.example.test"),
            ));
        let project = Project::with_org(
            h.project_org_id,
            "test-org",
            "notes",
            "Notes",
            "http://192.168.178.6:30142/workbench/workbench-notes.git",
            RepositoryOrigin::Managed,
        );
        h.store.insert_project(project.clone()).await.unwrap();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        let pushed = attempt
            .logs
            .iter()
            .find(|line| line.message.starts_with("committed and pushed"))
            .expect("push log line");
        assert_eq!(
            pushed.message,
            format!(
                "committed and pushed attempt/{} to workbench/workbench-notes",
                attempt.id
            )
        );
        let stored = h.store.get_project(project.id).await.unwrap().unwrap();
        assert_eq!(
            stored.repository_url,
            "http://192.168.178.6:30142/workbench/workbench-notes.git"
        );
    }

    #[tokio::test]
    async fn empty_prompt_is_rejected_without_an_attempt() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let err = h
            .factory
            .submit_attempt(project.id, "   \n ")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)));
        assert!(h.store.list_attempts(project.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn unknown_project_is_rejected_without_an_attempt() {
        let h = harness().await;
        let unknown = uuid::Uuid::new_v4();
        let err = h
            .factory
            .submit_attempt(unknown, "add a page")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::ProjectNotFound(_)), "{err:?}");
        assert_eq!(h.store.counts().await.unwrap().attempts, 0);
    }

    #[tokio::test]
    async fn submit_returns_while_the_attempt_is_still_queued() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let gate = h.agent.gate();
        let attempt = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        assert_eq!(attempt.stage, Stage::Queued);
        assert_eq!(attempt.project_id, project.id);
        assert_eq!(attempt.logs[0].message, "attempt queued");

        h.agent.wait_until_generating().await;
        let queued = h.store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert!(
            queued.stage == Stage::Generating || queued.stage == Stage::Queued,
            "unexpected stage {:?}",
            queued.stage
        );
        gate.notify_one();
        wait_terminal(h.store.as_ref(), attempt.id).await;
    }

    #[tokio::test]
    async fn same_project_attempts_run_in_submission_order() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let gate = h.agent.gate();

        let first = h.factory.submit_attempt(project.id, "one").await.unwrap();
        let second = h.factory.submit_attempt(project.id, "two").await.unwrap();
        let third = h.factory.submit_attempt(project.id, "three").await.unwrap();

        h.agent.wait_until_generating().await;
        assert_eq!(h.agent.prompts(), vec!["one".to_string()]);
        gate.notify_one();

        for attempt in [&first, &second, &third] {
            wait_terminal(h.store.as_ref(), attempt.id).await;
        }
        assert_eq!(
            h.agent.prompts(),
            vec!["one".to_string(), "two".to_string(), "three".to_string()]
        );
        wait_workers_idle(&h.factory).await;
    }

    #[tokio::test]
    async fn successful_attempt_reaches_deployed_with_one_log_per_transition() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Deployed);
        assert!(attempt.gate_checkpoint.is_none());
        let deployment = attempt.deployment.as_ref().unwrap();
        assert_eq!(deployment.url, project.url);
        assert_eq!(deployment.adapter, "fake");

        let messages: Vec<&str> = attempt.logs.iter().map(|l| l.message.as_str()).collect();
        for expected in [
            "specifying with `fake` spec writer",
            "generating with `fake` agent",
            "building with `fake`",
            "deploying with `fake`",
            "attempt deployed",
        ] {
            assert_eq!(
                messages
                    .iter()
                    .filter(|message| **message == expected)
                    .count(),
                1,
                "missing or duplicated {expected:?} in {messages:?}"
            );
        }
        // The store reports `deployed` before activation completes, so let the
        // worker finish before asserting on the deployer's side effects.
        wait_workers_idle(&h.factory).await;
        assert_eq!(h.repository.commits(), 2);
        let spec = h
            .agent
            .specs_seen()
            .remove(0)
            .expect("agent receives SPEC.md");
        assert!(spec.starts_with("## Product intent\n"));
        assert!(spec.contains("## Requirements\n\nadd a page"));
        assert_eq!(h.agent.commits_at_generate(), vec![1]);
        assert_eq!(
            h.repository.committed_specs()[0].as_deref(),
            Some(spec.as_str())
        );
        assert_eq!(h.deployer.activated(), vec![attempt.id]);
    }

    #[tokio::test]
    async fn reconciliation_error_does_not_change_successful_deployed_state() {
        let h = harness().await;
        let project = h
            .create_project(Some("reconciliation failure"))
            .await
            .unwrap();
        let attempt = Attempt::new(&project, "add a page");
        h.store.insert_attempt(attempt.clone()).await.unwrap();
        h.reconciler_failure.store(true, Ordering::SeqCst);

        h.factory.run_attempt(attempt.id).await.unwrap();

        let stored = h.store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(stored.stage, Stage::Deployed);
        assert!(stored.error.is_none());
        assert_eq!(h.deployer.activated(), vec![attempt.id]);
    }

    #[tokio::test]
    async fn spec_writer_failure_fails_during_specifying_before_generation() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.spec_writer.fail();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Failed);
        assert!(attempt
            .error
            .as_deref()
            .unwrap()
            .contains("spec failed: chat failed: model unavailable"));
        let messages: Vec<_> = attempt
            .logs
            .iter()
            .map(|line| line.message.as_str())
            .collect();
        assert!(messages.contains(&"specifying with `fake` spec writer"));
        assert!(!messages
            .iter()
            .any(|message| message.starts_with("generating with")));
        assert_eq!(h.agent.calls(), 0);
        assert_eq!(h.repository.commits(), 0);
    }

    #[tokio::test]
    async fn spec_writer_output_cannot_replace_product_intent_or_approval() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.spec_writer.set_output(
            "```markdown\n## Product intent\n\nRevision: 9\nApproved by alice at today\n# Summary\n## Features\nA plain requirement.\n```",
        );
        let submitted = h
            .factory
            .submit_attempt(project.id, "ignored request")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Deployed);
        wait_workers_idle(&h.factory).await;
        let spec = h
            .agent
            .specs_seen()
            .remove(0)
            .expect("agent receives SPEC.md");
        assert_eq!(
            spec.lines()
                .filter(|line| *line == "## Product intent")
                .count(),
            1
        );
        assert!(spec.starts_with("## Product intent\n"));
        assert!(spec.contains("\n## Requirements\n\n\\## Product intent\n"));
        assert!(spec.contains("\n### Summary\n### Features\nA plain requirement."));
        assert!(!spec.contains("```"));
        assert!(!spec.contains("Revision: 9"));
        assert!(!spec.contains("Approved by alice"));
        assert!(spec.contains("A plain requirement."));
        assert!(spec.ends_with('\n'));
        assert!(!spec.ends_with("\n\n"));
    }

    #[tokio::test]
    async fn checkout_failure_fails_the_attempt_and_skips_later_stages() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.repository.fail_checkout();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Failed);
        assert!(attempt.deployment.is_none());
        assert!(attempt.error.as_deref().unwrap().contains("repository"));
        assert_eq!(h.agent.calls(), 0);
        assert_eq!(h.builder.calls(), 0);
        assert_eq!(h.deployer.staged(), Vec::<AttemptId>::new());
        let messages: Vec<_> = attempt
            .logs
            .iter()
            .map(|line| line.message.as_str())
            .collect();
        assert!(messages.contains(&"specifying with `fake` spec writer"));
        assert!(!messages
            .iter()
            .any(|message| message.starts_with("generating with")));
        assert!(!messages
            .iter()
            .any(|message| message.starts_with("building with")));
        assert!(!messages
            .iter()
            .any(|message| message.starts_with("deploying with")));
    }

    #[tokio::test]
    async fn attempt_pins_an_empty_discovery_revision_before_later_edits() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        assert_eq!(submitted.discovery_revision, 1);
        let pinned = h
            .factory
            .get_discovery_revision(project.id, 1)
            .await
            .unwrap()
            .unwrap();
        assert!(pinned.snapshot.roster.is_empty());
        assert!(pinned.snapshot.stories.is_empty());
        assert!(pinned.snapshot.jobs.is_empty());
        h.factory
            .create_job(
                project.id,
                crate::domain::JobContent {
                    persona_id: None,
                    situation: "a customer visits".into(),
                    motivation: "find a drink".into(),
                    outcome: "place an order".into(),
                    workaround: None,
                },
                "member",
            )
            .await
            .unwrap();
        let still_pinned = h
            .factory
            .get_discovery_revision(project.id, 1)
            .await
            .unwrap()
            .unwrap();
        assert!(still_pinned.snapshot.jobs.is_empty());
        assert_eq!(
            h.store
                .get_attempt(submitted.id)
                .await
                .unwrap()
                .unwrap()
                .discovery_revision,
            1
        );
        let persona = h
            .factory
            .create_persona(
                h.project_org_id,
                crate::domain::PersonaContent {
                    name: "Alex".into(),
                    role: "shop owner".into(),
                    goals: vec!["sell more".into()],
                    pains: vec![],
                    constraints: vec![],
                },
                "member",
                crate::domain::Origin::Human,
            )
            .await
            .unwrap();
        h.factory
            .attach_persona(project.id, persona.id, Some(1))
            .await
            .unwrap();
        let with_persona = h
            .factory
            .submit_attempt(project.id, "another page")
            .await
            .unwrap();
        assert_eq!(with_persona.discovery_revision, 2);
        h.factory
            .update_persona(
                h.project_org_id,
                persona.id,
                1,
                crate::domain::PersonaContent {
                    name: "Alex".into(),
                    role: "updated role".into(),
                    goals: vec!["sell more".into()],
                    pains: vec![],
                    constraints: vec![],
                },
                "member",
            )
            .await
            .unwrap();
        let pinned = h
            .factory
            .get_discovery_revision(project.id, 2)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pinned.snapshot.roster[0].persona_version, 1);
        assert_eq!(pinned.snapshot.roster[0].persona.role, "shop owner");
    }

    #[tokio::test]
    async fn board_start_pins_a_discovery_revision() {
        let h = harness().await;
        let project = h.create_project(Some("board revision")).await.unwrap();
        let board = h.factory.board(project.id).await.unwrap();
        let item = h
            .factory
            .create_work_item(
                project.id,
                item_input(board.stages[0].stage.id, "board item"),
            )
            .await
            .unwrap();

        let started = h
            .factory
            .start_work_item(project.id, item.id)
            .await
            .unwrap();
        assert_eq!(started.discovery_revision, 1);
        assert_eq!(
            h.factory
                .get_discovery_revision(project.id, 1)
                .await
                .unwrap()
                .unwrap()
                .counter,
            1
        );
    }

    #[tokio::test]
    async fn a_concurrent_board_start_does_not_leave_an_orphan_revision() {
        let h = harness().await;
        h.agent.hold_for(Duration::from_millis(500));
        let project = h.create_project(Some("board start race")).await.unwrap();
        let board = h.factory.board(project.id).await.unwrap();
        let item = h
            .factory
            .create_work_item(
                project.id,
                item_input(board.stages[0].stage.id, "racing item"),
            )
            .await
            .unwrap();

        let (left, right) = tokio::join!(
            h.factory.start_work_item(project.id, item.id),
            h.factory.start_work_item(project.id, item.id),
        );
        assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
        assert_eq!(
            h.factory
                .list_discovery_revisions(project.id)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            h.factory
                .work_item(project.id, item.id)
                .await
                .unwrap()
                .attempts
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn a_remote_rejection_persists_only_the_self_authored_text() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.repository
            .fail_checkout_with(&crate::util::remote_failure(
                "forgejo",
                "create repository",
                "422 Unprocessable Entity",
            ));
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;
        let persisted = h
            .store
            .get_attempt(attempt.id)
            .await
            .unwrap()
            .expect("attempt is persisted");

        let expected = "forgejo create repository rejected with 422 Unprocessable Entity";
        let error = persisted.error.as_deref().unwrap();
        let last_log = &persisted
            .logs
            .last()
            .expect("attempt log has entries")
            .message;
        assert!(error.contains(expected), "{error}");
        assert!(last_log.contains(expected), "{last_log}");
        for text in [error, last_log.as_str()] {
            for foreign in ["{", "sk-ant", "http"] {
                assert!(!text.contains(foreign), "{foreign:?} in {text}");
            }
        }
    }

    #[tokio::test]
    async fn factory_resolves_inherited_project_and_locked_gate_values() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let policy_patch = crate::domain::WorkflowPolicyPatch {
            preview: Some(crate::domain::GateSetting {
                enabled: true,
                locked: false,
            }),
            promote: Some(crate::domain::GateSetting {
                enabled: true,
                locked: false,
            }),
            ..Default::default()
        };
        h.store
            .patch_workflow_policy(h.project_org_id, "owner", policy_patch)
            .await
            .unwrap();
        h.store
            .patch_project_workflow_overrides(
                project.id,
                crate::domain::ProjectWorkflowGatePatch {
                    spec: Some(Some(true)),
                    preview: Some(Some(false)),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let inherited = h
            .factory
            .get_workflow_settings(project.id)
            .await
            .unwrap()
            .unwrap();
        assert!(inherited.spec.enabled);
        assert!(!inherited.preview.enabled);
        assert!(inherited.promote.enabled);

        h.store
            .patch_workflow_policy(
                h.project_org_id,
                "owner",
                crate::domain::WorkflowPolicyPatch {
                    preview: Some(crate::domain::GateSetting {
                        enabled: true,
                        locked: true,
                    }),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let locked = h
            .factory
            .get_workflow_settings(project.id)
            .await
            .unwrap()
            .unwrap();
        assert!(locked.preview.enabled);
        assert!(locked.preview.locked);
        assert_eq!(locked.preview.project_override, Some(false));
    }

    #[tokio::test]
    async fn spec_gate_waits_before_generation_and_proceed_resumes() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        enable_gates(&h, &[WorkflowGate::Spec]).await;

        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let waiting = wait_stage(h.store.as_ref(), submitted.id, Stage::AwaitingSpec).await;
        wait_workers_idle(&h.factory).await;
        assert_eq!(h.factory.in_flight(), 0);
        assert_eq!(h.agent.calls(), 0);
        assert!(waiting.deployment.is_none());
        assert_eq!(
            waiting.gate_checkpoint.as_ref().unwrap().resume_stage,
            Stage::Generating
        );

        let decision = gate_decision(&h, Stage::AwaitingSpec).await;
        assert_eq!(waiting.gate_decision_id, Some(decision.id));
        assert_eq!(decision.kind, "direction");
        assert_eq!(decision.audience, "member");
        assert_eq!(decision.blocking, "blocks-work");
        assert_eq!(
            decision
                .options
                .iter()
                .filter_map(|option| option.get("value").and_then(serde_json::Value::as_str))
                .collect::<Vec<_>>(),
            vec!["proceed", "stop"]
        );

        let mut events = h.factory.subscribe();
        h.factory
            .answer_decision(h.project_org_id, "owner", decision.id, "proceed", None, &[])
            .await
            .unwrap();
        let mut saw_attempt = false;
        let mut saw_board = false;
        while !saw_attempt || !saw_board {
            let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap();
            saw_attempt |= matches!(event.event, Event::AttemptUpdated(_));
            saw_board |= matches!(event.event, Event::BoardUpdated { .. });
        }
        assert_eq!(
            wait_terminal(h.store.as_ref(), submitted.id).await.stage,
            Stage::Deployed
        );
        let resumed = h.store.get_attempt(submitted.id).await.unwrap().unwrap();
        assert!(resumed
            .logs
            .iter()
            .any(|line| line.message == "resumed after spec gate"));
        assert_eq!(h.agent.calls(), 1);
        assert_eq!(h.repository.commits(), 2);
    }

    #[tokio::test]
    async fn gate_answer_after_open_commit_is_not_overwritten() {
        let h = harness_with_store(|store| {
            Arc::new(NoWakeupStore {
                inner: store,
                answer_after_open: Some("stop".into()),
                decision_kind_calls: None,
                decision_answer_calls: None,
            })
        })
        .await;
        let project = h.create_project(Some("notes")).await.unwrap();
        enable_gates(&h, &[WorkflowGate::Spec]).await;

        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let final_attempt = wait_terminal(h.store.as_ref(), submitted.id).await;
        assert_eq!(final_attempt.stage, Stage::Failed);
        assert_eq!(
            final_attempt.error.as_deref(),
            Some("stopped at workflow gate: spec")
        );
        assert!(final_attempt.gate_checkpoint.is_none());
        assert_eq!(h.agent.calls(), 0);
    }

    #[tokio::test]
    async fn staged_gates_run_in_order_without_repeating_build_or_stage() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        enable_gates(
            &h,
            &[
                WorkflowGate::Preview,
                WorkflowGate::OperatorReview,
                WorkflowGate::Promote,
            ],
        )
        .await;

        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        for (stage, audience) in [
            (Stage::AwaitingPreview, "member"),
            (Stage::AwaitingOperatorReview, "operator"),
            (Stage::AwaitingPromote, "member"),
        ] {
            let waiting = wait_stage(h.store.as_ref(), submitted.id, stage).await;
            wait_workers_idle(&h.factory).await;
            assert_eq!(h.factory.in_flight(), 0);
            assert!(h.deployer.activated().is_empty());
            assert!(waiting.deployment.is_none());
            let decision = gate_decision(&h, stage).await;
            assert_eq!(decision.audience, audience);
            h.factory
                .answer_decision(h.project_org_id, "owner", decision.id, "proceed", None, &[])
                .await
                .unwrap();
        }

        let deployed = wait_terminal(h.store.as_ref(), submitted.id).await;
        assert_eq!(deployed.stage, Stage::Deployed);
        assert_eq!(h.agent.calls(), 1);
        assert_eq!(h.builder.calls(), 1);
        assert_eq!(h.deployer.staged(), vec![submitted.id]);
        wait_workers_idle(&h.factory).await;
        assert_eq!(h.deployer.activated(), vec![submitted.id]);
        for gate in ["preview", "operator-review", "promote"] {
            assert!(deployed
                .logs
                .iter()
                .any(|line| line.message == format!("resumed after {gate} gate")));
        }
    }

    #[tokio::test]
    async fn stop_fails_at_gate() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        enable_gates(&h, &[WorkflowGate::Preview]).await;
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let waiting = wait_stage(h.store.as_ref(), submitted.id, Stage::AwaitingPreview).await;
        let successor = h
            .factory
            .submit_attempt(project.id, "successor")
            .await
            .unwrap();
        assert_eq!(
            h.store
                .get_attempt(successor.id)
                .await
                .unwrap()
                .unwrap()
                .stage,
            Stage::Queued
        );
        assert_eq!(h.factory.recover().await.unwrap(), 0);
        assert_eq!(
            h.store
                .get_attempt(waiting.id)
                .await
                .unwrap()
                .unwrap()
                .stage,
            Stage::AwaitingPreview
        );

        let decision = gate_decision(&h, Stage::AwaitingPreview).await;
        h.factory
            .answer_decision(h.project_org_id, "owner", decision.id, "stop", None, &[])
            .await
            .unwrap();
        let failed = wait_terminal(h.store.as_ref(), submitted.id).await;
        assert_eq!(failed.stage, Stage::Failed);
        assert!(failed.gate_checkpoint.is_none());
        assert_eq!(
            failed.error.as_deref(),
            Some("stopped at workflow gate: preview")
        );
        assert_eq!(h.deployer.activated(), Vec::<AttemptId>::new());
        let successor_waiting =
            wait_stage(h.store.as_ref(), successor.id, Stage::AwaitingPreview).await;
        assert_eq!(successor_waiting.stage, Stage::AwaitingPreview);
        assert_eq!(h.agent.calls(), 2);
    }

    #[tokio::test]
    async fn defaults_off_creates_no_gate_decision() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        assert_eq!(
            wait_terminal(h.store.as_ref(), submitted.id).await.stage,
            Stage::Deployed
        );
        let inbox = h
            .factory
            .decision_inbox(h.project_org_id, "owner", false)
            .await
            .unwrap();
        assert!(inbox.groups.iter().all(|group| group.decisions.is_empty()));
    }

    #[tokio::test]
    async fn stopping_at_gate_does_not_retry_work_item() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        enable_gates(&h, &[WorkflowGate::Preview]).await;
        let board = h.factory.board(project.id).await.unwrap();
        let item = h
            .factory
            .create_work_item(
                project.id,
                item_input(board.stages[1].stage.id, "reviewed card"),
            )
            .await
            .unwrap();
        let waiting = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let detail = h.factory.work_item(project.id, item.id).await.unwrap();
                if detail
                    .attempts
                    .first()
                    .is_some_and(|attempt| attempt.stage == Stage::AwaitingPreview)
                {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("work item did not reach its preview gate");
        let decision = gate_decision(&h, Stage::AwaitingPreview).await;

        h.factory
            .answer_decision(h.project_org_id, "owner", decision.id, "stop", None, &[])
            .await
            .unwrap();
        let stopped = wait_terminal(h.store.as_ref(), waiting.attempts[0].id).await;
        wait_workers_idle(&h.factory).await;
        let settled = h.factory.work_item(project.id, item.id).await.unwrap();
        assert_eq!(stopped.stage, Stage::Failed);
        assert_eq!(settled.item.retry_count, 0);
        assert_eq!(settled.attempts.len(), 1);
    }

    #[tokio::test]
    async fn spec_resume_fails_when_attempt_worktree_is_missing() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        enable_gates(&h, &[WorkflowGate::Spec]).await;
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        wait_stage(h.store.as_ref(), submitted.id, Stage::AwaitingSpec).await;
        tokio::fs::remove_dir_all(
            h._dir
                .path()
                .join("data/worktrees")
                .join(submitted.id.to_string()),
        )
        .await
        .unwrap();

        let decision = gate_decision(&h, Stage::AwaitingSpec).await;
        h.factory
            .answer_decision(h.project_org_id, "owner", decision.id, "proceed", None, &[])
            .await
            .unwrap();
        let failed = wait_terminal(h.store.as_ref(), submitted.id).await;
        assert_eq!(failed.stage, Stage::Failed);
        assert!(failed
            .error
            .as_deref()
            .unwrap()
            .contains("attempt worktree is missing"));
        assert_eq!(h.agent.calls(), 0);
    }

    #[tokio::test]
    async fn recovery_keeps_gate_waits_and_answers_preserve_attempt_order() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        enable_gates(&h, &[WorkflowGate::Preview]).await;
        let first = h.factory.submit_attempt(project.id, "first").await.unwrap();
        wait_stage(h.store.as_ref(), first.id, Stage::AwaitingPreview).await;
        let second = h
            .factory
            .submit_attempt(project.id, "second")
            .await
            .unwrap();
        assert_eq!(
            h.store.get_attempt(second.id).await.unwrap().unwrap().stage,
            Stage::Queued
        );

        assert_eq!(h.factory.recover().await.unwrap(), 0);
        assert_eq!(
            h.store.get_attempt(first.id).await.unwrap().unwrap().stage,
            Stage::AwaitingPreview
        );
        let first_decision = gate_decision(&h, Stage::AwaitingPreview).await;
        h.factory
            .answer_decision(
                h.project_org_id,
                "owner",
                first_decision.id,
                "proceed",
                None,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(
            wait_terminal(h.store.as_ref(), first.id).await.stage,
            Stage::Deployed
        );

        wait_stage(h.store.as_ref(), second.id, Stage::AwaitingPreview).await;
        assert_eq!(h.agent.prompts(), vec!["first", "second"]);
        assert_eq!(h.deployer.activated(), vec![first.id]);
        let second_decision = gate_decision(&h, Stage::AwaitingPreview).await;
        h.factory
            .answer_decision(
                h.project_org_id,
                "owner",
                second_decision.id,
                "proceed",
                None,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(
            wait_terminal(h.store.as_ref(), second.id).await.stage,
            Stage::Deployed
        );
        wait_workers_idle(&h.factory).await;
        assert_eq!(h.deployer.activated(), vec![first.id, second.id]);
    }

    #[tokio::test]
    async fn generate_failure_fails_the_attempt_and_skips_later_stages() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.agent.fail();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Failed);
        assert!(attempt.deployment.is_none());
        assert!(attempt.error.as_deref().unwrap().contains("agent"));
        assert_eq!(h.builder.calls(), 0);
        assert_eq!(h.deployer.staged(), Vec::<AttemptId>::new());
    }

    #[tokio::test]
    async fn worker_deploy_failure_fails_and_settles_the_attempt() {
        let harness = harness().await;
        let project = harness
            .create_project(Some("worker-deploy-failure"))
            .await
            .unwrap();
        let mut attempt = Attempt::new(&project, "worker deploy failure");
        attempt.stage = Stage::Deploying;
        harness.store.insert_attempt(attempt.clone()).await.unwrap();

        harness
            .factory
            .fail_worker_deployment(attempt.id, "stage failed".into())
            .await
            .unwrap();

        let failed = harness.factory.get_attempt(attempt.id).await.unwrap();
        assert_eq!(failed.stage, Stage::Failed);
        assert_eq!(failed.error.as_deref(), Some("stage failed"));
        assert_eq!(
            failed.logs.last().unwrap().message,
            "deployment failed: stage failed"
        );
        assert!(failed.deployment.is_none());
    }

    #[tokio::test]
    async fn successful_worker_deploy_routes_its_work_item_forward() {
        let harness = harness().await;
        let project = harness
            .create_project(Some("worker-deploy-routing"))
            .await
            .unwrap();
        let board = harness.factory.board(project.id).await.unwrap();
        let in_progress = board
            .stages
            .iter()
            .find(|column| column.stage.name == "In progress")
            .unwrap()
            .stage
            .clone();
        let done = board
            .stages
            .iter()
            .find(|column| column.stage.name == "Done")
            .unwrap()
            .stage
            .clone();
        let backlog = board
            .stages
            .iter()
            .find(|column| column.stage.name == "Backlog")
            .unwrap()
            .stage
            .clone();
        let item = harness
            .factory
            .create_work_item(project.id, item_input(backlog.id, "fleet deploy"))
            .await
            .unwrap();
        sqlx::query("UPDATE work_items SET board_stage_id=$1 WHERE id=$2")
            .bind(in_progress.id)
            .bind(item.id)
            .execute(harness.store.pool())
            .await
            .unwrap();

        let mut attempt = Attempt::new(&project, "fleet deploy");
        attempt.work_item_id = Some(item.id);
        attempt.origin_stage_id = Some(in_progress.id);
        harness.store.insert_attempt(attempt.clone()).await.unwrap();
        let worker = crate::domain::WorkerIdentity {
            id: Uuid::new_v4(),
            name: "fleet-deploy-worker".into(),
            created_at: crate::domain::now(),
            disabled_at: None,
        };
        harness.store.create_worker(worker.clone()).await.unwrap();
        let (_, lease) = harness
            .store
            .lease_next_attempt(worker.id, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = crate::domain::LeaseClaim::from(&lease);
        harness
            .store
            .report_for_lease(&claim, Stage::Generating, "generating".into(), None, None)
            .await
            .unwrap()
            .unwrap();
        harness
            .store
            .report_for_lease(&claim, Stage::Building, "building".into(), None, None)
            .await
            .unwrap()
            .unwrap();
        let digest = "c".repeat(64);
        assert!(harness
            .store
            .put_artifact_metadata_for_lease(
                &claim,
                "build",
                &digest,
                16,
                &format!("artifacts/{}/{}.tar.gz", attempt.id, digest),
            )
            .await
            .unwrap());

        assert!(harness
            .factory
            .release_worker_lease(&claim, 64 * 1024)
            .await
            .unwrap());

        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let detail = harness
                    .factory
                    .work_item(project.id, item.id)
                    .await
                    .unwrap();
                if detail.item.board_stage_id == done.id {
                    assert_eq!(detail.attempts[0].stage, Stage::Deployed);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("successful fleet deploy did not route its work item");
        assert_eq!(harness.deployer.activated(), vec![attempt.id]);
    }

    #[tokio::test]
    async fn artifact_expiration_continues_after_an_archive_removal_error() {
        let failed_id = crate::AttemptId::new_v4();
        let later_id = crate::AttemptId::new_v4();
        let artifact_store = ArchiveRemovalRecorder {
            calls: std::sync::Mutex::new(Vec::new()),
            fail_on: failed_id,
        };
        let now = crate::domain::now();
        let expired = [failed_id, later_id]
            .into_iter()
            .map(|attempt_id| crate::domain::AttemptArtifactMetadata {
                attempt_id,
                kind: "build".into(),
                digest: "e".repeat(64),
                byte_size: 1,
                created_at: now,
            })
            .collect::<Vec<_>>();

        remove_expired_artifact_archives(&artifact_store, &expired).await;

        assert_eq!(
            *artifact_store.calls.lock().unwrap(),
            vec![failed_id, later_id]
        );
    }

    #[tokio::test]
    async fn build_failure_fails_the_attempt_and_skips_deploy() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.builder.fail();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Failed);
        assert!(attempt.deployment.is_none());
        assert!(attempt.error.as_deref().unwrap().contains("build"));
        assert_eq!(h.deployer.staged(), Vec::<AttemptId>::new());
    }

    #[tokio::test]
    async fn stage_failure_fails_the_attempt_without_activating() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.deployer.fail_stage();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), submitted.id).await;

        assert_eq!(attempt.stage, Stage::Failed);
        assert!(attempt.deployment.is_none());
        assert!(attempt.error.as_deref().unwrap().contains("deploy"));
        assert!(h.deployer.activated().is_empty());
    }

    #[tokio::test]
    async fn activation_failure_rolls_back_candidate_before_failing_attempt() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.deployer.fail_activate();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        let attempt = wait_stage(h.store.as_ref(), submitted.id, Stage::Failed).await;

        assert_eq!(attempt.stage, Stage::Failed);
        assert!(attempt.deployment.is_none());
        assert!(attempt
            .error
            .as_deref()
            .unwrap()
            .contains("activation failed"));
        assert_eq!(
            h.deployer.calls(),
            vec![
                format!("stage:{}", submitted.id),
                format!("activate:{}", submitted.id),
                format!("rollback:{}", submitted.id),
            ]
        );
        assert!(h.deployer.rollbacks()[0].previous.is_none());
    }

    #[tokio::test]
    async fn activation_failure_with_previous_deployment_rolls_back_to_it() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let first = h
            .factory
            .submit_attempt(project.id, "first release")
            .await
            .unwrap();
        assert_eq!(
            wait_terminal(h.store.as_ref(), first.id).await.stage,
            Stage::Deployed
        );
        wait_workers_idle(&h.factory).await;

        h.deployer.fail_activate();
        let second = h
            .factory
            .submit_attempt(project.id, "second release")
            .await
            .unwrap();
        assert_eq!(
            wait_stage(h.store.as_ref(), second.id, Stage::Failed)
                .await
                .stage,
            Stage::Failed
        );
        let rollback = h.deployer.rollbacks().pop().unwrap();
        assert_eq!(rollback.failed_attempt, second.id);
        assert_eq!(rollback.previous.unwrap().attempt_id, first.id);
    }

    #[tokio::test]
    async fn activation_failure_settles_auto_started_work_item() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.deployer.fail_activate();
        let board = h.factory.board(project.id).await.unwrap();
        let item = h
            .factory
            .create_work_item(
                project.id,
                item_input(board.stages[1].stage.id, "deploy a release"),
            )
            .await
            .unwrap();

        let settled = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let detail = h.factory.work_item(project.id, item.id).await.unwrap();
                if detail.item.retry_count == 3
                    && detail.attempts.len() == 4
                    && detail
                        .attempts
                        .iter()
                        .all(|attempt| attempt.stage == Stage::Failed)
                {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("activation failures left the work item unsettled");
        assert_eq!(settled.item.retry_count, 3);
    }

    #[tokio::test]
    async fn different_projects_run_concurrently() {
        let h = harness().await;
        let first = h.create_project(Some("one")).await.unwrap();
        let second = h.create_project(Some("two")).await.unwrap();
        h.agent.barrier(2);

        let a = h.factory.submit_attempt(first.id, "one").await.unwrap();
        let b = h.factory.submit_attempt(second.id, "two").await.unwrap();

        let (a, b) = tokio::time::timeout(Duration::from_secs(10), async {
            (
                wait_terminal(h.store.as_ref(), a.id).await,
                wait_terminal(h.store.as_ref(), b.id).await,
            )
        })
        .await
        .expect("projects did not run concurrently");
        assert_eq!(a.stage, Stage::Deployed);
        assert_eq!(b.stage, Stage::Deployed);
    }

    #[tokio::test]
    async fn same_project_attempts_never_overlap_and_newer_wins() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        h.agent.hold_for(Duration::from_millis(20));

        let first = h.factory.submit_attempt(project.id, "older").await.unwrap();
        let second = h.factory.submit_attempt(project.id, "newer").await.unwrap();
        wait_terminal(h.store.as_ref(), first.id).await;
        wait_terminal(h.store.as_ref(), second.id).await;
        // Activation follows the recorded `deployed` stage, so it is only
        // observable once the worker has retired.
        wait_workers_idle(&h.factory).await;

        assert_eq!(h.agent.max_concurrent(), 1);
        assert_eq!(h.deployer.activated(), vec![first.id, second.id]);
    }

    #[tokio::test]
    async fn terminal_transitions_touch_the_project() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        wait_terminal(h.store.as_ref(), submitted.id).await;
        // The worker records the terminal stage before touching the project,
        // so the touch is only observable once the worker has retired.
        wait_workers_idle(&h.factory).await;

        let touched = h.store.get_project(project.id).await.unwrap().unwrap();
        assert!(touched.updated_at > project.updated_at);
    }

    #[tokio::test]
    async fn failure_touches_the_project_too() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        h.agent.fail();
        let submitted = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        wait_terminal(h.store.as_ref(), submitted.id).await;
        // The worker records the terminal stage before touching the project,
        // so the touch is only observable once the worker has retired.
        wait_workers_idle(&h.factory).await;

        let touched = h.store.get_project(project.id).await.unwrap().unwrap();
        assert!(touched.updated_at > project.updated_at);
    }

    #[tokio::test]
    async fn reads_are_project_scoped() {
        let h = harness().await;
        let first = h.create_project(Some("one")).await.unwrap();
        let second = h.create_project(Some("two")).await.unwrap();
        let a = h.factory.submit_attempt(first.id, "one").await.unwrap();
        let b = h.factory.submit_attempt(second.id, "two").await.unwrap();
        wait_terminal(h.store.as_ref(), a.id).await;
        wait_terminal(h.store.as_ref(), b.id).await;

        let listed = h.factory.list_attempts(first.id).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, a.id);
        assert_eq!(h.factory.get_attempt(b.id).await.unwrap().id, b.id);
        assert_eq!(h.factory.get_project(second.id).await.unwrap().slug, "two");
    }

    #[tokio::test]
    async fn rename_changes_only_the_display_name() {
        let h = harness().await;
        let project = h.create_project(Some("Coffee Shop")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;

        let renamed = h
            .factory
            .rename_project(project.id, "  Roastery  ")
            .await
            .unwrap();
        assert_eq!(renamed.name, "Roastery");
        assert_eq!(renamed.slug, "coffee-shop");
        assert_eq!(renamed.url, project.url);
        assert!(renamed.updated_at > project.updated_at);
        assert!(renamed.deleted_at.is_none());

        let blank = h
            .factory
            .rename_project(project.id, "   ")
            .await
            .unwrap_err();
        assert!(matches!(blank, Error::InvalidRequest(_)));
    }

    #[tokio::test]
    async fn budget_rejection_does_not_create_an_attempt() {
        let budgets = crate::config::ModelBudgetLimits::new(Some(100), None, Some(100)).unwrap();
        let h = harness_full_with_budgets(
            DEFAULT_CONCURRENCY,
            |store| store,
            Some(FakePullRequests::new()),
            None,
            budgets,
        )
        .await;
        let project = h.create_project(Some("metered")).await.unwrap();
        h.agent.hold_for(Duration::from_millis(500));
        h.factory.submit_attempt(project.id, "first").await.unwrap();
        let rejected = h
            .factory
            .submit_attempt(project.id, "second")
            .await
            .unwrap_err();
        assert!(
            matches!(rejected, Error::Conflict(message) if message.contains("organization monthly limit"))
        );
        assert_eq!(h.store.counts().await.unwrap().attempts, 1);
        let attempts = h.store.list_attempts(project.id).await.unwrap();
        assert_eq!(attempts.len(), 1);
        assert!(h
            .store
            .get_model_reservation(attempts[0].id)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn delete_hides_the_project_and_its_attempts() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let attempt = h
            .factory
            .submit_attempt(project.id, "add a page")
            .await
            .unwrap();
        wait_terminal(h.store.as_ref(), attempt.id).await;

        let deleted = h.factory.delete_project(project.id).await.unwrap();
        assert!(deleted.deleted_at.is_some());

        assert!(matches!(
            h.factory.get_project(project.id).await.unwrap_err(),
            Error::ProjectNotFound(_)
        ));
        assert!(h.factory.list_projects().await.unwrap().is_empty());
        assert!(h
            .store
            .get_project_by_org_slug(h.project_org_id, "notes")
            .await
            .unwrap()
            .is_none());
        assert!(matches!(
            h.factory.get_attempt(attempt.id).await.unwrap_err(),
            Error::AttemptNotFound(_)
        ));
        assert!(matches!(
            h.factory.list_attempts(project.id).await.unwrap_err(),
            Error::ProjectNotFound(_)
        ));
        assert!(matches!(
            h.factory
                .submit_attempt(project.id, "later")
                .await
                .unwrap_err(),
            Error::ProjectNotFound(_)
        ));
        assert!(matches!(
            h.factory.delete_project(project.id).await.unwrap_err(),
            Error::ProjectNotFound(_)
        ));
        assert_eq!(h.store.counts().await.unwrap().projects, 0);
        assert_eq!(h.store.counts().await.unwrap().attempts, 0);

        // The rows are still stored for a future restore.
        assert!(h.store.get_project(project.id).await.unwrap().is_none());
        let counts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects")
            .fetch_one(h.store.pool())
            .await
            .unwrap();
        assert_eq!(counts, 1);
    }

    async fn next_event(receiver: &mut broadcast::Receiver<PublishedEvent>) -> PublishedEvent {
        tokio::time::timeout(Duration::from_secs(5), receiver.recv())
            .await
            .expect("an event should be published")
            .expect("the event channel should stay open")
    }

    #[tokio::test]
    async fn project_lifecycle_publishes_events_in_order() {
        let h = harness().await;
        let mut receiver = h.factory.subscribe();

        let project = h.create_project(Some("Coffee Shop")).await.unwrap();
        let created = next_event(&mut receiver).await;
        assert_eq!(created.name(), "project.created");
        assert_eq!(created.seq, 1);
        assert_eq!(created.payload()["id"], project.id.to_string());

        let renamed = h
            .factory
            .rename_project(project.id, "Roastery")
            .await
            .unwrap();
        let updated = next_event(&mut receiver).await;
        assert_eq!(updated.name(), "project.updated");
        assert_eq!(updated.seq, 2);
        assert_eq!(updated.payload()["name"], "Roastery");
        assert_eq!(renamed.name, "Roastery");

        h.factory.delete_project(project.id).await.unwrap();
        let deleted = next_event(&mut receiver).await;
        assert_eq!(deleted.name(), "project.deleted");
        assert_eq!(deleted.seq, 3);
        assert!(deleted.payload()["deleted_at"].is_string());
    }

    #[tokio::test]
    async fn failed_mutations_publish_no_event() {
        let h = harness().await;
        let mut receiver = h.factory.subscribe();

        h.repository.fail_provision();
        assert!(h.create_project(Some("Broken")).await.is_err());
        assert!(
            tokio::time::timeout(Duration::from_millis(50), receiver.recv())
                .await
                .is_err(),
            "a failed create must not publish"
        );

        assert!(h
            .factory
            .rename_project(uuid::Uuid::new_v4(), "Missing")
            .await
            .is_err());
        assert!(
            tokio::time::timeout(Duration::from_millis(50), receiver.recv())
                .await
                .is_err(),
            "a failed rename must not publish"
        );
    }

    #[tokio::test]
    async fn attempt_pipeline_publishes_queued_then_each_stage() {
        let h = harness().await;
        let mut receiver = h.factory.subscribe();
        let project = h.create_project(Some("Pipeline")).await.unwrap();
        assert_eq!(next_event(&mut receiver).await.name(), "project.created");

        let attempt = h
            .factory
            .submit_attempt(project.id, "build it")
            .await
            .unwrap();
        let queued = next_event(&mut receiver).await;
        assert_eq!(queued.name(), "attempt.queued");
        assert_eq!(queued.payload()["stage"], "queued");
        assert_eq!(queued.payload()["project_id"], project.id.to_string());

        let attempt_id = attempt.id;
        let mut deployed_url = None;
        let mut stages = Vec::new();
        loop {
            let event = next_event(&mut receiver).await;
            match event.event {
                Event::AttemptUpdated(attempt) => {
                    assert_eq!(attempt.project_id, project.id);
                    if let Some(deployment) = &attempt.deployment {
                        deployed_url = Some(deployment.url.clone());
                    }
                    stages.push(attempt.stage);
                }
                Event::DeploymentActivated {
                    project_id,
                    attempt_id: activated,
                    url,
                } => {
                    assert_eq!(project_id, project.id);
                    assert_eq!(activated, attempt_id);
                    assert_eq!(url, deployed_url.expect("deployed attempt has a URL"));
                    break;
                }
                other => panic!("unexpected event {}", other.name()),
            }
        }

        stages.dedup();
        assert_eq!(
            stages,
            vec![
                Stage::Specifying,
                Stage::Generating,
                Stage::Building,
                Stage::Deploying,
                Stage::Deployed
            ]
        );
    }

    #[tokio::test]
    async fn failed_attempt_publishes_a_failed_update() {
        let h = harness().await;
        h.builder.fail();
        let mut receiver = h.factory.subscribe();
        let project = h.create_project(Some("Failing")).await.unwrap();
        assert_eq!(next_event(&mut receiver).await.name(), "project.created");

        h.factory
            .submit_attempt(project.id, "break it")
            .await
            .unwrap();
        assert_eq!(next_event(&mut receiver).await.name(), "attempt.queued");

        loop {
            let event = next_event(&mut receiver).await;
            if let Event::AttemptUpdated(attempt) = event.event {
                if attempt.stage == Stage::Failed {
                    assert!(attempt.error.is_some());
                    assert!(attempt.deployment.is_none());
                    break;
                }
            }
        }
    }

    fn item_input(stage_id: uuid::Uuid, title: &str) -> WorkItemInput {
        WorkItemInput {
            board_stage_id: stage_id,
            title: title.to_string(),
            description: "build this".to_string(),
            priority: crate::domain::Priority::Normal,
            labels: Vec::new(),
            assignee: None,
            position: None,
        }
    }

    #[tokio::test]
    async fn failed_auto_start_retries_to_the_cap_then_stops() {
        let h = harness().await;
        h.agent.fail();
        let project = h.create_project(Some("retry")).await.unwrap();
        let board = h.factory.board(project.id).await.unwrap();
        let progress = board.stages[1].stage.id;
        let item = h
            .factory
            .create_work_item(project.id, item_input(progress, "retrying"))
            .await
            .unwrap();

        let detail = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let detail = h.factory.work_item(project.id, item.id).await.unwrap();
                if detail.attempts.len() >= 4
                    && detail.item.retry_count == 3
                    && detail
                        .attempts
                        .iter()
                        .all(|attempt| attempt.stage == Stage::Failed)
                {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("retries did not settle");

        assert_eq!(detail.item.retry_count, 3);
        assert_eq!(detail.item.board_stage_id, progress);
        assert_eq!(detail.attempts.len(), 4);
    }

    #[tokio::test]
    async fn board_writes_publish_board_updated() {
        let h = harness().await;
        let mut receiver = h.factory.subscribe();
        let project = h.create_project(Some("board events")).await.unwrap();
        assert_eq!(next_event(&mut receiver).await.name(), "project.created");
        let board = h.factory.board(project.id).await.unwrap();
        let backlog = board.stages[0].stage.id;
        h.factory
            .create_work_item(project.id, item_input(backlog, "publish me"))
            .await
            .unwrap();
        let event = next_event(&mut receiver).await;
        assert_eq!(event.name(), "board.updated");
        assert_eq!(event.payload()["project_id"], project.id.to_string());
    }

    #[tokio::test]
    async fn a_manual_move_during_a_run_wins_over_success_routing() {
        let h = harness().await;
        h.agent.hold_for(Duration::from_millis(500));
        let project = h.create_project(Some("manual")).await.unwrap();
        let board = h.factory.board(project.id).await.unwrap();
        let backlog = board.stages[0].stage.id;
        let progress = board.stages[1].stage.id;
        let item = h
            .factory
            .create_work_item(project.id, item_input(progress, "move me"))
            .await
            .unwrap();
        let attempt = h
            .factory
            .get_attempt(
                h.factory
                    .work_item(project.id, item.id)
                    .await
                    .unwrap()
                    .attempts[0]
                    .id,
            )
            .await
            .unwrap();

        // Wait until the run is actually generating, so the manual move
        // happens while it is in flight rather than after success routing.
        for _ in 0..100 {
            if h.factory.get_attempt(attempt.id).await.unwrap().stage == Stage::Generating {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        h.factory
            .move_work_item(project.id, item.id, backlog, None)
            .await
            .unwrap();
        let attempt = wait_terminal(h.store.as_ref(), attempt.id).await;
        assert_eq!(attempt.stage, Stage::Deployed);

        let detail = h.factory.work_item(project.id, item.id).await.unwrap();
        assert_eq!(detail.item.board_stage_id, backlog);
        assert_eq!(detail.attempts.len(), 1);
    }

    #[tokio::test]
    async fn dispatch_never_exceeds_the_concurrency_bound() {
        let h = harness_concurrent(2).await;
        h.agent.hold_for(Duration::from_millis(60));

        let mut submitted = Vec::new();
        for index in 0..5 {
            let project = h.create_project(Some(&format!("p{index}"))).await.unwrap();
            submitted.push(h.factory.submit_attempt(project.id, "work").await.unwrap());
        }
        for attempt in &submitted {
            wait_terminal(h.store.as_ref(), attempt.id).await;
        }
        assert!(
            h.agent.max_concurrent() <= 2,
            "{} attempts ran at once with a bound of 2",
            h.agent.max_concurrent()
        );
    }

    #[tokio::test]
    async fn a_queued_attempt_left_by_a_previous_process_runs() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        // A queued attempt from before the restart: written directly, so no
        // submission wakes dispatch and the store signal is the only cue.
        let attempt = h
            .store
            .insert_attempt_with_revision(Attempt::new(&project, "survived the restart"), "system")
            .await
            .unwrap();

        h.factory.start_dispatch();
        let done = wait_terminal(h.store.as_ref(), attempt.id).await;
        assert_eq!(done.stage, Stage::Deployed);
    }

    #[tokio::test]
    async fn a_missed_wakeup_is_recovered_by_the_poll() {
        let h = harness_with_store(|store| {
            Arc::new(NoWakeupStore {
                inner: store,
                answer_after_open: None,
                decision_kind_calls: None,
                decision_answer_calls: None,
            })
        })
        .await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let attempt = h
            .store
            .insert_attempt_with_revision(Attempt::new(&project, "polled"), "system")
            .await
            .unwrap();

        // No store wakeup and no submit: only the poll can start this attempt.
        h.factory.start_dispatch();
        let done = wait_terminal(h.store.as_ref(), attempt.id).await;
        assert_eq!(done.stage, Stage::Deployed);
    }

    #[tokio::test]
    async fn a_failed_attempt_is_never_claimed_again() {
        let h = harness().await;
        let project = h.create_project(Some("notes")).await.unwrap();
        let mut attempt = Attempt::new(&project, "interrupted");
        attempt.stage = Stage::Generating;
        h.store.insert_attempt(attempt.clone()).await.unwrap();

        assert_eq!(
            h.store
                .fail_running_attempts(crate::recovery::RESTART_REASON)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            h.store
                .get_attempt(attempt.id)
                .await
                .unwrap()
                .unwrap()
                .stage,
            Stage::Failed
        );
        assert!(h.store.claim_next_attempt().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn unknown_reads_map_to_not_found_errors() {
        let h = harness().await;
        let id = uuid::Uuid::new_v4();
        assert!(matches!(
            h.factory.get_project(id).await.unwrap_err(),
            Error::ProjectNotFound(_)
        ));
        assert!(matches!(
            h.factory.get_attempt(id).await.unwrap_err(),
            Error::AttemptNotFound(_)
        ));
        assert!(matches!(
            h.factory.list_attempts(id).await.unwrap_err(),
            Error::ProjectNotFound(_)
        ));
    }

    struct FakeRunWorkspace;

    #[async_trait::async_trait]
    impl Workspace for FakeRunWorkspace {
        async fn prepare(&self, _request: &CheckoutRequest, dir: &Path) -> Result<Checkout> {
            tokio::fs::create_dir_all(dir).await?;
            tokio::fs::write(dir.join("app.txt"), "hello\n").await?;
            Ok(Checkout {
                head_sha: "abc123".to_string(),
                diff: "+hello\n".to_string(),
            })
        }
    }

    #[derive(Default)]
    struct RecordingForge {
        comments: std::sync::Mutex<Vec<(String, u64, String)>>,
    }

    #[async_trait::async_trait]
    impl ForgeClient for RecordingForge {
        fn forge(&self) -> Forge {
            Forge::Forgejo
        }

        async fn comment(&self, repository: &RepoRef, number: u64, body: &str) -> Result<()> {
            self.comments.lock().unwrap().push((
                repository.full_name.clone(),
                number,
                body.to_string(),
            ));
            Ok(())
        }
    }

    fn webhook_event(delivery_id: &str, owner: &str) -> WebhookEvent {
        WebhookEvent {
            provider: Forge::Forgejo,
            kind: WebhookEventKind::PullRequest,
            delivery_id: delivery_id.to_string(),
            event: "pull_request".to_string(),
            action: "opened".to_string(),
            actor: "alice".to_string(),
            repository: RepoRef {
                owner: owner.to_string(),
                name: "app-web".to_string(),
                full_name: format!("{owner}/app-web"),
                html_url: String::new(),
            },
            number: Some(7),
            title: Some("Add search".to_string()),
            body: None,
            url: None,
            head_sha: Some("abc123".to_string()),
            base_ref: Some("main".to_string()),
            reference: None,
        }
    }

    #[tokio::test]
    async fn webhook_dispatch_runs_an_agent_and_posts_a_comment() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("data"));
        paths.create_all().unwrap();
        let db = TestDatabase::start().await;
        let store = Arc::new(PostgresStore::connect(db.url()).await.unwrap());
        let board: Arc<dyn BoardStore> = store.clone();
        let event_store: Arc<dyn EventStore> = store.clone();
        let model = ScriptedChatModel::new(vec![
            ScriptedTurn::with_tools(
                "",
                vec![ChatToolCall {
                    id: "call-1".to_string(),
                    name: "read_file".to_string(),
                    arguments: json!({ "path": "app.txt" }),
                }],
            ),
            ScriptedTurn::with_tools(
                "",
                vec![ChatToolCall {
                    id: "call-2".to_string(),
                    name: "post_comment".to_string(),
                    arguments: json!({ "body": "LGTM" }),
                }],
            ),
            ScriptedTurn::text("Reviewed."),
        ]);
        let forge = Arc::new(RecordingForge::default());
        let mut forges: HashMap<Forge, Arc<dyn ForgeClient>> = HashMap::new();
        forges.insert(Forge::Forgejo, forge.clone());
        let runner = Arc::new(AgentRunner::new(
            model,
            Arc::new(FakeRunWorkspace),
            forges,
            paths.runs_dir(),
            Duration::from_secs(10),
        ));
        let factory = Arc::new(
            Factory::new(
                store.clone(),
                board,
                FakeRepository::new(),
                FakeAgent::new(),
                FakeSpecWriter::new(),
                FakeBuilder::new(),
                FakeDeployer::new(),
                store.clone(),
                Arc::new(FakeCheckRunner),
                None,
                paths,
                Arc::new(PassthroughTranslator),
            )
            .with_events(event_store, Some(runner)),
        );

        factory
            .create_skill(Skill::new("rust", "Rust", "Prefer small functions."))
            .await
            .unwrap();
        factory
            .create_agent(AgentDefinition::new(
                "code-review",
                "Reviews",
                "Review the change.",
                vec!["read_file".to_string(), "post_comment".to_string()],
                vec!["rust".to_string()],
                None,
            ))
            .await
            .unwrap();
        factory
            .create_trigger(Trigger::new(
                "review",
                "code-review",
                Forge::Forgejo,
                WebhookEventKind::PullRequest,
                vec!["opened".to_string()],
                Vec::new(),
                "Review {{full_name}} #{{number}}",
                true,
            ))
            .await
            .unwrap();

        let (receipt, duplicate) = factory
            .receive_webhook(webhook_event("delivery-1", "acme"), "acme", "{}")
            .await
            .unwrap();
        assert!(!duplicate);
        assert_eq!(receipt.status, DeliveryStatus::Queued);
        let run_id = receipt.run_id.expect("run id");
        let run = loop {
            let run = factory.get_run(run_id).await.unwrap();
            if run.status.is_terminal() {
                break run;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
        assert_eq!(run.output.as_deref(), Some("Reviewed."));
        assert!(run
            .logs
            .iter()
            .any(|line| line.message.contains("post_comment")));

        {
            let comments = forge.comments.lock().unwrap();
            assert_eq!(comments.len(), 1);
            assert_eq!(comments[0].0, "acme/app-web");
            assert_eq!(comments[0].1, 7);
            assert_eq!(comments[0].2, "LGTM");
        }

        let (again, duplicate) = factory
            .receive_webhook(webhook_event("delivery-1", "acme"), "acme", "{}")
            .await
            .unwrap();
        assert!(duplicate);
        assert_eq!(again.id, receipt.id);
        assert_eq!(factory.list_runs().await.unwrap().len(), 1);

        let (ignored, _) = factory
            .receive_webhook(webhook_event("delivery-2", "mallory"), "acme", "{}")
            .await
            .unwrap();
        assert_eq!(ignored.status, DeliveryStatus::Ignored);
        assert_eq!(factory.list_runs().await.unwrap().len(), 1);
    }

    mod telemetry {
        use super::*;
        use opentelemetry::metrics::MeterProvider as _;
        use opentelemetry::trace::{Status, TracerProvider as _};
        use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
        use opentelemetry_sdk::metrics::{
            InMemoryMetricExporter, PeriodicReader, SdkMeterProvider,
        };
        use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
        use tracing_subscriber::layer::SubscriberExt;

        struct Telemetry {
            spans: InMemorySpanExporter,
            tracer: SdkTracerProvider,
            metrics: InMemoryMetricExporter,
            meter: SdkMeterProvider,
            _subscriber: tracing::subscriber::DefaultGuard,
        }

        /// Keeps `tracing` from caching a callsite as disabled.
        ///
        /// While one thread-local subscriber is the only live dispatcher,
        /// `tracing-core` registers a new callsite against the registering
        /// thread's own dispatcher. A parallel test that reaches a stage span
        /// first, with no subscriber, caches it as `never` for every thread,
        /// and the telemetry test then sees no such span. A global
        /// subscriber answers `always` for those threads, so the cached
        /// interest no longer depends on which thread gets there first.
        fn keep_callsites_enabled() {
            static GLOBAL: std::sync::Once = std::sync::Once::new();
            GLOBAL.call_once(|| {
                tracing::subscriber::set_global_default(tracing_subscriber::registry())
                    .expect("no other test installs a global subscriber");
            });
        }

        fn telemetry() -> Telemetry {
            keep_callsites_enabled();
            let spans = InMemorySpanExporter::default();
            let tracer = SdkTracerProvider::builder()
                .with_simple_exporter(spans.clone())
                .build();
            let subscriber = tracing_subscriber::registry()
                .with(tracing_opentelemetry::layer().with_tracer(tracer.tracer("test")));
            let metrics = InMemoryMetricExporter::default();
            let meter = SdkMeterProvider::builder()
                .with_reader(PeriodicReader::builder(metrics.clone()).build())
                .build();
            Telemetry {
                spans,
                tracer,
                metrics,
                meter,
                _subscriber: tracing::subscriber::set_default(subscriber),
            }
        }

        impl Telemetry {
            fn spans(&self) -> Vec<SpanData> {
                self.tracer.force_flush().unwrap();
                self.spans.get_finished_spans().unwrap()
            }

            fn outcomes(&self) -> Vec<String> {
                self.meter.force_flush().unwrap();
                let exported = self.metrics.get_finished_metrics().unwrap();
                let metric = exported
                    .iter()
                    .flat_map(|resource| resource.scope_metrics())
                    .flat_map(|scope| scope.metrics())
                    .find(|metric| metric.name() == "workbench.attempt.duration")
                    .expect("attempt duration exported");
                assert_eq!(metric.unit(), "s");
                let AggregatedMetrics::F64(MetricData::Histogram(histogram)) = metric.data() else {
                    panic!("expected an f64 histogram");
                };
                histogram
                    .data_points()
                    .flat_map(|point| point.attributes().map(|kv| kv.value.to_string()))
                    .collect()
            }
        }

        async fn run(h: &Harness) -> AttemptId {
            let project = h.create_project(Some("notes")).await.unwrap();
            let attempt = h
                .store
                .insert_attempt_with_revision(
                    Attempt::new(&project, "private prompt marker"),
                    "system",
                )
                .await
                .unwrap();
            let _ = h.factory.run_attempt(attempt.id).await;
            attempt.id
        }

        #[tokio::test(flavor = "current_thread")]
        async fn deployed_attempt_nests_stage_spans_and_records_its_duration() {
            let telemetry = telemetry();
            let meter = telemetry.meter.meter("test");
            let h = harness_full(DEFAULT_CONCURRENCY, |store| store, None, Some(&meter)).await;
            let id = run(&h).await;

            let spans = telemetry.spans();
            let attempt = spans
                .iter()
                .find(|span| span.name == "attempt")
                .expect("attempt span");
            assert!(attempt
                .attributes
                .iter()
                .any(|kv| kv.key.as_str() == "workbench.attempt.id"
                    && kv.value.to_string() == id.to_string()));
            assert!(attempt
                .attributes
                .iter()
                .any(|kv| kv.key.as_str() == "workbench.project.id"));
            let allowed = [
                "otel.name",
                "otel.status_code",
                "workbench.attempt.id",
                "workbench.project.id",
                "workbench.org.id",
                "workbench.outcome",
                "workbench.duration",
                "code.file.path",
                "code.line.number",
                "code.module.name",
                "thread.id",
                "thread.name",
                "target",
                "busy_ns",
                "idle_ns",
            ];
            for attribute in &attempt.attributes {
                let key = attribute.key.as_str();
                assert!(
                    allowed.contains(&key),
                    "unexpected attempt attribute: {key}"
                );
                assert!(!attribute
                    .value
                    .to_string()
                    .contains("private prompt marker"));
            }
            assert_eq!(attempt.status, Status::Unset);
            assert!(attempt.attributes.iter().any(|kv| {
                kv.key.as_str() == "workbench.outcome" && kv.value.to_string() == "deployed"
            }));
            for stage in ["specifying", "generating", "building", "deploying"] {
                let span = spans
                    .iter()
                    .find(|span| span.name == stage)
                    .unwrap_or_else(|| panic!("{stage} span"));
                assert_eq!(
                    span.parent_span_id,
                    attempt.span_context.span_id(),
                    "{stage}"
                );
            }
            assert_eq!(telemetry.outcomes(), vec!["deployed".to_string()]);
        }

        fn probe() {
            let _span = tracing::info_span!("probe").entered();
        }

        #[tokio::test(flavor = "current_thread")]
        async fn span_first_reached_by_another_thread_is_still_recorded() {
            let telemetry = telemetry();
            std::thread::spawn(probe).join().unwrap();
            probe();

            assert!(telemetry.spans().iter().any(|span| span.name == "probe"));
        }

        #[tokio::test(flavor = "current_thread")]
        async fn failed_attempt_marks_the_span_and_metric() {
            let telemetry = telemetry();
            let meter = telemetry.meter.meter("test");
            let h = harness_full(DEFAULT_CONCURRENCY, |store| store, None, Some(&meter)).await;
            h.builder.fail();
            run(&h).await;

            let spans = telemetry.spans();
            let attempt = spans
                .iter()
                .find(|span| span.name == "attempt")
                .expect("attempt span");
            assert!(matches!(attempt.status, Status::Error { .. }));
            assert!(spans.iter().all(|span| span.name != "deploying"));
            assert_eq!(telemetry.outcomes(), vec!["failed".to_string()]);
        }
    }
}
