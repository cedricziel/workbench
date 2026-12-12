use crate::auth::{Identity, Session, SessionStore};
use crate::domain::{
    AgentResult, Approval, ApprovalStatus, Attempt, AttemptId, AttemptLease, Board, BoardItem,
    BoardStage, BoardStageColumn, BoardStageId, ChatRole, CodeWorkspace, CodeWorkspaceId,
    CodeWorkspaceStatus, Counts, Deployment, LeaseClaim, LeaseId, LogLine, MessageStatus,
    NewThreadMessage, Origin, Overview, Persona, PersonaVersion, Priority, Project, ProjectId,
    ProjectOverview, RepositoryOrigin, RosterEntry, Stage, StageCount, Thread, ThreadDetail,
    ThreadId, ThreadMessage, WorkItem, WorkItemDecision, WorkItemDetail, WorkItemId, WorkerId,
    WorkerIdentity,
};
use crate::ports::{BoardStore, ConversationStore, Store};
use crate::{Error, Result, SecretEncryptionKey, SecretValue};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::postgres::{PgListener, PgPool, PgPoolOptions, PgRow};
use sqlx::types::Json;
use sqlx::{AssertSqlSafe, Postgres, Row, Transaction};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use uuid::Uuid;

mod customer;
mod decisions;
mod discovery;
mod tenancy;
mod usage;
pub use crate::domain::DecisionAnswerEvent;
pub use customer::{
    CustomerContact, CustomerDataGapDraft, CustomerIntakeGap, CustomerIntakeProfile,
    CustomerIntakeResult, CustomerIntakeSubmission, CustomerSheet, CustomerSheetDecision,
    CustomerSheetLinkLookup, CustomerSheetLinkStatus,
};
pub use decisions::{
    AnsweredSinceLastLook, DecisionAffectedWorkItem, DecisionAnswerResult, DecisionDetail,
    DecisionDraft, DecisionEvidenceDetail, DecisionGate, DecisionHistory, DecisionInbox,
    DecisionInboxGroup, DecisionInboxItem, FileDecisionResult, OpenGateDecisionResult,
    StoredDecision, MAX_BULK_DECISIONS, MAX_DECISION_ANSWER_LENGTH, MAX_RESULTING_WORK_ITEMS,
};
pub use discovery::DiscoveryBatchOperation;
pub use usage::UsageTotals;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryImageRecord {
    pub project_id: ProjectId,
    pub repository: String,
    pub digest: crate::OciDigest,
    pub created_at: DateTime<Utc>,
    pub activated_at: Option<DateTime<Utc>>,
    pub preview_expires_at: Option<DateTime<Utc>>,
    pub active: bool,
}

pub async fn cleanup_registry_images(
    store: &dyn crate::ports::Store,
    registry: &dyn crate::ports::Registry,
    now: DateTime<Utc>,
    limit: usize,
) -> Result<usize> {
    let candidates = store.registry_cleanup_candidates(now, limit).await?;
    let mut cleaned = 0;
    for (repository, digest) in candidates {
        if !store
            .claim_registry_image_for_cleanup(now, &repository, &digest)
            .await?
        {
            continue;
        }
        match registry
            .delete(
                &repository,
                &digest,
                crate::ports::ImageReferences::default(),
            )
            .await
        {
            Ok(_) => {
                if store
                    .forget_registry_image(now, &repository, &digest)
                    .await?
                {
                    cleaned += 1;
                }
            }
            Err(_) => {
                tracing::warn!(
                    repository,
                    digest = digest.as_str(),
                    "registry image cleanup delete failed; will retry"
                );
            }
        }
    }
    Ok(cleaned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretScopeIdentity {
    Org { org_id: Uuid },
    Project { org_id: Uuid, project_id: ProjectId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretMetadata {
    pub scope: SecretScopeIdentity,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A durable Postgres service binding. The credential is decrypted only for
/// provisioning and deployment-time resolution.
pub struct ManagedPostgresBinding {
    pub id: Uuid,
    pub resource_id: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub credential: SecretValue,
}

fn scope_parts(scope: SecretScopeIdentity) -> (&'static str, Uuid, Option<ProjectId>) {
    match scope {
        SecretScopeIdentity::Org { org_id } => ("org", org_id, None),
        SecretScopeIdentity::Project { org_id, project_id } => {
            ("project", org_id, Some(project_id))
        }
    }
}

fn secret_aad(scope: SecretScopeIdentity, name: &str) -> Vec<u8> {
    let (kind, org_id, project_id) = scope_parts(scope);
    format!(
        "workbench-secret-v1|{kind}|{org_id}|{}|{name}",
        project_id.map_or_else(|| "-".to_string(), |id| id.to_string())
    )
    .into_bytes()
}

fn deployment_ids(identity: &crate::ports::DeploymentIdentity) -> (Uuid, ProjectId) {
    match identity {
        crate::ports::DeploymentIdentity::Production { org_id, project_id }
        | crate::ports::DeploymentIdentity::Preview {
            org_id, project_id, ..
        } => (*org_id, *project_id),
    }
}

fn validate_secret_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|first| first.is_ascii_uppercase() || first == '_')
        && chars.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
    if name.len() > 64 || !valid {
        return Err(Error::Store("secret name is invalid".into()));
    }
    Ok(())
}

/// Serializes schema creation across processes starting at the same time.
const SCHEMA_LOCK_KEY: i64 = 0x7762_656E_6368_0001;
const WORKER_LEASE_LOCK_KEY: i64 = SCHEMA_LOCK_KEY ^ 0x4c45415345;

/// Bump whenever `SCHEMA` changes. A missing marker permits creation only when
/// the configured schema has no application tables; other versions are refused.
const SCHEMA_VERSION: i32 = 27;

/// Postgres SQLSTATE for a detected deadlock.
const DEADLOCK_DETECTED: &str = "40P01";

/// Tables are created in dependency order: a foreign key can only reference a
/// table that already exists. Everything the factory and the feature surfaces
/// need lives in this one statement, so there is exactly one DDL site.
///
/// The batch is idempotent but not lock-free: `ALTER TABLE ... ADD COLUMN IF
/// NOT EXISTS` takes ACCESS EXCLUSIVE on the table even when the column is
/// already there, and holds it until the transaction ends. It therefore runs
/// only for an empty schema state; see
/// `ensure_schema`. The marker row is written by `apply_schema`, in the same
/// transaction, so a database either has the whole schema and its marker or
/// neither.
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS workbench_schema (
  version    integer PRIMARY KEY,
  applied_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS orgs (
  id         uuid PRIMARY KEY,
  slug       text NOT NULL UNIQUE,
  name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
  created_by text NOT NULL,
  created_at timestamptz NOT NULL,
  updated_at timestamptz NOT NULL,
  deleted_at timestamptz
);

ALTER TABLE orgs
  ADD COLUMN IF NOT EXISTS gate_spec_enabled boolean NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS gate_spec_locked boolean NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS gate_preview_enabled boolean NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS gate_preview_locked boolean NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS gate_operator_review_enabled boolean NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS gate_operator_review_locked boolean NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS gate_promote_enabled boolean NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS gate_promote_locked boolean NOT NULL DEFAULT false;

CREATE TABLE IF NOT EXISTS projects (
  seq            bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id             uuid PRIMARY KEY,
  org_id         uuid NOT NULL REFERENCES orgs(id),
  slug           text NOT NULL,
  name           text NOT NULL,
  repository_url text NOT NULL,
  repository_origin text NOT NULL
                 CHECK (repository_origin IN ('managed', 'attached')),
  url            text NOT NULL,
  created_at     timestamptz NOT NULL,
  updated_at     timestamptz NOT NULL,
  deleted_at     timestamptz,
  UNIQUE (org_id, id)
);

ALTER TABLE projects
  ADD COLUMN IF NOT EXISTS gate_spec_override boolean,
  ADD COLUMN IF NOT EXISTS gate_preview_override boolean,
  ADD COLUMN IF NOT EXISTS gate_operator_review_override boolean,
  ADD COLUMN IF NOT EXISTS gate_promote_override boolean;

CREATE UNIQUE INDEX IF NOT EXISTS projects_org_slug_key
  ON projects (org_id, slug);

CREATE UNIQUE INDEX IF NOT EXISTS projects_repository_url_key
  ON projects (repository_url);

CREATE TABLE IF NOT EXISTS managed_service_bindings (
  id              uuid PRIMARY KEY,
  org_id          uuid NOT NULL REFERENCES orgs(id),
  project_id      uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  environment     text NOT NULL CHECK (environment IN ('production', 'preview')),
  attempt_id      uuid,
  name            text NOT NULL,
  kind            text NOT NULL CHECK (kind IN ('postgres', 'object-storage')),
  resource_id     text,
  endpoint_host   text,
  endpoint_port   integer CHECK (endpoint_port BETWEEN 1 AND 65535),
  provision_state text NOT NULL CHECK (provision_state IN ('pending', 'ready', 'failed')),
  created_at      timestamptz NOT NULL,
  updated_at      timestamptz NOT NULL,
  CHECK ((environment = 'production' AND attempt_id IS NULL)
      OR (environment = 'preview' AND attempt_id IS NOT NULL)),
  FOREIGN KEY (org_id, project_id) REFERENCES projects(org_id, id) ON DELETE CASCADE,
  UNIQUE (id, org_id, project_id, environment, attempt_id, name)
);

CREATE UNIQUE INDEX IF NOT EXISTS managed_service_bindings_production_key
  ON managed_service_bindings (org_id, project_id, name, kind)
  WHERE environment = 'production';
CREATE UNIQUE INDEX IF NOT EXISTS managed_service_bindings_preview_key
  ON managed_service_bindings (org_id, project_id, attempt_id, name, kind)
  WHERE environment = 'preview';

CREATE TABLE IF NOT EXISTS managed_service_credentials (
  binding_id      uuid PRIMARY KEY REFERENCES managed_service_bindings(id) ON DELETE CASCADE,
  ciphertext      bytea NOT NULL,
  updated_at      timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS managed_service_deletions (
  binding_id      uuid PRIMARY KEY REFERENCES managed_service_bindings(id) ON DELETE CASCADE,
  delete_after    timestamptz NOT NULL,
  attempt_count   integer NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
  last_attempt_at timestamptz,
  last_error      text
);

CREATE TABLE IF NOT EXISTS managed_secrets (
  id          uuid PRIMARY KEY,
  scope       text NOT NULL CHECK (scope IN ('org', 'project')),
  org_id      uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
  project_id  uuid REFERENCES projects(id) ON DELETE CASCADE,
  name        text NOT NULL,
  ciphertext  bytea NOT NULL,
  created_at  timestamptz NOT NULL,
  updated_at  timestamptz NOT NULL,
  CHECK ((scope = 'org' AND project_id IS NULL)
      OR (scope = 'project' AND project_id IS NOT NULL)),
  FOREIGN KEY (org_id, project_id) REFERENCES projects(org_id, id) ON DELETE CASCADE
);

CREATE UNIQUE INDEX IF NOT EXISTS managed_secrets_org_name_key
  ON managed_secrets (org_id, name) WHERE scope = 'org';
CREATE UNIQUE INDEX IF NOT EXISTS managed_secrets_project_name_key
  ON managed_secrets (org_id, project_id, name) WHERE scope = 'project';

-- Databases created before the column existed keep their rows and gain a
-- managed origin. Startup recovery reads this column, so the upgrade has to
-- run before the first project query.
ALTER TABLE projects
  ADD COLUMN IF NOT EXISTS repository_origin text NOT NULL DEFAULT 'managed';

CREATE TABLE IF NOT EXISTS board_stages (
  seq                 bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id                  uuid PRIMARY KEY,
  project_id          uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name                text NOT NULL,
  position            integer NOT NULL,
  auto_start          boolean NOT NULL DEFAULT false,
  on_success_stage_id uuid,
  max_retries         integer NOT NULL DEFAULT 3 CHECK (max_retries >= 0),
  created_at          timestamptz NOT NULL,
  updated_at          timestamptz NOT NULL,
  UNIQUE (project_id, id),
  FOREIGN KEY (project_id, on_success_stage_id)
    REFERENCES board_stages(project_id, id) ON DELETE SET NULL (on_success_stage_id)
);

CREATE TABLE IF NOT EXISTS work_items (
  seq            bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id             uuid PRIMARY KEY,
  project_id     uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  board_stage_id uuid NOT NULL,
  title          text NOT NULL,
  kind           text NOT NULL DEFAULT 'work' CHECK (kind IN ('work', 'decision')),
  description    text NOT NULL DEFAULT '',
  priority       text NOT NULL DEFAULT 'normal'
                 CHECK (priority IN ('low', 'normal', 'high', 'urgent')),
  labels         text[] NOT NULL DEFAULT '{}',
  assignee       text,
  position       integer NOT NULL,
  retry_count    integer NOT NULL DEFAULT 0 CHECK (retry_count >= 0),
  decision_kind  text,
  question       text,
  options        jsonb,
  default_applied text,
  blocking       text,
  audience       text CHECK (audience IN ('member', 'customer', 'operator')),
  answer_state   text CHECK (answer_state IN ('open', 'answered')),
  answer         text,
  answered_by    text,
  answered_at    timestamptz,
  dedupe_key     text,
  previous_decision_id uuid,
  created_at     timestamptz NOT NULL,
  updated_at     timestamptz NOT NULL,
  UNIQUE (project_id, id),
  FOREIGN KEY (project_id, board_stage_id) REFERENCES board_stages(project_id, id),
  CONSTRAINT work_items_previous_decision_fk
    FOREIGN KEY (project_id, previous_decision_id) REFERENCES work_items(project_id, id),
  CHECK ((kind = 'work' AND decision_kind IS NULL AND question IS NULL AND options IS NULL
          AND default_applied IS NULL AND blocking IS NULL AND audience IS NULL
          AND answer_state IS NULL AND answer IS NULL AND answered_by IS NULL
          AND answered_at IS NULL AND dedupe_key IS NULL AND previous_decision_id IS NULL)
      OR (kind = 'decision' AND decision_kind IS NOT NULL AND question IS NOT NULL
          AND options IS NOT NULL AND blocking IS NOT NULL AND audience IS NOT NULL
          AND answer_state IS NOT NULL AND dedupe_key IS NOT NULL
          AND length(btrim(question)) > 0 AND length(btrim(dedupe_key)) > 0
          AND jsonb_typeof(options) = 'array'
          AND ((answer_state = 'open' AND answer IS NULL AND answered_by IS NULL AND answered_at IS NULL)
            OR (answer_state = 'answered' AND answer IS NOT NULL AND length(btrim(answer)) > 0
                AND answered_by IS NOT NULL AND answered_at IS NOT NULL))))
);

ALTER TABLE work_items
  ADD COLUMN IF NOT EXISTS kind text NOT NULL DEFAULT 'work',
  ADD COLUMN IF NOT EXISTS decision_kind text,
  ADD COLUMN IF NOT EXISTS question text,
  ADD COLUMN IF NOT EXISTS options jsonb,
  ADD COLUMN IF NOT EXISTS default_applied text,
  ADD COLUMN IF NOT EXISTS blocking text,
  ADD COLUMN IF NOT EXISTS audience text,
  ADD COLUMN IF NOT EXISTS answer_state text,
  ADD COLUMN IF NOT EXISTS answer text,
  ADD COLUMN IF NOT EXISTS answered_by text,
  ADD COLUMN IF NOT EXISTS answered_at timestamptz,
  ADD COLUMN IF NOT EXISTS dedupe_key text,
  ADD COLUMN IF NOT EXISTS previous_decision_id uuid;

ALTER TABLE work_items DROP CONSTRAINT IF EXISTS work_items_decision_kind_check;
ALTER TABLE work_items ADD CONSTRAINT work_items_decision_kind_check
  CHECK (decision_kind IS NULL OR decision_kind IN
    ('direction', 'wording-drift', 'default-applied', 'spec-mismatch', 'spec-conflict', 'customer-question', 'data-gap'));
ALTER TABLE work_items DROP CONSTRAINT IF EXISTS work_items_audience_check;
ALTER TABLE work_items ADD CONSTRAINT work_items_audience_check
  CHECK (audience IS NULL OR audience IN ('member', 'customer', 'operator'));

DO $$ BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_constraint
    WHERE conname = 'work_items_previous_decision_fk'
      AND conrelid = 'work_items'::regclass
  ) THEN
    ALTER TABLE work_items ADD CONSTRAINT work_items_previous_decision_fk
      FOREIGN KEY (project_id, previous_decision_id) REFERENCES work_items(project_id, id);
  END IF;
END $$;

DROP INDEX IF EXISTS work_items_open_decision_subject;
CREATE UNIQUE INDEX IF NOT EXISTS work_items_open_decision_subject
  ON work_items(project_id, decision_kind, dedupe_key)
  WHERE kind = 'decision' AND answer_state = 'open';

CREATE TABLE IF NOT EXISTS decision_affected_work_items (
  project_id          uuid NOT NULL,
  decision_id         uuid NOT NULL,
  affected_work_item_id uuid NOT NULL,
  PRIMARY KEY (project_id, decision_id, affected_work_item_id),
  FOREIGN KEY (project_id, decision_id) REFERENCES work_items(project_id, id) ON DELETE CASCADE,
  FOREIGN KEY (project_id, affected_work_item_id) REFERENCES work_items(project_id, id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS customer_contacts (
  id uuid PRIMARY KEY, project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  label text, language_tag text NOT NULL CHECK (length(language_tag) BETWEEN 2 AND 63),
  created_at timestamptz NOT NULL, updated_at timestamptz NOT NULL, UNIQUE (project_id, id)
);
CREATE TABLE IF NOT EXISTS customer_intake_profiles (
  id uuid PRIMARY KEY, project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  required_fields jsonb NOT NULL CHECK (jsonb_typeof(required_fields)='array'),
  updated_at timestamptz NOT NULL, UNIQUE (project_id, id), UNIQUE (project_id)
);
CREATE TABLE IF NOT EXISTS customer_sheets (
  id uuid PRIMARY KEY, project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  contact_id uuid NOT NULL, language_tag text NOT NULL, decisions jsonb NOT NULL CHECK (jsonb_typeof(decisions)='array'),
  intake_profile_id uuid, created_at timestamptz NOT NULL, expires_at timestamptz NOT NULL,
  UNIQUE (project_id, id),
  FOREIGN KEY (project_id, contact_id) REFERENCES customer_contacts(project_id, id),
  FOREIGN KEY (project_id, intake_profile_id) REFERENCES customer_intake_profiles(project_id, id)
);
CREATE TABLE IF NOT EXISTS customer_sheet_links (
  digest text PRIMARY KEY, sheet_id uuid NOT NULL REFERENCES customer_sheets(id) ON DELETE CASCADE,
  expires_at timestamptz NOT NULL, revoked_at timestamptz,
  request_times timestamptz[] NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS customer_intake_summaries (
  id uuid PRIMARY KEY, project_id uuid NOT NULL, sheet_id uuid, profile_id uuid NOT NULL,
  submitted_at timestamptz NOT NULL, content_digest text NOT NULL, header jsonb NOT NULL,
  row_count integer NOT NULL CHECK (row_count >= 0),
  UNIQUE (project_id, id),
  FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
  FOREIGN KEY (project_id, sheet_id) REFERENCES customer_sheets(project_id, id),
  FOREIGN KEY (project_id, profile_id) REFERENCES customer_intake_profiles(project_id, id)
);
CREATE TABLE IF NOT EXISTS customer_intake_gaps (
  project_id uuid NOT NULL, intake_id uuid NOT NULL, decision_id uuid NOT NULL, field text NOT NULL,
  PRIMARY KEY (intake_id, decision_id),
  FOREIGN KEY (project_id, intake_id) REFERENCES customer_intake_summaries(project_id, id) ON DELETE CASCADE,
  FOREIGN KEY (project_id, decision_id) REFERENCES work_items(project_id, id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS attempts (
  seq             bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id              uuid PRIMARY KEY,
  project_id      uuid NOT NULL REFERENCES projects(id),
  name            text NOT NULL,
  prompt          text NOT NULL,
  stage           text NOT NULL,
  logs            jsonb NOT NULL,
  error           text,
  deployment      jsonb,
  agent_result    jsonb,
  work_item_id    uuid,
  origin_stage_id uuid,
  discovery_revision bigint NOT NULL,
  gate_decision_id uuid,
  gate_checkpoint jsonb,
  created_at      timestamptz NOT NULL,
  updated_at      timestamptz NOT NULL,
  UNIQUE (project_id, id),
  FOREIGN KEY (project_id, work_item_id) REFERENCES work_items(project_id, id)
    ON DELETE SET NULL (work_item_id),
  FOREIGN KEY (project_id, origin_stage_id) REFERENCES board_stages(project_id, id)
    ON DELETE SET NULL (origin_stage_id)
);

CREATE TABLE IF NOT EXISTS workers (
  id uuid PRIMARY KEY,
  name text NOT NULL UNIQUE,
  created_at timestamptz NOT NULL,
  disabled_at timestamptz
);

CREATE TABLE IF NOT EXISTS worker_tokens (
  id uuid PRIMARY KEY,
  worker_id uuid NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  token_hash text NOT NULL UNIQUE CHECK (length(token_hash) = 64),
  created_at timestamptz NOT NULL,
  revoked_at timestamptz
);

CREATE TABLE IF NOT EXISTS attempt_leases (
  id uuid PRIMARY KEY,
  attempt_id uuid NOT NULL REFERENCES attempts(id) ON DELETE CASCADE,
  worker_id uuid NOT NULL REFERENCES workers(id),
  fencing_value bigint NOT NULL CHECK (fencing_value > 0),
  expires_at timestamptz NOT NULL,
  released_at timestamptz,
  created_at timestamptz NOT NULL,
  UNIQUE (attempt_id, fencing_value)
);

CREATE TABLE IF NOT EXISTS attempt_artifacts (
  attempt_id uuid NOT NULL REFERENCES attempts(id) ON DELETE CASCADE,
  kind text NOT NULL CHECK (kind IN ('source', 'build')),
  digest text NOT NULL CHECK (length(digest) = 64),
  byte_size bigint NOT NULL CHECK (byte_size >= 0),
  storage_key text NOT NULL,
  created_at timestamptz NOT NULL,
  PRIMARY KEY (attempt_id, kind, digest)
);

CREATE TABLE IF NOT EXISTS registry_images (
  project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  repository text NOT NULL,
  digest text NOT NULL CHECK (digest ~ '^sha256:[0-9a-f]{64}$'),
  created_at timestamptz NOT NULL,
  activated_at timestamptz,
  preview_expires_at timestamptz,
  active boolean NOT NULL DEFAULT false,
  deleting boolean NOT NULL DEFAULT false,
  delete_attempted_at timestamptz,
  PRIMARY KEY (project_id, repository, digest)
);

CREATE INDEX IF NOT EXISTS registry_images_by_activation
  ON registry_images(project_id, activated_at DESC) WHERE activated_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS registry_images_cleanup
  ON registry_images(created_at) WHERE active = false;

CREATE TABLE IF NOT EXISTS model_usage (
  id           uuid PRIMARY KEY,
  request_id   text NOT NULL,
  org_id       uuid NOT NULL REFERENCES orgs(id),
  project_id   uuid NOT NULL REFERENCES projects(id),
  attempt_id   uuid NOT NULL,
  provider     text NOT NULL,
  model        text NOT NULL,
  input_tokens bigint NOT NULL CHECK (input_tokens >= 0),
  output_tokens bigint NOT NULL CHECK (output_tokens >= 0),
  month        date NOT NULL CHECK (EXTRACT(DAY FROM month) = 1),
  recorded_at  timestamptz NOT NULL,
  UNIQUE (provider, request_id),
  FOREIGN KEY (project_id, attempt_id) REFERENCES attempts(project_id, id) ON DELETE RESTRICT
);

ALTER TABLE model_usage
  ADD COLUMN IF NOT EXISTS estimated boolean NOT NULL DEFAULT false;

CREATE TABLE IF NOT EXISTS model_reservations (
  attempt_id      uuid PRIMARY KEY,
  org_id          uuid NOT NULL REFERENCES orgs(id),
  project_id      uuid NOT NULL REFERENCES projects(id),
  month           date NOT NULL CHECK (EXTRACT(DAY FROM month) = 1),
  reserved_tokens bigint NOT NULL CHECK (reserved_tokens > 0),
  used_tokens     bigint NOT NULL DEFAULT 0 CHECK (used_tokens >= 0),
  inflight_tokens bigint NOT NULL DEFAULT 0,
  overrun_tokens  bigint NOT NULL DEFAULT 0 CHECK (overrun_tokens >= 0),
  remaining_tokens bigint NOT NULL CHECK (remaining_tokens >= 0),
  CHECK (remaining_tokens <= GREATEST(reserved_tokens - used_tokens, 0)),
  released_at     timestamptz,
  created_at      timestamptz NOT NULL,
  updated_at      timestamptz NOT NULL,
  FOREIGN KEY (project_id, attempt_id) REFERENCES attempts(project_id, id) ON DELETE CASCADE
);

ALTER TABLE model_reservations
  ADD COLUMN IF NOT EXISTS inflight_tokens bigint NOT NULL DEFAULT 0;

DO $$ BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_constraint
    WHERE conname = 'model_reservations_inflight_tokens_nonnegative'
      AND conrelid = 'model_reservations'::regclass
  ) THEN
    ALTER TABLE model_reservations
      ADD CONSTRAINT model_reservations_inflight_tokens_nonnegative
      CHECK (inflight_tokens >= 0);
  END IF;
END $$;

CREATE INDEX IF NOT EXISTS model_usage_by_org_month ON model_usage(org_id, month);
CREATE INDEX IF NOT EXISTS model_usage_by_project_month ON model_usage(project_id, month);
CREATE INDEX IF NOT EXISTS model_usage_by_attempt ON model_usage(attempt_id);
CREATE INDEX IF NOT EXISTS model_reservations_by_org_month ON model_reservations(org_id, month)
  WHERE released_at IS NULL;
CREATE INDEX IF NOT EXISTS model_reservations_by_project_month ON model_reservations(project_id, month)
  WHERE released_at IS NULL;

ALTER TABLE attempts
  ADD COLUMN IF NOT EXISTS agent_result jsonb,
  ADD COLUMN IF NOT EXISTS gate_decision_id uuid,
  ADD COLUMN IF NOT EXISTS gate_checkpoint jsonb;

CREATE TABLE IF NOT EXISTS attempt_gate_decisions (
  decision_id uuid PRIMARY KEY,
  project_id uuid NOT NULL,
  attempt_id uuid NOT NULL,
  gate text NOT NULL CHECK (gate IN ('spec', 'preview', 'operator-review', 'promote')),
  created_at timestamptz NOT NULL,
  FOREIGN KEY (project_id, attempt_id) REFERENCES attempts(project_id, id) ON DELETE CASCADE,
  FOREIGN KEY (project_id, decision_id) REFERENCES work_items(project_id, id) ON DELETE CASCADE,
  UNIQUE (attempt_id, gate)
);

DO $$ BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_constraint WHERE conname = 'attempts_gate_decision_fk'
  ) THEN
    ALTER TABLE attempts ADD CONSTRAINT attempts_gate_decision_fk
      FOREIGN KEY (gate_decision_id) REFERENCES attempt_gate_decisions(decision_id);
  END IF;
END $$;

CREATE INDEX IF NOT EXISTS attempt_gate_decisions_by_attempt
  ON attempt_gate_decisions(attempt_id, created_at DESC);

CREATE TABLE IF NOT EXISTS decision_evidence (
  seq         bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  project_id  uuid NOT NULL,
  decision_id uuid NOT NULL,
  attempt_id  uuid,
  evidence    jsonb NOT NULL,
  created_at  timestamptz NOT NULL,
  FOREIGN KEY (project_id, decision_id) REFERENCES work_items(project_id, id) ON DELETE CASCADE,
  FOREIGN KEY (project_id, attempt_id) REFERENCES attempts(project_id, id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS threads (
  seq        bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id         uuid PRIMARY KEY,
  title      text NOT NULL,
  project_id uuid REFERENCES projects(id) ON DELETE SET NULL,
  created_at timestamptz NOT NULL,
  updated_at timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
  seq        bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id         uuid PRIMARY KEY,
  thread_id  uuid NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  role       text NOT NULL,
  parts      jsonb NOT NULL,
  status     text NOT NULL CHECK (status IN ('complete', 'incomplete')),
  created_at timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
  token_hash   text PRIMARY KEY,
  subject      text NOT NULL,
  username     text NOT NULL,
  email        text,
  display_name text,
  groups       jsonb NOT NULL,
  id_token     text,
  created_at   timestamptz NOT NULL,
  expires_at   timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS memberships (
  org_id     uuid NOT NULL REFERENCES orgs(id),
  subject    text NOT NULL,
  username   text NOT NULL,
  role       text NOT NULL CHECK (role IN ('owner', 'admin', 'member')),
  created_at timestamptz NOT NULL,
  PRIMARY KEY (org_id, subject)
);

CREATE TABLE IF NOT EXISTS decision_answer_events (
  seq         bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id          uuid PRIMARY KEY,
  org_id      uuid NOT NULL,
  project_id  uuid NOT NULL,
  decision_id uuid NOT NULL,
  subject     text NOT NULL,
  answer      text NOT NULL,
  actor_context jsonb,
  action      jsonb,
  normalized_input jsonb,
  produced    jsonb,
  created_at  timestamptz NOT NULL,
  FOREIGN KEY (org_id, project_id) REFERENCES projects(org_id, id),
  FOREIGN KEY (project_id, decision_id) REFERENCES work_items(project_id, id),
  CONSTRAINT decision_answer_events_answer_check CHECK (length(btrim(answer)) > 0),
  CONSTRAINT decision_answer_events_action_check CHECK (
    action IS NULL OR (jsonb_typeof(action) = 'string'
      AND action #>> '{}' IN ('spec_change', 'code_fix', 'clarification', 'discovery_batch', 'none'))
  ),
  CONSTRAINT decision_answer_events_produced_check CHECK (
    produced IS NULL OR jsonb_typeof(produced) = 'array'
  )
);

ALTER TABLE decision_answer_events
  ADD COLUMN IF NOT EXISTS action jsonb,
  ADD COLUMN IF NOT EXISTS normalized_input jsonb,
  ADD COLUMN IF NOT EXISTS produced jsonb,
  ADD COLUMN IF NOT EXISTS actor_context jsonb,
  DROP COLUMN IF EXISTS resulting_work_item_ids;

ALTER TABLE decision_answer_events
  ALTER COLUMN action DROP DEFAULT,
  ALTER COLUMN action DROP NOT NULL,
  ALTER COLUMN normalized_input DROP DEFAULT,
  ALTER COLUMN normalized_input DROP NOT NULL,
  ALTER COLUMN produced DROP DEFAULT,
  ALTER COLUMN produced DROP NOT NULL;

DO $$ BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname='decision_answer_events_answer_check'
                 AND conrelid='decision_answer_events'::regclass) THEN
    ALTER TABLE decision_answer_events ADD CONSTRAINT decision_answer_events_answer_check
      CHECK (length(btrim(answer)) > 0);
  END IF;
  ALTER TABLE decision_answer_events DROP CONSTRAINT IF EXISTS decision_answer_events_action_check;
  ALTER TABLE decision_answer_events ADD CONSTRAINT decision_answer_events_action_check
    CHECK (action IS NULL OR (jsonb_typeof(action) = 'string'
      AND action #>> '{}' IN ('spec_change', 'code_fix', 'clarification', 'discovery_batch', 'none')));
  IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname='decision_answer_events_produced_check'
                 AND conrelid='decision_answer_events'::regclass) THEN
    ALTER TABLE decision_answer_events ADD CONSTRAINT decision_answer_events_produced_check
      CHECK (produced IS NULL OR jsonb_typeof(produced) = 'array');
  END IF;
END $$;

DROP TABLE IF EXISTS decision_inbox_cursors;

CREATE TABLE IF NOT EXISTS decision_seen (
  org_id       uuid NOT NULL,
  subject      text NOT NULL,
  decision_id  uuid NOT NULL,
  seen_updated_at timestamptz NOT NULL,
  PRIMARY KEY (org_id, subject, decision_id),
  FOREIGN KEY (decision_id) REFERENCES work_items(id) ON DELETE CASCADE,
  FOREIGN KEY (org_id, subject) REFERENCES memberships(org_id, subject) ON DELETE CASCADE
);

CREATE OR REPLACE FUNCTION reject_decision_event_mutation() RETURNS trigger
LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'decision answer events are append-only'; END $$;

DROP TRIGGER IF EXISTS decision_answer_events_append_only ON decision_answer_events;
CREATE TRIGGER decision_answer_events_append_only
  BEFORE UPDATE OR DELETE ON decision_answer_events
  FOR EACH ROW EXECUTE FUNCTION reject_decision_event_mutation();
DROP TRIGGER IF EXISTS decision_answer_events_no_truncate ON decision_answer_events;
CREATE TRIGGER decision_answer_events_no_truncate
  BEFORE TRUNCATE ON decision_answer_events
  FOR EACH STATEMENT EXECUTE FUNCTION reject_decision_event_mutation();

CREATE TABLE IF NOT EXISTS invites (
  id          uuid PRIMARY KEY,
  org_id      uuid NOT NULL REFERENCES orgs(id),
  role        text NOT NULL CHECK (role IN ('admin', 'member')),
  token_hash  text NOT NULL UNIQUE,
  created_by  text NOT NULL,
  created_at  timestamptz NOT NULL,
  expires_at  timestamptz NOT NULL,
  redeemed_by text,
  redeemed_at timestamptz,
  revoked_at  timestamptz
);

CREATE TABLE IF NOT EXISTS api_tokens (
  id         uuid PRIMARY KEY,
  subject    text NOT NULL,
  username   text NOT NULL,
  name       text NOT NULL CHECK (length(name) >= 1),
  token_hash text NOT NULL UNIQUE,
  created_at timestamptz NOT NULL,
  revoked_at timestamptz
);

CREATE TABLE IF NOT EXISTS personas (
  id           uuid PRIMARY KEY,
  org_id       uuid NOT NULL REFERENCES orgs(id),
  name         text NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
  role         text NOT NULL CHECK (length(role) BETWEEN 1 AND 120),
  goals        jsonb NOT NULL DEFAULT '[]'::jsonb,
  pains        jsonb NOT NULL DEFAULT '[]'::jsonb,
  constraints  jsonb NOT NULL DEFAULT '[]'::jsonb,
  version      integer NOT NULL CHECK (version >= 1),
  origin       text NOT NULL CHECK (origin IN ('human', 'assistant', 'imported')),
  created_by   text NOT NULL,
  updated_by   text NOT NULL,
  created_at   timestamptz NOT NULL,
  updated_at   timestamptz NOT NULL,
  archived_at  timestamptz
);

CREATE TABLE IF NOT EXISTS persona_versions (
  persona_id   uuid NOT NULL REFERENCES personas(id),
  version      integer NOT NULL CHECK (version >= 1),
  name         text NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
  role         text NOT NULL CHECK (length(role) BETWEEN 1 AND 120),
  goals        jsonb NOT NULL,
  pains        jsonb NOT NULL,
  constraints  jsonb NOT NULL,
  origin       text NOT NULL CHECK (origin IN ('human', 'assistant', 'imported')),
  created_by   text NOT NULL,
  updated_by   text NOT NULL,
  created_at   timestamptz NOT NULL,
  PRIMARY KEY (persona_id, version)
);

CREATE TABLE IF NOT EXISTS project_roster (
  project_id      uuid NOT NULL REFERENCES projects(id),
  persona_id      uuid NOT NULL,
  persona_version integer NOT NULL,
  attached_at     timestamptz NOT NULL,
  PRIMARY KEY (project_id, persona_id),
  FOREIGN KEY (persona_id, persona_version)
    REFERENCES persona_versions(persona_id, version)
);

CREATE TABLE IF NOT EXISTS user_stories (
  id                   uuid PRIMARY KEY,
  project_id           uuid NOT NULL REFERENCES projects(id),
  persona_id           uuid NOT NULL REFERENCES personas(id),
  title                text NOT NULL CHECK (length(title) BETWEEN 1 AND 120),
  as_a                 text NOT NULL CHECK (length(as_a) > 0),
  i_want               text NOT NULL CHECK (length(i_want) > 0),
  so_that              text NOT NULL CHECK (length(so_that) > 0),
  acceptance_criteria  jsonb NOT NULL,
  priority             text NOT NULL CHECK (priority IN ('must', 'should', 'could')),
  created_by           text NOT NULL,
  updated_by           text NOT NULL,
  created_at           timestamptz NOT NULL,
  updated_at           timestamptz NOT NULL,
  archived_at          timestamptz
);

CREATE TABLE IF NOT EXISTS jobs (
  id          uuid PRIMARY KEY,
  project_id  uuid NOT NULL REFERENCES projects(id),
  persona_id  uuid REFERENCES personas(id),
  situation   text NOT NULL CHECK (length(situation) > 0),
  motivation  text NOT NULL CHECK (length(motivation) > 0),
  outcome     text NOT NULL CHECK (length(outcome) > 0),
  workaround  text,
  created_by  text NOT NULL,
  updated_by  text NOT NULL,
  created_at  timestamptz NOT NULL,
  updated_at  timestamptz NOT NULL,
  archived_at timestamptz
);

CREATE TABLE IF NOT EXISTS discovery_revisions (
  id                       uuid PRIMARY KEY,
  project_id               uuid NOT NULL REFERENCES projects(id),
  counter                  bigint NOT NULL CHECK (counter >= 1),
  snapshot                 jsonb NOT NULL,
  digest                   text NOT NULL,
  pinned_persona_versions jsonb NOT NULL,
  created_by               text NOT NULL,
  created_at               timestamptz NOT NULL,
  approved_by              text,
  approved_at              timestamptz,
  UNIQUE (project_id, counter)
);

CREATE TABLE IF NOT EXISTS approvals (
  seq          bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id           uuid PRIMARY KEY,
  thread_id    uuid NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  tool_call_id text NOT NULL,
  tool_name    text NOT NULL,
  arguments    jsonb NOT NULL,
  status       text NOT NULL CHECK (status IN ('pending', 'allowed', 'denied')),
  created_at   timestamptz NOT NULL,
  decided_at   timestamptz,
  turns_used   integer NOT NULL DEFAULT 0,
  UNIQUE (thread_id, tool_call_id)
);

-- Approval tables created before the turn bound spanned resumes gain the
-- column with a zero count.
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS turns_used integer NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS webhook_deliveries (
  seq                  bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id                   uuid PRIMARY KEY,
  provider             text NOT NULL,
  provider_delivery_id text NOT NULL,
  event                text NOT NULL,
  action               text NOT NULL,
  repository           text NOT NULL,
  number               bigint,
  actor                text NOT NULL,
  status               text NOT NULL,
  reason               text,
  run_id               uuid,
  payload              jsonb NOT NULL,
  received_at          timestamptz NOT NULL,
  UNIQUE (provider, provider_delivery_id)
);

CREATE TABLE IF NOT EXISTS agents (
  name          text PRIMARY KEY,
  description   text NOT NULL,
  system_prompt text NOT NULL,
  tools         jsonb NOT NULL,
  skills        jsonb NOT NULL,
  max_turns     integer NOT NULL CHECK (max_turns BETWEEN 1 AND 16),
  created_at    timestamptz NOT NULL,
  updated_at    timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS skills (
  name        text PRIMARY KEY,
  description text NOT NULL,
  body        text NOT NULL,
  created_at  timestamptz NOT NULL,
  updated_at  timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS triggers (
  seq          bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id           uuid PRIMARY KEY,
  name         text NOT NULL UNIQUE,
  agent        text NOT NULL REFERENCES agents(name),
  provider     text NOT NULL,
  event        text NOT NULL,
  actions      jsonb NOT NULL,
  repositories jsonb NOT NULL,
  prompt       text NOT NULL,
  enabled      boolean NOT NULL,
  created_at   timestamptz NOT NULL,
  updated_at   timestamptz NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_runs (
  seq         bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id          uuid PRIMARY KEY,
  delivery_id uuid REFERENCES webhook_deliveries(id),
  agent       text NOT NULL,
  trigger     text NOT NULL,
  status      text NOT NULL,
  repository  text NOT NULL,
  number      bigint,
  head_sha    text,
  prompt      text NOT NULL,
  logs        jsonb NOT NULL,
  output      text,
  error       text,
  created_at  timestamptz NOT NULL,
  updated_at  timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS workspaces (
  seq               bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
  id                uuid PRIMARY KEY,
  thread_id         uuid NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  project_id        uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  base_sha          text NOT NULL,
  branch            text,
  pull_request_url  text,
  status            text NOT NULL CHECK (status IN ('open', 'closed')),
  created_at        timestamptz NOT NULL,
  updated_at        timestamptz NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS workspaces_one_open_per_thread
  ON workspaces (thread_id) WHERE status = 'open';

CREATE INDEX IF NOT EXISTS attempts_by_project ON attempts(project_id, seq DESC);
CREATE INDEX IF NOT EXISTS attempts_queued ON attempts(seq) WHERE stage = 'queued';
CREATE UNIQUE INDEX IF NOT EXISTS attempt_leases_one_active
  ON attempt_leases(attempt_id) WHERE released_at IS NULL;
CREATE INDEX IF NOT EXISTS attempt_leases_by_expiry
  ON attempt_leases(expires_at) WHERE released_at IS NULL;
CREATE INDEX IF NOT EXISTS worker_tokens_by_worker
  ON worker_tokens(worker_id, created_at DESC) WHERE revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS attempt_artifacts_latest
  ON attempt_artifacts(attempt_id, kind, created_at DESC);
DROP INDEX IF EXISTS attempts_one_running_per_project;
CREATE UNIQUE INDEX IF NOT EXISTS attempts_one_running_per_project
  ON attempts(project_id)
  WHERE stage IN ('specifying', 'generating', 'building', 'deploying', 'awaiting_spec',
                  'awaiting_preview', 'awaiting_operator_review', 'awaiting_promote');
DROP INDEX IF EXISTS attempts_one_active_per_work_item;
CREATE UNIQUE INDEX IF NOT EXISTS attempts_one_active_per_work_item
  ON attempts(work_item_id)
  WHERE work_item_id IS NOT NULL
    AND stage IN ('queued', 'specifying', 'generating', 'building', 'deploying', 'awaiting_spec',
                  'awaiting_preview', 'awaiting_operator_review', 'awaiting_promote');
CREATE INDEX IF NOT EXISTS board_stages_by_project
  ON board_stages(project_id, position, seq);
CREATE INDEX IF NOT EXISTS work_items_by_stage
  ON work_items(board_stage_id, position, seq);
CREATE INDEX IF NOT EXISTS work_items_by_labels ON work_items USING gin (labels);
CREATE INDEX IF NOT EXISTS threads_recent ON threads(updated_at DESC, seq DESC);
CREATE INDEX IF NOT EXISTS threads_by_project ON threads(project_id, updated_at DESC);
CREATE INDEX IF NOT EXISTS messages_by_thread ON messages(thread_id, seq);
CREATE INDEX IF NOT EXISTS sessions_by_expiry ON sessions(expires_at);
"#;

/// Postgres-backed store. Attempt state and queue membership live in the same
/// tables, so a worker in any process can claim work without coordinating with
/// this one.
pub struct PostgresStore {
    pool: PgPool,
    secret_encryption_key: Option<SecretEncryptionKey>,
    discovery_limits: crate::config::DiscoveryLimits,
    model_budgets: crate::config::ModelBudgetLimits,
    wakeup: Option<Arc<Notify>>,
    listener: Mutex<Option<JoinHandle<()>>>,
}

/// Channel the enqueue path notifies. Payload-less on purpose: it only says
/// "the queue may have grown", and a missed message is recovered by the poll.
const NOTIFY_CHANNEL: &str = "workbench_attempts";

// These fixed column lists are the only SQL fragments interpolated below.
const ATTEMPT_COLUMNS: &str = "id, project_id, name, prompt, stage, logs, error, deployment, agent_result, work_item_id, origin_stage_id, discovery_revision, gate_decision_id, gate_checkpoint, created_at, updated_at";
const ATTEMPT_COLUMNS_A: &str = "a.id, a.project_id, a.name, a.prompt, a.stage, a.logs, a.error, a.deployment, a.agent_result, a.work_item_id, a.origin_stage_id, a.discovery_revision, a.gate_decision_id, a.gate_checkpoint, a.created_at, a.updated_at";

/// Claims the oldest queued attempt whose project has nothing running. Skips
/// locked rows so concurrent workers take different attempts. The partial
/// unique index on running attempts is the real guard: two workers can both
/// pass the `NOT EXISTS` check, and the loser's update fails instead of
/// starting a second attempt on one project.
const CLAIM_NEXT: &str = r#"
WITH next AS (
  SELECT a.id
  FROM attempts a
  JOIN projects p ON p.id = a.project_id
  WHERE a.stage = 'queued'
    AND p.deleted_at IS NULL
    AND NOT EXISTS (
      SELECT 1 FROM attempts running
      WHERE running.project_id = a.project_id
        AND running.stage IN ('specifying', 'generating', 'building', 'deploying', 'awaiting_spec',
                              'awaiting_preview', 'awaiting_operator_review', 'awaiting_promote'))
    -- Only a project's oldest queued attempt is eligible. SKIP LOCKED would
    -- otherwise pass over an older attempt that a concurrent claim has locked
    -- and let the newer one win the one-running-per-project index.
    AND NOT EXISTS (
      SELECT 1 FROM attempts earlier
      WHERE earlier.project_id = a.project_id
        AND earlier.stage = 'queued'
        AND earlier.seq < a.seq)
  ORDER BY a.seq
  FOR UPDATE OF a SKIP LOCKED
  LIMIT 1
)
UPDATE attempts SET stage = CASE
      WHEN gate_checkpoint->'deployment' IS NOT NULL
       AND gate_checkpoint->'deployment' <> 'null'::jsonb THEN 'deploying'
      ELSE COALESCE(gate_checkpoint->>'resume_stage', 'specifying')
    END,
    updated_at = now()
WHERE id = (SELECT id FROM next)
RETURNING {ATTEMPT_COLUMNS}
"#;

impl fmt::Debug for PostgresStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PostgresStore").finish_non_exhaustive()
    }
}

impl PostgresStore {
    /// Connects, then brings the schema up to date if it is not already.
    pub async fn connect(database_url: &str) -> Result<Self> {
        Self::connect_with_discovery_limits(database_url, crate::config::DiscoveryLimits::default())
            .await
    }

    /// Connects using the discovery create limits validated from startup config.
    pub async fn connect_with_discovery_limits(
        database_url: &str,
        discovery_limits: crate::config::DiscoveryLimits,
    ) -> Result<Self> {
        Self::connect_with_limits(
            database_url,
            discovery_limits,
            crate::config::ModelBudgetLimits::default(),
        )
        .await
    }

    pub async fn connect_with_limits(
        database_url: &str,
        discovery_limits: crate::config::DiscoveryLimits,
        model_budgets: crate::config::ModelBudgetLimits,
    ) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(10)
            .connect(database_url)
            .await
            .map_err(db_err)?;
        Self::from_pool(pool, database_url, discovery_limits, model_budgets).await
    }

    async fn from_pool(
        pool: PgPool,
        database_url: &str,
        discovery_limits: crate::config::DiscoveryLimits,
        model_budgets: crate::config::ModelBudgetLimits,
    ) -> Result<Self> {
        ensure_schema(&pool).await?;

        // Without a listener the store still works; dispatch just polls.
        let (wakeup, listener) = match listen_for_queued_attempts(database_url).await {
            Ok((notify, handle)) => (Some(notify), Some(handle)),
            Err(err) => {
                tracing::warn!(error = %err, "queue listener unavailable; dispatch will poll");
                (None, None)
            }
        };
        Ok(Self {
            pool,
            secret_encryption_key: None,
            discovery_limits,
            model_budgets,
            wakeup,
            listener: Mutex::new(listener),
        })
    }

    /// The pool, for store implementations that share this schema.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn with_secret_encryption_key(mut self, key: SecretEncryptionKey) -> Self {
        self.secret_encryption_key = Some(key);
        self
    }

    fn secret_encryption_key(&self) -> Result<&SecretEncryptionKey> {
        self.secret_encryption_key.as_ref().ok_or_else(|| {
            Error::Config("WORKBENCH_SECRET_ENCRYPTION_KEY is required for managed services".into())
        })
    }

    async fn put_secret_value(
        &self,
        scope: SecretScopeIdentity,
        name: &str,
        value: SecretValue,
    ) -> Result<SecretMetadata> {
        validate_secret_name(name)?;
        let key = self.secret_encryption_key()?;
        let ciphertext = crate::secret_encryption::encrypt(
            key,
            &secret_aad(scope, name),
            value.expose().as_bytes(),
        )?;
        let now = crate::domain::now();
        let id = Uuid::new_v4();
        let (scope_name, org_id, project_id) = scope_parts(scope);
        let query = if scope_name == "org" {
            "INSERT INTO managed_secrets (id, scope, org_id, project_id, name, ciphertext, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $7) \
             ON CONFLICT (org_id, name) WHERE scope = 'org' DO UPDATE SET ciphertext = EXCLUDED.ciphertext, updated_at = EXCLUDED.updated_at"
        } else {
            "INSERT INTO managed_secrets (id, scope, org_id, project_id, name, ciphertext, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $7) \
             ON CONFLICT (org_id, project_id, name) WHERE scope = 'project' DO UPDATE SET ciphertext = EXCLUDED.ciphertext, updated_at = EXCLUDED.updated_at"
        };
        sqlx::query(query)
            .bind(id)
            .bind(scope_name)
            .bind(org_id)
            .bind(project_id)
            .bind(name)
            .bind(ciphertext)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        let row = sqlx::query(
            "SELECT created_at, updated_at FROM managed_secrets WHERE scope = $1 AND org_id = $2 AND project_id IS NOT DISTINCT FROM $3 AND name = $4",
        )
        .bind(scope_name)
        .bind(org_id)
        .bind(project_id)
        .bind(name)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(SecretMetadata {
            scope,
            name: name.to_string(),
            created_at: row.try_get("created_at").map_err(db_err)?,
            updated_at: row.try_get("updated_at").map_err(db_err)?,
        })
    }

    async fn list_secret_metadata(
        &self,
        scope: SecretScopeIdentity,
    ) -> Result<Vec<SecretMetadata>> {
        let (scope_name, org_id, project_id) = scope_parts(scope);
        let rows = sqlx::query(
            "SELECT name, created_at, updated_at FROM managed_secrets WHERE scope = $1 AND org_id = $2 AND project_id IS NOT DISTINCT FROM $3 ORDER BY name",
        )
        .bind(scope_name)
        .bind(org_id)
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|row| {
                Ok(SecretMetadata {
                    scope,
                    name: row.try_get("name").map_err(db_err)?,
                    created_at: row.try_get("created_at").map_err(db_err)?,
                    updated_at: row.try_get("updated_at").map_err(db_err)?,
                })
            })
            .collect()
    }

    async fn delete_secret_value(&self, scope: SecretScopeIdentity, name: &str) -> Result<bool> {
        validate_secret_name(name)?;
        let (scope_name, org_id, project_id) = scope_parts(scope);
        let result = sqlx::query(
            "DELETE FROM managed_secrets WHERE scope = $1 AND org_id = $2 AND project_id IS NOT DISTINCT FROM $3 AND name = $4",
        )
        .bind(scope_name)
        .bind(org_id)
        .bind(project_id)
        .bind(name)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(result.rows_affected() != 0)
    }

    async fn resolve_secrets(
        &self,
        identity: &crate::ports::DeploymentIdentity,
        secrets: &[crate::SecretReference],
    ) -> Result<Vec<crate::ports::RuntimeEnvironmentVariable>> {
        let key = self.secret_encryption_key()?;
        let (org_id, project_id) = deployment_ids(identity);
        let mut bindings = Vec::with_capacity(secrets.len());
        for secret in secrets {
            let scope = match secret.scope {
                crate::SecretScope::Org => SecretScopeIdentity::Org { org_id },
                crate::SecretScope::Project => SecretScopeIdentity::Project { org_id, project_id },
            };
            let (scope_name, bound_org, bound_project) = scope_parts(scope);
            let ciphertext: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT ciphertext FROM managed_secrets WHERE scope = $1 AND org_id = $2 AND project_id IS NOT DISTINCT FROM $3 AND name = $4",
            )
            .bind(scope_name)
            .bind(bound_org)
            .bind(bound_project)
            .bind(&secret.name)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
            let ciphertext =
                ciphertext.ok_or_else(|| Error::Store("declared secret is unavailable".into()))?;
            let plaintext = crate::secret_encryption::decrypt(
                key,
                &secret_aad(scope, &secret.name),
                &ciphertext,
            )?;
            let value = String::from_utf8(plaintext)
                .map_err(|_| Error::Store("stored secret is not valid UTF-8".into()))?;
            bindings.push(crate::ports::RuntimeEnvironmentVariable {
                name: secret.name.clone(),
                value,
            });
        }
        Ok(bindings)
    }

    /// Convenience for fixtures: insert a project with the default board.
    pub async fn insert_project(&self, project: Project) -> Result<()> {
        let stages = crate::domain::default_board_stages(project.id);
        <Self as Store>::insert_project(self, project, stages).await
    }

    pub async fn record_registry_image(&self, record: RegistryImageRecord) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1 || ':' || $2, 0))")
            .bind(&record.repository)
            .bind(record.digest.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let deleting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM registry_images WHERE repository = $1 AND digest = $2 AND deleting)",
        )
        .bind(&record.repository)
        .bind(record.digest.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if deleting {
            return Err(Error::Store("registry image is being deleted".into()));
        }
        sqlx::query(
            "INSERT INTO registry_images \
             (project_id, repository, digest, created_at, activated_at, preview_expires_at, active, deleting) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, false) \
             ON CONFLICT (project_id, repository, digest) DO UPDATE SET \
             created_at = EXCLUDED.created_at, \
             activated_at = COALESCE(EXCLUDED.activated_at, registry_images.activated_at), \
             preview_expires_at = EXCLUDED.preview_expires_at, active = EXCLUDED.active",
        )
        .bind(record.project_id)
        .bind(record.repository)
        .bind(record.digest.as_str())
        .bind(record.created_at)
        .bind(record.activated_at)
        .bind(record.preview_expires_at)
        .bind(record.active)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    pub async fn registry_cleanup_candidates(
        &self,
        now: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<(String, crate::OciDigest)>> {
        if limit == 0 || limit > 1000 {
            return Err(Error::InvalidRequest(
                "registry cleanup limit must be between 1 and 1000".into(),
            ));
        }
        let rows = sqlx::query(
            r#"WITH ranked AS (
                 SELECT project_id, repository, digest, active, preview_expires_at,
                   row_number() OVER (PARTITION BY project_id ORDER BY activated_at DESC NULLS LAST) AS position
                 FROM registry_images WHERE activated_at IS NOT NULL
               ), protected AS (
                 SELECT repository, digest FROM registry_images WHERE active OR preview_expires_at > $1
                 UNION SELECT repository, digest FROM ranked WHERE position <= 10
               )
               SELECT image.repository, image.digest,
                 MIN(image.delete_attempted_at) AS delete_attempted_at,
                 MIN(image.created_at) AS created_at
               FROM registry_images image
               WHERE (image.deleting AND image.delete_attempted_at <= $1 - INTERVAL '5 minutes')
                 OR (NOT image.deleting AND image.created_at <= $1 - INTERVAL '24 hours'
                 AND NOT EXISTS (SELECT 1 FROM protected WHERE protected.repository = image.repository
                   AND protected.digest = image.digest))
               GROUP BY image.repository, image.digest
               ORDER BY delete_attempted_at ASC NULLS FIRST, created_at, image.repository, image.digest
               LIMIT $2"#,
        )
        .bind(now)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|row| {
                let repository: String = row.try_get("repository").map_err(db_err)?;
                let digest: String = row.try_get("digest").map_err(db_err)?;
                Ok((repository, crate::OciDigest::parse(digest)?))
            })
            .collect()
    }

    pub async fn claim_registry_image_for_cleanup(
        &self,
        now: DateTime<Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1 || ':' || $2, 0))")
            .bind(repository)
            .bind(digest.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let claimed = sqlx::query(
            r#"WITH ranked AS (
                 SELECT project_id, repository, digest,
                   row_number() OVER (PARTITION BY project_id ORDER BY activated_at DESC NULLS LAST) AS position
                 FROM registry_images WHERE activated_at IS NOT NULL
               )
               UPDATE registry_images image SET deleting = true, delete_attempted_at = $3
               WHERE image.repository = $1 AND image.digest = $2
                 AND ((image.deleting AND image.delete_attempted_at <= $3 - INTERVAL '5 minutes')
                   OR (NOT image.deleting AND image.created_at <= $3 - INTERVAL '24 hours'))
                 AND NOT EXISTS (
                   SELECT 1 FROM registry_images protected
                   WHERE protected.repository = $1 AND protected.digest = $2
                     AND (protected.active OR protected.preview_expires_at > $3 OR protected.created_at > $3 - INTERVAL '24 hours')
                 )
                 AND NOT EXISTS (
                   SELECT 1 FROM ranked WHERE ranked.repository = $1 AND ranked.digest = $2 AND ranked.position <= 10
                 )"#,
        )
        .bind(repository)
        .bind(digest.as_str())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected()
            > 0;
        tx.commit().await.map_err(db_err)?;
        Ok(claimed)
    }

    pub async fn forget_registry_image(
        &self,
        now: DateTime<Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1 || ':' || $2, 0))")
            .bind(repository)
            .bind(digest.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let deleted = sqlx::query(
            r#"WITH ranked AS (
                 SELECT project_id, repository, digest,
                   row_number() OVER (PARTITION BY project_id ORDER BY activated_at DESC NULLS LAST) AS position
                 FROM registry_images WHERE activated_at IS NOT NULL
               )
               DELETE FROM registry_images image
               WHERE image.repository = $1 AND image.digest = $2 AND image.deleting
                 AND NOT image.active AND (image.preview_expires_at IS NULL OR image.preview_expires_at <= $3)
                 AND image.created_at <= $3 - INTERVAL '24 hours'
                 AND NOT EXISTS (
                   SELECT 1 FROM registry_images protected WHERE protected.repository = $1 AND protected.digest = $2
                     AND (protected.active OR protected.preview_expires_at > $3 OR protected.created_at > $3 - INTERVAL '24 hours')
                 )
                 AND NOT EXISTS (
                   SELECT 1 FROM ranked WHERE ranked.repository = $1 AND ranked.digest = $2 AND ranked.position <= 10
                 )"#,
        )
        .bind(repository)
        .bind(digest.as_str())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(deleted.rows_affected() > 0)
    }
}

/// Runs the DDL only when the version marker is missing or stale.
///
/// Why concurrent `connect` calls are safe:
///
/// - On a current schema nothing here takes a lock on an application table: the
///   check is one plain read of `workbench_schema`. A process connecting to a
///   live database therefore cannot queue an ACCESS EXCLUSIVE lock behind, or
///   in front of, another session's ordinary work. That collision, between the
///   DDL batch and the dispatch poller, was the 40P01 deadlock behind RAK-48.
///   The advisory lock below only serializes DDL against other DDL and could
///   never have prevented it.
/// - When the schema is missing, the advisory lock makes processes take turns
///   and the schema state is re-checked under it, so the loser of a race finds
///   the work done and skips it. A fresh database has no data session to collide
///   with; creation can still retry once if a lock cycle occurs.
async fn ensure_schema(pool: &PgPool) -> Result<()> {
    let mut conn = pool.acquire().await.map_err(db_err)?;
    match schema_status(&mut conn).await.map_err(db_err)? {
        SchemaStatus::Current => return Ok(()),
        SchemaStatus::Incompatible(found) => return Err(schema_version_error(&found)),
        SchemaStatus::Missing => {}
    }
    match apply_schema(pool).await {
        Err(SchemaApplyError::Database(err)) if is_deadlock(&err) => {
            tracing::error!(
                sqlstate = DEADLOCK_DETECTED,
                error = %err,
                "schema upgrade deadlocked with another session; retrying once"
            );
            apply_schema(pool).await.map_err(schema_apply_error)
        }
        Err(SchemaApplyError::Incompatible(found)) => Err(schema_version_error(&found)),
        Err(SchemaApplyError::Database(err)) => Err(db_err(err)),
        Ok(()) => Ok(()),
    }
}

/// Takes the advisory lock, re-checks the marker, and only then runs the batch
/// and records the version, all in one transaction.
async fn apply_schema(pool: &PgPool) -> std::result::Result<(), SchemaApplyError> {
    let mut tx = pool.begin().await.map_err(SchemaApplyError::Database)?;
    lock_schema(&mut tx)
        .await
        .map_err(SchemaApplyError::Database)?;
    match schema_status(&mut tx)
        .await
        .map_err(SchemaApplyError::Database)?
    {
        SchemaStatus::Current => {
            return tx.commit().await.map_err(SchemaApplyError::Database);
        }
        SchemaStatus::Missing => {}
        SchemaStatus::Incompatible(found) => return Err(SchemaApplyError::Incompatible(found)),
    }
    sqlx::raw_sql(SCHEMA)
        .execute(&mut *tx)
        .await
        .map_err(SchemaApplyError::Database)?;
    sqlx::query("DELETE FROM workbench_schema")
        .execute(&mut *tx)
        .await
        .map_err(SchemaApplyError::Database)?;
    sqlx::query("INSERT INTO workbench_schema (version) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(SCHEMA_VERSION)
        .execute(&mut *tx)
        .await
        .map_err(SchemaApplyError::Database)?;
    tx.commit().await.map_err(SchemaApplyError::Database)
}

enum SchemaStatus {
    Current,
    Missing,
    Incompatible(String),
}

enum SchemaApplyError {
    Database(sqlx::Error),
    Incompatible(String),
}

fn schema_apply_error(error: SchemaApplyError) -> Error {
    match error {
        SchemaApplyError::Database(error) => db_err(error),
        SchemaApplyError::Incompatible(found) => schema_version_error(&found),
    }
}

fn schema_version_error(found: &str) -> Error {
    Error::Store(format!(
        "database schema has found version {found}; expected version {SCHEMA_VERSION}. Workbench does not migrate schemas; the database must be dropped and recreated"
    ))
}

/// A missing marker table is checked by name first: querying it directly would
/// fail, and a failed statement aborts the transaction it ran in.
async fn schema_status(
    conn: &mut sqlx::PgConnection,
) -> std::result::Result<SchemaStatus, sqlx::Error> {
    let marker_table_exists: bool =
        sqlx::query_scalar("SELECT to_regclass('workbench_schema') IS NOT NULL")
            .fetch_one(&mut *conn)
            .await?;
    if marker_table_exists {
        let versions: Vec<i32> = sqlx::query_scalar("SELECT version FROM workbench_schema")
            .fetch_all(&mut *conn)
            .await?;
        if let Some(version) = versions.iter().find(|version| **version != SCHEMA_VERSION) {
            return Ok(SchemaStatus::Incompatible(version.to_string()));
        }
        if !versions.is_empty() {
            return Ok(SchemaStatus::Current);
        }
    }

    let application_tables_exist: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM pg_tables
            WHERE schemaname = current_schema() AND tablename <> 'workbench_schema'
        )",
    )
    .fetch_one(&mut *conn)
    .await?;
    if application_tables_exist {
        Ok(SchemaStatus::Incompatible("unversioned".into()))
    } else {
        Ok(SchemaStatus::Missing)
    }
}

fn is_deadlock(err: &sqlx::Error) -> bool {
    matches!(err, sqlx::Error::Database(db) if db.code().as_deref() == Some(DEADLOCK_DETECTED))
}

async fn lock_schema(tx: &mut Transaction<'_, Postgres>) -> std::result::Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(SCHEMA_LOCK_KEY)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[async_trait]
impl Store for PostgresStore {
    async fn get_managed_postgres_binding(
        &self,
        identity: &crate::ports::DeploymentIdentity,
        name: &str,
    ) -> Result<Option<ManagedPostgresBinding>> {
        let key = self.secret_encryption_key()?;
        let (environment, org_id, project_id, attempt_id) = match identity {
            crate::ports::DeploymentIdentity::Production { org_id, project_id } => {
                ("production", *org_id, *project_id, None)
            }
            crate::ports::DeploymentIdentity::Preview {
                org_id,
                project_id,
                attempt_id,
            } => ("preview", *org_id, *project_id, Some(*attempt_id)),
        };
        let row = sqlx::query(
            "SELECT b.id, b.resource_id, b.endpoint_host, b.endpoint_port, c.ciphertext FROM managed_service_bindings b JOIN managed_service_credentials c ON c.binding_id = b.id WHERE b.org_id = $1 AND b.project_id = $2 AND b.environment = $3 AND b.attempt_id IS NOT DISTINCT FROM $4 AND b.name = $5 AND b.kind = 'postgres'",
        )
        .bind(org_id)
        .bind(project_id)
        .bind(environment)
        .bind(attempt_id)
        .bind(name)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(row) = row else { return Ok(None) };
        let id = row.try_get("id").map_err(db_err)?;
        let ciphertext: Vec<u8> = row.try_get("ciphertext").map_err(db_err)?;
        let credential = crate::secret_encryption::decrypt_service_credentials(
            key,
            identity,
            name,
            crate::ServiceKind::Postgres,
            &ciphertext,
        )?;
        let endpoint_port: Option<i32> = row.try_get("endpoint_port").map_err(db_err)?;
        Ok(Some(ManagedPostgresBinding {
            id,
            resource_id: row.try_get("resource_id").map_err(db_err)?,
            host: row.try_get("endpoint_host").map_err(db_err)?,
            port: endpoint_port.and_then(|port| u16::try_from(port).ok()),
            credential,
        }))
    }

    async fn prepare_managed_postgres_binding(
        &self,
        identity: &crate::ports::DeploymentIdentity,
        name: &str,
        proposed_id: Uuid,
        proposed_credential: SecretValue,
    ) -> Result<ManagedPostgresBinding> {
        let key = self.secret_encryption_key()?;
        let (environment, org_id, project_id, attempt_id) = match identity {
            crate::ports::DeploymentIdentity::Production { org_id, project_id } => {
                ("production", *org_id, *project_id, None)
            }
            crate::ports::DeploymentIdentity::Preview {
                org_id,
                project_id,
                attempt_id,
            } => ("preview", *org_id, *project_id, Some(*attempt_id)),
        };
        let encrypted = crate::secret_encryption::encrypt_service_credentials(
            key,
            identity,
            name,
            crate::ServiceKind::Postgres,
            &proposed_credential,
        )?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO managed_service_bindings (id, org_id, project_id, environment, attempt_id, name, kind, provision_state, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, 'postgres', 'pending', now(), now()) ON CONFLICT DO NOTHING",
        )
        .bind(proposed_id)
        .bind(org_id)
        .bind(project_id)
        .bind(environment)
        .bind(attempt_id)
        .bind(name)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let row = sqlx::query(
            "SELECT id, resource_id, endpoint_host, endpoint_port FROM managed_service_bindings WHERE org_id = $1 AND project_id = $2 AND environment = $3 AND attempt_id IS NOT DISTINCT FROM $4 AND name = $5 AND kind = 'postgres' FOR UPDATE",
        )
        .bind(org_id)
        .bind(project_id)
        .bind(environment)
        .bind(attempt_id)
        .bind(name)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let id: Uuid = row.try_get("id").map_err(db_err)?;
        sqlx::query(
            "INSERT INTO managed_service_credentials (binding_id, ciphertext, updated_at) VALUES ($1, $2, now()) ON CONFLICT (binding_id) DO NOTHING",
        )
        .bind(id)
        .bind(encrypted)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let ciphertext: Vec<u8> = sqlx::query_scalar(
            "SELECT ciphertext FROM managed_service_credentials WHERE binding_id = $1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        let credential = crate::secret_encryption::decrypt_service_credentials(
            key,
            identity,
            name,
            crate::ServiceKind::Postgres,
            &ciphertext,
        )?;
        let endpoint_port: Option<i32> = row.try_get("endpoint_port").map_err(db_err)?;
        Ok(ManagedPostgresBinding {
            id,
            resource_id: row.try_get("resource_id").map_err(db_err)?,
            host: row.try_get("endpoint_host").map_err(db_err)?,
            port: endpoint_port.and_then(|port| u16::try_from(port).ok()),
            credential,
        })
    }

    async fn mark_managed_postgres_binding_ready(
        &self,
        identity: &crate::ports::DeploymentIdentity,
        name: &str,
        resource_id: &str,
        host: &str,
        port: u16,
    ) -> Result<()> {
        let (environment, org_id, project_id, attempt_id) = match identity {
            crate::ports::DeploymentIdentity::Production { org_id, project_id } => {
                ("production", *org_id, *project_id, None)
            }
            crate::ports::DeploymentIdentity::Preview {
                org_id,
                project_id,
                attempt_id,
            } => ("preview", *org_id, *project_id, Some(*attempt_id)),
        };
        let result = sqlx::query(
            "UPDATE managed_service_bindings SET resource_id = $1, endpoint_host = $2, endpoint_port = $3, provision_state = 'ready', updated_at = now() WHERE org_id = $4 AND project_id = $5 AND environment = $6 AND attempt_id IS NOT DISTINCT FROM $7 AND name = $8 AND kind = 'postgres'",
        )
        .bind(resource_id)
        .bind(host)
        .bind(i32::from(port))
        .bind(org_id)
        .bind(project_id)
        .bind(environment)
        .bind(attempt_id)
        .bind(name)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if result.rows_affected() != 1 {
            return Err(Error::Store("managed service binding unavailable".into()));
        }
        Ok(())
    }

    async fn delete_managed_postgres_binding(
        &self,
        identity: &crate::ports::DeploymentIdentity,
        name: &str,
    ) -> Result<()> {
        let (environment, org_id, project_id, attempt_id) = match identity {
            crate::ports::DeploymentIdentity::Production { org_id, project_id } => {
                ("production", *org_id, *project_id, None)
            }
            crate::ports::DeploymentIdentity::Preview {
                org_id,
                project_id,
                attempt_id,
            } => ("preview", *org_id, *project_id, Some(*attempt_id)),
        };
        sqlx::query(
            "DELETE FROM managed_service_bindings WHERE org_id = $1 AND project_id = $2 AND environment = $3 AND attempt_id IS NOT DISTINCT FROM $4 AND name = $5 AND kind = 'postgres'",
        )
        .bind(org_id)
        .bind(project_id)
        .bind(environment)
        .bind(attempt_id)
        .bind(name)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn put_secret(
        &self,
        scope: SecretScopeIdentity,
        name: &str,
        value: SecretValue,
    ) -> Result<SecretMetadata> {
        self.put_secret_value(scope, name, value).await
    }

    async fn list_secrets(&self, scope: SecretScopeIdentity) -> Result<Vec<SecretMetadata>> {
        self.list_secret_metadata(scope).await
    }

    async fn delete_secret(&self, scope: SecretScopeIdentity, name: &str) -> Result<bool> {
        self.delete_secret_value(scope, name).await
    }
    async fn list_customer_contacts(&self, project: ProjectId) -> Result<Vec<CustomerContact>> {
        PostgresStore::list_customer_contacts(self, project).await
    }
    async fn update_customer_contact(
        &self,
        project: ProjectId,
        id: Uuid,
        label: Option<String>,
        language_tag: String,
    ) -> Result<Option<CustomerContact>> {
        PostgresStore::update_customer_contact(self, project, id, label, language_tag).await
    }
    async fn create_customer_contact(&self, contact: CustomerContact) -> Result<()> {
        PostgresStore::create_customer_contact(self, contact).await
    }
    async fn get_customer_contact(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerContact>> {
        PostgresStore::get_customer_contact(self, project, id).await
    }
    async fn create_customer_sheet(&self, sheet: CustomerSheet) -> Result<()> {
        PostgresStore::create_customer_sheet(self, sheet).await
    }
    async fn get_customer_sheet(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerSheet>> {
        PostgresStore::get_customer_sheet(self, project, id).await
    }

    async fn list_customer_sheets(&self, project: ProjectId) -> Result<Vec<CustomerSheet>> {
        PostgresStore::list_customer_sheets(self, project).await
    }
    async fn issue_customer_sheet_link(
        &self,
        project: ProjectId,
        sheet: Uuid,
        digest: &str,
        expires: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        PostgresStore::issue_customer_sheet_link(self, project, sheet, digest, expires, now).await
    }
    async fn customer_sheet_for_link(
        &self,
        digest: &str,
        now: DateTime<Utc>,
    ) -> Result<CustomerSheetLinkLookup> {
        PostgresStore::customer_sheet_for_link(self, digest, now).await
    }
    async fn answer_customer_decision(
        &self,
        digest: &str,
        decision_id: Uuid,
        answer: &str,
    ) -> Result<decisions::DecisionAnswerResult> {
        PostgresStore::answer_customer_decision(self, digest, decision_id, answer).await
    }
    async fn revoke_customer_sheet_link(
        &self,
        project: ProjectId,
        sheet: Uuid,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        PostgresStore::revoke_customer_sheet_link(self, project, sheet, now).await
    }
    async fn put_customer_intake_profile(&self, profile: CustomerIntakeProfile) -> Result<()> {
        PostgresStore::put_customer_intake_profile(self, profile).await
    }
    async fn get_customer_intake_profile(
        &self,
        project: ProjectId,
    ) -> Result<Option<CustomerIntakeProfile>> {
        PostgresStore::get_customer_intake_profile(self, project).await
    }
    async fn file_customer_intake(
        &self,
        intake: &CustomerIntakeSubmission,
        stage: Uuid,
        gaps: &[CustomerDataGapDraft],
    ) -> Result<CustomerIntakeResult> {
        PostgresStore::file_customer_intake(self, intake, stage, gaps).await
    }
    async fn get_customer_intake_summary(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerIntakeResult>> {
        PostgresStore::get_customer_intake_summary(self, project, id).await
    }

    async fn list_customer_intake_summaries(
        &self,
        project: ProjectId,
    ) -> Result<Vec<CustomerIntakeResult>> {
        PostgresStore::list_customer_intake_summaries(self, project).await
    }
    async fn create_org(
        &self,
        name: Option<&str>,
        creator_subject: &str,
        creator_username: &str,
    ) -> Result<crate::domain::Org> {
        PostgresStore::create_org(self, name, creator_subject, creator_username).await
    }
    async fn list_orgs(&self, subject: &str) -> Result<Vec<crate::domain::OrgWithRole>> {
        PostgresStore::list_orgs(self, subject).await
    }
    async fn get_org(&self, id: Uuid, subject: &str) -> Result<Option<crate::domain::Org>> {
        PostgresStore::get_org(self, id, subject).await
    }
    async fn rename_org(
        &self,
        id: Uuid,
        actor_subject: &str,
        name: &str,
    ) -> Result<Option<crate::domain::Org>> {
        PostgresStore::rename_org(self, id, actor_subject, name).await
    }
    async fn soft_delete_org(&self, id: Uuid, actor_subject: &str) -> Result<bool> {
        PostgresStore::soft_delete_org(self, id, actor_subject).await
    }
    async fn list_memberships(
        &self,
        org_id: Uuid,
        actor_subject: &str,
    ) -> Result<Vec<crate::domain::Membership>> {
        PostgresStore::list_memberships(self, org_id, actor_subject).await
    }
    async fn change_membership_role(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        subject: &str,
        role: crate::domain::Role,
    ) -> Result<Option<crate::domain::Membership>> {
        PostgresStore::change_membership_role(self, org_id, actor_subject, subject, role).await
    }
    async fn remove_membership(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        subject: &str,
    ) -> Result<bool> {
        PostgresStore::remove_membership(self, org_id, actor_subject, subject).await
    }
    async fn create_invite(
        &self,
        org_id: Uuid,
        actor: &str,
        role: crate::domain::Role,
    ) -> Result<crate::domain::CreatedInvite> {
        PostgresStore::create_invite(self, org_id, actor, role).await
    }
    async fn list_invites(&self, org_id: Uuid, actor: &str) -> Result<Vec<crate::domain::Invite>> {
        PostgresStore::list_invites(self, org_id, actor).await
    }
    async fn revoke_invite(&self, org_id: Uuid, actor: &str, invite_id: Uuid) -> Result<bool> {
        PostgresStore::revoke_invite(self, org_id, actor, invite_id).await
    }
    async fn redeem_invite(
        &self,
        token: &str,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Membership> {
        PostgresStore::redeem_invite(self, token, subject, username).await
    }

    async fn create_api_token(
        &self,
        subject: &str,
        username: &str,
        name: &str,
    ) -> Result<crate::domain::CreatedApiToken> {
        PostgresStore::create_api_token(self, subject, username, name).await
    }
    async fn list_api_tokens(&self, subject: &str) -> Result<Vec<crate::domain::ApiToken>> {
        PostgresStore::list_api_tokens(self, subject).await
    }
    async fn revoke_api_token(&self, subject: &str, id: Uuid) -> Result<bool> {
        PostgresStore::revoke_api_token(self, subject, id).await
    }
    async fn lookup_api_token(&self, token_hash: &str) -> Result<Option<crate::domain::Actor>> {
        PostgresStore::lookup_api_token(self, token_hash).await
    }
    async fn actor_for_subject(
        &self,
        subject: &str,
        username: &str,
    ) -> Result<crate::domain::Actor> {
        PostgresStore::actor_for_subject(self, subject, username).await
    }

    async fn get_workflow_policy(
        &self,
        org_id: Uuid,
    ) -> Result<Option<crate::domain::WorkflowPolicy>> {
        let row = sqlx::query(
            "SELECT id, gate_spec_enabled, gate_spec_locked, gate_preview_enabled,
                    gate_preview_locked, gate_operator_review_enabled,
                    gate_operator_review_locked, gate_promote_enabled, gate_promote_locked
             FROM orgs WHERE id=$1 AND deleted_at IS NULL",
        )
        .bind(org_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| {
            use crate::domain::{GateSetting, WorkflowPolicy};
            Ok(WorkflowPolicy {
                org_id: row.try_get("id").map_err(db_err)?,
                spec: GateSetting {
                    enabled: row.try_get("gate_spec_enabled").map_err(db_err)?,
                    locked: row.try_get("gate_spec_locked").map_err(db_err)?,
                },
                preview: GateSetting {
                    enabled: row.try_get("gate_preview_enabled").map_err(db_err)?,
                    locked: row.try_get("gate_preview_locked").map_err(db_err)?,
                },
                operator_review: GateSetting {
                    enabled: row
                        .try_get("gate_operator_review_enabled")
                        .map_err(db_err)?,
                    locked: row.try_get("gate_operator_review_locked").map_err(db_err)?,
                },
                promote: GateSetting {
                    enabled: row.try_get("gate_promote_enabled").map_err(db_err)?,
                    locked: row.try_get("gate_promote_locked").map_err(db_err)?,
                },
            })
        })
        .transpose()
    }

    async fn patch_workflow_policy(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        patch: crate::domain::WorkflowPolicyPatch,
    ) -> Result<crate::domain::WorkflowPolicy> {
        use crate::domain::{GateSetting, Role, WorkflowPolicy};

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        tenancy::require_org_role(&mut tx, org_id, actor_subject, Role::Admin).await?;
        let row = sqlx::query(
            "SELECT id, gate_spec_enabled, gate_spec_locked, gate_preview_enabled,
                    gate_preview_locked, gate_operator_review_enabled,
                    gate_operator_review_locked, gate_promote_enabled, gate_promote_locked
             FROM orgs WHERE id=$1 AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::OrgNotFound(org_id))?;
        let mut policy = WorkflowPolicy {
            org_id,
            spec: GateSetting {
                enabled: row.try_get("gate_spec_enabled").map_err(db_err)?,
                locked: row.try_get("gate_spec_locked").map_err(db_err)?,
            },
            preview: GateSetting {
                enabled: row.try_get("gate_preview_enabled").map_err(db_err)?,
                locked: row.try_get("gate_preview_locked").map_err(db_err)?,
            },
            operator_review: GateSetting {
                enabled: row
                    .try_get("gate_operator_review_enabled")
                    .map_err(db_err)?,
                locked: row.try_get("gate_operator_review_locked").map_err(db_err)?,
            },
            promote: GateSetting {
                enabled: row.try_get("gate_promote_enabled").map_err(db_err)?,
                locked: row.try_get("gate_promote_locked").map_err(db_err)?,
            },
        };
        if let Some(value) = patch.spec {
            policy.spec = value;
        }
        if let Some(value) = patch.preview {
            policy.preview = value;
        }
        if let Some(value) = patch.operator_review {
            policy.operator_review = value;
        }
        if let Some(value) = patch.promote {
            policy.promote = value;
        }
        sqlx::query(
            "UPDATE orgs SET gate_spec_enabled=$1, gate_spec_locked=$2,
                    gate_preview_enabled=$3, gate_preview_locked=$4,
                    gate_operator_review_enabled=$5, gate_operator_review_locked=$6,
                    gate_promote_enabled=$7, gate_promote_locked=$8, updated_at=$9
             WHERE id=$10 AND deleted_at IS NULL",
        )
        .bind(policy.spec.enabled)
        .bind(policy.spec.locked)
        .bind(policy.preview.enabled)
        .bind(policy.preview.locked)
        .bind(policy.operator_review.enabled)
        .bind(policy.operator_review.locked)
        .bind(policy.promote.enabled)
        .bind(policy.promote.locked)
        .bind(crate::domain::now())
        .bind(org_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(policy)
    }

    async fn get_project_workflow_overrides(
        &self,
        project_id: crate::domain::ProjectId,
    ) -> Result<Option<crate::domain::ProjectWorkflowOverrides>> {
        let row = sqlx::query(
            "SELECT id, gate_spec_override, gate_preview_override,
                    gate_operator_review_override, gate_promote_override
             FROM projects WHERE id=$1 AND deleted_at IS NULL",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| {
            Ok(crate::domain::ProjectWorkflowOverrides {
                project_id: row.try_get("id").map_err(db_err)?,
                spec: row.try_get("gate_spec_override").map_err(db_err)?,
                preview: row.try_get("gate_preview_override").map_err(db_err)?,
                operator_review: row
                    .try_get("gate_operator_review_override")
                    .map_err(db_err)?,
                promote: row.try_get("gate_promote_override").map_err(db_err)?,
            })
        })
        .transpose()
    }

    async fn patch_project_workflow_overrides(
        &self,
        project_id: crate::domain::ProjectId,
        patch: crate::domain::ProjectWorkflowGatePatch,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let current = sqlx::query(
            "SELECT o.gate_spec_locked, o.gate_preview_locked,
                    o.gate_operator_review_locked, o.gate_promote_locked,
                    p.gate_spec_override, p.gate_preview_override,
                    p.gate_operator_review_override, p.gate_promote_override
             FROM projects p JOIN orgs o ON o.id=p.org_id
             WHERE p.id=$1 AND p.deleted_at IS NULL AND o.deleted_at IS NULL
             FOR UPDATE OF p, o",
        )
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::ProjectNotFound(project_id))?;
        let mut spec: Option<bool> = current.try_get("gate_spec_override").map_err(db_err)?;
        let mut preview: Option<bool> = current.try_get("gate_preview_override").map_err(db_err)?;
        let mut operator_review: Option<bool> = current
            .try_get("gate_operator_review_override")
            .map_err(db_err)?;
        let mut promote: Option<bool> = current.try_get("gate_promote_override").map_err(db_err)?;
        for (gate, locked, old, patch_value) in [
            (
                "spec",
                current
                    .try_get::<bool, _>("gate_spec_locked")
                    .map_err(db_err)?,
                spec,
                patch.spec,
            ),
            (
                "preview",
                current
                    .try_get::<bool, _>("gate_preview_locked")
                    .map_err(db_err)?,
                preview,
                patch.preview,
            ),
            (
                "operator-review",
                current
                    .try_get::<bool, _>("gate_operator_review_locked")
                    .map_err(db_err)?,
                operator_review,
                patch.operator_review,
            ),
            (
                "promote",
                current
                    .try_get::<bool, _>("gate_promote_locked")
                    .map_err(db_err)?,
                promote,
                patch.promote,
            ),
        ] {
            if let Some(new) = patch_value {
                if locked && old != new {
                    return Err(Error::Conflict(format!(
                        "workflow gate {gate} is locked by the organization"
                    )));
                }
            }
        }
        if let Some(value) = patch.spec {
            spec = value;
        }
        if let Some(value) = patch.preview {
            preview = value;
        }
        if let Some(value) = patch.operator_review {
            operator_review = value;
        }
        if let Some(value) = patch.promote {
            promote = value;
        }
        sqlx::query(
            "UPDATE projects SET gate_spec_override=$1, gate_preview_override=$2,
                    gate_operator_review_override=$3, gate_promote_override=$4,
                    updated_at=$5 WHERE id=$6 AND deleted_at IS NULL",
        )
        .bind(spec)
        .bind(preview)
        .bind(operator_review)
        .bind(promote)
        .bind(crate::domain::now())
        .bind(project_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    async fn get_workflow_settings(
        &self,
        project_id: crate::domain::ProjectId,
    ) -> Result<Option<crate::domain::WorkflowSettings>> {
        use crate::domain::{EffectiveGateSetting, WorkflowSettings};
        let row = sqlx::query(
            "SELECT p.id, o.gate_spec_enabled, o.gate_spec_locked, p.gate_spec_override,
                    o.gate_preview_enabled, o.gate_preview_locked, p.gate_preview_override,
                    o.gate_operator_review_enabled, o.gate_operator_review_locked,
                    p.gate_operator_review_override, o.gate_promote_enabled,
                    o.gate_promote_locked, p.gate_promote_override
             FROM projects p JOIN orgs o ON o.id=p.org_id
             WHERE p.id=$1 AND p.deleted_at IS NULL AND o.deleted_at IS NULL",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| {
            let setting = |enabled: bool, locked: bool, project_override: Option<bool>| {
                EffectiveGateSetting {
                    org_enabled: enabled,
                    locked,
                    project_override,
                    enabled: if locked {
                        enabled
                    } else {
                        project_override.unwrap_or(enabled)
                    },
                }
            };
            Ok(WorkflowSettings {
                project_id: row.try_get("id").map_err(db_err)?,
                spec: setting(
                    row.try_get("gate_spec_enabled").map_err(db_err)?,
                    row.try_get("gate_spec_locked").map_err(db_err)?,
                    row.try_get("gate_spec_override").map_err(db_err)?,
                ),
                preview: setting(
                    row.try_get("gate_preview_enabled").map_err(db_err)?,
                    row.try_get("gate_preview_locked").map_err(db_err)?,
                    row.try_get("gate_preview_override").map_err(db_err)?,
                ),
                operator_review: setting(
                    row.try_get("gate_operator_review_enabled")
                        .map_err(db_err)?,
                    row.try_get("gate_operator_review_locked").map_err(db_err)?,
                    row.try_get("gate_operator_review_override")
                        .map_err(db_err)?,
                ),
                promote: setting(
                    row.try_get("gate_promote_enabled").map_err(db_err)?,
                    row.try_get("gate_promote_locked").map_err(db_err)?,
                    row.try_get("gate_promote_override").map_err(db_err)?,
                ),
            })
        })
        .transpose()
    }

    async fn get_discovery(
        &self,
        project: ProjectId,
    ) -> Result<crate::domain::DiscoveryWorkingSet> {
        PostgresStore::get_discovery(self, project).await
    }
    async fn create_discovery_revision(
        &self,
        project: ProjectId,
        subject: &str,
    ) -> Result<crate::domain::DiscoveryRevision> {
        PostgresStore::create_discovery_revision(self, project, subject).await
    }
    async fn approve_discovery_revision(
        &self,
        project: ProjectId,
        subject: &str,
    ) -> Result<(crate::domain::DiscoveryRevision, bool)> {
        PostgresStore::approve_discovery_revision(self, project, subject).await
    }
    async fn get_discovery_revision(
        &self,
        project: ProjectId,
        counter: i64,
    ) -> Result<Option<crate::domain::DiscoveryRevision>> {
        PostgresStore::get_discovery_revision(self, project, counter).await
    }
    async fn list_discovery_revisions(
        &self,
        project: ProjectId,
    ) -> Result<Vec<crate::domain::DiscoveryRevision>> {
        PostgresStore::list_discovery_revisions(self, project).await
    }
    async fn create_persona(
        &self,
        org: Uuid,
        content: crate::domain::PersonaContent,
        subject: &str,
        origin: crate::domain::Origin,
    ) -> Result<crate::domain::Persona> {
        PostgresStore::create_persona(self, org, content, subject, origin).await
    }
    async fn get_persona(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
    ) -> Result<Option<crate::domain::Persona>> {
        PostgresStore::get_persona(self, org, persona).await
    }
    async fn list_personas(&self, org: Uuid) -> Result<Vec<crate::domain::Persona>> {
        PostgresStore::list_personas(self, org).await
    }
    async fn search_personas(
        &self,
        org: Uuid,
        query: Option<&str>,
        include_archived: bool,
        limit: i64,
    ) -> Result<Vec<crate::domain::Persona>> {
        PostgresStore::search_personas(self, org, query, include_archived, limit).await
    }
    async fn get_persona_version(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
        version: i32,
    ) -> Result<Option<crate::domain::PersonaVersion>> {
        PostgresStore::get_persona_version(self, org, persona, version).await
    }
    async fn update_persona(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
        base_version: i32,
        content: crate::domain::PersonaContent,
        subject: &str,
    ) -> Result<crate::domain::Persona> {
        PostgresStore::update_persona(self, org, persona, base_version, content, subject).await
    }
    async fn archive_persona(
        &self,
        org: Uuid,
        persona: crate::domain::PersonaId,
        subject: &str,
    ) -> Result<crate::domain::Persona> {
        PostgresStore::archive_persona(self, org, persona, subject).await
    }
    async fn attach_persona(
        &self,
        project: ProjectId,
        persona: crate::domain::PersonaId,
        version: Option<i32>,
    ) -> Result<(crate::domain::RosterEntry, bool)> {
        PostgresStore::attach_persona(self, project, persona, version).await
    }
    async fn get_roster_entry(
        &self,
        project: ProjectId,
        persona: crate::domain::PersonaId,
    ) -> Result<Option<crate::domain::RosterEntry>> {
        PostgresStore::get_roster_entry(self, project, persona).await
    }
    async fn list_project_roster(
        &self,
        project: ProjectId,
    ) -> Result<Vec<crate::domain::RosterEntry>> {
        PostgresStore::list_project_roster(self, project).await
    }
    async fn detach_persona(
        &self,
        project: ProjectId,
        persona: crate::domain::PersonaId,
    ) -> Result<()> {
        PostgresStore::detach_persona(self, project, persona).await
    }
    async fn create_user_story(
        &self,
        project: ProjectId,
        content: crate::domain::UserStoryContent,
        subject: &str,
    ) -> Result<crate::domain::UserStory> {
        PostgresStore::create_user_story(self, project, content, subject).await
    }
    async fn list_user_stories(&self, project: ProjectId) -> Result<Vec<crate::domain::UserStory>> {
        PostgresStore::list_user_stories(self, project).await
    }
    async fn update_user_story(
        &self,
        project: ProjectId,
        story: crate::domain::UserStoryId,
        content: crate::domain::UserStoryContent,
        subject: &str,
    ) -> Result<crate::domain::UserStory> {
        PostgresStore::update_user_story(self, project, story, content, subject).await
    }
    async fn archive_user_story(
        &self,
        project: ProjectId,
        story: crate::domain::UserStoryId,
        subject: &str,
    ) -> Result<()> {
        PostgresStore::archive_user_story(self, project, story, subject).await
    }
    async fn create_job(
        &self,
        project: ProjectId,
        content: crate::domain::JobContent,
        subject: &str,
    ) -> Result<crate::domain::Job> {
        PostgresStore::create_job(self, project, content, subject).await
    }
    async fn list_jobs(&self, project: ProjectId) -> Result<Vec<crate::domain::Job>> {
        PostgresStore::list_jobs(self, project).await
    }
    async fn update_job(
        &self,
        project: ProjectId,
        job: crate::domain::JobId,
        content: crate::domain::JobContent,
        subject: &str,
    ) -> Result<crate::domain::Job> {
        PostgresStore::update_job(self, project, job, content, subject).await
    }
    async fn archive_job(
        &self,
        project: ProjectId,
        job: crate::domain::JobId,
        subject: &str,
    ) -> Result<()> {
        PostgresStore::archive_job(self, project, job, subject).await
    }
    async fn apply_discovery_batch(&self, operations: &[DiscoveryBatchOperation]) -> Result<()> {
        PostgresStore::apply_discovery_batch(self, operations).await
    }

    async fn insert_project(&self, project: Project, stages: Vec<BoardStage>) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO projects
             (id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at, deleted_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(project.id)
        .bind(project.org_id)
        .bind(&project.slug)
        .bind(&project.name)
        .bind(&project.repository_url)
        .bind(project.repository_origin.as_str())
        .bind(&project.url)
        .bind(project.created_at)
        .bind(project.updated_at)
        .bind(project.deleted_at)
        .execute(&mut *tx)
        .await
        .map_err(constraint_err)?;
        for stage in &stages {
            sqlx::query(
                "INSERT INTO board_stages
                 (id, project_id, name, position, auto_start, on_success_stage_id,
                  max_retries, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(stage.id)
            .bind(stage.project_id)
            .bind(&stage.name)
            .bind(stage.position)
            .bind(stage.auto_start)
            .bind(None::<BoardStageId>)
            .bind(stage.max_retries)
            .bind(stage.created_at)
            .bind(stage.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(constraint_err)?;
        }
        for stage in &stages {
            if let Some(target) = stage.on_success_stage_id {
                sqlx::query("UPDATE board_stages SET on_success_stage_id = $1 WHERE id = $2")
                    .bind(target)
                    .bind(stage.id)
                    .execute(&mut *tx)
                    .await
                    .map_err(constraint_err)?;
            }
        }
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>> {
        let row = sqlx::query(
            "SELECT id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at, deleted_at
             FROM projects WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(project_from_row).transpose()
    }

    async fn get_project_by_org_slug(&self, org_id: Uuid, slug: &str) -> Result<Option<Project>> {
        let row = sqlx::query(
            "SELECT id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at, deleted_at
             FROM projects WHERE org_id = $1 AND slug = $2 AND deleted_at IS NULL",
        )
        .bind(org_id)
        .bind(slug)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(project_from_row).transpose()
    }

    async fn get_project_by_org_and_slug(
        &self,
        org_slug: &str,
        project_slug: &str,
    ) -> Result<Option<Project>> {
        let row = sqlx::query(
            "SELECT p.id, p.org_id, p.slug, p.name, p.repository_url,
                    p.repository_origin, p.url, p.created_at, p.updated_at, p.deleted_at
             FROM projects p JOIN orgs o ON o.id = p.org_id
             WHERE o.slug = $1 AND p.slug = $2 AND p.deleted_at IS NULL
               AND o.deleted_at IS NULL",
        )
        .bind(org_slug)
        .bind(project_slug)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(project_from_row).transpose()
    }

    async fn get_project_by_repository_url(&self, repository_url: &str) -> Result<Option<Project>> {
        let row = sqlx::query(
            "SELECT id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at, deleted_at
             FROM projects WHERE repository_url = $1",
        )
        .bind(repository_url)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(project_from_row).transpose()
    }

    async fn list_projects(&self) -> Result<Vec<Project>> {
        let rows = sqlx::query(
            "SELECT id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at, deleted_at
             FROM projects WHERE deleted_at IS NULL ORDER BY seq DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(project_from_row).collect()
    }

    async fn list_projects_for_org(&self, org_id: Uuid) -> Result<Vec<Project>> {
        let rows = sqlx::query(
            "SELECT id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at, deleted_at
             FROM projects WHERE org_id = $1 AND deleted_at IS NULL ORDER BY seq DESC",
        )
        .bind(org_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(project_from_row).collect()
    }

    async fn update_project(&self, project: Project) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE projects SET name = $1, updated_at = $2
             WHERE id = $3 AND deleted_at IS NULL",
        )
        .bind(&project.name)
        .bind(project.updated_at)
        .bind(project.id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn insert_workspace(&self, workspace: CodeWorkspace) -> Result<()> {
        sqlx::query(
            "INSERT INTO workspaces
             (id, thread_id, project_id, base_sha, branch, pull_request_url,
              status, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(workspace.id)
        .bind(workspace.thread_id)
        .bind(workspace.project_id)
        .bind(&workspace.base_sha)
        .bind(&workspace.branch)
        .bind(&workspace.pull_request_url)
        .bind(workspace.status.as_str())
        .bind(workspace.created_at)
        .bind(workspace.updated_at)
        .execute(&self.pool)
        .await
        .map_err(|err| {
            if is_unique_violation(&err) {
                Error::Conflict(format!(
                    "thread {} already has an open workspace",
                    workspace.thread_id
                ))
            } else {
                constraint_err(err)
            }
        })?;
        Ok(())
    }

    async fn get_workspace(&self, id: CodeWorkspaceId) -> Result<Option<CodeWorkspace>> {
        let row = sqlx::query(
            "SELECT id, thread_id, project_id, base_sha, branch, pull_request_url,
                    status, created_at, updated_at
             FROM workspaces WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(workspace_from_row).transpose()
    }

    async fn get_open_workspace(&self, thread: ThreadId) -> Result<Option<CodeWorkspace>> {
        let row = sqlx::query(
            "SELECT id, thread_id, project_id, base_sha, branch, pull_request_url,
                    status, created_at, updated_at
             FROM workspaces WHERE thread_id = $1 AND status = 'open'",
        )
        .bind(thread)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(workspace_from_row).transpose()
    }

    async fn update_workspace(&self, workspace: CodeWorkspace) -> Result<()> {
        let changed = sqlx::query(
            "UPDATE workspaces
             SET base_sha = $1, branch = $2, pull_request_url = $3,
                 status = $4, updated_at = $5
             WHERE id = $6",
        )
        .bind(&workspace.base_sha)
        .bind(&workspace.branch)
        .bind(&workspace.pull_request_url)
        .bind(workspace.status.as_str())
        .bind(workspace.updated_at)
        .bind(workspace.id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if changed.rows_affected() == 0 {
            return Err(Error::WorkspaceNotFound(workspace.id));
        }
        Ok(())
    }

    async fn soft_delete_project(&self, id: ProjectId, deleted_at: DateTime<Utc>) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let changed = sqlx::query(
            "UPDATE projects SET deleted_at = $1, updated_at = $1
             WHERE id = $2 AND deleted_at IS NULL",
        )
        .bind(deleted_at)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if changed.rows_affected() == 1 {
            let attempt_ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT id FROM attempts WHERE project_id = $1
                 AND stage NOT IN ('failed', 'deployed')",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
            usage::release_attempt_reservations(&mut tx, &attempt_ids, deleted_at).await?;
            // A soft delete keeps the project row, so the foreign key's
            // ON DELETE SET NULL never fires. Clear the scope explicitly.
            sqlx::query("UPDATE threads SET project_id = NULL WHERE project_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn touch_project(&self, id: ProjectId) -> Result<()> {
        sqlx::query("UPDATE projects SET updated_at = $1 WHERE id = $2")
            .bind(crate::domain::now())
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn insert_attempt(&self, attempt: Attempt) -> Result<()> {
        self.insert_attempt_with_revision(attempt, "system").await?;
        Ok(())
    }

    async fn file_decision(&self, draft: &DecisionDraft) -> Result<FileDecisionResult> {
        PostgresStore::file_decision(self, draft).await
    }

    async fn file_decisions(&self, drafts: &[DecisionDraft]) -> Result<Vec<FileDecisionResult>> {
        PostgresStore::file_decisions(self, drafts).await
    }

    async fn open_gate_decision(
        &self,
        draft: &DecisionDraft,
        gate: crate::domain::WorkflowGate,
        waiting_stage: Stage,
        checkpoint: crate::domain::GateCheckpoint,
    ) -> Result<decisions::OpenGateDecisionResult> {
        PostgresStore::open_gate_decision(self, draft, gate, waiting_stage, checkpoint).await
    }

    async fn decision_inbox(
        &self,
        org_id: Uuid,
        subject: &str,
        mark_seen: bool,
    ) -> Result<decisions::DecisionInbox> {
        PostgresStore::decision_inbox(self, org_id, subject, mark_seen).await
    }

    async fn answer_decision(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
        command: &crate::domain::DecisionAnswerCommand,
        at: DateTime<Utc>,
    ) -> Result<decisions::DecisionAnswerResult> {
        PostgresStore::answer_decision(self, org_id, subject, decision_id, command, at).await
    }

    async fn answer_decisions(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_ids: &[Uuid],
        kind: &str,
        at: DateTime<Utc>,
    ) -> Result<Vec<DecisionAnswerEvent>> {
        PostgresStore::answer_decisions(self, org_id, subject, decision_ids, kind, at).await
    }

    async fn decision_history(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<DecisionHistory> {
        PostgresStore::decision_history(self, org_id, subject, decision_id).await
    }

    async fn decision_project_id(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<Uuid> {
        PostgresStore::decision_project_id(self, org_id, subject, decision_id).await
    }

    async fn decision_kind(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<String> {
        PostgresStore::decision_kind(self, org_id, subject, decision_id).await
    }

    async fn insert_attempt_with_revision(
        &self,
        attempt: Attempt,
        created_by: &str,
    ) -> Result<Attempt> {
        PostgresStore::insert_attempt_with_revision(self, attempt, created_by).await
    }

    async fn record_model_usage(&self, usage: crate::domain::ModelUsage) -> Result<bool> {
        PostgresStore::record_model_usage(self, usage).await
    }

    async fn record_registry_image(&self, record: RegistryImageRecord) -> Result<()> {
        PostgresStore::record_registry_image(self, record).await
    }

    async fn registry_cleanup_candidates(
        &self,
        now: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<(String, crate::OciDigest)>> {
        PostgresStore::registry_cleanup_candidates(self, now, limit).await
    }

    async fn claim_registry_image_for_cleanup(
        &self,
        now: DateTime<Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        PostgresStore::claim_registry_image_for_cleanup(self, now, repository, digest).await
    }

    async fn forget_registry_image(
        &self,
        now: DateTime<Utc>,
        repository: &str,
        digest: &crate::OciDigest,
    ) -> Result<bool> {
        PostgresStore::forget_registry_image(self, now, repository, digest).await
    }

    async fn reserve_model_tokens(&self, attempt_id: AttemptId, tokens: i64) -> Result<bool> {
        PostgresStore::reserve_model_tokens(self, attempt_id, tokens).await
    }

    async fn release_model_tokens(&self, attempt_id: AttemptId, tokens: i64) -> Result<bool> {
        PostgresStore::release_model_tokens(self, attempt_id, tokens).await
    }

    async fn model_usage_totals(
        &self,
        org_id: Uuid,
        project_id: Option<Uuid>,
        month: chrono::NaiveDate,
    ) -> Result<UsageTotals> {
        PostgresStore::model_usage_totals(self, org_id, project_id, month).await
    }

    async fn get_model_reservation(
        &self,
        attempt_id: AttemptId,
    ) -> Result<Option<crate::domain::ModelReservation>> {
        PostgresStore::get_model_reservation(self, attempt_id).await
    }

    async fn reconcile_model_reservation(
        &self,
        attempt_id: AttemptId,
        at: DateTime<Utc>,
    ) -> Result<Option<crate::domain::ModelReservation>> {
        PostgresStore::reconcile_model_reservation(self, attempt_id, at).await
    }

    async fn release_model_reservation(
        &self,
        attempt_id: AttemptId,
        at: DateTime<Utc>,
    ) -> Result<bool> {
        PostgresStore::release_model_reservation(self, attempt_id, at).await
    }

    async fn get_attempt(&self, id: AttemptId) -> Result<Option<Attempt>> {
        let query = format!(
            "SELECT {ATTEMPT_COLUMNS_A} FROM attempts a
             JOIN projects p ON p.id = a.project_id
             WHERE a.id = $1 AND p.deleted_at IS NULL"
        );
        let row = sqlx::query(AssertSqlSafe(query))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.as_ref().map(attempt_from_row).transpose()
    }

    async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>> {
        let query = format!(
            "SELECT {ATTEMPT_COLUMNS} FROM attempts WHERE project_id = $1 ORDER BY seq DESC"
        );
        let rows = sqlx::query(AssertSqlSafe(query))
            .bind(project)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        rows.iter().map(attempt_from_row).collect()
    }

    async fn update_attempt(&self, attempt: Attempt) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        update_attempt_tx(&mut tx, &attempt).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    async fn create_worker(&self, worker: WorkerIdentity) -> Result<()> {
        if worker.name.trim().is_empty() {
            return Err(Error::InvalidRequest(
                "worker name must not be empty".into(),
            ));
        }
        sqlx::query(
            "INSERT INTO workers (id, name, created_at, disabled_at) VALUES ($1, $2, $3, $4)",
        )
        .bind(worker.id)
        .bind(&worker.name)
        .bind(worker.created_at)
        .bind(worker.disabled_at)
        .execute(&self.pool)
        .await
        .map_err(|err| match is_unique_violation(&err) {
            true => Error::Conflict("worker name already exists".into()),
            false => db_err(err),
        })?;
        Ok(())
    }

    async fn list_workers(&self) -> Result<Vec<crate::domain::WorkerRecord>> {
        PostgresStore::list_workers(self).await
    }

    async fn issue_worker_token(
        &self,
        worker_id: WorkerId,
    ) -> Result<Option<crate::domain::CreatedWorkerToken>> {
        PostgresStore::issue_worker_token(self, worker_id).await
    }

    async fn revoke_worker_token(&self, worker_id: WorkerId, token_id: Uuid) -> Result<bool> {
        PostgresStore::revoke_worker_token(self, worker_id, token_id).await
    }

    async fn authenticate_worker_token(&self, token: &str) -> Result<Option<WorkerIdentity>> {
        PostgresStore::authenticate_worker_token(self, token).await
    }

    async fn validate_worker_lease(&self, claim: &LeaseClaim) -> Result<bool> {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM attempt_leases l
                JOIN workers w ON w.id = l.worker_id
                WHERE l.id = $1 AND l.attempt_id = $2 AND l.worker_id = $3
                  AND l.fencing_value = $4 AND l.released_at IS NULL
                  AND l.expires_at > $5 AND w.disabled_at IS NULL
            )",
        )
        .bind(claim.id)
        .bind(claim.attempt_id)
        .bind(claim.worker_id)
        .bind(claim.fencing_value)
        .bind(crate::domain::now())
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(valid)
    }

    async fn lease_next_attempt(
        &self,
        worker_id: WorkerId,
        ttl_secs: i64,
        max_concurrency: i64,
    ) -> Result<Option<(Attempt, AttemptLease)>> {
        if ttl_secs <= 0 || max_concurrency <= 0 {
            return Err(Error::Store("lease limits must be positive".into()));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(WORKER_LEASE_LOCK_KEY)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let at = crate::domain::now();
        let expires_at = at + chrono::Duration::seconds(ttl_secs);
        recover_expired_leases_tx(&mut tx, at).await?;
        let worker_active: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM workers WHERE id = $1 AND disabled_at IS NULL)",
        )
        .bind(worker_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if !worker_active {
            tx.rollback().await.map_err(db_err)?;
            return Err(Error::Conflict("worker is missing or disabled".into()));
        }
        let active: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM attempts a
             WHERE a.stage IN ('specifying', 'generating', 'building', 'deploying')",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if active >= max_concurrency {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        }
        let attempt_id: Option<AttemptId> = sqlx::query_scalar(
            "SELECT a.id FROM attempts a JOIN projects p ON p.id = a.project_id
             WHERE a.stage = 'queued' AND p.deleted_at IS NULL
               AND (a.gate_checkpoint->'deployment' IS NULL OR a.gate_checkpoint->'deployment' = 'null'::jsonb)
               AND COALESCE(a.gate_checkpoint->>'resume_stage', 'specifying') IN ('specifying', 'generating', 'building')
               AND NOT EXISTS (SELECT 1 FROM attempts active WHERE active.project_id = a.project_id
                 AND active.stage IN ('specifying', 'generating', 'building', 'deploying', 'awaiting_spec',
                   'awaiting_preview', 'awaiting_operator_review', 'awaiting_promote'))
               AND NOT EXISTS (SELECT 1 FROM attempts earlier WHERE earlier.project_id = a.project_id
                 AND earlier.stage = 'queued' AND earlier.seq < a.seq)
             ORDER BY a.seq FOR UPDATE OF a SKIP LOCKED LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(attempt_id) = attempt_id else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };
        let fencing_value: i64 = sqlx::query_scalar(
            "SELECT COALESCE(max(fencing_value), 0) + 1 FROM attempt_leases WHERE attempt_id = $1",
        )
        .bind(attempt_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let lease_id = LeaseId::new_v4();
        let query = format!(
            "UPDATE attempts a SET stage = COALESCE(a.gate_checkpoint->>'resume_stage', 'specifying'),
             updated_at=$1 WHERE a.id=$2 RETURNING {ATTEMPT_COLUMNS}"
        );
        let row = match sqlx::query(AssertSqlSafe(query))
            .bind(at)
            .bind(attempt_id)
            .fetch_one(&mut *tx)
            .await
        {
            Ok(row) => row,
            Err(err) if is_unique_violation(&err) => {
                tx.rollback().await.map_err(db_err)?;
                return Ok(None);
            }
            Err(err) => return Err(db_err(err)),
        };
        let inserted = sqlx::query(
            "INSERT INTO attempt_leases (id, attempt_id, worker_id, fencing_value, expires_at, created_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(lease_id)
        .bind(attempt_id)
        .bind(worker_id)
        .bind(fencing_value)
        .bind(expires_at)
        .bind(at)
        .execute(&mut *tx)
        .await;
        if let Err(err) = inserted {
            if is_unique_violation(&err) {
                tx.rollback().await.map_err(db_err)?;
                return Ok(None);
            }
            return Err(db_err(err));
        }
        tx.commit().await.map_err(db_err)?;
        Ok(Some((
            attempt_from_row(&row)?,
            AttemptLease {
                id: lease_id,
                attempt_id,
                worker_id,
                fencing_value,
                expires_at,
                released_at: None,
            },
        )))
    }

    async fn heartbeat_lease(
        &self,
        claim: &LeaseClaim,
        ttl_secs: i64,
    ) -> Result<Option<AttemptLease>> {
        if ttl_secs <= 0 {
            return Err(Error::Store("lease limits must be positive".into()));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let lease = sqlx::query(
            "SELECT l.expires_at, l.released_at, w.disabled_at
             FROM attempt_leases l JOIN workers w ON w.id=l.worker_id
             WHERE l.id=$1 AND l.attempt_id=$2 AND l.worker_id=$3 AND l.fencing_value=$4
             FOR UPDATE OF l, w",
        )
        .bind(claim.id)
        .bind(claim.attempt_id)
        .bind(claim.worker_id)
        .bind(claim.fencing_value)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let at = crate::domain::now();
        let active = lease.is_some_and(|row| {
            let expires_at: DateTime<Utc> = row.get("expires_at");
            let released_at: Option<DateTime<Utc>> = row.get("released_at");
            let disabled_at: Option<DateTime<Utc>> = row.get("disabled_at");
            expires_at > at && released_at.is_none() && disabled_at.is_none()
        });
        if !active {
            tx.rollback().await.map_err(db_err)?;
            return Ok(None);
        }
        let expires_at = at + chrono::Duration::seconds(ttl_secs);
        sqlx::query("UPDATE attempt_leases SET expires_at=$1 WHERE id=$2")
            .bind(expires_at)
            .bind(claim.id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Some(AttemptLease {
            id: claim.id,
            attempt_id: claim.attempt_id,
            worker_id: claim.worker_id,
            fencing_value: claim.fencing_value,
            expires_at,
            released_at: None,
        }))
    }

    async fn update_attempt_for_lease(&self, claim: &LeaseClaim, attempt: Attempt) -> Result<bool> {
        if attempt.id != claim.attempt_id {
            return Ok(false);
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let lease = sqlx::query(
            "SELECT l.expires_at, l.released_at, w.disabled_at
             FROM attempt_leases l JOIN workers w ON w.id=l.worker_id
             WHERE l.id=$1 AND l.attempt_id=$2 AND l.worker_id=$3 AND l.fencing_value=$4
             FOR UPDATE OF l, w",
        )
        .bind(claim.id)
        .bind(claim.attempt_id)
        .bind(claim.worker_id)
        .bind(claim.fencing_value)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let current = lease.is_some_and(|row| {
            let expires_at: DateTime<Utc> = row.get("expires_at");
            let released_at: Option<DateTime<Utc>> = row.get("released_at");
            let disabled_at: Option<DateTime<Utc>> = row.get("disabled_at");
            expires_at > crate::domain::now() && released_at.is_none() && disabled_at.is_none()
        });
        if !current {
            tx.rollback().await.map_err(db_err)?;
            return Ok(false);
        }
        let stage: Option<String> =
            sqlx::query_scalar("SELECT stage FROM attempts WHERE id=$1 FOR UPDATE")
                .bind(claim.attempt_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        let valid_transition = stage
            .as_deref()
            .and_then(crate::domain::Stage::parse)
            .is_some_and(|stage| stage.allows_worker_transition(attempt.stage));
        if !valid_transition {
            tx.rollback().await.map_err(db_err)?;
            return Ok(false);
        }
        update_attempt_tx(&mut tx, &attempt).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    async fn report_for_lease(
        &self,
        claim: &LeaseClaim,
        stage: crate::domain::Stage,
        log_line: String,
        agent_result: Option<crate::domain::AgentResult>,
        error: Option<String>,
    ) -> Result<Option<Attempt>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let lease = sqlx::query(
            "SELECT l.expires_at, l.released_at, w.disabled_at
             FROM attempt_leases l JOIN workers w ON w.id=l.worker_id
             WHERE l.id=$1 AND l.attempt_id=$2 AND l.worker_id=$3 AND l.fencing_value=$4
             FOR UPDATE OF l, w",
        )
        .bind(claim.id)
        .bind(claim.attempt_id)
        .bind(claim.worker_id)
        .bind(claim.fencing_value)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let current = lease.is_some_and(|row| {
            let expires_at: DateTime<Utc> = row.get("expires_at");
            let released_at: Option<DateTime<Utc>> = row.get("released_at");
            let disabled_at: Option<DateTime<Utc>> = row.get("disabled_at");
            expires_at > crate::domain::now() && released_at.is_none() && disabled_at.is_none()
        });
        if !current {
            tx.rollback().await.map_err(db_err)?;
            return Ok(None);
        }
        let current_stage: Option<String> =
            sqlx::query_scalar("SELECT stage FROM attempts WHERE id=$1 FOR UPDATE")
                .bind(claim.attempt_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        let valid_transition = current_stage
            .as_deref()
            .and_then(crate::domain::Stage::parse)
            .is_some_and(|current| current.allows_worker_transition(stage));
        if !valid_transition {
            tx.rollback().await.map_err(db_err)?;
            return Ok(None);
        }
        let at = crate::domain::now();
        let query = format!(
            "UPDATE attempts a SET stage=$1,
             logs=a.logs || jsonb_build_array(jsonb_build_object('at', $2, 'message', $4)),
             agent_result=COALESCE($5, a.agent_result),
             error=CASE WHEN $1='failed' THEN $6 ELSE a.error END, updated_at=$3
             WHERE a.id=$7 RETURNING {ATTEMPT_COLUMNS_A}"
        );
        let row = sqlx::query(AssertSqlSafe(query))
            .bind(stage.as_str())
            .bind(at.to_rfc3339())
            .bind(at)
            .bind(log_line)
            .bind(agent_result.as_ref().map(Json))
            .bind(error)
            .bind(claim.attempt_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        if stage.is_terminal() {
            usage::release_attempt_reservations(&mut tx, &[claim.attempt_id], at).await?;
        }
        let attempt = attempt_from_row(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Some(attempt))
    }

    async fn release_lease(&self, claim: &LeaseClaim) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(WORKER_LEASE_LOCK_KEY)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let at = crate::domain::now();
        let released = sqlx::query(
            "UPDATE attempt_leases l SET released_at=$1 FROM workers w
             WHERE l.id=$2 AND l.attempt_id=$3 AND l.worker_id=$4 AND l.fencing_value=$5
             AND l.released_at IS NULL AND l.expires_at>$1 AND w.id=l.worker_id AND w.disabled_at IS NULL
             RETURNING l.attempt_id",
        )
            .bind(at)
            .bind(claim.id)
            .bind(claim.attempt_id)
            .bind(claim.worker_id)
            .bind(claim.fencing_value)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
        if released.is_some() {
            sqlx::query(
                "UPDATE attempts SET stage='queued', updated_at=$1 WHERE id=$2
                 AND stage IN ('specifying', 'generating', 'building')",
            )
            .bind(at)
            .bind(claim.attempt_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(released.is_some())
    }

    async fn release_worker_lease(&self, claim: &LeaseClaim) -> Result<Option<Attempt>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(WORKER_LEASE_LOCK_KEY)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let at = crate::domain::now();
        let valid = sqlx::query(
            "SELECT l.attempt_id FROM attempt_leases l
             JOIN workers w ON w.id=l.worker_id
             WHERE l.id=$1 AND l.attempt_id=$2 AND l.worker_id=$3 AND l.fencing_value=$4
               AND l.released_at IS NULL AND l.expires_at>$5 AND w.disabled_at IS NULL
             FOR UPDATE OF l, w",
        )
        .bind(claim.id)
        .bind(claim.attempt_id)
        .bind(claim.worker_id)
        .bind(claim.fencing_value)
        .bind(at)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if valid.is_none() {
            tx.rollback().await.map_err(db_err)?;
            return Ok(None);
        }
        let build_accepted: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM attempt_artifacts
             WHERE attempt_id=$1 AND kind='build')",
        )
        .bind(claim.attempt_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE attempt_leases SET released_at=$1
             WHERE id=$2 AND released_at IS NULL",
        )
        .bind(at)
        .bind(claim.id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        let row = sqlx::query(AssertSqlSafe(format!(
            "UPDATE attempts a SET
               stage=CASE
                 WHEN $3 AND a.stage='building' THEN 'deploying'
                 WHEN a.stage NOT IN ('deployed', 'failed') THEN 'queued'
                 ELSE a.stage
               END,
               logs=CASE
                 WHEN $3 AND a.stage='building' THEN a.logs || jsonb_build_array(
                   jsonb_build_object('at', $1, 'message', 'worker released build artifact; deployment started'))
                 ELSE a.logs
               END,
               updated_at=CASE
                 WHEN a.stage NOT IN ('deployed', 'failed') THEN $1
                 ELSE a.updated_at
               END
             WHERE a.id=$2 RETURNING {ATTEMPT_COLUMNS_A}"
        )))
            .bind(at)
            .bind(claim.attempt_id)
            .bind(build_accepted)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
        let Some(row) = row else {
            tx.rollback().await.map_err(db_err)?;
            return Ok(None);
        };
        let attempt = attempt_from_row(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Some(attempt))
    }

    async fn put_artifact_metadata_for_lease(
        &self,
        claim: &LeaseClaim,
        kind: &str,
        digest: &str,
        byte_size: i64,
        storage_key: &str,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let valid = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM attempt_leases l JOIN workers w ON w.id=l.worker_id
             WHERE l.id=$1 AND l.attempt_id=$2 AND l.worker_id=$3 AND l.fencing_value=$4
             AND l.released_at IS NULL AND l.expires_at>now() AND w.disabled_at IS NULL
             FOR UPDATE OF l, w)",
        )
        .bind(claim.id)
        .bind(claim.attempt_id)
        .bind(claim.worker_id)
        .bind(claim.fencing_value)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if !valid {
            tx.rollback().await.map_err(db_err)?;
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO attempt_artifacts (attempt_id, kind, digest, byte_size, storage_key, created_at)
             VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (attempt_id, kind, digest) DO UPDATE
             SET byte_size=EXCLUDED.byte_size, created_at=EXCLUDED.created_at",
        )
        .bind(claim.attempt_id)
        .bind(kind)
        .bind(digest)
        .bind(byte_size)
        .bind(storage_key)
        .bind(crate::domain::now())
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    async fn get_artifact_metadata_for_lease(
        &self,
        claim: &LeaseClaim,
        kind: &str,
    ) -> Result<Option<crate::domain::AttemptArtifactMetadata>> {
        let row = sqlx::query(
            "SELECT a.attempt_id, a.kind, a.digest, a.byte_size, a.created_at
             FROM attempt_artifacts a
             JOIN attempt_leases l ON l.attempt_id=a.attempt_id
             JOIN workers w ON w.id=l.worker_id
             WHERE a.attempt_id=$1 AND a.kind=$2 AND l.id=$3 AND l.worker_id=$4
             AND l.fencing_value=$5 AND l.released_at IS NULL AND l.expires_at>now()
             AND w.disabled_at IS NULL ORDER BY a.created_at DESC LIMIT 1",
        )
        .bind(claim.attempt_id)
        .bind(kind)
        .bind(claim.id)
        .bind(claim.worker_id)
        .bind(claim.fencing_value)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| {
            Ok(crate::domain::AttemptArtifactMetadata {
                attempt_id: row.try_get("attempt_id").map_err(db_err)?,
                kind: row.try_get("kind").map_err(db_err)?,
                digest: row.try_get("digest").map_err(db_err)?,
                byte_size: row.try_get("byte_size").map_err(db_err)?,
                created_at: row.try_get("created_at").map_err(db_err)?,
            })
        })
        .transpose()
    }

    async fn expire_terminal_artifacts(
        &self,
        cutoff: DateTime<Utc>,
    ) -> Result<Vec<crate::domain::AttemptArtifactMetadata>> {
        let rows = sqlx::query(
            "DELETE FROM attempt_artifacts a USING attempts t
             WHERE a.attempt_id=t.id AND t.stage IN ('deployed','failed') AND t.updated_at<$1
             RETURNING a.attempt_id, a.kind, a.digest, a.byte_size, a.created_at",
        )
        .bind(cutoff)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|row| {
                Ok(crate::domain::AttemptArtifactMetadata {
                    attempt_id: row.try_get("attempt_id").map_err(db_err)?,
                    kind: row.try_get("kind").map_err(db_err)?,
                    digest: row.try_get("digest").map_err(db_err)?,
                    byte_size: row.try_get("byte_size").map_err(db_err)?,
                    created_at: row.try_get("created_at").map_err(db_err)?,
                })
            })
            .collect()
    }

    async fn recover_expired_leases(&self, at: DateTime<Utc>) -> Result<Vec<Attempt>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(WORKER_LEASE_LOCK_KEY)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let recovered = recover_expired_leases_tx(&mut tx, at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(recovered)
    }

    async fn claim_next_attempt(&self) -> Result<Option<Attempt>> {
        let query = CLAIM_NEXT.replace("{ATTEMPT_COLUMNS}", ATTEMPT_COLUMNS);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(WORKER_LEASE_LOCK_KEY)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let result = sqlx::query(AssertSqlSafe(query))
            .fetch_optional(&mut *tx)
            .await;
        tx.commit().await.map_err(db_err)?;
        match result {
            Ok(Some(row)) => Ok(Some(attempt_from_row(&row)?)),
            Ok(None) => Ok(None),
            // Another worker claimed a queued attempt of the same project first,
            // so this project already has a running attempt. Not an error.
            Err(err) if is_unique_violation(&err) => Ok(None),
            Err(err) => Err(db_err(err)),
        }
    }

    fn wakeup(&self) -> Option<Arc<Notify>> {
        self.wakeup.clone()
    }

    async fn fail_running_attempts(&self, reason: &str) -> Result<Vec<Attempt>> {
        let now = crate::domain::now();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let message = format!("failed: {reason}");
        let query = format!(
            "UPDATE attempts
             SET stage = 'failed',
                 error = $1,
                 logs = logs || jsonb_build_array(
                   jsonb_build_object('at', $2::text, 'message', $3::text)),
                 updated_at = $4
             WHERE stage IN ('specifying', 'generating', 'building', 'deploying')
                 RETURNING {ATTEMPT_COLUMNS}"
        );
        let rows = sqlx::query(AssertSqlSafe(query))
            .bind(reason)
            .bind(now.to_rfc3339())
            .bind(message)
            .bind(now)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
        let attempts = rows
            .iter()
            .map(attempt_from_row)
            .collect::<Result<Vec<_>>>()?;
        let attempt_ids = attempts
            .iter()
            .map(|attempt| attempt.id)
            .collect::<Vec<_>>();
        usage::release_attempt_reservations(&mut tx, &attempt_ids, now).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(attempts)
    }

    async fn counts(&self) -> Result<Counts> {
        let row = sqlx::query(
            "SELECT (SELECT COUNT(*) FROM projects WHERE deleted_at IS NULL)::bigint
                    AS projects,
                    (SELECT COUNT(*) FROM attempts a
                     JOIN projects p ON p.id = a.project_id
                     WHERE p.deleted_at IS NULL)::bigint AS attempts",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(Counts {
            projects: row.try_get::<i64, _>("projects").map_err(db_err)?,
            attempts: row.try_get::<i64, _>("attempts").map_err(db_err)?,
        })
    }
}

#[async_trait]
impl crate::ports::SecretStore for PostgresStore {
    async fn resolve_for_deployment(
        &self,
        identity: &crate::ports::DeploymentIdentity,
        secrets: &[crate::SecretReference],
    ) -> Result<Vec<crate::ports::RuntimeEnvironmentVariable>> {
        self.resolve_secrets(identity, secrets).await
    }
}

#[async_trait]
impl BoardStore for PostgresStore {
    async fn list_stages(&self, project: ProjectId) -> Result<Vec<BoardStage>> {
        let rows = sqlx::query(
            "SELECT id, project_id, name, position, auto_start, on_success_stage_id,
                    max_retries, created_at, updated_at
             FROM board_stages WHERE project_id = $1 ORDER BY position, seq",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(stage_from_row).collect()
    }

    async fn insert_stage(&self, stage: BoardStage) -> Result<BoardStage> {
        ensure_stage_fields(&stage)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let stages = lock_stages(&mut tx, stage.project_id).await?;
        validate_route(&stages, stage.id, stage.on_success_stage_id)?;
        let index = clamp_position(stage.position, stages.len());
        sqlx::query(
            "INSERT INTO board_stages
             (id, project_id, name, position, auto_start, on_success_stage_id,
              max_retries, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(stage.id)
        .bind(stage.project_id)
        .bind(&stage.name)
        .bind(index as i32)
        .bind(stage.auto_start)
        .bind(stage.on_success_stage_id)
        .bind(stage.max_retries)
        .bind(stage.created_at)
        .bind(stage.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(constraint_err)?;
        let mut ids: Vec<BoardStageId> = stages.iter().map(|row| row.id).collect();
        ids.insert(index, stage.id);
        renumber_stages(&mut tx, &ids).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(BoardStage {
            position: index as i32,
            ..stage
        })
    }

    async fn update_stage(&self, stage: BoardStage) -> Result<BoardStage> {
        ensure_stage_fields(&stage)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let stages = lock_stages(&mut tx, stage.project_id).await?;
        let Some(current) = stages.iter().position(|row| row.id == stage.id) else {
            return Err(Error::BoardStageNotFound(stage.id));
        };
        if stage.auto_start {
            let decisions: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM work_items WHERE board_stage_id=$1 AND kind='decision'",
            )
            .bind(stage.id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
            if decisions > 0 {
                return Err(Error::Conflict(
                    "a stage containing decisions cannot enable auto-start".into(),
                ));
            }
        }
        validate_route(&stages, stage.id, stage.on_success_stage_id)?;
        let mut ids: Vec<BoardStageId> = stages.iter().map(|row| row.id).collect();
        ids.remove(current);
        let index = clamp_position(stage.position, ids.len());
        ids.insert(index, stage.id);
        sqlx::query(
            "UPDATE board_stages
             SET name = $1, position = $2, auto_start = $3, on_success_stage_id = $4,
                 max_retries = $5, updated_at = $6
             WHERE id = $7 AND project_id = $8",
        )
        .bind(&stage.name)
        .bind(index as i32)
        .bind(stage.auto_start)
        .bind(stage.on_success_stage_id)
        .bind(stage.max_retries)
        .bind(stage.updated_at)
        .bind(stage.id)
        .bind(stage.project_id)
        .execute(&mut *tx)
        .await
        .map_err(constraint_err)?;
        renumber_stages(&mut tx, &ids).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(BoardStage {
            position: index as i32,
            ..stage
        })
    }

    async fn delete_stage(&self, project: ProjectId, stage: BoardStageId) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let stages = lock_stages(&mut tx, project).await?;
        if !stages.iter().any(|row| row.id == stage) {
            return Err(Error::BoardStageNotFound(stage));
        }
        if stages.len() <= 1 {
            return Err(Error::Conflict(
                "a project must keep at least one stage".into(),
            ));
        }
        let items: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM work_items WHERE board_stage_id = $1")
                .bind(stage)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
        if items > 0 {
            return Err(Error::Conflict("stage still contains work items".into()));
        }
        sqlx::query("DELETE FROM board_stages WHERE id = $1 AND project_id = $2")
            .bind(stage)
            .bind(project)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let ids: Vec<BoardStageId> = stages
            .iter()
            .map(|row| row.id)
            .filter(|id| *id != stage)
            .collect();
        renumber_stages(&mut tx, &ids).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    async fn board(&self, project: ProjectId) -> Result<Board> {
        let stages = self.list_stages(project).await?;
        let item_rows = sqlx::query(
            "SELECT id, project_id, board_stage_id, title, description, priority,
                    labels, assignee, position, retry_count, kind, decision_kind, question,
                    options, default_applied, blocking, audience, answer_state, answer,
                    answered_by, answered_at, dedupe_key, previous_decision_id,
                    created_at, updated_at
             FROM work_items WHERE project_id = $1
             ORDER BY board_stage_id, position, seq",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let items: Vec<WorkItem> = item_rows
            .iter()
            .map(work_item_from_row)
            .collect::<Result<Vec<_>>>()?;
        let attempt_query = format!(
            "SELECT DISTINCT ON (work_item_id) {ATTEMPT_COLUMNS_A}
             FROM attempts a
             WHERE a.project_id = $1 AND a.work_item_id IS NOT NULL
             ORDER BY a.work_item_id, a.seq DESC"
        );
        let attempt_rows = sqlx::query(AssertSqlSafe(attempt_query))
            .bind(project)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut latest: HashMap<WorkItemId, Attempt> = HashMap::new();
        for row in &attempt_rows {
            let attempt = attempt_from_row(row)?;
            if let Some(item) = attempt.work_item_id {
                latest.insert(item, attempt);
            }
        }

        let mut columns: Vec<BoardStageColumn> = stages
            .into_iter()
            .map(|stage| BoardStageColumn {
                stage,
                items: Vec::new(),
            })
            .collect();
        let index: HashMap<BoardStageId, usize> = columns
            .iter()
            .enumerate()
            .map(|(position, column)| (column.stage.id, position))
            .collect();
        for item in items {
            if let Some(position) = index.get(&item.board_stage_id).copied() {
                let latest_attempt = latest.get(&item.id).cloned();
                columns[position].items.push(BoardItem {
                    item,
                    latest_attempt,
                });
            }
        }
        Ok(Board {
            project_id: project,
            stages: columns,
        })
    }

    async fn work_item(
        &self,
        project: ProjectId,
        item: WorkItemId,
    ) -> Result<Option<WorkItemDetail>> {
        let row = sqlx::query(
            "SELECT id, project_id, board_stage_id, title, description, priority,
                    labels, assignee, position, retry_count, kind, decision_kind, question,
                    options, default_applied, blocking, audience, answer_state, answer,
                    answered_by, answered_at, dedupe_key, previous_decision_id,
                    created_at, updated_at
             FROM work_items WHERE id = $1 AND project_id = $2",
        )
        .bind(item)
        .bind(project)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let item = work_item_from_row(&row)?;
        let query = format!(
            "SELECT {ATTEMPT_COLUMNS} FROM attempts WHERE work_item_id = $1 ORDER BY seq DESC"
        );
        let attempts = sqlx::query(AssertSqlSafe(query))
            .bind(item.id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
            .iter()
            .map(attempt_from_row)
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(WorkItemDetail { item, attempts }))
    }

    async fn create_work_item(&self, item: WorkItem) -> Result<WorkItem> {
        ensure_work_item_fields(&item)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let stage =
            sqlx::query("SELECT id FROM board_stages WHERE id = $1 AND project_id = $2 FOR UPDATE")
                .bind(item.board_stage_id)
                .bind(item.project_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        if stage.is_none() {
            return Err(Error::BoardStageNotFound(item.board_stage_id));
        }
        let ids = lock_item_ids(&mut tx, item.board_stage_id).await?;
        let index = clamp_position(item.position, ids.len());
        sqlx::query(
            "INSERT INTO work_items
             (id, project_id, board_stage_id, title, description, priority, labels,
              assignee, position, retry_count, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(item.id)
        .bind(item.project_id)
        .bind(item.board_stage_id)
        .bind(&item.title)
        .bind(&item.description)
        .bind(item.priority.as_str())
        .bind(&item.labels)
        .bind(&item.assignee)
        .bind(index as i32)
        .bind(item.retry_count)
        .bind(item.created_at)
        .bind(item.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(constraint_err)?;
        let mut ordered = ids;
        ordered.insert(index, item.id);
        renumber_items(&mut tx, &ordered).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(WorkItem {
            position: index as i32,
            ..item
        })
    }

    async fn update_work_item(&self, item: WorkItem) -> Result<WorkItem> {
        ensure_work_item_fields(&item)?;
        let changed = sqlx::query(
            "UPDATE work_items
             SET title = $1, description = $2, priority = $3, labels = $4,
                 assignee = $5, updated_at = $6
             WHERE id = $7 AND project_id = $8",
        )
        .bind(&item.title)
        .bind(&item.description)
        .bind(item.priority.as_str())
        .bind(&item.labels)
        .bind(&item.assignee)
        .bind(item.updated_at)
        .bind(item.id)
        .bind(item.project_id)
        .execute(&self.pool)
        .await
        .map_err(constraint_err)?;
        if changed.rows_affected() == 0 {
            return Err(Error::WorkItemNotFound(item.id));
        }
        Ok(item)
    }

    async fn delete_work_item(&self, project: ProjectId, item: WorkItemId) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "SELECT board_stage_id, kind FROM work_items
             WHERE id = $1 AND project_id = $2 FOR UPDATE",
        )
        .bind(item)
        .bind(project)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            return Err(Error::WorkItemNotFound(item));
        };
        let stage: BoardStageId = row.try_get("board_stage_id").map_err(db_err)?;
        let kind: String = row.try_get("kind").map_err(db_err)?;
        if kind == "decision" {
            let references: i64 = sqlx::query_scalar(
                "SELECT (SELECT COUNT(*) FROM decision_answer_events WHERE decision_id=$1)
                     + (SELECT COUNT(*) FROM work_items WHERE previous_decision_id=$1)",
            )
            .bind(item)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
            if references > 0 {
                return Err(Error::Conflict(
                    "decision with answer history or recurrence links cannot be deleted".into(),
                ));
            }
        }
        let active: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM attempts
             WHERE work_item_id = $1
               AND stage IN ('queued', 'specifying', 'generating', 'building', 'deploying', 'awaiting_spec',
                             'awaiting_preview', 'awaiting_operator_review', 'awaiting_promote')
             LIMIT 1",
        )
        .bind(item)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if active.is_some() {
            return Err(Error::Conflict(
                "work item still has an active attempt".into(),
            ));
        }
        sqlx::query("DELETE FROM work_items WHERE id = $1 AND project_id = $2")
            .bind(item)
            .bind(project)
            .execute(&mut *tx)
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(database) if database.code().as_deref() == Some("23503") => {
                    Error::Conflict("work item is referenced by decision history".into())
                }
                _ => db_err(error),
            })?;
        let ids: Vec<WorkItemId> = lock_item_ids(&mut tx, stage)
            .await?
            .into_iter()
            .filter(|id| *id != item)
            .collect();
        renumber_items(&mut tx, &ids).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    async fn move_work_item(
        &self,
        project: ProjectId,
        item: WorkItemId,
        stage: BoardStageId,
        position: Option<i32>,
    ) -> Result<WorkItem> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "SELECT id, project_id, board_stage_id, title, description, priority,
                    labels, assignee, position, retry_count, kind, decision_kind, question,
                    options, default_applied, blocking, audience, answer_state, answer,
                    answered_by, answered_at, dedupe_key, previous_decision_id,
                    created_at, updated_at
             FROM work_items WHERE id = $1 AND project_id = $2 FOR UPDATE",
        )
        .bind(item)
        .bind(project)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            return Err(Error::WorkItemNotFound(item));
        };
        let mut moved = work_item_from_row(&row)?;
        let target = sqlx::query(
            "SELECT id, auto_start FROM board_stages WHERE id = $1 AND project_id = $2 FOR UPDATE",
        )
        .bind(stage)
        .bind(project)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(target) = target else {
            return Err(Error::BoardStageNotFound(stage));
        };
        if moved.decision.is_some() && target.try_get::<bool, _>("auto_start").map_err(db_err)? {
            return Err(Error::Conflict(
                "decisions cannot be moved into an auto-start stage".into(),
            ));
        }
        let source = moved.board_stage_id;
        let mut source_ids = lock_item_ids(&mut tx, source).await?;
        source_ids.retain(|id| *id != item);
        let mut target_ids = if source == stage {
            source_ids.clone()
        } else {
            lock_item_ids(&mut tx, stage).await?
        };
        let index = clamp_position(position.unwrap_or(i32::MAX), target_ids.len());
        target_ids.insert(index, item);
        moved.board_stage_id = stage;
        moved.position = index as i32;
        moved.updated_at = crate::domain::now();
        sqlx::query(
            "UPDATE work_items SET board_stage_id = $1, position = $2, updated_at = $3
             WHERE id = $4",
        )
        .bind(stage)
        .bind(index as i32)
        .bind(moved.updated_at)
        .bind(item)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if source == stage {
            renumber_items(&mut tx, &target_ids).await?;
        } else {
            renumber_items(&mut tx, &source_ids).await?;
            renumber_items(&mut tx, &target_ids).await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(moved)
    }

    async fn set_retry_count(
        &self,
        project: ProjectId,
        item: WorkItemId,
        count: i32,
    ) -> Result<()> {
        let changed = sqlx::query(
            "UPDATE work_items SET retry_count = $1, updated_at = $2
             WHERE id = $3 AND project_id = $4",
        )
        .bind(count.max(0))
        .bind(crate::domain::now())
        .bind(item)
        .bind(project)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if changed.rows_affected() == 0 {
            return Err(Error::WorkItemNotFound(item));
        }
        Ok(())
    }

    async fn active_attempt(&self, item: WorkItemId) -> Result<Option<Attempt>> {
        let query = format!(
            "SELECT {ATTEMPT_COLUMNS} FROM attempts
             WHERE work_item_id = $1
               AND stage IN ('queued', 'specifying', 'generating', 'building', 'deploying', 'awaiting_spec',
                             'awaiting_preview', 'awaiting_operator_review', 'awaiting_promote')
             ORDER BY seq DESC LIMIT 1"
        );
        let row = sqlx::query(AssertSqlSafe(query))
            .bind(item)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.as_ref().map(attempt_from_row).transpose()
    }

    async fn overview(&self) -> Result<Overview> {
        let projects = self.list_projects().await?;
        let mut overview = Vec::with_capacity(projects.len());
        for project in projects {
            let board = self.board(project.id).await?;
            let mut stages = Vec::with_capacity(board.stages.len());
            let mut running = 0;
            let mut needs_attention = 0;
            for column in &board.stages {
                stages.push(StageCount {
                    stage_id: column.stage.id,
                    name: column.stage.name.clone(),
                    count: column.items.len() as i64,
                });
                for card in &column.items {
                    let Some(attempt) = &card.latest_attempt else {
                        continue;
                    };
                    if !attempt.stage.is_terminal() {
                        running += 1;
                    } else if attempt.stage == Stage::Failed
                        && !(column.stage.auto_start
                            && card.item.retry_count < column.stage.max_retries)
                    {
                        needs_attention += 1;
                    }
                }
            }
            overview.push(ProjectOverview {
                id: project.id,
                slug: project.slug,
                name: project.name,
                url: project.url,
                stages,
                running,
                needs_attention,
            });
        }
        Ok(Overview { projects: overview })
    }
}

async fn lock_stages(
    tx: &mut Transaction<'_, Postgres>,
    project: ProjectId,
) -> Result<Vec<BoardStage>> {
    let rows = sqlx::query(
        "SELECT id, project_id, name, position, auto_start, on_success_stage_id,
                max_retries, created_at, updated_at
         FROM board_stages WHERE project_id = $1
         ORDER BY position, seq FOR UPDATE",
    )
    .bind(project)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    rows.iter().map(stage_from_row).collect()
}

async fn lock_item_ids(
    tx: &mut Transaction<'_, Postgres>,
    stage: BoardStageId,
) -> Result<Vec<WorkItemId>> {
    let rows = sqlx::query(
        "SELECT id FROM work_items WHERE board_stage_id = $1
         ORDER BY position, seq FOR UPDATE",
    )
    .bind(stage)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    rows.iter()
        .map(|row| row.try_get("id").map_err(db_err))
        .collect()
}

async fn renumber_stages(tx: &mut Transaction<'_, Postgres>, ids: &[BoardStageId]) -> Result<()> {
    for (position, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE board_stages SET position = $1 WHERE id = $2")
            .bind(position as i32)
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(db_err)?;
    }
    Ok(())
}

async fn renumber_items(tx: &mut Transaction<'_, Postgres>, ids: &[WorkItemId]) -> Result<()> {
    for (position, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE work_items SET position = $1 WHERE id = $2")
            .bind(position as i32)
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(db_err)?;
    }
    Ok(())
}

fn clamp_position(raw: i32, len: usize) -> usize {
    raw.clamp(0, len as i32) as usize
}

fn ensure_stage_fields(stage: &BoardStage) -> Result<()> {
    if stage.name.trim().is_empty() {
        return Err(Error::InvalidRequest("stage name must not be empty".into()));
    }
    if stage.max_retries < 0 {
        return Err(Error::InvalidRequest(
            "max_retries must not be negative".into(),
        ));
    }
    Ok(())
}

fn ensure_work_item_fields(item: &WorkItem) -> Result<()> {
    if !item.priority.is_work_item() {
        return Err(Error::InvalidRequest(
            "work item priority must be low, normal, high, or urgent".into(),
        ));
    }
    if item.title.trim().is_empty() {
        return Err(Error::InvalidRequest("title must not be empty".into()));
    }
    Ok(())
}

fn validate_route(
    stages: &[BoardStage],
    edited: BoardStageId,
    target: Option<BoardStageId>,
) -> Result<()> {
    let Some(target) = target else {
        return Ok(());
    };
    if target == edited {
        return Err(Error::Conflict(format!(
            "success route would create a cycle: {} -> {}",
            stage_name(stages, edited),
            stage_name(stages, edited)
        )));
    }
    if !stages.iter().any(|stage| stage.id == target) {
        return Err(Error::InvalidRequest(
            "success target must be a stage in the same project".into(),
        ));
    }
    let mut next: HashMap<BoardStageId, Option<BoardStageId>> = stages
        .iter()
        .map(|stage| (stage.id, stage.on_success_stage_id))
        .collect();
    next.insert(edited, Some(target));
    let mut path = vec![edited];
    let mut cursor = Some(target);
    while let Some(id) = cursor {
        path.push(id);
        if id == edited {
            let names: Vec<String> = path
                .iter()
                .map(|stage| stage_name(stages, *stage))
                .collect();
            return Err(Error::Conflict(format!(
                "success route would create a cycle: {}",
                names.join(" -> ")
            )));
        }
        if path.len() > stages.len() + 2 {
            return Err(Error::Conflict("success route would create a cycle".into()));
        }
        cursor = next.get(&id).copied().flatten();
    }
    Ok(())
}

fn stage_name(stages: &[BoardStage], id: BoardStageId) -> String {
    stages
        .iter()
        .find(|stage| stage.id == id)
        .map(|stage| stage.name.clone())
        .unwrap_or_else(|| id.to_string())
}

async fn recover_expired_leases_tx(
    tx: &mut Transaction<'_, Postgres>,
    at: DateTime<Utc>,
) -> Result<Vec<Attempt>> {
    let query = format!(
        "WITH expired AS (
           UPDATE attempt_leases l SET released_at=$1
           WHERE l.released_at IS NULL AND l.expires_at<=$1
           RETURNING l.attempt_id
         )
         UPDATE attempts a SET
           stage = 'queued',
           logs = a.logs || jsonb_build_array(jsonb_build_object(
             'at', $2::text, 'message', 'worker lease expired; attempt recovered')),
           updated_at=$1
         FROM expired e WHERE a.id=e.attempt_id
           AND a.stage IN ('specifying', 'generating', 'building')
         RETURNING {ATTEMPT_COLUMNS_A}"
    );
    sqlx::query(AssertSqlSafe(query))
        .bind(at)
        .bind(at.to_rfc3339())
        .fetch_all(&mut **tx)
        .await
        .map_err(db_err)?
        .iter()
        .map(attempt_from_row)
        .collect()
}

async fn update_attempt_tx(tx: &mut Transaction<'_, Postgres>, attempt: &Attempt) -> Result<()> {
    sqlx::query(
        "UPDATE attempts
         SET name = $1, prompt = $2, stage = $3, logs = $4, error = $5,
             deployment = $6, agent_result = $7, work_item_id = $8, origin_stage_id = $9,
             discovery_revision = $10, gate_decision_id = $11, gate_checkpoint = $12,
             updated_at = $13
         WHERE id = $14",
    )
    .bind(&attempt.name)
    .bind(&attempt.prompt)
    .bind(attempt.stage.as_str())
    .bind(Json(&attempt.logs))
    .bind(&attempt.error)
    .bind(attempt.deployment.as_ref().map(Json))
    .bind(attempt.agent_result.as_ref().map(Json))
    .bind(attempt.work_item_id)
    .bind(attempt.origin_stage_id)
    .bind(attempt.discovery_revision)
    .bind(attempt.gate_decision_id)
    .bind(attempt.gate_checkpoint.as_ref().map(Json))
    .bind(attempt.updated_at)
    .bind(attempt.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    if attempt.stage.is_terminal() {
        usage::release_attempt_reservations(tx, &[attempt.id], attempt.updated_at).await?;
    }
    Ok(())
}

fn stage_from_row(row: &PgRow) -> Result<BoardStage> {
    Ok(BoardStage {
        id: row.try_get("id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        position: row.try_get("position").map_err(db_err)?,
        auto_start: row.try_get("auto_start").map_err(db_err)?,
        on_success_stage_id: row.try_get("on_success_stage_id").map_err(db_err)?,
        max_retries: row.try_get("max_retries").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn work_item_from_row(row: &PgRow) -> Result<WorkItem> {
    let priority: String = row.try_get("priority").map_err(db_err)?;
    let kind: String = row.try_get("kind").map_err(db_err)?;
    let decision = if kind == "decision" {
        let options: Option<Json<Vec<serde_json::Value>>> =
            row.try_get("options").map_err(db_err)?;
        Some(WorkItemDecision {
            kind: row.try_get("decision_kind").map_err(db_err)?,
            question: row.try_get("question").map_err(db_err)?,
            options: options.map(|value| value.0).unwrap_or_default(),
            default_applied: row.try_get("default_applied").map_err(db_err)?,
            blocking: row.try_get("blocking").map_err(db_err)?,
            audience: row.try_get("audience").map_err(db_err)?,
            answer_state: row.try_get("answer_state").map_err(db_err)?,
            answer: row.try_get("answer").map_err(db_err)?,
            answered_by: row.try_get("answered_by").map_err(db_err)?,
            answered_at: row.try_get("answered_at").map_err(db_err)?,
            dedupe_key: row.try_get("dedupe_key").map_err(db_err)?,
            previous_decision_id: row.try_get("previous_decision_id").map_err(db_err)?,
        })
    } else {
        None
    };
    Ok(WorkItem {
        id: row.try_get("id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        board_stage_id: row.try_get("board_stage_id").map_err(db_err)?,
        title: row.try_get("title").map_err(db_err)?,
        description: row.try_get("description").map_err(db_err)?,
        priority: Priority::parse(&priority)
            .ok_or_else(|| Error::Store(format!("unknown work item priority {priority:?}")))?,
        labels: row.try_get("labels").map_err(db_err)?,
        assignee: row.try_get("assignee").map_err(db_err)?,
        position: row.try_get("position").map_err(db_err)?,
        retry_count: row.try_get("retry_count").map_err(db_err)?,
        decision,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

#[async_trait]
impl SessionStore for PostgresStore {
    async fn insert_session(&self, session: Session) -> Result<()> {
        sqlx::query(
            "INSERT INTO sessions
             (token_hash, subject, username, email, display_name, groups, id_token,
              created_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(&session.token_hash)
        .bind(&session.identity.subject)
        .bind(&session.identity.username)
        .bind(&session.identity.email)
        .bind(&session.identity.display_name)
        .bind(Json(&session.identity.groups))
        .bind(&session.id_token)
        .bind(session.created_at)
        .bind(session.expires_at)
        .execute(&self.pool)
        .await
        .map_err(constraint_err)?;
        Ok(())
    }

    async fn get_session(&self, token_hash: &str) -> Result<Option<Session>> {
        let row = sqlx::query(
            "SELECT token_hash, subject, username, email, display_name, groups, id_token,
                    created_at, expires_at
             FROM sessions WHERE token_hash = $1",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(session_from_row).transpose()
    }

    async fn delete_session(&self, token_hash: &str) -> Result<()> {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(token_hash)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn prune_expired_sessions(&self, now: DateTime<Utc>) -> Result<usize> {
        let deleted = sqlx::query("DELETE FROM sessions WHERE expires_at <= $1")
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(deleted.rows_affected() as usize)
    }
}

#[async_trait]
impl ConversationStore for PostgresStore {
    async fn create_thread(&self, title: &str, project_id: Option<ProjectId>) -> Result<Thread> {
        let thread = Thread {
            id: Uuid::new_v4(),
            title: title.to_owned(),
            project_id,
            created_at: crate::domain::now(),
            updated_at: crate::domain::now(),
        };
        sqlx::query(
            "INSERT INTO threads (id, title, project_id, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(thread.id)
        .bind(&thread.title)
        .bind(thread.project_id)
        .bind(thread.created_at)
        .bind(thread.updated_at)
        .execute(&self.pool)
        .await
        .map_err(constraint_err)?;
        Ok(thread)
    }

    async fn list_threads(&self, project_id: Option<ProjectId>) -> Result<Vec<Thread>> {
        let rows = match project_id {
            Some(project) => {
                sqlx::query(
                    "SELECT id, title, project_id, created_at, updated_at
                     FROM threads WHERE project_id = $1
                     ORDER BY updated_at DESC, seq DESC",
                )
                .bind(project)
                .fetch_all(&self.pool)
                .await
            }
            None => {
                sqlx::query(
                    "SELECT id, title, project_id, created_at, updated_at
                     FROM threads ORDER BY updated_at DESC, seq DESC",
                )
                .fetch_all(&self.pool)
                .await
            }
        }
        .map_err(db_err)?;
        rows.iter().map(thread_from_row).collect()
    }

    async fn get_thread(&self, id: ThreadId) -> Result<Option<Thread>> {
        let row = sqlx::query(
            "SELECT id, title, project_id, created_at, updated_at FROM threads WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(thread_from_row).transpose()
    }

    async fn get_thread_detail(&self, id: ThreadId) -> Result<Option<ThreadDetail>> {
        let Some(thread) = self.get_thread(id).await? else {
            return Ok(None);
        };
        let rows = sqlx::query(
            "SELECT id, thread_id, role, parts, status, created_at
             FROM messages WHERE thread_id = $1 ORDER BY seq",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let messages = rows
            .iter()
            .map(message_from_row)
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(ThreadDetail { thread, messages }))
    }

    async fn update_thread(
        &self,
        id: ThreadId,
        title: Option<&str>,
        project_id: Option<ProjectId>,
    ) -> Result<Thread> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "SELECT id, title, project_id, created_at, updated_at
             FROM threads WHERE id = $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(existing) = row.as_ref().map(thread_from_row).transpose()? else {
            return Err(Error::ThreadNotFound(id));
        };

        let project = match (existing.project_id, project_id) {
            (Some(current), Some(requested)) if current != requested => {
                return Err(Error::Conflict(
                    "a scoped thread cannot move to another project".into(),
                ));
            }
            (Some(current), _) => Some(current),
            (None, requested) => requested,
        };
        let title = title.unwrap_or(&existing.title);
        let updated_at = crate::domain::now();
        let row = sqlx::query(
            "UPDATE threads SET title = $2, project_id = $3, updated_at = $4
             WHERE id = $1
             RETURNING id, title, project_id, created_at, updated_at",
        )
        .bind(id)
        .bind(title)
        .bind(project)
        .bind(updated_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(constraint_err)?;
        tx.commit().await.map_err(db_err)?;
        thread_from_row(&row)
    }

    async fn delete_thread(&self, id: ThreadId) -> Result<bool> {
        let deleted = sqlx::query("DELETE FROM threads WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(deleted.rows_affected() > 0)
    }

    async fn replace_messages(&self, id: ThreadId, messages: Vec<NewThreadMessage>) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let exists = sqlx::query("SELECT 1 FROM threads WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
        if exists.is_none() {
            return Err(Error::ThreadNotFound(id));
        }
        sqlx::query("DELETE FROM messages WHERE thread_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        for message in messages {
            sqlx::query(
                "INSERT INTO messages (id, thread_id, role, parts, status, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(Uuid::new_v4())
            .bind(id)
            .bind(role_name(message.role))
            .bind(Json(message.content))
            .bind(status_name(message.status))
            .bind(crate::domain::now())
            .execute(&mut *tx)
            .await
            .map_err(constraint_err)?;
        }
        sqlx::query("UPDATE threads SET updated_at = $2 WHERE id = $1")
            .bind(id)
            .bind(crate::domain::now())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    async fn create_approval(
        &self,
        thread_id: ThreadId,
        tool_call_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
        turns_used: u32,
    ) -> Result<Approval> {
        let created_at = crate::domain::now();
        let inserted = sqlx::query(
            "INSERT INTO approvals
             (id, thread_id, tool_call_id, tool_name, arguments, status, created_at, turns_used)
             VALUES ($1, $2, $3, $4, $5, 'pending', $6, $7)
             ON CONFLICT (thread_id, tool_call_id) DO NOTHING
             RETURNING id, thread_id, tool_call_id, tool_name, arguments, status, created_at,
                       decided_at, turns_used",
        )
        .bind(Uuid::new_v4())
        .bind(thread_id)
        .bind(tool_call_id)
        .bind(tool_name)
        .bind(Json(arguments))
        .bind(created_at)
        .bind(i32::try_from(turns_used).map_err(|_| Error::Store("turn count overflow".into()))?)
        .fetch_optional(&self.pool)
        .await
        .map_err(constraint_err)?;
        match inserted {
            Some(row) => approval_from_row(&row),
            None => self
                .get_approval(thread_id, tool_call_id)
                .await?
                .ok_or_else(|| Error::Store("approval insert vanished".into())),
        }
    }

    async fn get_approval(
        &self,
        thread_id: ThreadId,
        tool_call_id: &str,
    ) -> Result<Option<Approval>> {
        let row = sqlx::query(
            "SELECT id, thread_id, tool_call_id, tool_name, arguments, status, created_at,
                    decided_at, turns_used
             FROM approvals WHERE thread_id = $1 AND tool_call_id = $2",
        )
        .bind(thread_id)
        .bind(tool_call_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(approval_from_row).transpose()
    }

    async fn decide_approval(
        &self,
        thread_id: ThreadId,
        tool_call_id: &str,
        approved: bool,
    ) -> Result<Option<Approval>> {
        let decided_at = crate::domain::now();
        let row = sqlx::query(
            "UPDATE approvals SET status = $3, decided_at = $4
             WHERE thread_id = $1 AND tool_call_id = $2 AND status = 'pending'
             RETURNING id, thread_id, tool_call_id, tool_name, arguments, status, created_at,
                       decided_at, turns_used",
        )
        .bind(thread_id)
        .bind(tool_call_id)
        .bind(if approved { "allowed" } else { "denied" })
        .bind(decided_at)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(approval_from_row).transpose()
    }
}

fn approval_from_row(row: &PgRow) -> Result<Approval> {
    let arguments: Json<serde_json::Value> = row.try_get("arguments").map_err(db_err)?;
    let status: String = row.try_get("status").map_err(db_err)?;
    Ok(Approval {
        id: row.try_get("id").map_err(db_err)?,
        thread_id: row.try_get("thread_id").map_err(db_err)?,
        tool_call_id: row.try_get("tool_call_id").map_err(db_err)?,
        tool_name: row.try_get("tool_name").map_err(db_err)?,
        arguments: arguments.0,
        status: match status.as_str() {
            "pending" => ApprovalStatus::Pending,
            "allowed" => ApprovalStatus::Allowed,
            "denied" => ApprovalStatus::Denied,
            other => return Err(Error::Store(format!("unknown approval status: {other}"))),
        },
        created_at: row.try_get("created_at").map_err(db_err)?,
        decided_at: row.try_get("decided_at").map_err(db_err)?,
        turns_used: u32::try_from(row.try_get::<i32, _>("turns_used").map_err(db_err)?)
            .map_err(|_| Error::Store("negative turn count".into()))?,
    })
}

fn thread_from_row(row: &PgRow) -> Result<Thread> {
    Ok(Thread {
        id: row.try_get("id").map_err(db_err)?,
        title: row.try_get("title").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn message_from_row(row: &PgRow) -> Result<ThreadMessage> {
    let parts: Json<Vec<crate::domain::ChatPart>> = row.try_get("parts").map_err(db_err)?;
    let role: String = row.try_get("role").map_err(db_err)?;
    let status: String = row.try_get("status").map_err(db_err)?;
    Ok(ThreadMessage {
        id: row.try_get("id").map_err(db_err)?,
        thread_id: row.try_get("thread_id").map_err(db_err)?,
        role: role_from_name(&role)?,
        content: parts.0,
        status: status_from_name(&status)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
    })
}

fn role_name(role: ChatRole) -> &'static str {
    match role {
        ChatRole::System => "system",
        ChatRole::User => "user",
        ChatRole::Assistant => "assistant",
        ChatRole::Tool => "tool",
    }
}

fn role_from_name(name: &str) -> Result<ChatRole> {
    match name {
        "system" => Ok(ChatRole::System),
        "user" => Ok(ChatRole::User),
        "assistant" => Ok(ChatRole::Assistant),
        "tool" => Ok(ChatRole::Tool),
        other => Err(Error::Store(format!("unknown message role: {other}"))),
    }
}

fn status_name(status: MessageStatus) -> &'static str {
    match status {
        MessageStatus::Complete => "complete",
        MessageStatus::Incomplete => "incomplete",
    }
}

fn status_from_name(name: &str) -> Result<MessageStatus> {
    match name {
        "complete" => Ok(MessageStatus::Complete),
        "incomplete" => Ok(MessageStatus::Incomplete),
        other => Err(Error::Store(format!("unknown message status: {other}"))),
    }
}

fn session_from_row(row: &PgRow) -> Result<Session> {
    let groups: Json<Vec<String>> = row.try_get("groups").map_err(db_err)?;
    Ok(Session {
        token_hash: row.try_get("token_hash").map_err(db_err)?,
        identity: Identity {
            subject: row.try_get("subject").map_err(db_err)?,
            username: row.try_get("username").map_err(db_err)?,
            email: row.try_get("email").map_err(db_err)?,
            display_name: row.try_get("display_name").map_err(db_err)?,
            groups: groups.0,
        },
        id_token: row.try_get("id_token").map_err(db_err)?,
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(db_err)?,
        expires_at: row
            .try_get::<DateTime<Utc>, _>("expires_at")
            .map_err(db_err)?,
    })
}

impl Drop for PostgresStore {
    fn drop(&mut self) {
        if let Ok(mut listener) = self.listener.lock() {
            if let Some(handle) = listener.take() {
                handle.abort();
            }
        }
    }
}

/// Listens for enqueues on a dedicated connection, outside the pool, so a
/// long-lived subscriber cannot starve queries.
async fn listen_for_queued_attempts(database_url: &str) -> Result<(Arc<Notify>, JoinHandle<()>)> {
    let listener = open_listener(database_url).await?;
    let notify = Arc::new(Notify::new());
    let signal = Arc::clone(&notify);
    let url = database_url.to_string();
    let handle = tokio::spawn(async move {
        let mut listener = listener;
        loop {
            match listener.recv().await {
                Ok(_) => signal.notify_waiters(),
                Err(err) => {
                    tracing::warn!(error = %err, "queue listener disconnected; reconnecting");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if let Ok(fresh) = open_listener(&url).await {
                        listener = fresh;
                    }
                }
            }
        }
    });
    Ok((notify, handle))
}

async fn open_listener(database_url: &str) -> Result<PgListener> {
    let mut listener = PgListener::connect(database_url).await.map_err(db_err)?;
    listener.listen(NOTIFY_CHANNEL).await.map_err(db_err)?;
    Ok(listener)
}

fn is_unique_violation(err: &sqlx::Error) -> bool {
    matches!(err, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
}

fn project_from_row(row: &PgRow) -> Result<Project> {
    let origin: String = row.try_get("repository_origin").map_err(db_err)?;
    let repository_origin = RepositoryOrigin::parse(&origin).ok_or_else(|| {
        Error::Store(format!(
            "unknown repository origin {origin:?} in the database"
        ))
    })?;
    Ok(Project {
        id: row.try_get("id").map_err(db_err)?,
        org_id: row.try_get("org_id").map_err(db_err)?,
        slug: row.try_get("slug").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        repository_url: row.try_get("repository_url").map_err(db_err)?,
        repository_origin,
        url: row.try_get("url").map_err(db_err)?,
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(db_err)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(db_err)?,
        deleted_at: row.try_get("deleted_at").map_err(db_err)?,
    })
}

fn workspace_from_row(row: &PgRow) -> Result<CodeWorkspace> {
    let status: String = row.try_get("status").map_err(db_err)?;
    let status = CodeWorkspaceStatus::parse(&status)
        .ok_or_else(|| Error::Store(format!("unknown workspace status {status:?}")))?;
    Ok(CodeWorkspace {
        id: row.try_get("id").map_err(db_err)?,
        thread_id: row.try_get("thread_id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        base_sha: row.try_get("base_sha").map_err(db_err)?,
        branch: row.try_get("branch").map_err(db_err)?,
        pull_request_url: row.try_get("pull_request_url").map_err(db_err)?,
        status,
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(db_err)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(db_err)?,
    })
}

fn attempt_from_row(row: &PgRow) -> Result<Attempt> {
    let stage: String = row.try_get("stage").map_err(db_err)?;
    let stage = Stage::parse(&stage)
        .ok_or_else(|| Error::Store(format!("unknown attempt stage {stage:?} in the database")))?;
    let logs: Json<Vec<LogLine>> = row.try_get("logs").map_err(db_err)?;
    let deployment: Option<Json<Deployment>> = row.try_get("deployment").map_err(db_err)?;
    let agent_result: Option<Json<AgentResult>> = row.try_get("agent_result").map_err(db_err)?;
    let gate_checkpoint: Option<Json<crate::domain::GateCheckpoint>> =
        row.try_get("gate_checkpoint").map_err(db_err)?;
    Ok(Attempt {
        id: row.try_get("id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        prompt: row.try_get("prompt").map_err(db_err)?,
        stage,
        logs: logs.0,
        error: row.try_get("error").map_err(db_err)?,
        deployment: deployment.map(|json| json.0),
        agent_result: agent_result.map(|json| json.0),
        work_item_id: row.try_get("work_item_id").map_err(db_err)?,
        origin_stage_id: row.try_get("origin_stage_id").map_err(db_err)?,
        discovery_revision: row.try_get("discovery_revision").map_err(db_err)?,
        gate_decision_id: row.try_get("gate_decision_id").map_err(db_err)?,
        gate_checkpoint: gate_checkpoint.map(|json| json.0),
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(db_err)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(db_err)?,
    })
}

fn db_err(err: sqlx::Error) -> Error {
    Error::Store(err.to_string())
}

/// Uniqueness and foreign key failures are reported as constraint failures so
/// callers can distinguish "this conflicts with an existing row" from a broken
/// connection.
fn constraint_err(err: sqlx::Error) -> Error {
    let is_constraint = matches!(
        &err,
        sqlx::Error::Database(db) if db.code().as_deref().is_some_and(|code| {
            code.starts_with("23")
        })
    );
    if is_constraint {
        Error::Store(format!("database constraint violated: {err}"))
    } else {
        db_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDatabase;
    use crate::AttemptCredentialVerifier;
    use sqlx::Connection;
    use std::time::Duration;
    use uuid::Uuid;

    async fn store() -> (TestDatabase, PostgresStore) {
        let db = TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        sqlx::query(
            "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
             VALUES ($1, 'test', 'Test', 'test', now(), now())",
        )
        .bind(Uuid::from_u128(1))
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO memberships (org_id, subject, username, role, created_at)
             VALUES ($1, 'owner-sub', 'owner', 'owner', now())",
        )
        .bind(Uuid::from_u128(1))
        .execute(&store.pool)
        .await
        .unwrap();
        (db, store)
    }

    #[tokio::test]
    async fn encrypted_secrets_are_tenant_scoped_and_tamper_evident() {
        use crate::ports::SecretStore as _;
        use crate::{SecretEncryptionKey, SecretValue};

        const SENTINEL: &str = "managed-secret-sentinel-98231";
        let (_db, plain_store) = store().await;
        let other_org = plain_store
            .create_org(Some("Other org"), "owner-sub", "owner")
            .await
            .unwrap();
        let project = new_project("secret-tenant");
        plain_store.insert_project(project.clone()).await.unwrap();
        let key = SecretEncryptionKey::from_base64(&base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            [6; 32],
        ))
        .unwrap();
        let store = plain_store.with_secret_encryption_key(key);
        let org_scope = SecretScopeIdentity::Org {
            org_id: Uuid::from_u128(1),
        };
        let other_scope = SecretScopeIdentity::Org {
            org_id: other_org.id,
        };
        let metadata = store
            .put_secret(org_scope, "PAYMENTS_KEY", SecretValue::new(SENTINEL))
            .await
            .unwrap();
        assert_eq!(metadata.name, "PAYMENTS_KEY");
        assert_eq!(store.list_secrets(org_scope).await.unwrap(), vec![metadata]);
        assert_eq!(store.list_secrets(other_scope).await.unwrap(), Vec::new());

        let production = crate::DeploymentIdentity::Production {
            org_id: Uuid::from_u128(1),
            project_id: project.id,
        };
        let preview = crate::DeploymentIdentity::Preview {
            org_id: Uuid::from_u128(1),
            project_id: project.id,
            attempt_id: Uuid::new_v4(),
        };
        let reference = crate::SecretReference {
            name: "PAYMENTS_KEY".into(),
            scope: crate::SecretScope::Org,
        };
        let resolved = store
            .resolve_for_deployment(&production, std::slice::from_ref(&reference))
            .await
            .unwrap();
        assert_eq!(resolved[0].value, SENTINEL);
        assert!(!format!("{resolved:?}").contains(SENTINEL));
        assert!(store
            .resolve_for_deployment(
                &crate::DeploymentIdentity::Production {
                    org_id: other_org.id,
                    project_id: Uuid::new_v4(),
                },
                &[reference],
            )
            .await
            .is_err());
        assert!(store
            .resolve_for_deployment(
                &production,
                &[crate::SecretReference {
                    name: "PAYMENTS_KEY".into(),
                    scope: crate::SecretScope::Project,
                }],
            )
            .await
            .is_err());

        let stored: Vec<u8> = sqlx::query_scalar(
            "SELECT ciphertext FROM managed_secrets WHERE scope = 'org' AND org_id = $1 AND name = 'PAYMENTS_KEY'",
        )
        .bind(Uuid::from_u128(1))
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert!(!String::from_utf8_lossy(&stored).contains(SENTINEL));
        assert!(!format!("{store:?}").contains(SENTINEL));

        let binding_kind = crate::ServiceKind::Postgres;
        let production_credentials = crate::secret_encryption::encrypt_service_credentials(
            store.secret_encryption_key().unwrap(),
            &production,
            "database",
            binding_kind,
            &SecretValue::new(SENTINEL),
        )
        .unwrap();
        let preview_credentials = crate::secret_encryption::encrypt_service_credentials(
            store.secret_encryption_key().unwrap(),
            &preview,
            "database",
            binding_kind,
            &SecretValue::new(SENTINEL),
        )
        .unwrap();
        for (identity, environment, attempt_id, ciphertext) in [
            (&production, "production", None, production_credentials),
            (
                &preview,
                "preview",
                match &preview {
                    crate::DeploymentIdentity::Preview { attempt_id, .. } => Some(*attempt_id),
                    _ => unreachable!(),
                },
                preview_credentials,
            ),
        ] {
            let binding_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO managed_service_bindings (id, org_id, project_id, environment, attempt_id, name, kind, provision_state, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, 'database', 'postgres', 'ready', now(), now())",
            )
            .bind(binding_id)
            .bind(Uuid::from_u128(1))
            .bind(project.id)
            .bind(environment)
            .bind(attempt_id)
            .execute(store.pool())
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO managed_service_credentials (binding_id, ciphertext, updated_at) VALUES ($1, $2, now())",
            )
            .bind(binding_id)
            .bind(&ciphertext)
            .execute(store.pool())
            .await
            .unwrap();
            assert!(crate::secret_encryption::decrypt_service_credentials(
                store.secret_encryption_key().unwrap(),
                identity,
                "database",
                binding_kind,
                &ciphertext,
            )
            .is_ok());
            let wrong_identity = if environment == "production" {
                &preview
            } else {
                &production
            };
            assert!(crate::secret_encryption::decrypt_service_credentials(
                store.secret_encryption_key().unwrap(),
                wrong_identity,
                "database",
                binding_kind,
                &ciphertext,
            )
            .is_err());
            assert!(!String::from_utf8_lossy(&ciphertext).contains(SENTINEL));
        }

        sqlx::query(
            "UPDATE managed_secrets SET ciphertext = set_byte(ciphertext, octet_length(ciphertext) - 1, get_byte(ciphertext, octet_length(ciphertext) - 1) # 1) WHERE scope = 'org' AND org_id = $1 AND name = 'PAYMENTS_KEY'",
        )
        .bind(Uuid::from_u128(1))
        .execute(store.pool())
        .await
        .unwrap();
        let reference = crate::SecretReference {
            name: "PAYMENTS_KEY".into(),
            scope: crate::SecretScope::Org,
        };
        assert!(store
            .resolve_for_deployment(&production, &[reference])
            .await
            .is_err());
        assert!(store
            .delete_secret(org_scope, "PAYMENTS_KEY")
            .await
            .unwrap());
        assert!(store.list_secrets(org_scope).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn managed_postgres_bindings_reuse_encrypted_credentials_and_delete_cleanly() {
        use crate::ports::Store as _;
        use crate::{DeploymentIdentity, SecretEncryptionKey, SecretValue};

        let (_db, plain_store) = store().await;
        let project = new_project("managed-postgres-binding");
        plain_store.insert_project(project.clone()).await.unwrap();
        let key = SecretEncryptionKey::from_base64(&base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            [8; 32],
        ))
        .unwrap();
        let store = plain_store.with_secret_encryption_key(key);
        let identity = DeploymentIdentity::Production {
            org_id: project.org_id,
            project_id: project.id,
        };
        let first = store
            .prepare_managed_postgres_binding(
                &identity,
                "database",
                Uuid::from_u128(101),
                SecretValue::new("credential-sentinel-1"),
            )
            .await
            .unwrap();
        let retry = store
            .prepare_managed_postgres_binding(
                &identity,
                "database",
                Uuid::from_u128(102),
                SecretValue::new("credential-sentinel-2"),
            )
            .await
            .unwrap();
        assert_eq!(first.id, retry.id);
        assert_eq!(retry.credential.expose(), "credential-sentinel-1");
        store
            .mark_managed_postgres_binding_ready(
                &identity,
                "database",
                "wb_db_00000000000000000000000000000065",
                "127.0.0.1",
                55432,
            )
            .await
            .unwrap();
        let loaded = store
            .get_managed_postgres_binding(&identity, "database")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.credential.expose(), "credential-sentinel-1");
        assert_eq!(
            loaded.resource_id.as_deref(),
            Some("wb_db_00000000000000000000000000000065")
        );
        let ciphertext: Vec<u8> = sqlx::query_scalar(
            "SELECT ciphertext FROM managed_service_credentials WHERE binding_id = $1",
        )
        .bind(first.id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert!(!String::from_utf8_lossy(&ciphertext).contains("credential-sentinel-1"));
        store
            .delete_managed_postgres_binding(&identity, "database")
            .await
            .unwrap();
        assert!(store
            .get_managed_postgres_binding(&identity, "database")
            .await
            .unwrap()
            .is_none());
    }

    async fn store_with_model_budgets(
        budgets: crate::config::ModelBudgetLimits,
    ) -> (TestDatabase, PostgresStore) {
        let (db, mut store) = store().await;
        store.model_budgets = budgets;
        (db, store)
    }

    #[derive(Default)]
    struct FailingDeleteRegistry {
        failures_remaining: Mutex<HashMap<String, usize>>,
    }

    #[async_trait]
    impl crate::ports::Registry for FailingDeleteRegistry {
        fn name(&self) -> &'static str {
            "failing-delete-test"
        }

        async fn push(
            &self,
            _layout: &std::path::Path,
            _image: &crate::OciImageDescriptor,
        ) -> Result<()> {
            Ok(())
        }

        async fn lookup(&self, _repository: &str, _digest: &crate::OciDigest) -> Result<bool> {
            Ok(false)
        }

        async fn delete(
            &self,
            _repository: &str,
            digest: &crate::OciDigest,
            _references: crate::ports::ImageReferences,
        ) -> Result<bool> {
            let mut remaining = self.failures_remaining.lock().unwrap();
            if let Some(count) = remaining.get_mut(digest.as_str()) {
                if *count > 0 {
                    *count -= 1;
                    return Err(Error::Store("injected delete failure".into()));
                }
            }
            // False models an already-absent manifest, as FakeRegistry does.
            Ok(false)
        }
    }

    #[tokio::test]
    async fn project_slugs_are_unique_within_each_org() {
        let (_db, store) = store().await;
        let first = store
            .create_org(Some("Acme"), "owner-sub", "owner")
            .await
            .unwrap();
        let second = store
            .create_org(Some("Beta"), "owner-sub", "owner")
            .await
            .unwrap();
        let now = crate::domain::now();

        for org_id in [first.id, second.id] {
            sqlx::query(
                "INSERT INTO projects
                 (id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at)
                 VALUES ($1, $2, 'notes', 'notes', $3, 'managed', '/apps/acme/notes/', $4, $4)",
            )
            .bind(Uuid::new_v4())
            .bind(org_id)
            .bind(format!("file:///repos/{org_id}.git"))
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        }

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE slug = 'notes'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(count, 2);
    }

    #[tokio::test]
    async fn registry_cleanup_preserves_active_preview_and_last_ten_images() {
        let (_db, store) = store().await;
        let project = new_project("registry-retention");
        store.insert_project(project.clone()).await.unwrap();
        let now = Utc::now();
        for day in 0..12 {
            store
                .record_registry_image(RegistryImageRecord {
                    project_id: project.id,
                    repository: "team/app".into(),
                    digest: crate::OciDigest::parse(format!("sha256:{:064x}", day + 1)).unwrap(),
                    created_at: now - chrono::Duration::days(12 - day),
                    activated_at: Some(now - chrono::Duration::days(day)),
                    preview_expires_at: None,
                    active: false,
                })
                .await
                .unwrap();
        }
        let active = crate::OciDigest::parse(format!("sha256:{}", "e".repeat(64))).unwrap();
        store
            .record_registry_image(RegistryImageRecord {
                project_id: project.id,
                repository: "team/app".into(),
                digest: active.clone(),
                created_at: now,
                activated_at: Some(now),
                preview_expires_at: None,
                active: true,
            })
            .await
            .unwrap();
        let preview = crate::OciDigest::parse(format!("sha256:{}", "f".repeat(64))).unwrap();
        store
            .record_registry_image(RegistryImageRecord {
                project_id: project.id,
                repository: "team/app".into(),
                digest: preview.clone(),
                created_at: now,
                activated_at: None,
                preview_expires_at: Some(now + chrono::Duration::hours(1)),
                active: false,
            })
            .await
            .unwrap();

        let candidates = store.registry_cleanup_candidates(now, 100).await.unwrap();
        assert_eq!(candidates.len(), 3);
        assert!(!candidates
            .iter()
            .any(|(_, digest)| digest == &active || digest == &preview));
        assert!(
            store
                .registry_cleanup_candidates(now, 1)
                .await
                .unwrap()
                .len()
                <= 1
        );
        assert!(store.registry_cleanup_candidates(now, 0).await.is_err());
    }

    #[tokio::test]
    async fn registry_cleanup_protects_recent_incomplete_pushes() {
        let (_db, store) = store().await;
        let project = new_project("registry-grace-period");
        store.insert_project(project.clone()).await.unwrap();
        let now = Utc::now();
        for (id, age) in [
            (1, chrono::Duration::hours(23)),
            (2, chrono::Duration::hours(25)),
        ] {
            store
                .record_registry_image(RegistryImageRecord {
                    project_id: project.id,
                    repository: "team/app".into(),
                    digest: crate::OciDigest::parse(format!("sha256:{id:064x}")).unwrap(),
                    created_at: now - age,
                    activated_at: None,
                    preview_expires_at: None,
                    active: false,
                })
                .await
                .unwrap();
        }

        let candidates = store.registry_cleanup_candidates(now, 100).await.unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].1.as_str(), format!("sha256:{:064x}", 2));
    }

    #[tokio::test]
    async fn repushing_an_old_registry_digest_resets_its_grace_period() {
        let (_db, store) = store().await;
        let project = new_project("registry-repush-grace-period");
        store.insert_project(project.clone()).await.unwrap();
        let now = Utc::now();
        let digest = crate::OciDigest::parse(format!("sha256:{}", "5".repeat(64))).unwrap();
        let record = |created_at| RegistryImageRecord {
            project_id: project.id,
            repository: "team/repush".into(),
            digest: digest.clone(),
            created_at,
            activated_at: None,
            preview_expires_at: None,
            active: false,
        };
        store
            .record_registry_image(record(now - chrono::Duration::days(2)))
            .await
            .unwrap();
        store.record_registry_image(record(now)).await.unwrap();

        assert!(store
            .registry_cleanup_candidates(now, 10)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn registry_cleanup_finalizes_missing_images_and_retries_failed_deletes() {
        let (_db, store) = store().await;
        let project = new_project("registry-cleanup-retry");
        store.insert_project(project.clone()).await.unwrap();
        let now = Utc::now();
        let retry_digest = crate::OciDigest::parse(format!("sha256:{}", "1".repeat(64))).unwrap();
        let missing_digest = crate::OciDigest::parse(format!("sha256:{}", "2".repeat(64))).unwrap();
        for digest in [&retry_digest, &missing_digest] {
            store
                .record_registry_image(RegistryImageRecord {
                    project_id: project.id,
                    repository: "team/retry".into(),
                    digest: digest.clone(),
                    created_at: now - chrono::Duration::days(2),
                    activated_at: None,
                    preview_expires_at: None,
                    active: false,
                })
                .await
                .unwrap();
        }
        let registry = FailingDeleteRegistry::default();
        registry
            .failures_remaining
            .lock()
            .unwrap()
            .insert(retry_digest.as_str().to_string(), 1);

        assert_eq!(
            cleanup_registry_images(&store, &registry, now, 10)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store.registry_cleanup_candidates(now, 10).await.unwrap(),
            Vec::new()
        );
        let retry_at = now + chrono::Duration::minutes(6);
        assert_eq!(
            cleanup_registry_images(&store, &registry, retry_at, 10)
                .await
                .unwrap(),
            1
        );
        assert!(store
            .registry_cleanup_candidates(retry_at, 10)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn permanently_failing_registry_image_does_not_block_cleanup_pass() {
        let (_db, store) = store().await;
        let project = new_project("registry-cleanup-permanent-failure");
        store.insert_project(project.clone()).await.unwrap();
        let now = Utc::now();
        let failing_digest = crate::OciDigest::parse(format!("sha256:{}", "3".repeat(64))).unwrap();
        let missing_digest = crate::OciDigest::parse(format!("sha256:{}", "4".repeat(64))).unwrap();
        for digest in [&failing_digest, &missing_digest] {
            store
                .record_registry_image(RegistryImageRecord {
                    project_id: project.id,
                    repository: "team/permanent".into(),
                    digest: digest.clone(),
                    created_at: now - chrono::Duration::days(2),
                    activated_at: None,
                    preview_expires_at: None,
                    active: false,
                })
                .await
                .unwrap();
        }
        let registry = FailingDeleteRegistry::default();
        registry
            .failures_remaining
            .lock()
            .unwrap()
            .insert(failing_digest.as_str().to_string(), usize::MAX);

        assert_eq!(
            cleanup_registry_images(&store, &registry, now, 10)
                .await
                .unwrap(),
            1
        );
        let candidates = store
            .registry_cleanup_candidates(now + chrono::Duration::minutes(6), 10)
            .await
            .unwrap();
        assert_eq!(candidates, vec![("team/permanent".into(), failing_digest)]);
    }

    #[tokio::test]
    async fn registry_cleanup_protects_shared_digest_when_any_project_uses_it() {
        let (_db, store) = store().await;
        let active_project = new_project("registry-shared-active");
        let expired_project = new_project("registry-shared-expired");
        store.insert_project(active_project.clone()).await.unwrap();
        store.insert_project(expired_project.clone()).await.unwrap();
        let now = Utc::now();
        let digest = crate::OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap();
        for (project_id, active, expiry) in [
            (active_project.id, true, None),
            (
                expired_project.id,
                false,
                Some(now - chrono::Duration::hours(1)),
            ),
        ] {
            store
                .record_registry_image(RegistryImageRecord {
                    project_id,
                    repository: "team/app".into(),
                    digest: digest.clone(),
                    created_at: now - chrono::Duration::days(2),
                    activated_at: None,
                    preview_expires_at: expiry,
                    active,
                })
                .await
                .unwrap();
        }

        assert!(store
            .registry_cleanup_candidates(now, 100)
            .await
            .unwrap()
            .iter()
            .all(|(_, candidate)| candidate != &digest));
    }

    #[tokio::test]
    async fn registry_cleanup_claim_refuses_a_repush_until_deletion_finishes() {
        let (_db, store) = store().await;
        let project = new_project("registry-delete-race");
        store.insert_project(project.clone()).await.unwrap();
        let now = Utc::now();
        let digest = crate::OciDigest::parse(format!("sha256:{}", "b".repeat(64))).unwrap();
        store
            .record_registry_image(RegistryImageRecord {
                project_id: project.id,
                repository: "team/app".into(),
                digest: digest.clone(),
                created_at: now - chrono::Duration::days(2),
                activated_at: None,
                preview_expires_at: None,
                active: false,
            })
            .await
            .unwrap();

        assert!(store
            .claim_registry_image_for_cleanup(now, "team/app", &digest)
            .await
            .unwrap());
        assert!(store
            .record_registry_image(RegistryImageRecord {
                project_id: project.id,
                repository: "team/app".into(),
                digest: digest.clone(),
                created_at: now,
                activated_at: Some(now),
                preview_expires_at: None,
                active: true,
            })
            .await
            .is_err());
        assert!(store
            .forget_registry_image(now, "team/app", &digest)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn customer_sheets_keep_project_scope_snapshot_links_and_limits() {
        let (_db, store) = store().await;
        let project = new_project("customer-one");
        let other = new_project("customer-two");
        store.insert_project(project.clone()).await.unwrap();
        store.insert_project(other.clone()).await.unwrap();
        let now = crate::domain::now();
        let contact = CustomerContact {
            id: Uuid::new_v4(),
            project_id: project.id,
            label: Some("Acme".into()),
            language_tag: "de".into(),
            created_at: now,
            updated_at: now,
        };
        store
            .create_customer_contact(contact.clone())
            .await
            .unwrap();
        assert!(store
            .get_customer_contact(other.id, contact.id)
            .await
            .unwrap()
            .is_none());

        let stage_id: Uuid = sqlx::query_scalar(
            "SELECT id FROM board_stages WHERE project_id=$1 ORDER BY position LIMIT 1",
        )
        .bind(project.id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let decision_id = Uuid::new_v4();
        sqlx::query("INSERT INTO work_items (id,project_id,board_stage_id,title,kind,position,decision_kind,question,options,blocking,audience,answer_state,dedupe_key,created_at,updated_at) VALUES ($1,$2,$3,'Question','decision',0,'customer-question','Source question','[]','informational','customer','open','question',now(),now())")
            .bind(decision_id)
            .bind(project.id)
            .bind(stage_id)
            .execute(&store.pool)
            .await
            .unwrap();

        let sheet = CustomerSheet {
            id: Uuid::new_v4(),
            project_id: project.id,
            contact_id: contact.id,
            language_tag: contact.language_tag.clone(),
            decisions: vec![CustomerSheetDecision {
                decision_id,
                question: "Captured question".into(),
                options: vec![crate::domain::DecisionOption {
                    value: "yes".into(),
                    label: "Yes".into(),
                }],
                default_applied: None,
                answer_state: Some("open".into()),
            }],
            intake_profile_id: None,
            created_at: now,
            expires_at: now + chrono::Duration::days(7),
            link_status: CustomerSheetLinkStatus::Unissued,
        };
        store.create_customer_sheet(sheet.clone()).await.unwrap();
        assert!(store
            .get_customer_sheet(other.id, sheet.id)
            .await
            .unwrap()
            .is_none());
        assert!(!store
            .revoke_customer_sheet_link(other.id, sheet.id, now)
            .await
            .unwrap());
        assert!(matches!(
            store
                .issue_customer_sheet_link(
                    other.id,
                    sheet.id,
                    "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                    sheet.expires_at,
                    now
                )
                .await,
            Err(Error::WorkItemNotFound(_))
        ));
        sqlx::query("UPDATE work_items SET question='Changed source' WHERE id=$1")
            .bind(decision_id)
            .execute(&store.pool)
            .await
            .unwrap();
        let digest = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        store
            .issue_customer_sheet_link(project.id, sheet.id, digest, sheet.expires_at, now)
            .await
            .unwrap();
        assert_eq!(
            store
                .get_customer_sheet(project.id, sheet.id)
                .await
                .unwrap()
                .unwrap()
                .decisions[0]
                .question,
            "Source question"
        );
        let unrelated_decision = Uuid::new_v4();
        sqlx::query("INSERT INTO work_items (id,project_id,board_stage_id,title,kind,position,decision_kind,question,options,blocking,audience,answer_state,dedupe_key,created_at,updated_at) VALUES ($1,$2,$3,'Unlisted','decision',1,'customer-question','Unlisted','[]','informational','customer','open','unlisted',now(),now())")
            .bind(unrelated_decision).bind(project.id).bind(stage_id)
            .execute(&store.pool).await.unwrap();
        assert!(matches!(
            store
                .answer_customer_decision(digest, unrelated_decision, "no")
                .await,
            Err(Error::WorkItemNotFound(_))
        ));
        sqlx::query("UPDATE work_items SET audience='member' WHERE id=$1")
            .bind(decision_id)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store
                .answer_customer_decision(digest, decision_id, "no")
                .await,
            Err(Error::Forbidden(_))
        ));
        sqlx::query("UPDATE work_items SET audience='customer' WHERE id=$1")
            .bind(decision_id)
            .execute(&store.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE customer_sheet_links SET expires_at=$2 WHERE digest=$1")
            .bind(digest)
            .bind(now - chrono::Duration::seconds(1))
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store
                .answer_customer_decision(digest, decision_id, "no")
                .await,
            Err(Error::WorkItemNotFound(_))
        ));
        sqlx::query("UPDATE customer_sheet_links SET expires_at=$2 WHERE digest=$1")
            .bind(digest)
            .bind(sheet.expires_at)
            .execute(&store.pool)
            .await
            .unwrap();
        store
            .revoke_customer_sheet_link(project.id, sheet.id, now)
            .await
            .unwrap();
        assert!(matches!(
            store
                .answer_customer_decision(digest, decision_id, "no")
                .await,
            Err(Error::WorkItemNotFound(_))
        ));
        let digest = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        store
            .issue_customer_sheet_link(project.id, sheet.id, digest, sheet.expires_at, now)
            .await
            .unwrap();
        sqlx::query("UPDATE projects SET deleted_at=$2 WHERE id=$1")
            .bind(project.id)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store
                .answer_customer_decision(digest, decision_id, "no")
                .await,
            Err(Error::WorkItemNotFound(_))
        ));
        sqlx::query("UPDATE projects SET deleted_at=NULL WHERE id=$1")
            .bind(project.id)
            .execute(&store.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE orgs SET deleted_at=$2 WHERE id=$1")
            .bind(project.org_id)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store
                .answer_customer_decision(digest, decision_id, "no")
                .await,
            Err(Error::WorkItemNotFound(_))
        ));
        sqlx::query("UPDATE orgs SET deleted_at=NULL WHERE id=$1")
            .bind(project.org_id)
            .execute(&store.pool)
            .await
            .unwrap();
        let answer = store
            .answer_customer_decision(digest, decision_id, "yes")
            .await
            .unwrap();
        assert_eq!(
            answer.event.actor_context.as_ref().unwrap().contact_id,
            contact.id
        );
        assert_eq!(
            answer.event.actor_context.as_ref().unwrap().sheet_id,
            sheet.id
        );
        assert!(matches!(
            store
                .answer_customer_decision(digest, decision_id, "again")
                .await,
            Err(Error::Conflict(_))
        ));
        let event_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM decision_answer_events WHERE decision_id=$1")
                .bind(decision_id)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(event_count, 1);
        sqlx::query("INSERT INTO memberships (org_id,subject,username,role,created_at) VALUES ($1,'customer-history-member','member','member',$2)")
            .bind(project.org_id).bind(now).execute(&store.pool).await.unwrap();
        sqlx::query("UPDATE work_items SET answer_state='open',answer=NULL,answered_by=NULL,answered_at=NULL,audience='member' WHERE id=$1")
            .bind(decision_id).execute(&store.pool).await.unwrap();
        store
            .answer_decision(
                project.org_id,
                "customer-history-member",
                decision_id,
                &crate::domain::DecisionAnswerCommand::no_action("member answer"),
                now,
            )
            .await
            .unwrap();
        let history = store
            .decision_history(project.org_id, "customer-history-member", decision_id)
            .await
            .unwrap();
        assert_eq!(history.events.len(), 2);
        assert!(history.events[0].actor_context.is_some());
        assert!(history.events[1].actor_context.is_none());
        for _ in 0..58 {
            assert!(matches!(
                store.customer_sheet_for_link(digest, now).await.unwrap(),
                CustomerSheetLinkLookup::Found(_)
            ));
        }
        assert!(matches!(
            store.customer_sheet_for_link(digest, now).await.unwrap(),
            CustomerSheetLinkLookup::RateLimited { retry_after } if (1..=3600).contains(&retry_after)
        ));
        assert!(matches!(
            store
                .customer_sheet_for_link(digest, sheet.expires_at)
                .await
                .unwrap(),
            CustomerSheetLinkLookup::NotFound
        ));
        let revoked_digest = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        store
            .issue_customer_sheet_link(project.id, sheet.id, revoked_digest, sheet.expires_at, now)
            .await
            .unwrap();
        store
            .revoke_customer_sheet_link(project.id, sheet.id, now)
            .await
            .unwrap();
        assert!(matches!(
            store
                .customer_sheet_for_link(revoked_digest, now + chrono::Duration::seconds(1))
                .await
                .unwrap(),
            CustomerSheetLinkLookup::NotFound
        ));
        let soft_deleted_digest =
            "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
        store
            .issue_customer_sheet_link(
                project.id,
                sheet.id,
                soft_deleted_digest,
                sheet.expires_at,
                now,
            )
            .await
            .unwrap();
        sqlx::query("UPDATE projects SET deleted_at=$2 WHERE id=$1")
            .bind(project.id)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store
                .customer_sheet_for_link(soft_deleted_digest, now)
                .await
                .unwrap(),
            CustomerSheetLinkLookup::NotFound
        ));
        sqlx::query("UPDATE projects SET deleted_at=NULL WHERE id=$1")
            .bind(project.id)
            .execute(&store.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE orgs SET deleted_at=$2 WHERE id=$1")
            .bind(project.org_id)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store
                .customer_sheet_for_link(soft_deleted_digest, now)
                .await
                .unwrap(),
            CustomerSheetLinkLookup::NotFound
        ));
    }

    #[tokio::test]
    async fn customer_intake_retains_summary_and_deduplicates_open_gaps() {
        let (_db, store) = store().await;
        let project = new_project("customer-intake");
        store.insert_project(project.clone()).await.unwrap();
        let stage_id: Uuid = sqlx::query_scalar(
            "SELECT id FROM board_stages WHERE project_id=$1 ORDER BY position LIMIT 1",
        )
        .bind(project.id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let profile = CustomerIntakeProfile {
            id: Uuid::new_v4(),
            project_id: project.id,
            required_fields: vec![" Email ".into(), "name".into()],
            updated_at: crate::domain::now(),
        };
        store
            .put_customer_intake_profile(profile.clone())
            .await
            .unwrap();
        assert_eq!(
            store
                .get_customer_intake_profile(project.id)
                .await
                .unwrap()
                .unwrap()
                .required_fields,
            vec!["email", "name"]
        );
        assert!(matches!(
            store
                .put_customer_intake_profile(CustomerIntakeProfile {
                    required_fields: Vec::new(),
                    ..profile.clone()
                })
                .await,
            Err(Error::InvalidRequest(_))
        ));
        let other = new_project("other-profile");
        store.insert_project(other.clone()).await.unwrap();
        let other_contact = CustomerContact {
            id: Uuid::new_v4(),
            project_id: other.id,
            label: None,
            language_tag: "en".into(),
            created_at: crate::domain::now(),
            updated_at: crate::domain::now(),
        };
        store
            .create_customer_contact(other_contact.clone())
            .await
            .unwrap();
        let other_stage: Uuid = sqlx::query_scalar(
            "SELECT id FROM board_stages WHERE project_id=$1 ORDER BY position LIMIT 1",
        )
        .bind(other.id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let other_decision = Uuid::new_v4();
        sqlx::query("INSERT INTO work_items (id,project_id,board_stage_id,title,kind,position,decision_kind,question,options,blocking,audience,answer_state,dedupe_key,created_at,updated_at) VALUES ($1,$2,$3,'Question','decision',0,'customer-question','Question','[]','informational','customer','open','foreign-question',now(),now())")
            .bind(other_decision)
            .bind(other.id)
            .bind(other_stage)
            .execute(&store.pool)
            .await
            .unwrap();
        let foreign_profile_sheet = CustomerSheet {
            id: Uuid::new_v4(),
            project_id: other.id,
            contact_id: other_contact.id,
            language_tag: "en".into(),
            decisions: vec![CustomerSheetDecision {
                decision_id: other_decision,
                question: "q".into(),
                options: Vec::new(),
                default_applied: None,
                answer_state: Some("open".into()),
            }],
            intake_profile_id: Some(profile.id),
            created_at: crate::domain::now(),
            expires_at: crate::domain::now() + chrono::Duration::days(7),
            link_status: CustomerSheetLinkStatus::Unissued,
        };
        assert!(store
            .create_customer_sheet(foreign_profile_sheet)
            .await
            .is_err());
        assert!(store
            .get_customer_intake_summary(project.id, Uuid::new_v4())
            .await
            .unwrap()
            .is_none());
        let summary = CustomerIntakeSubmission {
            id: Uuid::new_v4(),
            project_id: project.id,
            sheet_id: None,
            profile_id: profile.id,
            submitted_at: crate::domain::now(),
            content_digest: "sha256:digest".into(),
            header: vec!["email".into()],
            row_count: 3,
        };
        let gaps = [CustomerDataGapDraft {
            field: "name".into(),
            question: "Please provide name".into(),
        }];
        let first = store
            .file_customer_intake(&summary, stage_id, &gaps)
            .await
            .unwrap();
        assert!(store
            .get_customer_intake_summary(other.id, first.submission.id)
            .await
            .unwrap()
            .is_none());
        let duplicate = CustomerIntakeSubmission {
            id: Uuid::new_v4(),
            ..summary.clone()
        };
        let second = store
            .file_customer_intake(&duplicate, stage_id, &gaps)
            .await
            .unwrap();
        assert_eq!(first.gaps, second.gaps);
        assert_eq!(
            store
                .get_customer_intake_summary(project.id, first.submission.id)
                .await
                .unwrap()
                .unwrap()
                .submission
                .content_digest,
            "sha256:digest"
        );
        let file_columns: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM information_schema.columns WHERE table_name='customer_intake_summaries' AND column_name IN ('body', 'file_bytes')",
        ).fetch_one(&store.pool).await.unwrap();
        assert_eq!(file_columns, 0);
    }

    fn new_project(slug: &str) -> Project {
        let mut project = Project::new(slug, slug, format!("file:///repos/{slug}.git"));
        project.org_id = Uuid::from_u128(1);
        project.url = crate::domain::org_app_url("test", slug);
        project
    }

    fn deployment() -> Deployment {
        Deployment {
            url: "/apps/projects/notes/".into(),
            target: "/data/deployments/project/attempt".into(),
            adapter: "local".into(),
            candidate: None,
        }
    }

    #[tokio::test]
    async fn usage_recording_is_idempotent_and_reservation_reconciliation_is_atomic() {
        let limits = crate::config::ModelBudgetLimits::new(Some(100), None, None).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let project = new_project("usage-ledger");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = store
            .insert_attempt_with_revision(Attempt::new(&project, "meter this"), "test")
            .await
            .unwrap();
        assert!(store.reserve_model_tokens(attempt.id, 40).await.unwrap());
        assert!(!store.reserve_model_tokens(attempt.id, 61).await.unwrap());
        let usage = crate::domain::ModelUsage {
            request_id: "provider-response-1".into(),
            estimated: false,
            org_id: project.org_id,
            project_id: project.id,
            attempt_id: attempt.id,
            provider: "fake".into(),
            model: "fake-model".into(),
            input_tokens: 7,
            output_tokens: 11,
            month: crate::domain::model_usage_month(attempt.created_at),
            recorded_at: attempt.created_at,
        };
        assert!(store.record_model_usage(usage.clone()).await.unwrap());
        assert!(store.release_model_tokens(attempt.id, 40).await.unwrap());
        assert!(!store.record_model_usage(usage).await.unwrap());
        let conflicting = crate::domain::ModelUsage {
            request_id: "provider-response-1".into(),
            estimated: false,
            org_id: project.org_id,
            project_id: project.id,
            attempt_id: attempt.id,
            provider: "fake".into(),
            model: "fake-model".into(),
            input_tokens: 7,
            output_tokens: 12,
            month: crate::domain::model_usage_month(attempt.created_at),
            recorded_at: attempt.created_at,
        };
        assert!(matches!(
            store.record_model_usage(conflicting.clone()).await,
            Err(Error::Conflict(_))
        ));
        let totals = store
            .model_usage_totals(
                project.org_id,
                Some(project.id),
                crate::domain::model_usage_month(attempt.created_at),
            )
            .await
            .unwrap();
        assert_eq!(totals.usage_tokens, 18);
        assert_eq!(totals.reserved_tokens, 82);

        let reconciled = store
            .reconcile_model_reservation(attempt.id, attempt.updated_at)
            .await
            .unwrap();
        let reconciled = reconciled.unwrap();
        assert_eq!(reconciled.used_tokens, 18);
        assert_eq!(reconciled.remaining_tokens, 0);
        assert!(reconciled.released_at.is_some());
        assert!(!store
            .release_model_reservation(attempt.id, attempt.updated_at)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn releasing_a_queued_attempt_reservation_is_idempotent() {
        let limits = crate::config::ModelBudgetLimits::new(Some(100), None, None).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let project = new_project("usage-release");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = store
            .insert_attempt_with_revision(Attempt::new(&project, "release this"), "test")
            .await
            .unwrap();
        assert!(store
            .release_model_reservation(attempt.id, attempt.updated_at)
            .await
            .unwrap());
        assert!(!store
            .release_model_reservation(attempt.id, attempt.updated_at)
            .await
            .unwrap());
        let reservation = store
            .get_model_reservation(attempt.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.remaining_tokens, 0);
        assert_eq!(reservation.used_tokens, 0);
        let usage = crate::domain::ModelUsage {
            request_id: "late-usage-after-release".into(),
            estimated: false,
            org_id: project.org_id,
            project_id: project.id,
            attempt_id: attempt.id,
            provider: "fake".into(),
            model: "fake-model".into(),
            input_tokens: 3,
            output_tokens: 2,
            month: crate::domain::model_usage_month(attempt.created_at),
            recorded_at: attempt.created_at,
        };
        assert!(store.record_model_usage(usage).await.unwrap());
        let reservation = store
            .get_model_reservation(attempt.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.used_tokens, 5);
        assert_eq!(reservation.remaining_tokens, 0);
    }

    #[tokio::test]
    async fn terminal_release_closes_a_fully_inflight_reservation() {
        let limits = crate::config::ModelBudgetLimits::new(Some(100), None, None).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let project = new_project("usage-inflight-terminal");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = store
            .insert_attempt_with_revision(Attempt::new(&project, "release in flight"), "test")
            .await
            .unwrap();
        assert!(store.reserve_model_tokens(attempt.id, 100).await.unwrap());
        let reservation = store
            .get_model_reservation(attempt.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.remaining_tokens, 0);
        assert_eq!(reservation.inflight_tokens, 100);

        let mut attempt = attempt;
        attempt.stage = Stage::Failed;
        store.update_attempt(attempt.clone()).await.unwrap();
        let terminal = store
            .get_model_reservation(attempt.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(terminal.inflight_tokens, 0);
        assert!(terminal.released_at.is_some());
        assert!(!store
            .release_model_reservation(attempt.id, attempt.updated_at)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn gateway_authorization_binds_claims_to_generating_attempt_scope() {
        let (_db, store) = store().await;
        let project = new_project("gateway-authorize");
        store.insert_project(project.clone()).await.unwrap();
        let mut attempt = store
            .insert_attempt_with_revision(Attempt::new(&project, "authorize this"), "test")
            .await
            .unwrap();
        attempt.stage = Stage::Generating;
        store.update_attempt(attempt.clone()).await.unwrap();
        let scope = crate::AttemptScope {
            attempt_id: attempt.id,
            project_id: project.id,
            org_id: project.org_id,
        };
        let verifier = crate::HmacAttemptCredentialVerifier::new(vec![9; 32]).unwrap();
        let now = 1_000;
        let valid = verifier
            .issue(crate::AttemptCredentialClaims::new(scope, now + 60), now)
            .unwrap();
        assert_eq!(
            verifier
                .authorize(&valid, now, &store)
                .await
                .unwrap()
                .scope(),
            scope
        );
        let missing_attempt = crate::AttemptScope {
            attempt_id: Uuid::from_u128(79),
            ..scope
        };
        let token = verifier
            .issue(
                crate::AttemptCredentialClaims::new(missing_attempt, now + 60),
                now,
            )
            .unwrap();
        assert!(verifier.authorize(&token, now, &store).await.is_err());

        for invalid_scope in [
            crate::AttemptScope {
                project_id: Uuid::from_u128(77),
                ..scope
            },
            crate::AttemptScope {
                org_id: Uuid::from_u128(78),
                ..scope
            },
        ] {
            let token = verifier
                .issue(
                    crate::AttemptCredentialClaims::new(invalid_scope, now + 60),
                    now,
                )
                .unwrap();
            assert!(verifier.authorize(&token, now, &store).await.is_err());
        }

        attempt.stage = Stage::Building;
        store.update_attempt(attempt).await.unwrap();
        assert!(verifier.authorize(&valid, now, &store).await.is_err());
    }

    #[tokio::test]
    async fn concurrent_model_token_reservations_cannot_oversubscribe() {
        let limits = crate::config::ModelBudgetLimits::new(Some(100), None, None).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let project = new_project("usage-concurrent-reserve");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = store
            .insert_attempt_with_revision(Attempt::new(&project, "reserve concurrently"), "test")
            .await
            .unwrap();
        let (first, second) = tokio::join!(
            store.reserve_model_tokens(attempt.id, 60),
            store.reserve_model_tokens(attempt.id, 60),
        );
        let accepted = [first.unwrap(), second.unwrap()]
            .into_iter()
            .filter(|reserved| *reserved)
            .count();
        assert_eq!(accepted, 1);
        let reservation = store
            .get_model_reservation(attempt.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.inflight_tokens, 60);
        assert_eq!(reservation.remaining_tokens, 40);
    }

    #[tokio::test]
    async fn soft_deleting_project_releases_queued_reservations() {
        let limits = crate::config::ModelBudgetLimits::new(Some(100), None, None).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let project = new_project("usage-delete");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = store
            .insert_attempt_with_revision(Attempt::new(&project, "queued"), "test")
            .await
            .unwrap();
        assert!(store
            .soft_delete_project(project.id, crate::domain::now())
            .await
            .unwrap());
        let reservation = store
            .get_model_reservation(attempt.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.remaining_tokens, 0);
        assert!(reservation.released_at.is_some());
    }

    #[tokio::test]
    async fn terminal_attempt_writers_release_reservations() {
        let limits = crate::config::ModelBudgetLimits::new(Some(100), None, None).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let first = new_project("usage-update-release");
        let second = new_project("usage-recovery-release");
        store.insert_project(first.clone()).await.unwrap();
        store.insert_project(second.clone()).await.unwrap();
        let mut completed = store
            .insert_attempt_with_revision(Attempt::new(&first, "complete"), "test")
            .await
            .unwrap();
        completed.stage = Stage::Failed;
        store.update_attempt(completed.clone()).await.unwrap();
        let mut running = Attempt::new(&second, "recover");
        running.stage = Stage::Generating;
        let running = store
            .insert_attempt_with_revision(running, "test")
            .await
            .unwrap();
        store.fail_running_attempts("restart").await.unwrap();
        for id in [completed.id, running.id] {
            let reservation = store.get_model_reservation(id).await.unwrap().unwrap();
            assert_eq!(reservation.remaining_tokens, 0);
            assert!(reservation.released_at.is_some());
        }
    }

    #[tokio::test]
    async fn concurrent_attempts_reserve_only_the_remaining_org_budget() {
        let limits =
            crate::config::ModelBudgetLimits::new(Some(100), Some(100), Some(250)).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let mut projects = Vec::new();
        for index in 0..10 {
            let project = new_project(&format!("usage-race-{index}"));
            store.insert_project(project.clone()).await.unwrap();
            projects.push(project);
        }
        let barrier = Arc::new(tokio::sync::Barrier::new(projects.len()));
        let store = Arc::new(store);
        let mut tasks = Vec::new();
        for project in &projects {
            let project = project.clone();
            let store = Arc::clone(&store);
            let barrier = Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                store
                    .insert_attempt_with_revision(Attempt::new(&project, "race"), "test")
                    .await
            }));
        }
        let mut admitted = 0;
        for task in tasks {
            if task.await.unwrap().is_ok() {
                admitted += 1;
            }
        }
        assert_eq!(admitted, 2);
        assert_eq!(store.counts().await.unwrap().attempts, 2);
        let totals = store
            .model_usage_totals(
                projects[0].org_id,
                None,
                crate::domain::model_usage_month(projects[0].created_at),
            )
            .await
            .unwrap();
        assert_eq!(totals.reserved_tokens, 200);
    }

    #[tokio::test]
    async fn provider_overrun_is_recorded_and_reported() {
        let limits = crate::config::ModelBudgetLimits::new(Some(20), Some(20), Some(20)).unwrap();
        let (_db, store) = store_with_model_budgets(limits).await;
        let project = new_project("usage-rollback");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = store
            .insert_attempt_with_revision(Attempt::new(&project, "meter this"), "test")
            .await
            .unwrap();
        let usage = crate::domain::ModelUsage {
            request_id: "too-many-tokens".into(),
            estimated: false,
            org_id: project.org_id,
            project_id: project.id,
            attempt_id: attempt.id,
            provider: "fake".into(),
            model: "fake-model".into(),
            input_tokens: 15,
            output_tokens: 6,
            month: crate::domain::model_usage_month(attempt.created_at),
            recorded_at: attempt.created_at + chrono::Duration::days(40),
        };
        assert!(store.record_model_usage(usage).await.unwrap());
        let totals = store
            .model_usage_totals(
                project.org_id,
                Some(project.id),
                crate::domain::model_usage_month(attempt.created_at),
            )
            .await
            .unwrap();
        assert_eq!(totals.usage_tokens, 21);
        assert_eq!(totals.reserved_tokens, 0);
        let reservation = store
            .get_model_reservation(attempt.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.used_tokens, 21);
        assert_eq!(reservation.remaining_tokens, 0);
        assert_eq!(reservation.overrun_tokens, 1);
        let reconciled = store
            .reconcile_model_reservation(attempt.id, attempt.updated_at)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reconciled.used_tokens, 21);
        assert_eq!(reconciled.overrun_tokens, 1);
    }

    #[tokio::test]
    async fn workflow_policy_defaults_to_disabled_and_unlocked() {
        let (_db, store) = store().await;
        let policy = store
            .get_workflow_policy(Uuid::from_u128(1))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(policy.org_id, Uuid::from_u128(1));
        for gate in [
            policy.spec,
            policy.preview,
            policy.operator_review,
            policy.promote,
        ] {
            assert!(!gate.enabled);
            assert!(!gate.locked);
        }
    }

    #[tokio::test]
    async fn workflow_settings_inherit_overrides_and_respect_org_locks() {
        let (_db, store) = store().await;
        let project = new_project("gates");
        store.insert_project(project.clone()).await.unwrap();
        let defaults = store
            .get_project_workflow_overrides(project.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(defaults.spec, None);
        assert_eq!(defaults.preview, None);

        store
            .patch_project_workflow_overrides(
                project.id,
                crate::domain::ProjectWorkflowGatePatch {
                    spec: Some(Some(true)),
                    preview: Some(Some(false)),
                    promote: Some(Some(false)),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let mut policy = store
            .get_workflow_policy(project.org_id)
            .await
            .unwrap()
            .unwrap();
        policy.preview = crate::domain::GateSetting {
            enabled: true,
            locked: false,
        };
        policy.promote = crate::domain::GateSetting {
            enabled: true,
            locked: true,
        };
        store
            .patch_workflow_policy(
                project.org_id,
                "owner-sub",
                crate::domain::WorkflowPolicyPatch {
                    preview: Some(policy.preview),
                    promote: Some(policy.promote),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let effective = store
            .get_workflow_settings(project.id)
            .await
            .unwrap()
            .unwrap();
        assert!(effective.spec.enabled);
        assert!(effective.preview.org_enabled);
        assert!(!effective.preview.enabled);
        assert_eq!(effective.operator_review.project_override, None);
        assert!(!effective.operator_review.enabled);
        assert!(effective.promote.locked);
        assert!(effective.promote.enabled);
        assert_eq!(effective.promote.project_override, Some(false));
        assert!(matches!(
            store
                .patch_project_workflow_overrides(
                    project.id,
                    crate::domain::ProjectWorkflowGatePatch {
                        promote: Some(None),
                        ..Default::default()
                    }
                )
                .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn project_gate_patch_preserves_a_concurrent_change_to_another_locked_gate() {
        let (_db, store) = store().await;
        let project = new_project("gate-patch-race");
        store.insert_project(project.clone()).await.unwrap();
        store
            .patch_workflow_policy(
                project.org_id,
                "owner-sub",
                crate::domain::WorkflowPolicyPatch {
                    spec: Some(crate::domain::GateSetting {
                        enabled: false,
                        locked: true,
                    }),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let stale = store
            .get_project_workflow_overrides(project.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stale.spec, None);

        sqlx::query("UPDATE projects SET gate_spec_override=true WHERE id=$1")
            .bind(project.id)
            .execute(&store.pool)
            .await
            .unwrap();

        store
            .patch_project_workflow_overrides(
                project.id,
                crate::domain::ProjectWorkflowGatePatch {
                    preview: Some(Some(true)),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let current = store
            .get_project_workflow_overrides(project.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.spec, Some(true));
        assert_eq!(current.preview, Some(true));
    }

    #[tokio::test]
    async fn waiting_attempt_persists_checkpoint_and_reserves_project() {
        let (_db, store) = store().await;
        let waiting_project = new_project("waiting");
        let other_project = new_project("other-gate");
        store.insert_project(waiting_project.clone()).await.unwrap();
        store.insert_project(other_project.clone()).await.unwrap();
        let stage = board_stage(&store, &waiting_project, "Gate review").await;
        let item = work_item(&store, &waiting_project, stage, "Review me").await;

        let mut waiting = Attempt::new(&waiting_project, "spec then wait");
        waiting.stage = Stage::AwaitingPreview;
        waiting.work_item_id = Some(item);
        waiting.origin_stage_id = Some(stage);
        waiting.gate_checkpoint = Some(crate::domain::GateCheckpoint {
            resume_stage: Stage::AwaitingPromote,
            deployment: Some(deployment()),
            spec_snapshot: None,
        });
        store.insert_attempt(waiting.clone()).await.unwrap();
        let queued = Attempt::new(&waiting_project, "must wait behind review");
        let other = Attempt::new(&other_project, "other project can proceed");
        store.insert_attempt(queued.clone()).await.unwrap();
        store.insert_attempt(other.clone()).await.unwrap();

        let reconnected = PostgresStore::connect(_db.url()).await.unwrap();
        let restored = reconnected.get_attempt(waiting.id).await.unwrap().unwrap();
        assert_eq!(restored.stage, Stage::AwaitingPreview);
        assert_eq!(restored.gate_decision_id, None);
        assert_eq!(restored.gate_checkpoint, waiting.gate_checkpoint);
        assert_eq!(
            reconnected.active_attempt(item).await.unwrap().unwrap().id,
            waiting.id
        );
        assert_eq!(
            reconnected.claim_next_attempt().await.unwrap().unwrap().id,
            other.id
        );
        assert_eq!(
            reconnected
                .get_attempt(queued.id)
                .await
                .unwrap()
                .unwrap()
                .stage,
            Stage::Queued
        );
    }

    /// Inserts a board stage directly; the board store belongs to another
    /// change and these tables only need to prove their constraints.
    async fn board_stage(store: &PostgresStore, project: &Project, name: &str) -> Uuid {
        let id = Uuid::new_v4();
        let now = crate::domain::now();
        sqlx::query(
            "INSERT INTO board_stages (id, project_id, name, position, created_at, updated_at)
             VALUES ($1, $2, $3, 0, $4, $4)",
        )
        .bind(id)
        .bind(project.id)
        .bind(name)
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();
        id
    }

    async fn work_item(store: &PostgresStore, project: &Project, stage: Uuid, title: &str) -> Uuid {
        let id = Uuid::new_v4();
        let now = crate::domain::now();
        sqlx::query(
            "INSERT INTO work_items (id, project_id, board_stage_id, title, position, created_at, updated_at)
             VALUES ($1, $2, $3, $4, 0, $5, $5)",
        )
        .bind(id)
        .bind(project.id)
        .bind(stage)
        .bind(title)
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();
        id
    }

    #[tokio::test]
    async fn projects_round_trip_origin_and_reject_duplicate_repository_urls() {
        let (_db, store) = store().await;
        let mut attached =
            Project::attached("workbench", "Workbench", "file:///repos/workbench.git");
        attached.org_id = Uuid::from_u128(1);
        store.insert_project(attached.clone()).await.unwrap();

        let loaded = store
            .get_project_by_repository_url("file:///repos/workbench.git")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.id, attached.id);
        assert_eq!(loaded.repository_origin, RepositoryOrigin::Attached);

        let mut duplicate = Project::new("other", "Other", "file:///repos/workbench.git");
        duplicate.org_id = Uuid::from_u128(1);
        let err = store.insert_project(duplicate).await.unwrap_err();
        assert!(matches!(err, Error::Store(_)), "{err:?}");

        store
            .soft_delete_project(attached.id, crate::domain::now())
            .await
            .unwrap();
        assert!(store
            .get_project_by_repository_url("file:///repos/workbench.git")
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn workspaces_round_trip_and_allow_one_open_per_thread() {
        let (_db, store) = store().await;
        let project = new_project("workbench");
        store.insert_project(project.clone()).await.unwrap();
        let thread = ConversationStore::create_thread(&store, "Work", Some(project.id))
            .await
            .unwrap();

        let workspace = CodeWorkspace::open(thread.id, project.id, "base-sha");
        store.insert_workspace(workspace.clone()).await.unwrap();
        let loaded = store.get_workspace(workspace.id).await.unwrap().unwrap();
        assert_eq!(loaded.base_sha, "base-sha");
        assert_eq!(loaded.status, CodeWorkspaceStatus::Open);
        assert_eq!(
            store
                .get_open_workspace(thread.id)
                .await
                .unwrap()
                .unwrap()
                .id,
            workspace.id
        );

        let second = CodeWorkspace::open(thread.id, project.id, "other");
        let err = store.insert_workspace(second).await.unwrap_err();
        assert!(matches!(err, Error::Conflict(_)), "{err:?}");

        let mut closed = loaded;
        closed.status = CodeWorkspaceStatus::Closed;
        closed.updated_at = crate::domain::now();
        store.update_workspace(closed.clone()).await.unwrap();
        assert!(store.get_open_workspace(thread.id).await.unwrap().is_none());
        assert_eq!(
            store
                .get_workspace(closed.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            CodeWorkspaceStatus::Closed
        );
    }

    #[tokio::test]
    async fn unversioned_projects_table_is_rejected_without_reapplying_schema() {
        let db = TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        let org = store
            .create_org(Some("Legacy"), "owner", "owner")
            .await
            .unwrap();
        let mut project = new_project("legacy");
        project.org_id = org.id;
        project.url = crate::domain::org_app_url(&org.slug, &project.slug);
        store.insert_project(project.clone()).await.unwrap();
        sqlx::query("ALTER TABLE projects DROP COLUMN repository_origin")
            .execute(store.pool())
            .await
            .unwrap();
        // Simulate an existing schema whose marker was not recorded.
        sqlx::query("DELETE FROM workbench_schema")
            .execute(store.pool())
            .await
            .unwrap();

        let error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("an unversioned projects table must be rejected"),
        };
        assert!(error.contains("unversioned"), "{error}");
        let column_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM information_schema.columns
             WHERE table_name='projects' AND column_name='repository_origin')",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert!(!column_exists);
    }

    #[tokio::test]
    async fn schema_creation_is_idempotent_across_processes() {
        let db = TestDatabase::start().await;
        PostgresStore::connect(db.url()).await.unwrap();
        let reopened = PostgresStore::connect(db.url()).await.unwrap();
        assert_eq!(reopened.counts().await.unwrap().projects, 0);
    }

    #[tokio::test]
    async fn project_round_trips_every_field() {
        let (_db, store) = store().await;
        let project = new_project("coffee-shop");
        store.insert_project(project.clone()).await.unwrap();

        let by_id = store.get_project(project.id).await.unwrap().unwrap();
        let by_slug = store
            .get_project_by_org_slug(project.org_id, "coffee-shop")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(by_id.slug, by_slug.slug);
        assert_eq!(by_id.name, "coffee-shop");
        assert_eq!(by_id.repository_url, project.repository_url);
        assert_eq!(by_id.url, "/apps/test/coffee-shop/");
        assert_eq!(by_id.created_at, project.created_at);
        assert_eq!(by_id.updated_at, project.updated_at);

        assert!(store.get_project(Uuid::new_v4()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn project_requires_an_existing_org() {
        let (_db, store) = store().await;
        let mut project = Project::new("orphan", "Orphan", "file:///repos/orphan.git");
        project.org_id = Uuid::new_v4();

        let err = store.insert_project(project).await.unwrap_err();

        assert!(matches!(err, Error::Store(message) if message.contains("foreign key")));
        assert_eq!(store.counts().await.unwrap().projects, 0);
    }

    #[tokio::test]
    async fn project_lists_newest_first_even_for_same_millisecond_inserts() {
        let (_db, store) = store().await;
        let mut first = new_project("first");
        let mut second = new_project("second");
        let same = crate::domain::now();
        for project in [&mut first, &mut second] {
            project.created_at = same;
            project.updated_at = same;
            store.insert_project(project.clone()).await.unwrap();
        }
        let listed = store.list_projects().await.unwrap();
        assert_eq!(listed[0].slug, "second");
        assert_eq!(listed[1].slug, "first");
    }

    #[tokio::test]
    async fn duplicate_slug_is_a_store_error() {
        let (_db, store) = store().await;
        let first = new_project("notes");
        store.insert_project(first.clone()).await.unwrap();
        let mut duplicate = new_project("notes");
        duplicate.id = Uuid::new_v4();
        let err = store.insert_project(duplicate).await.unwrap_err();
        assert!(matches!(err, Error::Store(_)), "{err:?}");
        assert!(err.to_string().contains("constraint"), "{err}");
    }

    #[tokio::test]
    async fn touch_project_advances_updated_at_only() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        store.touch_project(project.id).await.unwrap();
        let touched = store.get_project(project.id).await.unwrap().unwrap();
        assert!(touched.updated_at > project.updated_at);
        assert_eq!(touched.created_at, project.created_at);
    }

    #[tokio::test]
    async fn deployed_attempt_round_trips_logs_and_deployment() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let mut attempt = Attempt::new(&project, "add a page");
        attempt.log("generating");
        attempt.log("deploying");
        attempt.stage = Stage::Deployed;
        attempt.deployment = Some(deployment());
        store.insert_attempt(attempt.clone()).await.unwrap();

        let loaded = store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(loaded.logs.len(), 3);
        assert_eq!(loaded.logs[0].message, "attempt queued");
        assert_eq!(loaded.logs[2].message, "deploying");
        assert_eq!(loaded.logs[2].at, attempt.logs[2].at);
        assert_eq!(
            loaded.deployment.as_ref().unwrap().url,
            "/apps/projects/notes/"
        );
        assert!(loaded.error.is_none());
        assert!(loaded.work_item_id.is_none());
    }

    #[tokio::test]
    async fn failed_attempt_round_trips_a_null_deployment() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let mut attempt = Attempt::new(&project, "add a page");
        attempt.stage = Stage::Failed;
        attempt.error = Some("build failed: boom".into());
        attempt.log("failed: build failed: boom");
        store.insert_attempt(attempt.clone()).await.unwrap();

        let loaded = store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(loaded.stage, Stage::Failed);
        assert!(loaded.deployment.is_none());
        assert_eq!(loaded.error.as_deref(), Some("build failed: boom"));
    }

    #[tokio::test]
    async fn attempts_are_listed_per_project_newest_first() {
        let (_db, store) = store().await;
        let first_project = new_project("first");
        let second_project = new_project("second");
        store.insert_project(first_project.clone()).await.unwrap();
        store.insert_project(second_project.clone()).await.unwrap();

        let old = Attempt::new(&first_project, "one");
        let new = Attempt::new(&first_project, "two");
        let other = Attempt::new(&second_project, "three");
        store.insert_attempt(old.clone()).await.unwrap();
        store.insert_attempt(new.clone()).await.unwrap();
        store.insert_attempt(other.clone()).await.unwrap();

        let listed = store.list_attempts(first_project.id).await.unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, new.id);
        assert_eq!(listed[1].id, old.id);
        assert_eq!(
            store.list_attempts(second_project.id).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn update_attempt_replaces_mutable_fields() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let mut attempt = Attempt::new(&project, "add a page");
        store.insert_attempt(attempt.clone()).await.unwrap();

        attempt.stage = Stage::Building;
        attempt.log("building");
        store.update_attempt(attempt.clone()).await.unwrap();
        let loaded = store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(loaded.stage, Stage::Building);
        assert_eq!(loaded.logs.len(), 2);
        assert_eq!(loaded.updated_at, attempt.updated_at);
    }

    #[tokio::test]
    async fn recovery_fails_only_running_attempts() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let mut queued = Attempt::new(&project, "queued");
        queued.stage = Stage::Queued;
        // Queued and generating cannot coexist for one project, so give the
        // generating attempt its own project.
        let other = new_project("other");
        store.insert_project(other.clone()).await.unwrap();
        let generating = {
            let mut attempt = Attempt::new(&other, "generating");
            attempt.stage = Stage::Generating;
            attempt
        };
        let mut deployed = Attempt::new(&other, "deployed");
        deployed.stage = Stage::Deployed;
        deployed.deployment = Some(deployment());
        let mut failed = Attempt::new(&other, "failed");
        failed.stage = Stage::Failed;
        failed.error = Some("earlier failure".into());
        let mut awaiting = Vec::new();
        for (index, stage) in [
            Stage::AwaitingSpec,
            Stage::AwaitingPreview,
            Stage::AwaitingOperatorReview,
            Stage::AwaitingPromote,
        ]
        .into_iter()
        .enumerate()
        {
            let waiting_project = new_project(&format!("waiting-{index}"));
            store.insert_project(waiting_project.clone()).await.unwrap();
            let mut attempt = Attempt::new(&waiting_project, "awaiting gate");
            attempt.stage = stage;
            let checkpoint = crate::domain::GateCheckpoint {
                resume_stage: Stage::Building,
                deployment: Some(deployment()),
                spec_snapshot: None,
            };
            attempt.gate_checkpoint = Some(checkpoint.clone());
            awaiting.push((attempt, checkpoint));
        }

        for attempt in [&queued, &generating, &deployed, &failed] {
            store.insert_attempt(attempt.clone()).await.unwrap();
        }
        for (attempt, _) in &awaiting {
            store.insert_attempt(attempt.clone()).await.unwrap();
        }

        let changed = store
            .fail_running_attempts("attempt interrupted by restart")
            .await
            .unwrap();
        assert_eq!(changed.len(), 1);

        let queued = store.get_attempt(queued.id).await.unwrap().unwrap();
        assert_eq!(queued.stage, Stage::Queued);
        assert!(queued.error.is_none());
        assert_eq!(queued.logs.len(), 1);

        let generating = store.get_attempt(generating.id).await.unwrap().unwrap();
        assert_eq!(generating.stage, Stage::Failed);
        assert_eq!(
            generating.error.as_deref(),
            Some("attempt interrupted by restart")
        );
        assert_eq!(generating.logs.len(), 2);
        assert!(generating.logs[1]
            .message
            .contains("interrupted by restart"));

        let deployed = store.get_attempt(deployed.id).await.unwrap().unwrap();
        assert_eq!(deployed.stage, Stage::Deployed);
        assert_eq!(deployed.logs.len(), 1);
        assert!(deployed.deployment.is_some());

        let failed = store.get_attempt(failed.id).await.unwrap().unwrap();
        assert_eq!(failed.stage, Stage::Failed);
        assert_eq!(failed.error.as_deref(), Some("earlier failure"));
        assert_eq!(failed.logs.len(), 1);

        for (attempt, checkpoint) in awaiting {
            let restored = store.get_attempt(attempt.id).await.unwrap().unwrap();
            assert_eq!(restored.stage, attempt.stage);
            assert_eq!(restored.gate_checkpoint, Some(checkpoint));
            assert_eq!(restored.logs.len(), 1);
        }

        assert_eq!(
            store
                .fail_running_attempts("second restart")
                .await
                .unwrap()
                .len(),
            0
        );
    }

    #[tokio::test]
    async fn counts_track_inserts_and_recovery() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "one");
        store.insert_attempt(attempt).await.unwrap();

        assert_eq!(
            store.counts().await.unwrap(),
            Counts {
                projects: 1,
                attempts: 1
            }
        );

        let inflight = Attempt::new(&project, "two");
        store.insert_attempt(inflight).await.unwrap();
        store
            .fail_running_attempts("attempt interrupted by restart")
            .await
            .unwrap();
        assert_eq!(
            store.counts().await.unwrap(),
            Counts {
                projects: 1,
                attempts: 2
            }
        );
    }

    #[tokio::test]
    async fn one_running_attempt_per_project_is_a_schema_invariant() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let mut first = Attempt::new(&project, "one");
        first.stage = Stage::Generating;
        store.insert_attempt(first.clone()).await.unwrap();

        let mut second = Attempt::new(&project, "two");
        second.stage = Stage::Building;
        let err = store.insert_attempt(second).await.unwrap_err();
        assert!(err.to_string().contains("constraint"), "{err}");

        // Queued work is not running work, so it may pile up.
        let mut queued_one = Attempt::new(&project, "queued one");
        queued_one.stage = Stage::Queued;
        let mut queued_two = Attempt::new(&project, "queued two");
        queued_two.stage = Stage::Queued;
        // The first attempt still occupies the running slot.
        store.insert_attempt(queued_one).await.unwrap();
        store.insert_attempt(queued_two).await.unwrap();
    }

    #[tokio::test]
    async fn inserting_a_queued_attempt_wakes_a_listener() {
        let (_db, store) = store().await;
        let notify = store.wakeup().expect("the postgres store notifies");
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let waiter = {
            let notify = std::sync::Arc::clone(&notify);
            tokio::spawn(async move { notify.notified().await })
        };
        // `notify_waiters` only reaches waiters already registered.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        store
            .insert_attempt(Attempt::new(&project, "one"))
            .await
            .unwrap();

        tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
            .await
            .expect("no wakeup after an insert")
            .unwrap();
    }

    async fn insert_worker(store: &PostgresStore, name: &str) -> WorkerId {
        let worker = WorkerIdentity {
            id: Uuid::new_v4(),
            name: name.into(),
            created_at: crate::domain::now(),
            disabled_at: None,
        };
        let id = worker.id;
        store.create_worker(worker).await.unwrap();
        id
    }

    #[tokio::test]
    async fn worker_lease_schema_is_created_and_reconnect_is_idempotent() {
        let (db, store) = store().await;
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT table_name FROM information_schema.tables WHERE table_schema='public' AND table_name IN
             ('workers', 'worker_tokens', 'attempt_leases', 'attempt_artifacts') ORDER BY table_name",
        )
        .fetch_all(&store.pool)
        .await
        .unwrap();
        assert_eq!(
            tables,
            vec![
                "attempt_artifacts",
                "attempt_leases",
                "worker_tokens",
                "workers"
            ]
        );
        let reconnected = PostgresStore::connect(db.url()).await.unwrap();
        let version: i32 = sqlx::query_scalar("SELECT version FROM workbench_schema")
            .fetch_one(&reconnected.pool)
            .await
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[tokio::test]
    async fn concurrent_worker_leases_are_exclusive_and_fenced() {
        let (_db, store) = store().await;
        let project = new_project("lease-race");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "work");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let first = insert_worker(&store, "first").await;
        let second = insert_worker(&store, "second").await;
        let one = store.lease_next_attempt(first, 90, 2);
        let two = store.lease_next_attempt(second, 90, 2);
        let (one, two) = tokio::join!(one, two);
        let leases = [one.unwrap(), two.unwrap()];
        assert_eq!(leases.iter().filter(|lease| lease.is_some()).count(), 1);
        let (claimed, lease) = leases.into_iter().flatten().next().unwrap();
        let claim = LeaseClaim {
            id: lease.id,
            attempt_id: lease.attempt_id,
            worker_id: lease.worker_id,
            fencing_value: lease.fencing_value,
        };
        let extended = store.heartbeat_lease(&claim, 180).await.unwrap().unwrap();
        assert!(store
            .update_attempt_for_lease(&claim, claimed.clone())
            .await
            .unwrap());
        assert!(extended.expires_at > lease.expires_at);
        assert!(store.release_lease(&claim).await.unwrap());
        let (_, replacement) = store
            .lease_next_attempt(second, 90, 2)
            .await
            .unwrap()
            .unwrap();
        assert!(replacement.fencing_value > lease.fencing_value);
        assert!(store.heartbeat_lease(&claim, 90).await.unwrap().is_none());
        assert!(!store
            .update_attempt_for_lease(&claim, claimed)
            .await
            .unwrap());
        let replacement_claim = LeaseClaim {
            id: replacement.id,
            attempt_id: replacement.attempt_id,
            worker_id: replacement.worker_id,
            fencing_value: replacement.fencing_value,
        };
        assert!(!store
            .update_attempt_for_lease(
                &LeaseClaim {
                    fencing_value: replacement_claim.fencing_value - 1,
                    ..replacement_claim.clone()
                },
                store.get_attempt(attempt.id).await.unwrap().unwrap(),
            )
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn lease_recovery_requeues_expired_work_and_preserves_project_and_global_limits() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "worker").await;
        let project = new_project("lease-recovery");
        let other_project = new_project("lease-other");
        store.insert_project(project.clone()).await.unwrap();
        store.insert_project(other_project.clone()).await.unwrap();
        let first = Attempt::new(&project, "first");
        let second = Attempt::new(&project, "second");
        let other = Attempt::new(&other_project, "other");
        store.insert_attempt(first.clone()).await.unwrap();
        store.insert_attempt(second.clone()).await.unwrap();
        store.insert_attempt(other.clone()).await.unwrap();
        let (claimed, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, first.id);
        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_none());

        let expired_at = crate::domain::now() - chrono::Duration::seconds(1);
        sqlx::query("UPDATE attempt_leases SET expires_at=$1 WHERE id=$2")
            .bind(expired_at)
            .bind(lease.id)
            .execute(&store.pool)
            .await
            .unwrap();
        let claim = LeaseClaim {
            id: lease.id,
            attempt_id: lease.attempt_id,
            worker_id: lease.worker_id,
            fencing_value: lease.fencing_value,
        };
        assert!(store.heartbeat_lease(&claim, 90).await.unwrap().is_none());
        let recovered = store
            .recover_expired_leases(crate::domain::now())
            .await
            .unwrap();
        assert_eq!(
            recovered
                .iter()
                .map(|attempt| attempt.id)
                .collect::<Vec<_>>(),
            vec![first.id]
        );
        let (_, next_lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next_lease.attempt_id, first.id);
        assert!(next_lease.fencing_value > lease.fencing_value);
        assert_eq!(
            store.get_attempt(second.id).await.unwrap().unwrap().stage,
            Stage::Queued
        );
        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn expired_lease_rejects_attempt_write_before_recovery() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "worker").await;
        let project = new_project("lease-expired-write");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "original");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        sqlx::query("UPDATE attempt_leases SET expires_at=$1 WHERE id=$2")
            .bind(crate::domain::now() - chrono::Duration::seconds(1))
            .bind(lease.id)
            .execute(&store.pool)
            .await
            .unwrap();

        let mut stale_write = attempt;
        stale_write.name = "stale write".into();
        assert!(!store
            .update_attempt_for_lease(
                &LeaseClaim {
                    id: lease.id,
                    attempt_id: lease.attempt_id,
                    worker_id: lease.worker_id,
                    fencing_value: lease.fencing_value,
                },
                stale_write,
            )
            .await
            .unwrap());
        let persisted = store.get_attempt(lease.attempt_id).await.unwrap().unwrap();
        assert_eq!(persisted.name, project.slug);
        assert_eq!(persisted.stage, Stage::Specifying);
    }

    #[tokio::test]
    async fn worker_reports_append_logs_and_validate_the_current_stage() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "report-worker").await;
        let project = new_project("worker-report");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "report");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = LeaseClaim {
            id: lease.id,
            attempt_id: lease.attempt_id,
            worker_id: lease.worker_id,
            fencing_value: lease.fencing_value,
        };

        let first = store
            .report_for_lease(
                &claim,
                Stage::Specifying,
                "first report".into(),
                Some(crate::domain::AgentResult::empty()),
                None,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.logs.last().unwrap().message, "first report");

        let second = store
            .report_for_lease(
                &claim,
                Stage::Generating,
                "second report".into(),
                None,
                None,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second.stage, Stage::Generating);
        assert_eq!(
            second.logs[second.logs.len() - 2..]
                .iter()
                .map(|line| line.message.as_str())
                .collect::<Vec<_>>(),
            vec!["first report", "second report"]
        );

        assert!(store
            .report_for_lease(&claim, Stage::Deployed, "invalid report".into(), None, None)
            .await
            .unwrap()
            .is_none());
        let persisted = store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(persisted.stage, Stage::Generating);
        assert_eq!(persisted.logs.len(), 3);
        assert!(persisted.error.is_none());
        assert_eq!(
            persisted.agent_result,
            Some(crate::domain::AgentResult::empty())
        );
    }

    #[tokio::test]
    async fn worker_snapshot_failure_is_terminal_and_releases_capacity() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "snapshot-failure-worker").await;
        let project = new_project("worker-snapshot-failure");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "snapshot failure");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = LeaseClaim::from(&lease);

        let failed = store
            .report_for_lease(
                &claim,
                Stage::Failed,
                "source snapshot failed: unsupported symlink".into(),
                None,
                Some("source snapshot failed: unsupported symlink".into()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(failed.stage, Stage::Failed);
        assert_eq!(
            failed.error.as_deref(),
            Some("source snapshot failed: unsupported symlink")
        );
        assert!(store.release_lease(&claim).await.unwrap());
        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn worker_lease_preflight_checks_owner_fencing_and_expiry() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "lease-preflight-worker").await;
        let project = new_project("worker-lease-preflight");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "upload");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = LeaseClaim::from(&lease);
        assert!(store.validate_worker_lease(&claim).await.unwrap());

        let stale_claim = LeaseClaim {
            fencing_value: claim.fencing_value + 1,
            ..claim.clone()
        };
        assert!(!store.validate_worker_lease(&stale_claim).await.unwrap());
        assert!(store.release_lease(&claim).await.unwrap());
        assert!(!store.validate_worker_lease(&claim).await.unwrap());
    }

    #[tokio::test]
    async fn releasing_a_build_artifact_moves_to_deploying_atomically() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "release-build-worker").await;
        let project = new_project("worker-release-build");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "build release");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = LeaseClaim::from(&lease);
        store
            .report_for_lease(&claim, Stage::Generating, "generating".into(), None, None)
            .await
            .unwrap()
            .unwrap();
        store
            .report_for_lease(&claim, Stage::Building, "building".into(), None, None)
            .await
            .unwrap()
            .unwrap();
        assert!(store
            .put_artifact_metadata_for_lease(
                &claim,
                "build",
                &"a".repeat(64),
                16,
                &format!("artifacts/{}/{}.tar.gz", attempt.id, "a".repeat(64)),
            )
            .await
            .unwrap());

        let released = store.release_worker_lease(&claim).await.unwrap().unwrap();

        assert_eq!(released.stage, Stage::Deploying);
        assert_eq!(
            released.logs.last().unwrap().message,
            "worker released build artifact; deployment started"
        );
        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.get_attempt(attempt.id).await.unwrap().unwrap().stage,
            Stage::Deploying
        );
    }

    #[tokio::test]
    async fn releasing_after_a_failed_report_frees_the_lease_without_requeueing() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "release-failed-worker").await;
        let project = new_project("worker-release-failed");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "failed release");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = LeaseClaim::from(&lease);
        store
            .report_for_lease(
                &claim,
                Stage::Failed,
                "worker failed".into(),
                None,
                Some("worker failed".into()),
            )
            .await
            .unwrap()
            .unwrap();

        let released = store.release_worker_lease(&claim).await.unwrap().unwrap();

        assert_eq!(released.stage, Stage::Failed);
        let released_at: Option<chrono::DateTime<chrono::Utc>> =
            sqlx::query_scalar("SELECT released_at FROM attempt_leases WHERE id=$1")
                .bind(lease.id)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(released_at.is_some());
        assert_eq!(
            store.get_attempt(attempt.id).await.unwrap().unwrap().stage,
            Stage::Failed
        );
    }

    #[tokio::test]
    async fn releasing_a_build_artifact_after_failure_does_not_deploy_it() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "release-failed-build-worker").await;
        let project = new_project("worker-release-failed-build");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "failed build release");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = LeaseClaim::from(&lease);
        store
            .report_for_lease(&claim, Stage::Generating, "generating".into(), None, None)
            .await
            .unwrap()
            .unwrap();
        store
            .report_for_lease(&claim, Stage::Building, "building".into(), None, None)
            .await
            .unwrap()
            .unwrap();
        assert!(store
            .put_artifact_metadata_for_lease(
                &claim,
                "build",
                &"b".repeat(64),
                16,
                &format!("artifacts/{}/{}.tar.gz", attempt.id, "b".repeat(64)),
            )
            .await
            .unwrap());
        store
            .report_for_lease(
                &claim,
                Stage::Failed,
                "worker failed".into(),
                None,
                Some("worker failed".into()),
            )
            .await
            .unwrap()
            .unwrap();

        let released = store.release_worker_lease(&claim).await.unwrap().unwrap();

        assert_eq!(released.stage, Stage::Failed);
        assert_eq!(
            store.get_attempt(attempt.id).await.unwrap().unwrap().stage,
            Stage::Failed
        );
        let released_at: Option<chrono::DateTime<chrono::Utc>> =
            sqlx::query_scalar("SELECT released_at FROM attempt_leases WHERE id=$1")
                .bind(lease.id)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(released_at.is_some());
    }

    #[tokio::test]
    async fn artifact_metadata_is_fenced_to_the_active_lease() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "artifact-worker").await;
        let project = new_project("artifact-metadata");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "metadata");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let claim = LeaseClaim {
            id: lease.id,
            attempt_id: lease.attempt_id,
            worker_id: lease.worker_id,
            fencing_value: lease.fencing_value,
        };

        assert!(store
            .put_artifact_metadata_for_lease(
                &claim,
                "source",
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                2048,
                "artifacts/test/source.tar.gz",
            )
            .await
            .unwrap());
        let metadata = store
            .get_artifact_metadata_for_lease(&claim, "source")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(metadata.attempt_id, attempt.id);
        assert_eq!(metadata.kind, "source");
        assert_eq!(metadata.byte_size, 2048);
        let storage_key: String = sqlx::query_scalar(
            "SELECT storage_key FROM attempt_artifacts WHERE attempt_id=$1 AND kind='source' AND digest=$2",
        )
        .bind(attempt.id)
        .bind(&metadata.digest)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(storage_key, "artifacts/test/source.tar.gz");

        sqlx::query("UPDATE attempt_artifacts SET created_at=now()-interval '1 hour' WHERE attempt_id=$1 AND kind='source' AND digest=$2")
            .bind(attempt.id)
            .bind(&metadata.digest)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store
            .put_artifact_metadata_for_lease(
                &claim,
                "source",
                &metadata.digest,
                2048,
                "artifacts/test/source.tar.gz",
            )
            .await
            .unwrap());
        let refreshed = store
            .get_artifact_metadata_for_lease(&claim, "source")
            .await
            .unwrap()
            .unwrap();
        assert!(refreshed.created_at > metadata.created_at - chrono::Duration::minutes(1));

        sqlx::query("UPDATE attempt_leases SET expires_at=$1 WHERE id=$2")
            .bind(crate::domain::now() - chrono::Duration::seconds(1))
            .bind(lease.id)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(!store
            .put_artifact_metadata_for_lease(
                &claim,
                "build",
                "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
                512,
                "artifacts/test/build.tar.gz",
            )
            .await
            .unwrap());
        assert!(store
            .get_artifact_metadata_for_lease(&claim, "source")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn artifact_retention_expires_only_old_terminal_attempts() {
        let (_db, store) = store().await;
        let old = crate::domain::now() - chrono::Duration::days(45);
        let mut attempts = Vec::new();
        for (index, stage) in ["generating", "awaiting_spec", "deployed"]
            .into_iter()
            .enumerate()
        {
            let project = new_project(&format!("artifact-retention-{index}"));
            store.insert_project(project.clone()).await.unwrap();
            let attempt = Attempt::new(&project, "retention");
            store.insert_attempt(attempt.clone()).await.unwrap();
            sqlx::query("UPDATE attempts SET stage=$1, updated_at=$2 WHERE id=$3")
                .bind(stage)
                .bind(old)
                .bind(attempt.id)
                .execute(&store.pool)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO attempt_artifacts
                 (attempt_id, kind, digest, byte_size, storage_key, created_at)
                 VALUES ($1,'source',$2,10,$3,$4)",
            )
            .bind(attempt.id)
            .bind(format!("{index:064x}"))
            .bind(format!("artifacts/{}/{}.tar.gz", attempt.id, index))
            .bind(old)
            .execute(&store.pool)
            .await
            .unwrap();
            attempts.push(attempt);
        }

        let expired = store
            .expire_terminal_artifacts(crate::domain::now() - chrono::Duration::days(30))
            .await
            .unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].attempt_id, attempts[2].id);
        for attempt in &attempts[..2] {
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM attempt_artifacts WHERE attempt_id=$1")
                    .bind(attempt.id)
                    .fetch_one(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(count, 1, "active and gate-waiting artifacts must survive");
        }
    }

    #[tokio::test]
    async fn lease_queue_obeys_global_concurrency_across_workers() {
        let (_db, store) = store().await;
        let workers = [
            insert_worker(&store, "first").await,
            insert_worker(&store, "second").await,
            insert_worker(&store, "third").await,
        ];
        let projects = [
            new_project("lease-cap-one"),
            new_project("lease-cap-two"),
            new_project("lease-cap-three"),
        ];
        for project in &projects {
            store.insert_project(project.clone()).await.unwrap();
            store
                .insert_attempt(Attempt::new(project, "work"))
                .await
                .unwrap();
        }

        let (_, first_lease) = store
            .lease_next_attempt(workers[0], 90, 1)
            .await
            .unwrap()
            .unwrap();
        assert!(store
            .lease_next_attempt(workers[1], 90, 1)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .release_lease(&LeaseClaim {
                id: first_lease.id,
                attempt_id: first_lease.attempt_id,
                worker_id: first_lease.worker_id,
                fencing_value: first_lease.fencing_value,
            })
            .await
            .unwrap());
        let claims = [
            store.lease_next_attempt(workers[1], 90, 2).await.unwrap(),
            store.lease_next_attempt(workers[2], 90, 2).await.unwrap(),
        ];
        assert!(claims.iter().all(Option::is_some));
        assert_ne!(
            claims[0].as_ref().unwrap().1.worker_id,
            claims[1].as_ref().unwrap().1.worker_id
        );
        assert!(store
            .lease_next_attempt(workers[2], 90, 2)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn gate_wait_reserves_project_and_queued_attempts_keep_fifo() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "worker").await;
        let gated_project = new_project("lease-gate-reservation");
        let available_project = new_project("lease-gate-available");
        store.insert_project(gated_project.clone()).await.unwrap();
        store
            .insert_project(available_project.clone())
            .await
            .unwrap();
        let mut gated = Attempt::new(&gated_project, "at gate");
        gated.stage = Stage::AwaitingPreview;
        let first = Attempt::new(&gated_project, "first queued");
        let second = Attempt::new(&gated_project, "second queued");
        let available = Attempt::new(&available_project, "available");
        let available_second = Attempt::new(&available_project, "available second");
        for attempt in [&gated, &first, &second, &available, &available_second] {
            store.insert_attempt(attempt.clone()).await.unwrap();
        }

        let (claimed, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, available.id);
        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.get_attempt(first.id).await.unwrap().unwrap().stage,
            Stage::Queued
        );

        let mut finished = claimed;
        finished.stage = Stage::Failed;
        finished.error = Some("done".into());
        assert!(store
            .update_attempt_for_lease(
                &LeaseClaim {
                    id: lease.id,
                    attempt_id: lease.attempt_id,
                    worker_id: lease.worker_id,
                    fencing_value: lease.fencing_value,
                },
                finished,
            )
            .await
            .unwrap());
        let (next, next_lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next.id, available_second.id);
        assert_eq!(next_lease.attempt_id, available_second.id);
        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.get_attempt(second.id).await.unwrap().unwrap().stage,
            Stage::Queued
        );
    }

    #[tokio::test]
    async fn queued_attempt_with_non_worker_resume_stage_preserves_project_fifo() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "worker-fifo-resume").await;
        let project = new_project("lease-fifo-resume-stage");
        store.insert_project(project.clone()).await.unwrap();
        let mut earlier = Attempt::new(&project, "earlier deploying checkpoint");
        earlier.gate_checkpoint = Some(crate::domain::GateCheckpoint {
            resume_stage: Stage::Deploying,
            deployment: None,
            spec_snapshot: None,
        });
        let later = Attempt::new(&project, "later queued attempt");
        store.insert_attempt(earlier.clone()).await.unwrap();
        store.insert_attempt(later.clone()).await.unwrap();

        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.get_attempt(later.id).await.unwrap().unwrap().stage,
            Stage::Queued
        );
    }

    #[tokio::test]
    async fn expired_lease_is_released_when_attempt_is_waiting_at_a_gate() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "worker").await;
        let project = new_project("lease-gate-expiry");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "work");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (mut leased, lease) = store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .unwrap();
        leased.stage = Stage::AwaitingPreview;
        store.update_attempt(leased).await.unwrap();
        let expired_at = crate::domain::now() - chrono::Duration::seconds(1);
        sqlx::query("UPDATE attempt_leases SET expires_at=$1 WHERE id=$2")
            .bind(expired_at)
            .bind(lease.id)
            .execute(&store.pool)
            .await
            .unwrap();

        assert!(store
            .recover_expired_leases(crate::domain::now())
            .await
            .unwrap()
            .is_empty());
        assert!(sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
            "SELECT released_at FROM attempt_leases WHERE id=$1"
        )
        .bind(lease.id)
        .fetch_one(&store.pool)
        .await
        .unwrap()
        .is_some());

        let mut queued = store.get_attempt(attempt.id).await.unwrap().unwrap();
        queued.stage = Stage::Queued;
        store.update_attempt(queued).await.unwrap();
        assert!(store
            .lease_next_attempt(worker, 90, 1)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn stale_lease_cannot_update_attempt_after_replacement() {
        let (_db, store) = store().await;
        let worker_a = insert_worker(&store, "first").await;
        let worker_b = insert_worker(&store, "second").await;
        let project = new_project("lease-stale-write");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "work");
        store.insert_attempt(attempt.clone()).await.unwrap();
        let (_, stale_lease) = store
            .lease_next_attempt(worker_a, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let stale_claim = LeaseClaim {
            id: stale_lease.id,
            attempt_id: stale_lease.attempt_id,
            worker_id: stale_lease.worker_id,
            fencing_value: stale_lease.fencing_value,
        };
        let expired_at = crate::domain::now() - chrono::Duration::seconds(1);
        sqlx::query("UPDATE attempt_leases SET expires_at=$1 WHERE id=$2")
            .bind(expired_at)
            .bind(stale_lease.id)
            .execute(&store.pool)
            .await
            .unwrap();
        store
            .recover_expired_leases(crate::domain::now())
            .await
            .unwrap();
        let (mut replacement_attempt, replacement) = store
            .lease_next_attempt(worker_b, 90, 1)
            .await
            .unwrap()
            .unwrap();
        let current_claim = LeaseClaim {
            id: replacement.id,
            attempt_id: replacement.attempt_id,
            worker_id: replacement.worker_id,
            fencing_value: replacement.fencing_value,
        };
        replacement_attempt.name = "replacement write".into();
        assert!(store
            .update_attempt_for_lease(&current_claim, replacement_attempt.clone())
            .await
            .unwrap());
        replacement_attempt.name = "stale write".into();
        assert!(!store
            .update_attempt_for_lease(&stale_claim, replacement_attempt)
            .await
            .unwrap());
        assert_eq!(
            store.get_attempt(attempt.id).await.unwrap().unwrap().name,
            "replacement write"
        );
        assert!(!store
            .update_attempt_for_lease(
                &LeaseClaim {
                    fencing_value: current_claim.fencing_value - 1,
                    ..current_claim.clone()
                },
                store.get_attempt(attempt.id).await.unwrap().unwrap(),
            )
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn disabled_workers_cannot_lease_attempts() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "disabled").await;
        sqlx::query("UPDATE workers SET disabled_at=$1 WHERE id=$2")
            .bind(crate::domain::now())
            .bind(worker)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            store.lease_next_attempt(worker, 90, 1).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn leases_respect_project_exclusion_above_global_limit() {
        let (_db, store) = store().await;
        let worker = insert_worker(&store, "worker").await;
        let project = new_project("lease-project-limit");
        let other_project = new_project("lease-project-other");
        store.insert_project(project.clone()).await.unwrap();
        store.insert_project(other_project.clone()).await.unwrap();
        let first = Attempt::new(&project, "first");
        let second = Attempt::new(&project, "second");
        let other = Attempt::new(&other_project, "other");
        store.insert_attempt(first.clone()).await.unwrap();
        store.insert_attempt(second).await.unwrap();
        store.insert_attempt(other.clone()).await.unwrap();
        assert_eq!(
            store
                .lease_next_attempt(worker, 90, 3)
                .await
                .unwrap()
                .unwrap()
                .0
                .id,
            first.id
        );
        assert_eq!(
            store
                .lease_next_attempt(worker, 90, 3)
                .await
                .unwrap()
                .unwrap()
                .0
                .id,
            other.id
        );
        assert!(store
            .lease_next_attempt(worker, 90, 3)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn claim_takes_the_oldest_queued_attempt() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let first = Attempt::new(&project, "one");
        let second = Attempt::new(&project, "two");
        store.insert_attempt(first.clone()).await.unwrap();
        store.insert_attempt(second.clone()).await.unwrap();

        let claimed = store.claim_next_attempt().await.unwrap().unwrap();
        assert_eq!(claimed.id, first.id);
        assert_eq!(claimed.stage, Stage::Specifying);

        // The project is busy now, so the second stays queued.
        assert!(store.claim_next_attempt().await.unwrap().is_none());
        assert_eq!(
            store.get_attempt(second.id).await.unwrap().unwrap().stage,
            Stage::Queued
        );

        let mut done = claimed;
        done.stage = Stage::Deployed;
        done.deployment = Some(deployment());
        store.update_attempt(done).await.unwrap();
        let next = store.claim_next_attempt().await.unwrap().unwrap();
        assert_eq!(next.id, second.id);
    }

    #[tokio::test]
    async fn claim_skips_projects_that_are_already_running() {
        let (_db, store) = store().await;
        let busy = new_project("busy");
        let idle = new_project("idle");
        store.insert_project(busy.clone()).await.unwrap();
        store.insert_project(idle.clone()).await.unwrap();

        let mut running = Attempt::new(&busy, "running");
        running.stage = Stage::Building;
        store.insert_attempt(running).await.unwrap();
        let waiting = Attempt::new(&busy, "waiting");
        store.insert_attempt(waiting.clone()).await.unwrap();
        let other = Attempt::new(&idle, "other");
        store.insert_attempt(other.clone()).await.unwrap();

        let claimed = store.claim_next_attempt().await.unwrap().unwrap();
        assert_eq!(claimed.id, other.id, "the busy project must be skipped");
        assert_eq!(
            store.get_attempt(waiting.id).await.unwrap().unwrap().stage,
            Stage::Queued
        );
    }

    #[tokio::test]
    async fn concurrent_claims_on_one_project_yield_one_winner() {
        let (db, store) = store().await;
        let other = PostgresStore::connect(db.url()).await.unwrap();
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let first = Attempt::new(&project, "one");
        let second = Attempt::new(&project, "two");
        store.insert_attempt(first).await.unwrap();
        store.insert_attempt(second).await.unwrap();

        let (a, b) = tokio::join!(store.claim_next_attempt(), other.claim_next_attempt());
        let claimed = [a.unwrap(), b.unwrap()];
        assert_eq!(
            claimed.iter().filter(|c| c.is_some()).count(),
            1,
            "two workers claimed the same project"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_claims_on_one_project_claim_the_oldest() {
        let (db, store) = store().await;
        let mut workers = vec![Arc::new(store)];
        for _ in 0..3 {
            workers.push(Arc::new(PostgresStore::connect(db.url()).await.unwrap()));
        }

        // The race needs a claim to lock the older row while another skips
        // it, so one round rarely hits it; many rounds make it routine.
        for round in 0..50 {
            let project = new_project(&format!("notes-{round}"));
            workers[0].insert_project(project.clone()).await.unwrap();
            let first = Attempt::new(&project, "one");
            let second = Attempt::new(&project, "two");
            workers[0].insert_attempt(first.clone()).await.unwrap();
            workers[0].insert_attempt(second).await.unwrap();

            let claims: Vec<_> = workers
                .iter()
                .map(|store| {
                    let store = Arc::clone(store);
                    tokio::spawn(async move { store.claim_next_attempt().await.unwrap() })
                })
                .collect();
            let mut claimed = Vec::new();
            for claim in claims {
                claimed.extend(claim.await.unwrap().map(|attempt| attempt.id));
            }
            assert_eq!(claimed, vec![first.id], "round {round}");

            let mut done = workers[0].get_attempt(first.id).await.unwrap().unwrap();
            done.stage = Stage::Failed;
            workers[0].update_attempt(done).await.unwrap();
            workers[0]
                .soft_delete_project(project.id, crate::domain::now())
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn claim_ignores_attempts_of_a_deleted_project() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "one");
        store.insert_attempt(attempt.clone()).await.unwrap();
        store
            .soft_delete_project(project.id, crate::domain::now())
            .await
            .unwrap();

        assert!(store.claim_next_attempt().await.unwrap().is_none());
        assert!(
            store.get_attempt(attempt.id).await.unwrap().is_none(),
            "a deleted project's attempts are not readable either"
        );
    }

    #[tokio::test]
    async fn thread_without_a_project_and_messages_are_stored() {
        let (_db, store) = store().await;
        let thread = Uuid::new_v4();
        let now = crate::domain::now();
        sqlx::query(
            "INSERT INTO threads (id, title, created_at, updated_at) VALUES ($1, $2, $3, $3)",
        )
        .bind(thread)
        .bind("New conversation")
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();

        let row = sqlx::query("SELECT project_id FROM threads WHERE id = $1")
            .bind(thread)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(row.get::<Option<Uuid>, _>("project_id").is_none());

        for (id, seq_hint) in [(Uuid::new_v4(), 1), (Uuid::new_v4(), 2)] {
            sqlx::query(
                "INSERT INTO messages (id, thread_id, role, parts, status, created_at)
                 VALUES ($1, $2, 'user', $3, 'complete', $4)",
            )
            .bind(id)
            .bind(thread)
            .bind(serde_json::json!([{ "type": "text", "text": seq_hint }]))
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        }

        let rows = sqlx::query("SELECT id FROM messages WHERE thread_id = $1 ORDER BY seq")
            .bind(thread)
            .fetch_all(&store.pool)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
    }

    #[tokio::test]
    async fn message_status_and_thread_reference_are_enforced() {
        let (_db, store) = store().await;
        let thread = Uuid::new_v4();
        let now = crate::domain::now();
        sqlx::query(
            "INSERT INTO threads (id, title, created_at, updated_at) VALUES ($1, $2, $3, $3)",
        )
        .bind(thread)
        .bind("t")
        .bind(now)
        .execute(&store.pool)
        .await
        .unwrap();

        let bad_status = sqlx::query(
            "INSERT INTO messages (id, thread_id, role, parts, status, created_at)
             VALUES ($1, $2, 'user', '[]', 'streaming', $3)",
        )
        .bind(Uuid::new_v4())
        .bind(thread)
        .bind(now)
        .execute(&store.pool)
        .await;
        assert!(bad_status.is_err(), "an unknown status was accepted");

        let orphan = sqlx::query(
            "INSERT INTO messages (id, thread_id, role, parts, status, created_at)
             VALUES ($1, $2, 'user', '[]', 'complete', $3)",
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(now)
        .execute(&store.pool)
        .await;
        assert!(orphan.is_err(), "a message without a thread was accepted");
    }

    #[tokio::test]
    async fn deleting_a_thread_removes_only_its_rows() {
        let (_db, store) = store().await;
        let now = crate::domain::now();
        let kept = Uuid::new_v4();
        let doomed = Uuid::new_v4();
        for thread in [kept, doomed] {
            sqlx::query(
                "INSERT INTO threads (id, title, created_at, updated_at) VALUES ($1, 't', $2, $2)",
            )
            .bind(thread)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO messages (id, thread_id, role, parts, status, created_at)
                 VALUES ($1, $2, 'user', '[]', 'complete', $3)",
            )
            .bind(Uuid::new_v4())
            .bind(thread)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO approvals (id, thread_id, tool_call_id, tool_name, arguments, status, created_at)
                 VALUES ($1, $2, 'call-1', 'submit_attempt', '{}', 'pending', $3)",
            )
            .bind(Uuid::new_v4())
            .bind(thread)
            .bind(now)
            .execute(&store.pool)
            .await
            .unwrap();
        }

        sqlx::query("DELETE FROM threads WHERE id = $1")
            .bind(doomed)
            .execute(&store.pool)
            .await
            .unwrap();

        let messages: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let approvals: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approvals")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let threads: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM threads")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!((threads, messages, approvals), (1, 1, 1));
    }

    #[tokio::test]
    async fn a_work_item_cannot_point_at_another_projects_stage() {
        let (_db, store) = store().await;
        let first = new_project("one");
        let second = new_project("two");
        store.insert_project(first.clone()).await.unwrap();
        store.insert_project(second.clone()).await.unwrap();
        let foreign_stage = board_stage(&store, &first, "Backlog").await;

        let err = sqlx::query(
            "INSERT INTO work_items (id, project_id, board_stage_id, title, position, created_at, updated_at)
             VALUES ($1, $2, $3, 'cross', 0, now(), now())",
        )
        .bind(Uuid::new_v4())
        .bind(second.id)
        .bind(foreign_stage)
        .execute(&store.pool)
        .await;
        assert!(err.is_err(), "a cross-project stage was accepted");
    }

    #[tokio::test]
    async fn a_stage_cannot_route_to_another_projects_stage() {
        let (_db, store) = store().await;
        let first = new_project("one");
        let second = new_project("two");
        store.insert_project(first.clone()).await.unwrap();
        store.insert_project(second.clone()).await.unwrap();
        let foreign = board_stage(&store, &second, "Done").await;

        let err = sqlx::query(
            "INSERT INTO board_stages
             (id, project_id, name, position, on_success_stage_id, created_at, updated_at)
             VALUES ($1, $2, 'Review', 1, $3, now(), now())",
        )
        .bind(Uuid::new_v4())
        .bind(first.id)
        .bind(foreign)
        .execute(&store.pool)
        .await;
        assert!(err.is_err(), "a cross-project route was accepted");
    }

    #[tokio::test]
    async fn retry_budgets_default_and_reject_negative_values() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let stage = board_stage(&store, &project, "In progress").await;
        let item = work_item(&store, &project, stage, "Ship it").await;

        let stage_row = sqlx::query("SELECT max_retries FROM board_stages WHERE id = $1")
            .bind(stage)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(stage_row.get::<i32, _>("max_retries"), 3);

        let item_row = sqlx::query("SELECT retry_count FROM work_items WHERE id = $1")
            .bind(item)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(item_row.get::<i32, _>("retry_count"), 0);

        let negative = sqlx::query("UPDATE work_items SET retry_count = -1 WHERE id = $1")
            .bind(item)
            .execute(&store.pool)
            .await;
        assert!(negative.is_err(), "a negative retry count was accepted");
    }

    #[tokio::test]
    async fn priority_accepts_urgent_and_rejects_unknown_values() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let stage = board_stage(&store, &project, "Backlog").await;
        let item = work_item(&store, &project, stage, "Ship it").await;

        sqlx::query("UPDATE work_items SET priority = 'urgent' WHERE id = $1")
            .bind(item)
            .execute(&store.pool)
            .await
            .expect("urgent is a valid priority");

        let rejected = sqlx::query("UPDATE work_items SET priority = 'critical' WHERE id = $1")
            .bind(item)
            .execute(&store.pool)
            .await;
        assert!(rejected.is_err(), "an unknown priority was accepted");
    }

    #[tokio::test]
    async fn a_work_item_has_at_most_one_attempt_in_flight() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let stage = board_stage(&store, &project, "In progress").await;
        let item = work_item(&store, &project, stage, "Ship it").await;

        let mut first = Attempt::new(&project, "one");
        first.work_item_id = Some(item);
        first.origin_stage_id = Some(stage);
        store.insert_attempt(first.clone()).await.unwrap();

        let mut second = Attempt::new(&project, "two");
        second.work_item_id = Some(item);
        let err = store.insert_attempt(second).await.unwrap_err();
        assert!(err.to_string().contains("constraint"), "{err}");

        // Once the first leaves the in-flight stages, the item is free again.
        let mut finished = first.clone();
        finished.stage = Stage::Deployed;
        finished.deployment = Some(deployment());
        store.update_attempt(finished).await.unwrap();

        let mut third = Attempt::new(&project, "three");
        third.work_item_id = Some(item);
        store.insert_attempt(third).await.unwrap();
    }

    #[tokio::test]
    async fn an_attempt_cannot_link_a_work_item_from_another_project() {
        let (_db, store) = store().await;
        let first = new_project("one");
        let second = new_project("two");
        store.insert_project(first.clone()).await.unwrap();
        store.insert_project(second.clone()).await.unwrap();
        let stage = board_stage(&store, &second, "Backlog").await;
        let foreign_item = work_item(&store, &second, stage, "Other").await;

        let mut attempt = Attempt::new(&first, "cross");
        attempt.work_item_id = Some(foreign_item);
        let err = store.insert_attempt(attempt).await.unwrap_err();
        assert!(err.to_string().contains("constraint"), "{err}");
    }

    #[tokio::test]
    async fn rename_project_updates_name_and_timestamp_only() {
        let (_db, store) = store().await;
        let project = new_project("notes");
        store.insert_project(project.clone()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;

        let mut renamed = project.clone();
        renamed.name = "Renamed".into();
        renamed.updated_at = crate::domain::now();
        assert!(store.update_project(renamed.clone()).await.unwrap());

        let loaded = store.get_project(project.id).await.unwrap().unwrap();
        assert_eq!(loaded.name, "Renamed");
        assert_eq!(loaded.slug, project.slug);
        assert_eq!(loaded.created_at, project.created_at);
        assert_eq!(loaded.updated_at, renamed.updated_at);
    }

    #[tokio::test]
    async fn soft_delete_hides_projects_and_their_attempts() {
        let (_db, store) = store().await;
        let live = new_project("live");
        let deleted = new_project("deleted");
        store.insert_project(live.clone()).await.unwrap();
        store.insert_project(deleted.clone()).await.unwrap();

        let live_attempt = Attempt::new(&live, "live");
        let deleted_attempt = Attempt::new(&deleted, "deleted");
        store.insert_attempt(live_attempt.clone()).await.unwrap();
        store.insert_attempt(deleted_attempt.clone()).await.unwrap();

        assert!(store
            .soft_delete_project(deleted.id, crate::domain::now())
            .await
            .unwrap());
        assert!(!store
            .soft_delete_project(deleted.id, crate::domain::now())
            .await
            .unwrap());

        assert!(store.get_project(deleted.id).await.unwrap().is_none());
        assert!(store
            .get_project_by_org_slug(deleted.org_id, "deleted")
            .await
            .unwrap()
            .is_none());
        let listed = store.list_projects().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, live.id);

        // A deleted project cannot be renamed either.
        let mut renamed = deleted.clone();
        renamed.name = "Back".into();
        assert!(!store.update_project(renamed).await.unwrap());

        assert!(store
            .get_attempt(deleted_attempt.id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.list_attempts(deleted.id).await.unwrap().len(),
            1,
            "attempt listing itself is not filtered; callers resolve the project first"
        );
        assert!(store.get_attempt(live_attempt.id).await.unwrap().is_some());

        assert_eq!(
            store.counts().await.unwrap(),
            Counts {
                projects: 1,
                attempts: 1
            }
        );
    }

    /// A session doing ordinary work holds a lock on an application table. A
    /// second `connect` on a current schema must not wait for it: before the
    /// schema was versioned, the DDL batch queued an ACCESS EXCLUSIVE `ALTER
    /// TABLE` behind that lock and, with the dispatch poller on the other side,
    /// deadlocked (SQLSTATE 40P01).
    #[tokio::test]
    async fn connect_on_a_current_schema_does_not_wait_for_table_locks() {
        let (db, _first) = store().await;

        let mut holder = sqlx::PgConnection::connect(db.url()).await.unwrap();
        sqlx::query("BEGIN").execute(&mut holder).await.unwrap();
        sqlx::query("LOCK TABLE projects IN ACCESS EXCLUSIVE MODE")
            .execute(&mut holder)
            .await
            .unwrap();

        let second = tokio::time::timeout(Duration::from_secs(5), PostgresStore::connect(db.url()))
            .await
            .expect("connect should not queue behind a lock held on an application table");
        second.unwrap();

        sqlx::query("ROLLBACK").execute(&mut holder).await.unwrap();
    }

    async fn table_exists(pool: &PgPool, table: &str) -> bool {
        sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(table)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    async fn marker_versions(pool: &PgPool) -> Vec<i32> {
        sqlx::query_scalar("SELECT version FROM workbench_schema ORDER BY version")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_connects_on_a_fresh_database_create_the_schema_once() {
        let db = TestDatabase::start().await;

        let connects: Vec<_> = (0..8)
            .map(|_| {
                let url = db.url().to_string();
                tokio::spawn(async move { PostgresStore::connect(&url).await })
            })
            .collect();
        let mut stores = Vec::new();
        for connect in connects {
            stores.push(
                connect
                    .await
                    .unwrap()
                    .expect("every connect should succeed"),
            );
        }

        let pool = stores[0].pool();
        assert!(table_exists(pool, "projects").await);
        assert_eq!(marker_versions(pool).await, vec![SCHEMA_VERSION]);
    }

    #[tokio::test]
    async fn stale_schema_version_fails_with_recreate_guidance_before_ddl() {
        let (db, store) = store().await;
        sqlx::query("DROP TABLE skills")
            .execute(store.pool())
            .await
            .unwrap();
        let found_version = SCHEMA_VERSION - 1;
        sqlx::query("UPDATE workbench_schema SET version = $1")
            .bind(found_version)
            .execute(store.pool())
            .await
            .unwrap();

        let error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("a stale schema version must be rejected"),
        };

        assert!(error.contains(&found_version.to_string()), "{error}");
        assert!(error.contains(&SCHEMA_VERSION.to_string()), "{error}");
        assert!(error.contains("does not migrate schemas"), "{error}");
        assert!(error.contains("must be dropped and recreated"), "{error}");
        assert!(!table_exists(store.pool(), "skills").await);
        assert_eq!(marker_versions(store.pool()).await, vec![found_version]);
    }

    #[tokio::test]
    async fn unversioned_application_table_fails_with_recreate_guidance_before_ddl() {
        let db = TestDatabase::start().await;
        let pool = PgPool::connect(db.url()).await.unwrap();
        sqlx::query("CREATE TABLE projects (id uuid PRIMARY KEY)")
            .execute(&pool)
            .await
            .unwrap();

        let error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("an unversioned application table must be rejected"),
        };

        assert!(error.contains("unversioned"), "{error}");
        assert!(error.contains(&SCHEMA_VERSION.to_string()), "{error}");
        assert!(error.contains("does not migrate schemas"), "{error}");
        assert!(error.contains("must be dropped and recreated"), "{error}");
        assert!(!table_exists(&pool, "workbench_schema").await);
        assert!(!table_exists(&pool, "skills").await);
    }

    /// Existing application tables without a current marker are refused.
    #[tokio::test]
    async fn connect_refuses_missing_or_stale_schema_markers() {
        let (db, store) = store().await;
        let pool = store.pool().clone();

        sqlx::query("DROP TABLE skills")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM workbench_schema")
            .execute(&pool)
            .await
            .unwrap();
        let unversioned_error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("a missing schema marker must be rejected"),
        };
        assert!(
            unversioned_error.contains("unversioned"),
            "{unversioned_error}"
        );
        assert!(!table_exists(&pool, "skills").await);
        assert!(marker_versions(&pool).await.is_empty());

        let found_version = 6;
        sqlx::query("INSERT INTO workbench_schema (version) VALUES ($1)")
            .bind(found_version)
            .execute(&pool)
            .await
            .unwrap();
        let stale_error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("a stale schema marker must be rejected"),
        };
        assert!(
            stale_error.contains(&found_version.to_string()),
            "{stale_error}"
        );
        assert!(!table_exists(&pool, "skills").await);
        assert_eq!(marker_versions(&pool).await, vec![found_version]);
    }

    #[tokio::test]
    async fn stale_schema_marker_does_not_restore_gate_columns_table_or_index() {
        let (db, store) = store().await;
        sqlx::query(
            "ALTER TABLE attempts DROP CONSTRAINT attempts_gate_decision_fk,
             DROP COLUMN gate_decision_id, DROP COLUMN gate_checkpoint",
        )
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query("DROP TABLE attempt_gate_decisions")
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("DROP INDEX IF EXISTS attempt_gate_decisions_by_attempt")
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("UPDATE workbench_schema SET version = version - 1")
            .execute(store.pool())
            .await
            .unwrap();

        let error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("a stale schema marker must be rejected"),
        };
        assert!(error.contains("does not migrate schemas"), "{error}");
        for column in ["gate_decision_id", "gate_checkpoint"] {
            let present: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM information_schema.columns
                 WHERE table_name='attempts' AND column_name=$1)",
            )
            .bind(column)
            .fetch_one(store.pool())
            .await
            .unwrap();
            assert!(!present, "unexpected attempts.{column}");
        }
        assert!(!table_exists(store.pool(), "attempt_gate_decisions").await);
        let index_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pg_indexes
             WHERE tablename='attempt_gate_decisions'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert_eq!(index_count, 0);
    }

    #[tokio::test]
    async fn stale_schema_marker_does_not_restore_gateway_inflight_tokens() {
        let (db, store) = store().await;
        sqlx::query("ALTER TABLE model_reservations DROP COLUMN inflight_tokens CASCADE")
            .execute(store.pool())
            .await
            .unwrap();
        sqlx::query("UPDATE workbench_schema SET version = version - 1")
            .execute(store.pool())
            .await
            .unwrap();

        let error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("a stale schema marker must be rejected"),
        };
        assert!(error.contains("does not migrate schemas"), "{error}");
        let column_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM information_schema.columns
             WHERE table_name = 'model_reservations' AND column_name = 'inflight_tokens')",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        let constraint_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_constraint
             WHERE conname = 'model_reservations_inflight_tokens_nonnegative')",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert!(!column_exists);
        assert!(!constraint_exists);
        assert_eq!(
            marker_versions(store.pool()).await,
            vec![SCHEMA_VERSION - 1]
        );
    }

    #[tokio::test]
    async fn stale_answer_event_schema_is_not_rewritten() {
        let (db, store) = store().await;
        sqlx::query(
            "ALTER TABLE decision_answer_events
             ADD COLUMN resulting_work_item_ids uuid[] DEFAULT '{}',
             ALTER COLUMN action SET DEFAULT '\"none\"'::jsonb,
             ALTER COLUMN normalized_input SET DEFAULT 'null'::jsonb,
             ALTER COLUMN produced SET DEFAULT '[{\"type\":\"no_action\"}]'::jsonb",
        )
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query("UPDATE workbench_schema SET version=version - 1")
            .execute(store.pool())
            .await
            .unwrap();

        let error = match PostgresStore::connect(db.url()).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("a stale schema marker must be rejected"),
        };
        assert!(error.contains("does not migrate schemas"), "{error}");
        let columns = sqlx::query(
            "SELECT column_name, column_default
             FROM information_schema.columns
             WHERE table_name='decision_answer_events'
               AND column_name = ANY($1)",
        )
        .bind(vec![
            "action".to_owned(),
            "normalized_input".to_owned(),
            "produced".to_owned(),
            "resulting_work_item_ids".to_owned(),
        ])
        .fetch_all(store.pool())
        .await
        .unwrap();
        assert_eq!(columns.len(), 4);
        for column in columns {
            let name: String = column.try_get("column_name").unwrap();
            let default: Option<String> = column.try_get("column_default").unwrap();
            assert!(default.is_some(), "{name} lost its old default");
        }
        let checks: Vec<String> = sqlx::query_scalar(
            "SELECT conname FROM pg_constraint
             WHERE conrelid='decision_answer_events'::regclass AND contype='c'
             ORDER BY conname",
        )
        .fetch_all(store.pool())
        .await
        .unwrap();
        for constraint in [
            "decision_answer_events_action_check",
            "decision_answer_events_answer_check",
            "decision_answer_events_produced_check",
        ] {
            assert!(checks.iter().any(|name| name == constraint));
        }
        assert_eq!(
            marker_versions(store.pool()).await,
            vec![SCHEMA_VERSION - 1]
        );
    }
}
