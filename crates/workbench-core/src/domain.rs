use crate::app_spec::AppSpec;
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use uuid::Uuid;

pub type ProjectId = Uuid;
pub type OrgId = Uuid;
pub type AttemptId = Uuid;
pub type PersonaId = Uuid;
pub type UserStoryId = Uuid;
pub type JobId = Uuid;
pub type DiscoveryRevisionId = Uuid;
pub type SnapshotDigest = String;

/// Default branch of a repository workbench provisions. Provisioning creates it
/// so it exists before the first attempt; attempts never move it.
pub const DEFAULT_BRANCH: &str = "main";

/// Branch an attempt's commit is pushed to. Attempts never write to a
/// repository's default branch; integration is a human or merge step.
pub fn attempt_branch(attempt: AttemptId) -> String {
    format!("attempt/{attempt}")
}

#[cfg(test)]
mod model_usage_tests {
    use super::{model_usage_month, ModelUsage};
    use chrono::{DateTime, NaiveDate, Utc};
    use uuid::Uuid;

    #[test]
    fn model_usage_serializes_attribution_and_utc_month() {
        let at = DateTime::parse_from_rfc3339("2026-03-01T00:30:00+02:00")
            .unwrap()
            .with_timezone(&Utc);
        let usage = ModelUsage {
            request_id: "response-1".into(),
            estimated: false,
            org_id: Uuid::nil(),
            project_id: Uuid::nil(),
            attempt_id: Uuid::nil(),
            provider: "example".into(),
            model: "model-v1".into(),
            input_tokens: 7,
            output_tokens: 11,
            month: model_usage_month(at),
            recorded_at: at,
        };
        assert_eq!(usage.month, NaiveDate::from_ymd_opt(2026, 2, 1).unwrap());
        assert_eq!(usage.total_tokens(), Some(18));
        let encoded = serde_json::to_value(&usage).unwrap();
        assert_eq!(encoded["month"], "2026-02-01");
        assert_eq!(
            serde_json::from_value::<ModelUsage>(encoded).unwrap(),
            usage
        );
    }
}
pub type ThreadId = Uuid;
pub type CodeWorkspaceId = Uuid;
pub type WorkerId = Uuid;
pub type LeaseId = Uuid;

/// A validated DNS hostname used by app ingress routes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hostname(String);

impl Hostname {
    pub fn parse(value: impl Into<String>) -> crate::Result<Self> {
        let value = value.into();
        if value.is_empty() || value.len() > 253 {
            return Err(crate::Error::InvalidRequest(
                "hostname must be between 1 and 253 characters".into(),
            ));
        }
        if value.ends_with('.') || !value.is_ascii() || value != value.to_ascii_lowercase() {
            return Err(crate::Error::InvalidRequest(
                "hostname must be lowercase ASCII without a trailing dot".into(),
            ));
        }
        for label in value.split('.') {
            if label.is_empty()
                || label.len() > 63
                || !label.as_bytes()[0].is_ascii_alphanumeric()
                || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            {
                return Err(crate::Error::InvalidRequest(format!(
                    "invalid hostname label: {label}"
                )));
            }
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn production(project: &str, org: &str, base: &Hostname) -> crate::Result<Self> {
        validate_app_slug(project)?;
        validate_app_slug(org)?;
        Self::parse(format!("{}.{}", app_label(project, org, 63), base.as_str()))
    }

    pub fn preview(
        attempt: AttemptId,
        project: &str,
        org: &str,
        base: &Hostname,
    ) -> crate::Result<Self> {
        validate_app_slug(project)?;
        validate_app_slug(org)?;
        let short_id = attempt.simple().to_string();
        let label = app_label(project, org, 63 - 12 - 2);
        Self::parse(format!("{}--{label}.{}", &short_id[..12], base.as_str()))
    }
}

fn app_label(project: &str, org: &str, limit: usize) -> String {
    let full = format!("{project}--{org}");
    if full.len() <= limit {
        return full;
    }

    use sha2::{Digest, Sha256};

    let hash: String = Sha256::digest(full.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let available = limit - 10;
    let mut project_len = available.div_ceil(2).min(project.len());
    let mut org_len = (available - project_len).min(org.len());
    project_len += (available - project_len - org_len).min(project.len() - project_len);
    org_len += (available - project_len - org_len).min(org.len() - org_len);
    format!(
        "{}--{}--{}",
        &project[..project_len],
        &org[..org_len],
        &hash[..6]
    )
}

impl TryFrom<String> for Hostname {
    type Error = crate::Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<Hostname> for String {
    fn from(value: Hostname) -> Self {
        value.0
    }
}

impl fmt::Display for Hostname {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn validate_app_slug(slug: &str) -> crate::Result<()> {
    if slug.contains("--")
        || slug.is_empty()
        || slug.len() > 63
        || !slug.as_bytes()[0].is_ascii_lowercase() && !slug.as_bytes()[0].is_ascii_digit()
        || !slug.as_bytes()[slug.len() - 1].is_ascii_lowercase()
            && !slug.as_bytes()[slug.len() - 1].is_ascii_digit()
        || !slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(crate::Error::InvalidRequest(
            "app slugs must be lowercase DNS labels without '--'".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod hostname_tests {
    use super::Hostname;
    use uuid::Uuid;

    #[test]
    fn app_hostnames_use_one_label_and_validate_lengths_and_slugs() {
        let base = Hostname::parse("apps.example.net").unwrap();
        assert_eq!(
            Hostname::production("shop", "acme", &base)
                .unwrap()
                .as_str(),
            "shop--acme.apps.example.net"
        );
        assert_eq!(
            Hostname::preview(Uuid::from_u128(1), "shop", "acme", &base)
                .unwrap()
                .as_str(),
            "000000000000--shop--acme.apps.example.net"
        );
        assert!(Hostname::production("two--parts", "acme", &base).is_err());
        assert!(Hostname::parse(format!("{}.example.net", "a".repeat(64))).is_err());
        assert!(Hostname::parse(format!("{}.{}", "a".repeat(63), "b".repeat(190))).is_err());
        assert!(Hostname::parse("Shop.example.net").is_err());
        assert!(Hostname::parse("shop..example.net").is_err());
    }

    #[test]
    fn long_app_slugs_are_truncated_stably_for_production_and_preview() {
        let base = Hostname::parse("apps.example.net").unwrap();
        let project = "project".repeat(9);
        let org = "organization".repeat(5) + "org";
        let production = Hostname::production(&project, &org, &base).unwrap();
        let preview = Hostname::preview(Uuid::from_u128(1), &project, &org, &base).unwrap();

        assert_eq!(
            production.as_str(),
            Hostname::production(&project, &org, &base)
                .unwrap()
                .as_str()
        );
        assert_eq!(
            preview.as_str(),
            Hostname::preview(Uuid::from_u128(1), &project, &org, &base)
                .unwrap()
                .as_str()
        );
        assert_eq!(production.as_str().split('.').next().unwrap().len(), 63);
        assert_eq!(preview.as_str().split('.').next().unwrap().len(), 63);
        assert!(production.as_str().contains("--"));
        assert!(preview.as_str().starts_with("000000000000--"));
        let production_hash = production
            .as_str()
            .split('.')
            .next()
            .unwrap()
            .rsplit("--")
            .next()
            .unwrap();
        let preview_hash = preview
            .as_str()
            .split('.')
            .next()
            .unwrap()
            .rsplit("--")
            .next()
            .unwrap();
        assert_eq!(production_hash, preview_hash);
        assert_eq!(production_hash.len(), 6);
        assert!(production_hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerIdentity {
    pub id: WorkerId,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub disabled_at: Option<DateTime<Utc>>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerToken {
    pub id: Uuid,
    pub worker_id: WorkerId,
    #[serde(skip)]
    pub token_hash: String,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for WorkerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkerToken")
            .field("id", &self.id)
            .field("worker_id", &self.worker_id)
            .field("token_hash", &"<redacted>")
            .field("created_at", &self.created_at)
            .field("revoked_at", &self.revoked_at)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedWorkerToken {
    pub token: WorkerToken,
    pub value: String,
}

impl fmt::Debug for CreatedWorkerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedWorkerToken")
            .field("token", &self.token)
            .field("value", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRecord {
    pub worker: WorkerIdentity,
    pub tokens: Vec<WorkerToken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptLease {
    pub id: LeaseId,
    pub attempt_id: AttemptId,
    pub worker_id: WorkerId,
    pub fencing_value: i64,
    pub expires_at: DateTime<Utc>,
    pub released_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptArtifactMetadata {
    pub attempt_id: AttemptId,
    pub kind: String,
    pub digest: String,
    pub byte_size: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseClaim {
    pub id: LeaseId,
    pub attempt_id: AttemptId,
    pub worker_id: WorkerId,
    pub fencing_value: i64,
}

impl From<&AttemptLease> for LeaseClaim {
    fn from(lease: &AttemptLease) -> Self {
        Self {
            id: lease.id,
            attempt_id: lease.attempt_id,
            worker_id: lease.worker_id,
            fencing_value: lease.fencing_value,
        }
    }
}

/// How a persona version entered the org library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Human,
    Assistant,
    Imported,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Assistant => "assistant",
            Self::Imported => "imported",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "human" => Self::Human,
            "assistant" => Self::Assistant,
            "imported" => Self::Imported,
            _ => return None,
        })
    }
}

/// Wall-clock time at microsecond precision.
///
/// Postgres stores `timestamptz` to microseconds, while `Utc::now()` is
/// nanosecond-precise on Linux. Truncating at the source keeps the value a
/// caller sees identical to the value that was stored, so a round trip is not
/// silently lossy.
pub fn now() -> DateTime<Utc> {
    let at = Utc::now();
    let micros = at.nanosecond() / 1_000 * 1_000;
    at.with_nanosecond(micros).unwrap_or(at)
}

/// Longest slug a project may own, including any numeric disambiguation suffix.
pub const MAX_SLUG_LEN: usize = 48;
pub const DEFAULT_SLUG: &str = "project";

/// How a project obtained its repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepositoryOrigin {
    /// Workbench created the repository when the project was created.
    Managed,
    /// The project points at a repository that already existed.
    Attached,
}

impl RepositoryOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            RepositoryOrigin::Managed => "managed",
            RepositoryOrigin::Attached => "attached",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "managed" => RepositoryOrigin::Managed,
            "attached" => RepositoryOrigin::Attached,
            _ => return None,
        })
    }
}

/// A named app that owns one git repository and one stable deployment URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub org_id: Uuid,
    pub slug: String,
    pub name: String,
    pub repository_url: String,
    pub repository_origin: RepositoryOrigin,
    pub url: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Set when the project is soft-deleted. Deleted projects are hidden from
    /// every read while their rows, repository, and deployments stay on disk.
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Current org-library persona content and its immutable version number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persona {
    pub id: PersonaId,
    pub org_id: Uuid,
    pub name: String,
    pub role: String,
    pub goals: Vec<String>,
    pub pains: Vec<String>,
    pub constraints: Vec<String>,
    pub version: i32,
    pub origin: Origin,
    pub created_by: String,
    pub updated_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

/// Mutable content submitted when creating or updating a persona.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaContent {
    pub name: String,
    pub role: String,
    pub goals: Vec<String>,
    pub pains: Vec<String>,
    pub constraints: Vec<String>,
}

/// Immutable content and attribution for one persona version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaVersion {
    pub persona_id: PersonaId,
    pub version: i32,
    pub name: String,
    pub role: String,
    pub goals: Vec<String>,
    pub pains: Vec<String>,
    pub constraints: Vec<String>,
    pub origin: Origin,
    pub created_by: String,
    pub updated_by: String,
    pub created_at: DateTime<Utc>,
}

/// A project's pin to one version of an org persona.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterEntry {
    pub project_id: ProjectId,
    pub persona_id: PersonaId,
    pub persona_version: i32,
    pub persona: Persona,
    pub attached_at: DateTime<Utc>,
}

/// One project story describing a user goal and its completion criteria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserStory {
    pub id: UserStoryId,
    pub project_id: ProjectId,
    pub persona_id: PersonaId,
    pub title: String,
    pub as_a: String,
    pub i_want: String,
    pub so_that: String,
    pub acceptance_criteria: Vec<String>,
    pub priority: Priority,
    pub created_by: String,
    pub updated_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserStoryContent {
    pub persona_id: PersonaId,
    pub title: String,
    pub as_a: String,
    pub i_want: String,
    pub so_that: String,
    pub acceptance_criteria: Vec<String>,
    pub priority: Priority,
}

/// A project job-to-be-done record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub project_id: ProjectId,
    pub persona_id: Option<PersonaId>,
    pub situation: String,
    pub motivation: String,
    pub outcome: String,
    pub workaround: Option<String>,
    pub created_by: String,
    pub updated_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobContent {
    pub persona_id: Option<PersonaId>,
    pub situation: String,
    pub motivation: String,
    pub outcome: String,
    pub workaround: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DiscoveryBatchOperation {
    CreatePersona(Persona),
    UpdatePersona {
        org_id: Uuid,
        persona_id: PersonaId,
        base_version: i32,
        content: PersonaContent,
        updated_by: String,
    },
    ArchivePersona {
        org_id: Uuid,
        persona_id: PersonaId,
        archived_by: String,
    },
    AttachPersona {
        project_id: ProjectId,
        persona_id: PersonaId,
        version: Option<i32>,
    },
    DetachPersona {
        project_id: ProjectId,
        persona_id: PersonaId,
    },
    CreateStory {
        project_id: ProjectId,
        content: UserStoryContent,
        created_by: String,
    },
    UpdateStory {
        project_id: ProjectId,
        story_id: UserStoryId,
        content: UserStoryContent,
        updated_by: String,
    },
    ArchiveStory {
        project_id: ProjectId,
        story_id: UserStoryId,
        archived_by: String,
    },
    CreateJob {
        project_id: ProjectId,
        content: JobContent,
        created_by: String,
    },
    UpdateJob {
        project_id: ProjectId,
        job_id: JobId,
        content: JobContent,
        updated_by: String,
    },
    ArchiveJob {
        project_id: ProjectId,
        job_id: JobId,
        archived_by: String,
    },
}

impl DiscoveryBatchOperation {
    pub(crate) fn normalized_input(&self) -> serde_json::Value {
        use DiscoveryBatchOperation as Operation;
        match self {
            Operation::CreatePersona(persona) => serde_json::json!({
                "type": "create_persona",
                "org_id": persona.org_id,
                "name": persona.name,
                "role": persona.role,
                "goals": persona.goals,
                "pains": persona.pains,
                "constraints": persona.constraints,
            }),
            Operation::UpdatePersona {
                org_id,
                persona_id,
                base_version,
                content,
                ..
            } => serde_json::json!({
                "type": "update_persona", "org_id": org_id, "persona_id": persona_id,
                "base_version": base_version, "content": content,
            }),
            Operation::ArchivePersona {
                org_id, persona_id, ..
            } => serde_json::json!({
                "type": "archive_persona", "org_id": org_id, "persona_id": persona_id,
            }),
            Operation::AttachPersona {
                project_id,
                persona_id,
                version,
            } => serde_json::json!({
                "type": "attach_persona", "project_id": project_id, "persona_id": persona_id,
                "version": version,
            }),
            Operation::DetachPersona {
                project_id,
                persona_id,
            } => serde_json::json!({
                "type": "detach_persona", "project_id": project_id, "persona_id": persona_id,
            }),
            Operation::CreateStory {
                project_id,
                content,
                ..
            } => serde_json::json!({
                "type": "create_story", "project_id": project_id, "content": content,
            }),
            Operation::UpdateStory {
                project_id,
                story_id,
                content,
                ..
            } => serde_json::json!({
                "type": "update_story", "project_id": project_id, "story_id": story_id,
                "content": content,
            }),
            Operation::ArchiveStory {
                project_id,
                story_id,
                ..
            } => serde_json::json!({
                "type": "archive_story", "project_id": project_id, "story_id": story_id,
            }),
            Operation::CreateJob {
                project_id,
                content,
                ..
            } => serde_json::json!({
                "type": "create_job", "project_id": project_id, "content": content,
            }),
            Operation::UpdateJob {
                project_id,
                job_id,
                content,
                ..
            } => serde_json::json!({
                "type": "update_job", "project_id": project_id, "job_id": job_id,
                "content": content,
            }),
            Operation::ArchiveJob {
                project_id, job_id, ..
            } => serde_json::json!({
                "type": "archive_job", "project_id": project_id, "job_id": job_id,
            }),
        }
    }
}

/// A project's current roster, live stories and live jobs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryWorkingSet {
    pub roster: Vec<RosterEntry>,
    pub stories: Vec<UserStory>,
    pub jobs: Vec<Job>,
}

impl DiscoveryWorkingSet {
    /// Returns this snapshot in its stable storage order.
    pub fn canonicalized(mut self) -> Self {
        self.roster.sort_by(|left, right| {
            (&left.persona.name, left.persona_id).cmp(&(&right.persona.name, right.persona_id))
        });
        self.stories.sort_by(|left, right| {
            let priority_order = |priority| match priority {
                Priority::Must => 0,
                Priority::Should => 1,
                Priority::Could => 2,
                _ => 3,
            };
            (priority_order(left.priority), &left.title, left.id).cmp(&(
                priority_order(right.priority),
                &right.title,
                right.id,
            ))
        });
        self.jobs.sort_by(|left, right| {
            (left.persona_id, &left.situation, left.id).cmp(&(
                right.persona_id,
                &right.situation,
                right.id,
            ))
        });
        self
    }

    /// Hashes only content fields after sorting collections into a stable order.
    pub fn canonical_digest(&self) -> SnapshotDigest {
        #[derive(Serialize)]
        struct Content<'a> {
            roster: Vec<RosterContent<'a>>,
            stories: Vec<StoryContent<'a>>,
            jobs: Vec<JobContentHash<'a>>,
        }
        #[derive(Serialize)]
        struct RosterContent<'a> {
            persona_id: PersonaId,
            version: i32,
            name: &'a str,
            role: &'a str,
            goals: &'a [String],
            pains: &'a [String],
            constraints: &'a [String],
        }
        #[derive(Serialize)]
        struct StoryContent<'a> {
            id: UserStoryId,
            persona_id: PersonaId,
            title: &'a str,
            as_a: &'a str,
            i_want: &'a str,
            so_that: &'a str,
            acceptance_criteria: &'a [String],
            priority: Priority,
        }
        #[derive(Serialize)]
        struct JobContentHash<'a> {
            id: JobId,
            persona_id: Option<PersonaId>,
            situation: &'a str,
            motivation: &'a str,
            outcome: &'a str,
            workaround: Option<&'a str>,
        }
        let snapshot = self.clone().canonicalized();
        let content = Content {
            roster: snapshot
                .roster
                .iter()
                .map(|entry| RosterContent {
                    persona_id: entry.persona_id,
                    version: entry.persona_version,
                    name: &entry.persona.name,
                    role: &entry.persona.role,
                    goals: &entry.persona.goals,
                    pains: &entry.persona.pains,
                    constraints: &entry.persona.constraints,
                })
                .collect(),
            stories: snapshot
                .stories
                .iter()
                .map(|story| StoryContent {
                    id: story.id,
                    persona_id: story.persona_id,
                    title: &story.title,
                    as_a: &story.as_a,
                    i_want: &story.i_want,
                    so_that: &story.so_that,
                    acceptance_criteria: &story.acceptance_criteria,
                    priority: story.priority,
                })
                .collect(),
            jobs: snapshot
                .jobs
                .iter()
                .map(|job| JobContentHash {
                    id: job.id,
                    persona_id: job.persona_id,
                    situation: &job.situation,
                    motivation: &job.motivation,
                    outcome: &job.outcome,
                    workaround: job.workaround.as_deref(),
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&content).expect("working set serialization is infallible");
        format!("sha256:{}", crate::webhook::sha256_hex(&bytes))
    }
}

/// One immutable snapshot of a project's discovery working set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRevision {
    pub id: DiscoveryRevisionId,
    pub project_id: ProjectId,
    pub counter: i64,
    pub snapshot: DiscoveryWorkingSet,
    pub digest: SnapshotDigest,
    pub persona_versions: Vec<PinnedPersonaVersion>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
}

/// Renders the immutable discovery snapshot as the stable product intent section.
pub fn render_product_intent(revision: &DiscoveryRevision) -> String {
    use std::fmt::Write;

    let snapshot = revision.snapshot.clone().canonicalized();
    let mut output = format!("## Product intent\n\nRevision: {}\n", revision.counter);
    match (revision.approved_by.as_deref(), revision.approved_at) {
        (Some(actor), Some(at)) => {
            let _ = writeln!(
                output,
                "Approved by {} at {}.\n",
                product_intent_text(actor),
                at.to_rfc3339()
            );
        }
        _ => output.push_str("This revision is not approved.\n\n"),
    }
    if snapshot.roster.is_empty() && snapshot.stories.is_empty() && snapshot.jobs.is_empty() {
        output.push_str("No personas, stories or jobs are recorded.\n");
        return output;
    }

    for entry in &snapshot.roster {
        let persona = &entry.persona;
        let _ = writeln!(
            output,
            "### {}\n\nRole: {}\n",
            product_intent_text(&persona.name),
            product_intent_text(&persona.role)
        );
        render_list(&mut output, "Goals", &persona.goals);
        render_list(&mut output, "Pains", &persona.pains);
        render_list(&mut output, "Constraints", &persona.constraints);

        let mut stories: Vec<_> = snapshot
            .stories
            .iter()
            .filter(|story| story.persona_id == entry.persona_id)
            .collect();
        stories.sort_by(|a, b| {
            (priority_order(a.priority), &a.title, a.id).cmp(&(
                priority_order(b.priority),
                &b.title,
                b.id,
            ))
        });
        if !stories.is_empty() {
            output.push_str("Stories:\n");
            for story in stories {
                let _ = writeln!(
                    output,
                    "- [{}] {}\n  As {}, I want {}, so that {}.",
                    priority_label(story.priority),
                    product_intent_text(&story.title),
                    product_intent_text(&story.as_a),
                    product_intent_text(&story.i_want),
                    product_intent_text(&story.so_that)
                );
                for (index, criterion) in story.acceptance_criteria.iter().enumerate() {
                    let _ = writeln!(
                        output,
                        "  {}. {}",
                        index + 1,
                        product_intent_text(criterion)
                    );
                }
            }
        }
        if !output.ends_with("\n\n") {
            output.push('\n');
        }
    }
    let persona_names: std::collections::HashMap<_, _> = snapshot
        .roster
        .iter()
        .map(|entry| (entry.persona_id, entry.persona.name.as_str()))
        .collect();
    let mut jobs: Vec<_> = snapshot.jobs.iter().collect();
    jobs.sort_by(|a, b| {
        (
            a.persona_id
                .and_then(|id| persona_names.get(&id).copied())
                .unwrap_or("Unassigned"),
            &a.situation,
            a.id,
        )
            .cmp(&(
                b.persona_id
                    .and_then(|id| persona_names.get(&id).copied())
                    .unwrap_or("Unassigned"),
                &b.situation,
                b.id,
            ))
    });
    if !jobs.is_empty() {
        output.push_str("### Jobs to be done\n\n");
        for job in jobs {
            let persona = job
                .persona_id
                .and_then(|id| persona_names.get(&id).copied())
                .unwrap_or("Unassigned");
            let _ = writeln!(
                output,
                "- {}: when {}, {} to {}.{}",
                product_intent_text(persona),
                product_intent_text(&job.situation),
                product_intent_text(&job.motivation),
                product_intent_text(&job.outcome),
                job.workaround
                    .as_ref()
                    .map(|value| format!(" Workaround: {}", product_intent_text(value)))
                    .unwrap_or_default()
            );
        }
    }
    output.trim_end().to_owned() + "\n"
}

fn render_list(output: &mut String, heading: &str, values: &[String]) {
    use std::fmt::Write;
    let _ = writeln!(output, "{heading}:");
    for value in values {
        let _ = writeln!(output, "- {}", product_intent_text(value));
    }
    output.push('\n');
}

/// Removes Markdown structures that could impersonate factory-owned spec sections.
pub fn sanitize_spec_remainder(input: &str) -> String {
    let input = strip_outer_markdown_fence(input.trim());
    let mut lines = Vec::new();
    for line in input.lines() {
        let trimmed = line.trim_start();
        let lowercase = trimmed.to_ascii_lowercase();
        if lowercase.starts_with("revision:") || lowercase.starts_with("approved by") {
            continue;
        }

        let indent = &line[..line.len() - trimmed.len()];
        let hash_count = trimmed.bytes().take_while(|byte| *byte == b'#').count();
        let heading = (1..=6)
            .contains(&hash_count)
            .then(|| trimmed[hash_count..].strip_prefix(' '))
            .flatten();
        if let Some(heading) = heading {
            let heading = heading.trim().trim_end_matches('#').trim();
            if heading.eq_ignore_ascii_case("product intent") {
                lines.push(format!("{indent}\\{trimmed}"));
            } else if hash_count <= 2 {
                lines.push(format!("{indent}###{rest}", rest = &trimmed[hash_count..]));
            } else {
                lines.push(line.to_string());
            }
        } else {
            lines.push(line.to_string());
        }
    }
    lines.join("\n").trim().to_string()
}

fn strip_outer_markdown_fence(input: &str) -> String {
    let lines: Vec<_> = input.lines().collect();
    if lines.len() >= 2
        && lines[0].trim_start().starts_with("```")
        && lines.last().is_some_and(|line| line.trim() == "```")
    {
        return lines[1..lines.len() - 1].join("\n");
    }
    input.to_string()
}

fn product_intent_text(value: &str) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut output = String::with_capacity(collapsed.len());
    let characters: Vec<_> = collapsed.chars().collect();
    let ordered_list_dot = characters
        .iter()
        .take_while(|character| character.is_ascii_digit())
        .count();
    let ordered_list_dot = (ordered_list_dot > 0 && characters.get(ordered_list_dot) == Some(&'.'))
        .then_some(ordered_list_dot);
    for (index, character) in characters.into_iter().enumerate() {
        let escape = match character {
            '\\' | '`' | '|' => true,
            '#' | '-' | '*' | '+' | '>' if index == 0 => true,
            '.' if ordered_list_dot == Some(index) => true,
            _ => false,
        };
        if escape {
            output.push('\\');
        }
        output.push(character);
    }
    output
}

fn priority_order(priority: Priority) -> u8 {
    match priority {
        Priority::Must => 0,
        Priority::Should => 1,
        Priority::Could => 2,
        _ => 3,
    }
}

fn priority_label(priority: Priority) -> &'static str {
    match priority {
        Priority::Must => "must",
        Priority::Should => "should",
        Priority::Could => "could",
        _ => "other",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedPersonaVersion {
    pub persona_id: PersonaId,
    pub version: i32,
}

/// A durable tenant and its globally unique URL slug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Org {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

/// An org and the caller's stored membership role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgWithRole {
    #[serde(flatten)]
    pub org: Org,
    pub role: Role,
}

impl Org {
    /// Builds a live org with a new UUID and matching creation and update times.
    pub fn new(
        slug: impl Into<String>,
        name: impl Into<String>,
        created_by: impl Into<String>,
    ) -> Self {
        let now = now();
        Self {
            id: Uuid::new_v4(),
            slug: slug.into(),
            name: name.into(),
            created_by: created_by.into(),
            created_at: now,
            updated_at: now,
            deleted_at: None,
        }
    }
}

/// A subject's role within an org. Ordering follows increasing capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Member,
    Admin,
    Owner,
}

impl Role {
    /// Returns the stable database and JSON value for this role.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Member => "member",
            Role::Admin => "admin",
            Role::Owner => "owner",
        }
    }

    /// Parses one of the stable role values, returning `None` for unknown values.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "member" => Role::Member,
            "admin" => Role::Admin,
            "owner" => Role::Owner,
            _ => return None,
        })
    }
}

/// One subject's membership in an org.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Membership {
    pub org_id: Uuid,
    pub subject: String,
    pub username: String,
    pub role: Role,
    pub created_at: DateTime<Utc>,
}

impl Membership {
    /// Builds a membership with the current creation time.
    pub fn new(
        org_id: Uuid,
        subject: impl Into<String>,
        username: impl Into<String>,
        role: Role,
    ) -> Self {
        Self {
            org_id,
            subject: subject.into(),
            username: username.into(),
            role,
            created_at: now(),
        }
    }
}

/// Invite metadata. The token hash is only used for lookup and is never exposed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub id: Uuid,
    pub org_id: Uuid,
    pub role: Role,
    #[serde(skip)]
    pub token_hash: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub redeemed_by: Option<String>,
    pub redeemed_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

impl Invite {
    /// Builds invite metadata; `token_hash` must be a digest, never the raw token.
    pub fn new(
        org_id: Uuid,
        role: Role,
        created_by: impl Into<String>,
        token_hash: impl Into<String>,
        created_at: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            org_id,
            role,
            token_hash: token_hash.into(),
            created_by: created_by.into(),
            created_at,
            expires_at,
            redeemed_by: None,
            redeemed_at: None,
            revoked_at: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedInvite {
    pub invite: Invite,
    pub token: String,
}

impl fmt::Debug for CreatedInvite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedInvite")
            .field("invite", &self.invite)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl fmt::Debug for Invite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invite")
            .field("id", &self.id)
            .field("org_id", &self.org_id)
            .field("role", &self.role)
            .field("token_hash", &"<redacted>")
            .field("created_by", &self.created_by)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field("redeemed_by", &self.redeemed_by)
            .field("redeemed_at", &self.redeemed_at)
            .field("revoked_at", &self.revoked_at)
            .finish()
    }
}

/// A user's persisted API credential. Its hash is omitted from serialization.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiToken {
    pub id: Uuid,
    pub subject: String,
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

impl ApiToken {
    /// Builds persisted token metadata; `token_hash` must be a digest, never the raw value.
    pub fn new(
        id: impl Into<Uuid>,
        subject: impl Into<String>,
        name: impl Into<String>,
        token_hash: impl Into<String>,
        created_at: DateTime<Utc>,
    ) -> Self {
        Self {
            id: id.into(),
            subject: subject.into(),
            name: name.into(),
            token_hash: token_hash.into(),
            created_at,
            revoked_at: None,
        }
    }
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiToken")
            .field("id", &self.id)
            .field("subject", &self.subject)
            .field("name", &self.name)
            .field("token_hash", &"<redacted>")
            .field("created_at", &self.created_at)
            .field("revoked_at", &self.revoked_at)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedApiToken {
    pub token: ApiToken,
    pub value: String,
}

impl fmt::Debug for CreatedApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedApiToken")
            .field("token", &self.token)
            .field("value", &"<redacted>")
            .finish()
    }
}

/// Authenticated caller plus the memberships resolved for that subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub subject: String,
    pub username: String,
    pub memberships: Vec<Membership>,
    /// Set only when authentication is disabled; never derived from a subject.
    #[serde(skip)]
    pub local: bool,
}

impl Actor {
    /// The caller when authentication is disabled: no subject to check.
    pub fn local() -> Self {
        Self {
            local: true,
            ..Self::new("local", "local", Vec::new())
        }
    }

    /// Builds an actor with the memberships already resolved for its subject.
    pub fn new(
        subject: impl Into<String>,
        username: impl Into<String>,
        memberships: Vec<Membership>,
    ) -> Self {
        Self {
            subject: subject.into(),
            username: username.into(),
            memberships,
            local: false,
        }
    }
}

impl Project {
    pub fn new(
        slug: impl Into<String>,
        name: impl Into<String>,
        repository_url: impl Into<String>,
    ) -> Self {
        Self::with_origin(slug, name, repository_url, RepositoryOrigin::Managed)
    }

    /// A project bound to an existing repository that workbench did not create.
    pub fn attached(
        slug: impl Into<String>,
        name: impl Into<String>,
        repository_url: impl Into<String>,
    ) -> Self {
        Self::with_origin(slug, name, repository_url, RepositoryOrigin::Attached)
    }

    pub fn with_origin(
        slug: impl Into<String>,
        name: impl Into<String>,
        repository_url: impl Into<String>,
        repository_origin: RepositoryOrigin,
    ) -> Self {
        let slug = slug.into();
        let now = now();
        Self {
            id: Uuid::new_v4(),
            org_id: Uuid::nil(),
            url: app_url(&slug),
            slug,
            name: name.into(),
            repository_url: repository_url.into(),
            repository_origin,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        }
    }

    pub fn with_org(
        org_id: Uuid,
        org_slug: &str,
        slug: impl Into<String>,
        name: impl Into<String>,
        repository_url: impl Into<String>,
        repository_origin: RepositoryOrigin,
    ) -> Self {
        let mut project = Self::with_origin(slug, name, repository_url, repository_origin);
        project.org_id = org_id;
        project.url = org_app_url(org_slug, &project.slug);
        project
    }
}

/// URL used by standalone project values that have no org context.
pub fn app_url(slug: &str) -> String {
    format!("/apps/projects/{slug}/")
}

/// Stable app URL for a project within an org.
pub fn org_app_url(org_slug: &str, project_slug: &str) -> String {
    format!("/apps/{org_slug}/{project_slug}/")
}

/// What a caller asks the agent to generate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerationRequest {
    pub prompt: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub result_contract: String,
}

/// Pipeline position of an attempt. `Failed` is terminal; so is `Deployed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Queued,
    Specifying,
    Generating,
    Building,
    Deploying,
    AwaitingSpec,
    AwaitingPreview,
    AwaitingOperatorReview,
    AwaitingPromote,
    Deployed,
    Failed,
}

impl Stage {
    pub fn is_terminal(self) -> bool {
        matches!(self, Stage::Deployed | Stage::Failed)
    }

    /// Wire value, also used as the stored `stage` column.
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Queued => "queued",
            Stage::Specifying => "specifying",
            Stage::Generating => "generating",
            Stage::Building => "building",
            Stage::Deploying => "deploying",
            Stage::AwaitingSpec => "awaiting_spec",
            Stage::AwaitingPreview => "awaiting_preview",
            Stage::AwaitingOperatorReview => "awaiting_operator_review",
            Stage::AwaitingPromote => "awaiting_promote",
            Stage::Deployed => "deployed",
            Stage::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "queued" => Stage::Queued,
            "specifying" => Stage::Specifying,
            "generating" => Stage::Generating,
            "building" => Stage::Building,
            "deploying" => Stage::Deploying,
            "awaiting_spec" => Stage::AwaitingSpec,
            "awaiting_preview" => Stage::AwaitingPreview,
            "awaiting_operator_review" => Stage::AwaitingOperatorReview,
            "awaiting_promote" => Stage::AwaitingPromote,
            "deployed" => Stage::Deployed,
            "failed" => Stage::Failed,
            _ => return None,
        })
    }

    pub fn allows_worker_transition(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Stage::Specifying,
                Stage::Specifying | Stage::Generating | Stage::Failed
            ) | (
                Stage::Generating,
                Stage::Generating | Stage::Building | Stage::Failed
            ) | (Stage::Building, Stage::Building | Stage::Failed)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogLine {
    pub at: DateTime<Utc>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionKind {
    Direction,
    WordingDrift,
    DefaultApplied,
    SpecMismatch,
    SpecConflict,
    CustomerQuestion,
    DataGap,
}

impl DecisionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direction => "direction",
            Self::WordingDrift => "wording-drift",
            Self::DefaultApplied => "default-applied",
            Self::SpecMismatch => "spec-mismatch",
            Self::SpecConflict => "spec-conflict",
            Self::CustomerQuestion => "customer-question",
            Self::DataGap => "data-gap",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "direction" => Self::Direction,
            "wording-drift" => Self::WordingDrift,
            "default-applied" => Self::DefaultApplied,
            "spec-mismatch" => Self::SpecMismatch,
            "spec-conflict" => Self::SpecConflict,
            "customer-question" => Self::CustomerQuestion,
            "data-gap" => Self::DataGap,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionAudience {
    Member,
    Customer,
    Operator,
}

impl DecisionAudience {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Customer => "customer",
            Self::Operator => "operator",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionEvidence {
    pub source: String,
    pub detail: String,
    #[serde(default)]
    pub location: Option<String>,
}

/// A specification fact available to deterministic reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecSignal {
    RequiredFile { path: String },
    Semantic { id: String, statement: String },
}

/// An implementation fact available to deterministic reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImplementationSignal {
    File { path: String },
    Semantic { id: String, statement: String },
}

/// A deterministic disagreement with enough provenance to file a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciliationConflict {
    pub subject: String,
    pub question: String,
    pub evidence: Vec<DecisionEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionBlockingLevel {
    BlocksWork,
    BlocksRelease,
    Informational,
}

impl DecisionBlockingLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BlocksWork => "blocks-work",
            Self::BlocksRelease => "blocks-release",
            Self::Informational => "informational",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentDecision {
    pub kind: DecisionKind,
    pub question: String,
    pub evidence: Vec<DecisionEvidence>,
    pub options: Vec<DecisionOption>,
    #[serde(default)]
    pub default_applied: Option<String>,
    pub blocking: DecisionBlockingLevel,
    pub audience: DecisionAudience,
    #[serde(default)]
    pub scenario_id: Option<String>,
    #[serde(default)]
    pub discovery_record_id: Option<String>,
    #[serde(default)]
    pub affected_work_item_ids: Vec<WorkItemId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecMismatch {
    pub question: String,
    pub evidence: Vec<DecisionEvidence>,
    pub blocking: DecisionBlockingLevel,
    pub audience: DecisionAudience,
    #[serde(default)]
    pub scenario_id: Option<String>,
    #[serde(default)]
    pub discovery_record_id: Option<String>,
    #[serde(default)]
    pub affected_work_item_ids: Vec<WorkItemId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResult {
    pub decisions: Vec<AgentDecision>,
    pub spec_mismatches: Vec<SpecMismatch>,
}

impl AgentResult {
    pub fn empty() -> Self {
        Self {
            decisions: Vec::new(),
            spec_mismatches: Vec::new(),
        }
    }

    pub fn from_json(json: &str) -> crate::Result<Self> {
        let result: Self = serde_json::from_str(json)
            .map_err(|error| crate::Error::Agent(format!("invalid result payload: {error}")))?;
        result.validate()?;
        Ok(result)
    }

    pub fn validate(&self) -> crate::Result<()> {
        if let Some(error) = self.validation_errors().into_iter().next() {
            return Err(crate::Error::Agent(error));
        }
        Ok(())
    }

    pub fn validation_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();
        for (index, decision) in self.decisions.iter().enumerate() {
            if decision.kind == DecisionKind::SpecConflict {
                errors.push(format!(
                    "decisions[{index}]: spec conflicts must be produced by reconciliation"
                ));
                continue;
            }
            if decision.kind == DecisionKind::SpecMismatch {
                errors.push(format!(
                    "decisions[{index}]: spec mismatches must use the spec_mismatches array"
                ));
                continue;
            }
            if let Err(error) = validate_agent_entry(AgentEntryValidation {
                kind: decision.kind,
                question: &decision.question,
                evidence: &decision.evidence,
                options: &decision.options,
                default_applied: decision.default_applied.as_deref(),
                scenario_id: decision.scenario_id.as_deref(),
                discovery_record_id: decision.discovery_record_id.as_deref(),
            }) {
                errors.push(format!("decisions[{index}]: {error}"));
            }
        }
        for (index, mismatch) in self.spec_mismatches.iter().enumerate() {
            if let Err(error) = validate_agent_entry(AgentEntryValidation {
                kind: DecisionKind::SpecMismatch,
                question: &mismatch.question,
                evidence: &mismatch.evidence,
                options: &[],
                default_applied: None,
                scenario_id: mismatch.scenario_id.as_deref(),
                discovery_record_id: mismatch.discovery_record_id.as_deref(),
            }) {
                errors.push(format!("spec_mismatches[{index}]: {error}"));
            }
        }
        errors
    }
}

const MAX_DECISION_QUESTION_LENGTH: usize = 4_000;
const MAX_DECISION_EVIDENCE_SOURCE_LENGTH: usize = 200;
const MAX_DECISION_EVIDENCE_DETAIL_LENGTH: usize = 4_000;
const MAX_DECISION_LOCATION_LENGTH: usize = 1_000;
const MAX_DECISION_OPTION_VALUE_LENGTH: usize = 200;
const MAX_DECISION_OPTION_LABEL_LENGTH: usize = 500;
const MAX_DECISION_DEFAULT_LENGTH: usize = 200;
const MAX_DECISION_SUBJECT_ID_LENGTH: usize = 200;

struct AgentEntryValidation<'a> {
    kind: DecisionKind,
    question: &'a str,
    evidence: &'a [DecisionEvidence],
    options: &'a [DecisionOption],
    default_applied: Option<&'a str>,
    scenario_id: Option<&'a str>,
    discovery_record_id: Option<&'a str>,
}

fn validate_agent_entry(entry: AgentEntryValidation<'_>) -> crate::Result<()> {
    let AgentEntryValidation {
        kind,
        question,
        evidence,
        options,
        default_applied,
        scenario_id,
        discovery_record_id,
    } = entry;
    let valid_evidence = !evidence.is_empty()
        && evidence.iter().all(|item| {
            !item.source.trim().is_empty()
                && item.source.len() <= MAX_DECISION_EVIDENCE_SOURCE_LENGTH
                && !item.detail.trim().is_empty()
                && item.detail.len() <= MAX_DECISION_EVIDENCE_DETAIL_LENGTH
                && item
                    .location
                    .as_ref()
                    .is_none_or(|location| location.len() <= MAX_DECISION_LOCATION_LENGTH)
        });
    let valid_options = options.iter().all(|option| {
        !option.value.trim().is_empty()
            && option.value.len() <= MAX_DECISION_OPTION_VALUE_LENGTH
            && !option.label.trim().is_empty()
            && option.label.len() <= MAX_DECISION_OPTION_LABEL_LENGTH
    });
    let unique_option_values = options
        .iter()
        .map(|option| option.value.trim())
        .collect::<std::collections::HashSet<_>>()
        .len()
        == options.len();
    let valid_kind_fields = match kind {
        DecisionKind::Direction => !options.is_empty(),
        DecisionKind::DefaultApplied => default_applied.is_some(),
        DecisionKind::WordingDrift | DecisionKind::SpecMismatch | DecisionKind::SpecConflict => {
            true
        }
        DecisionKind::CustomerQuestion | DecisionKind::DataGap => false,
    };
    if question.trim().is_empty()
        || question.len() > MAX_DECISION_QUESTION_LENGTH
        || !valid_evidence
        || !valid_options
        || !unique_option_values
        || !valid_kind_fields
        || default_applied.is_some_and(|value| {
            value.trim().is_empty()
                || value.len() > MAX_DECISION_DEFAULT_LENGTH
                || !options.iter().any(|option| option.value == value)
        })
        || scenario_id
            .is_some_and(|id| id.trim().is_empty() || id.len() > MAX_DECISION_SUBJECT_ID_LENGTH)
        || discovery_record_id
            .is_some_and(|id| id.trim().is_empty() || id.len() > MAX_DECISION_SUBJECT_ID_LENGTH)
    {
        return Err(crate::Error::Agent("invalid decision result entry".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionAnswerState {
    Open,
    Answered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionAnswer {
    pub answer: String,
    pub answered_by: String,
    pub answered_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionAnswerAction {
    SpecChange,
    CodeFix,
    Clarification,
    DiscoveryBatch,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionProducedReference {
    BoardItem { id: WorkItemId },
    DiscoveryEntity { kind: DiscoveryEntityKind, id: Uuid },
    NoAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryEntityKind {
    Persona,
    Story,
    Job,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionWorkItemDraft {
    pub title: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionAnswerCommand {
    pub answer: String,
    pub action: DecisionAnswerAction,
    pub normalized_input: serde_json::Value,
    pub work_items: Vec<DecisionWorkItemDraft>,
    pub discovery_references: Vec<DecisionProducedReference>,
    pub discovery_operations: Vec<DiscoveryBatchOperation>,
    #[serde(default)]
    pub actor_context: Option<DecisionAnswerActorContext>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionAnswerActorContext {
    pub contact_id: Uuid,
    pub sheet_id: Uuid,
}

impl DecisionAnswerCommand {
    pub fn from_board_items(
        answer: impl Into<String>,
        work_items: &[DecisionWorkItemDraft],
    ) -> Self {
        Self {
            answer: answer.into(),
            action: if work_items.is_empty() {
                DecisionAnswerAction::None
            } else {
                DecisionAnswerAction::CodeFix
            },
            normalized_input: serde_json::to_value(work_items).unwrap_or(serde_json::Value::Null),
            work_items: work_items.to_vec(),
            discovery_references: Vec::new(),
            discovery_operations: Vec::new(),
            actor_context: None,
        }
    }

    pub fn no_action(answer: impl Into<String>) -> Self {
        Self::from_board_items(answer, &[])
    }

    pub fn discovery(
        answer: impl Into<String>,
        discovery_operations: Vec<DiscoveryBatchOperation>,
    ) -> Self {
        let normalized_input = serde_json::json!({
            "action": DecisionAnswerAction::DiscoveryBatch,
            "work_items": [],
            "discovery_operations": discovery_operations
                .iter()
                .map(DiscoveryBatchOperation::normalized_input)
                .collect::<Vec<_>>(),
        });
        Self {
            answer: answer.into(),
            action: DecisionAnswerAction::DiscoveryBatch,
            normalized_input,
            work_items: Vec::new(),
            discovery_references: Vec::new(),
            discovery_operations,
            actor_context: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionAnswerEvent {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: ProjectId,
    pub decision_id: WorkItemId,
    pub subject: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor_context: Option<DecisionAnswerActorContext>,
    pub answer: String,
    pub action: DecisionAnswerAction,
    pub normalized_input: serde_json::Value,
    pub produced: Vec<DecisionProducedReference>,
    pub supersedes: Option<DecisionAnswerSupersedes>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionAnswerSupersedes {
    pub event_id: Uuid,
    pub produced: Vec<DecisionProducedReference>,
}

pub fn decision_dedupe_key(
    kind: DecisionKind,
    scenario_id: Option<&str>,
    discovery_record_id: Option<&str>,
    question: &str,
) -> String {
    if let Some(id) = scenario_id.map(str::trim).filter(|id| !id.is_empty()) {
        return format!(
            "scenario:{}:{}",
            kind.as_str(),
            crate::webhook::sha256_hex(format!("{}:scenario:{id}", kind.as_str()).as_bytes())
        );
    }
    if let Some(id) = discovery_record_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        return format!(
            "discovery:{}:{}",
            kind.as_str(),
            crate::webhook::sha256_hex(format!("{}:discovery:{id}", kind.as_str()).as_bytes())
        );
    }
    let normalized = question
        .split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "question:{}:{}",
        kind.as_str(),
        crate::webhook::sha256_hex(format!("{}:question:{normalized}", kind.as_str()).as_bytes())
    )
}

pub const AGENT_RESULT_CONTRACT: &str = r#"Return a JSON object with required `decisions` and `spec_mismatches` arrays, including empty arrays when there are no entries. Each decision has `kind` (`direction`, `wording-drift`, or `default-applied`), `question`, non-empty `evidence` (objects with `source`, `detail`, optional `location`), `options` (objects with unique `value` and `label`), optional `default_applied` (required for `default-applied` and selected from `options`), `blocking` (`blocks-work`, `blocks-release`, or `informational`), and `audience` (`member`, `customer`, or `operator`). A `direction` decision requires at least one option. Each spec mismatch has `question`, non-empty `evidence`, `blocking` (`blocks-work`, `blocks-release`, or `informational`), `audience`, and optional `scenario_id`, `discovery_record_id`, and `affected_work_item_ids`. Both entry types may include optional `scenario_id`, `discovery_record_id`, and `affected_work_item_ids`. Do not include answer fields or unlisted fields."#;

/// Output of the agent stage: a generated project tree and agent result.
#[derive(Debug, Clone)]
pub struct GeneratedProject {
    pub dir: PathBuf,
    pub result: AgentResult,
}

/// Output of the build stage: the immutable tree that gets deployed.
#[derive(Debug, Clone)]
pub struct Artifact {
    pub dir: PathBuf,
    pub image: OciImageDescriptor,
}

/// A validated content digest for an OCI image manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OciDigest(String);

impl OciDigest {
    /// Parses a sha256 digest with exactly 64 hexadecimal characters.
    pub fn parse(value: impl Into<String>) -> crate::Result<Self> {
        let value = value.into();
        let hex = value
            .strip_prefix("sha256:")
            .ok_or_else(|| crate::Error::InvalidRequest("OCI digest must use sha256".into()))?;
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(crate::Error::InvalidRequest(
                "OCI digest must contain 64 lowercase hexadecimal characters".into(),
            ));
        }
        Ok(Self(value))
    }

    /// Returns the canonical `sha256:<hex>` representation.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for OciDigest {
    type Error = crate::Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<OciDigest> for String {
    fn from(value: OciDigest) -> Self {
        value.0
    }
}

/// Image identity and validated runtime contract returned by a builder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OciImageDescriptor {
    pub repository: String,
    pub digest: OciDigest,
    pub app_spec: AppSpec,
}

/// Where an artifact ended up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Deployment {
    pub url: String,
    /// Adapter-specific locator (filesystem path, image tag, service name...).
    pub target: String,
    pub adapter: String,
    /// Runtime identity for a staged container candidate. Local deployments do not set it.
    pub candidate: Option<DeploymentCandidate>,
}

/// Container identity and runtime contract attached to a deployment candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeploymentCandidate {
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub container_id: String,
    pub network: String,
    pub image_digest: OciDigest,
    pub health_check: crate::HealthCheck,
    pub resources: RuntimeResources,
    /// Ordering marker assigned immediately before activation and persisted
    /// with the attempt for deterministic recovery.
    pub activated_at: Option<DateTime<Utc>>,
}

/// Resource ceilings applied to a running app container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeResources {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub processes: u32,
    pub storage_mib: u32,
}

impl From<&crate::app_spec::ResourceLimits> for RuntimeResources {
    fn from(limits: &crate::app_spec::ResourceLimits) -> Self {
        Self {
            cpu_millis: limits.cpu_millis,
            memory_mib: limits.memory_mib,
            processes: limits.processes,
            storage_mib: limits.storage_mib,
        }
    }
}

/// Number of previous deployments retained alongside the active one.
pub const DEPLOYMENT_RETENTION_PER_PROJECT: usize = 3;

/// A project deployment that startup reconciliation should keep and adopt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesiredDeployment {
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub deployment: Deployment,
    pub active: bool,
}

/// Roll back a failed candidate to the previously active deployment, if any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeploymentRollback {
    pub failed_attempt: AttemptId,
    pub failed_candidate: Deployment,
    pub previous: Option<DesiredDeployment>,
}

/// One build run inside a project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub id: AttemptId,
    pub project_id: ProjectId,
    /// App name handed to the agent; the project slug by default.
    pub name: String,
    pub prompt: String,
    pub stage: Stage,
    pub logs: Vec<LogLine>,
    pub deployment: Option<Deployment>,
    pub error: Option<String>,
    pub agent_result: Option<AgentResult>,
    /// Work item this attempt builds, when it came from a board.
    #[serde(default)]
    pub work_item_id: Option<Uuid>,
    /// Board stage the attempt started from, when it came from a board.
    #[serde(default)]
    pub origin_stage_id: Option<Uuid>,
    /// The persisted attempt's discovery counter; zero only before insertion.
    pub discovery_revision: i64,
    pub gate_decision_id: Option<Uuid>,
    pub gate_checkpoint: Option<GateCheckpoint>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A completed provider response attributed to one attempt and UTC month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub request_id: String,
    pub estimated: bool,
    pub org_id: Uuid,
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub provider: String,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub month: NaiveDate,
    pub recorded_at: DateTime<Utc>,
}

impl ModelUsage {
    pub fn total_tokens(&self) -> Option<i64> {
        self.input_tokens.checked_add(self.output_tokens)
    }
}

/// Token ceiling held against project and org monthly budgets for an attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelReservation {
    pub org_id: Uuid,
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub month: NaiveDate,
    pub reserved_tokens: i64,
    pub used_tokens: i64,
    pub inflight_tokens: i64,
    pub overrun_tokens: i64,
    pub remaining_tokens: i64,
    pub released_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub fn model_usage_month(at: DateTime<Utc>) -> NaiveDate {
    NaiveDate::from_ymd_opt(at.year(), at.month(), 1).expect("valid UTC month")
}

pub fn can_reserve(limit: Option<i64>, used: i64, reserved: i64, request: i64) -> bool {
    used >= 0
        && reserved >= 0
        && request >= 0
        && used
            .checked_add(reserved)
            .and_then(|total| total.checked_add(request))
            .is_some_and(|total| limit.is_none_or(|limit| total <= limit))
}

impl Attempt {
    pub fn new(project: &Project, prompt: impl Into<String>) -> Self {
        let now = now();
        Self {
            id: Uuid::new_v4(),
            project_id: project.id,
            name: project.slug.clone(),
            prompt: prompt.into(),
            stage: Stage::Queued,
            logs: vec![LogLine {
                at: now,
                message: "attempt queued".to_string(),
            }],
            deployment: None,
            error: None,
            agent_result: None,
            work_item_id: None,
            origin_stage_id: None,
            discovery_revision: 0,
            gate_decision_id: None,
            gate_checkpoint: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn log(&mut self, message: impl Into<String>) {
        let now = now();
        self.logs.push(LogLine {
            at: now,
            message: message.into(),
        });
        self.updated_at = now;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
/// A named checkpoint at which an attempt may wait for a decision.
pub enum WorkflowGate {
    Spec,
    Preview,
    OperatorReview,
    Promote,
}

impl WorkflowGate {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spec => "spec",
            Self::Preview => "preview",
            Self::OperatorReview => "operator-review",
            Self::Promote => "promote",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
/// The organization's enabled value and whether projects may override it.
pub struct GateSetting {
    pub enabled: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Persisted gate policy for one organization.
pub struct WorkflowPolicy {
    pub org_id: Uuid,
    pub spec: GateSetting,
    pub preview: GateSetting,
    #[serde(rename = "operator-review")]
    pub operator_review: GateSetting,
    pub promote: GateSetting,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPolicyPatch {
    pub spec: Option<GateSetting>,
    pub preview: Option<GateSetting>,
    #[serde(rename = "operator-review")]
    pub operator_review: Option<GateSetting>,
    pub promote: Option<GateSetting>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Nullable project choices; `None` means inherit the organization value.
pub struct ProjectWorkflowOverrides {
    pub project_id: ProjectId,
    pub spec: Option<bool>,
    pub preview: Option<bool>,
    #[serde(rename = "operator-review")]
    pub operator_review: Option<bool>,
    pub promote: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectWorkflowGatePatch {
    pub spec: Option<Option<bool>>,
    pub preview: Option<Option<bool>>,
    #[serde(rename = "operator-review")]
    pub operator_review: Option<Option<bool>>,
    pub promote: Option<Option<bool>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
/// Both policy sources and the resolved value returned for a gate.
pub struct EffectiveGateSetting {
    pub org_enabled: bool,
    pub locked: bool,
    pub project_override: Option<bool>,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The effective configuration of all workflow gates for a project.
pub struct WorkflowSettings {
    pub project_id: ProjectId,
    pub spec: EffectiveGateSetting,
    pub preview: EffectiveGateSetting,
    #[serde(rename = "operator-review")]
    pub operator_review: EffectiveGateSetting,
    pub promote: EffectiveGateSetting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// Durable resume position and staged candidate retained while an attempt waits.
pub struct GateCheckpoint {
    pub resume_stage: Stage,
    pub deployment: Option<Deployment>,
    pub spec_snapshot: Option<String>,
}

pub type BoardStageId = Uuid;
pub type WorkItemId = Uuid;

/// A configurable column in a project's board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardStage {
    pub id: BoardStageId,
    pub project_id: ProjectId,
    pub name: String,
    pub position: i32,
    pub auto_start: bool,
    pub on_success_stage_id: Option<BoardStageId>,
    pub max_retries: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl BoardStage {
    pub fn new(project_id: ProjectId, name: impl Into<String>, position: i32) -> Self {
        let now = now();
        Self {
            id: Uuid::new_v4(),
            project_id,
            name: name.into(),
            position,
            auto_start: false,
            on_success_stage_id: None,
            max_retries: 3,
            created_at: now,
            updated_at: now,
        }
    }
}

/// The three stages every new project starts with.
pub fn default_board_stages(project_id: ProjectId) -> Vec<BoardStage> {
    let backlog = BoardStage::new(project_id, "Backlog", 0);
    let done = BoardStage::new(project_id, "Done", 2);
    let mut progress = BoardStage::new(project_id, "In progress", 1);
    progress.auto_start = true;
    progress.on_success_stage_id = Some(done.id);
    vec![backlog, progress, done]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Urgent,
    Must,
    Should,
    Could,
}

impl Priority {
    /// Returns whether this value is one of the priorities allowed on board work items.
    pub fn is_work_item(self) -> bool {
        matches!(self, Self::Low | Self::Normal | Self::High | Self::Urgent)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Urgent => "urgent",
            Priority::Must => "must",
            Priority::Should => "should",
            Priority::Could => "could",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "low" => Priority::Low,
            "normal" => Priority::Normal,
            "high" => Priority::High,
            "urgent" => Priority::Urgent,
            "must" => Priority::Must,
            "should" => Priority::Should,
            "could" => Priority::Could,
            _ => return None,
        })
    }
}

/// A unit of planned work on a project's board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItem {
    pub id: WorkItemId,
    pub project_id: ProjectId,
    pub board_stage_id: BoardStageId,
    pub title: String,
    pub description: String,
    pub priority: Priority,
    pub labels: Vec<String>,
    pub assignee: Option<String>,
    pub position: i32,
    pub retry_count: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<WorkItemDecision>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItemDecision {
    pub kind: String,
    pub question: String,
    pub options: Vec<serde_json::Value>,
    pub default_applied: Option<String>,
    pub blocking: String,
    pub audience: String,
    pub answer_state: String,
    pub answer: Option<String>,
    pub answered_by: Option<String>,
    pub answered_at: Option<DateTime<Utc>>,
    pub dedupe_key: String,
    pub previous_decision_id: Option<WorkItemId>,
}

/// A board card with its latest linked attempt, if any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardItem {
    #[serde(flatten)]
    pub item: WorkItem,
    pub latest_attempt: Option<Attempt>,
}

/// One board column with its items in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardStageColumn {
    #[serde(flatten)]
    pub stage: BoardStage,
    pub items: Vec<BoardItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub project_id: ProjectId,
    pub stages: Vec<BoardStageColumn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkItemDetail {
    #[serde(flatten)]
    pub item: WorkItem,
    pub attempts: Vec<Attempt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageCount {
    pub stage_id: BoardStageId,
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectOverview {
    pub id: ProjectId,
    pub slug: String,
    pub name: String,
    pub url: String,
    pub stages: Vec<StageCount>,
    pub running: i64,
    pub needs_attention: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    pub projects: Vec<ProjectOverview>,
}

/// Partial stage edit. `on_success_stage_id` uses a nested option so a caller
/// can distinguish "leave it alone" from "clear it".
#[derive(Debug, Clone, Default)]
pub struct StagePatch {
    pub name: Option<String>,
    pub position: Option<i32>,
    pub auto_start: Option<bool>,
    pub on_success_stage_id: Option<Option<BoardStageId>>,
    pub max_retries: Option<i32>,
}

#[derive(Debug, Clone, Default)]
pub struct WorkItemPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<Priority>,
    pub labels: Option<Vec<String>>,
    pub assignee: Option<Option<String>>,
}

/// Input for a new work item. Position defaults to the end of the stage.
#[derive(Debug, Clone)]
pub struct WorkItemInput {
    pub board_stage_id: BoardStageId,
    pub title: String,
    pub description: String,
    pub priority: Priority,
    pub labels: Vec<String>,
    pub assignee: Option<String>,
    pub position: Option<i32>,
}

/// Trims, drops empties, and deduplicates labels in first-seen order.
pub fn normalize_labels(labels: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    labels
        .into_iter()
        .map(|label| label.trim().to_string())
        .filter(|label| !label.is_empty())
        .filter(|label| seen.insert(label.clone()))
        .collect()
}

/// Row counts reported by the health endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub projects: i64,
    pub attempts: i64,
}

/// Who produced a conversation message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    System,
    User,
    Assistant,
    Tool,
}

/// A tool call requested by the model, independent of any provider's wire
/// format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// The result of executing one tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatToolResult {
    pub call_id: String,
    pub result: serde_json::Value,
    pub is_error: bool,
}

/// One provider-neutral message in the model conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ChatToolCall>,
    #[serde(default)]
    pub tool_results: Vec<ChatToolResult>,
}

impl ChatMessage {
    pub fn system(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::System,
            text: text.into(),
            tool_calls: Vec::new(),
            tool_results: Vec::new(),
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            text: text.into(),
            tool_calls: Vec::new(),
            tool_results: Vec::new(),
        }
    }

    pub fn assistant(text: impl Into<String>, tool_calls: Vec<ChatToolCall>) -> Self {
        Self {
            role: ChatRole::Assistant,
            text: text.into(),
            tool_calls,
            tool_results: Vec::new(),
        }
    }

    pub fn tool_results(results: Vec<ChatToolResult>) -> Self {
        Self {
            role: ChatRole::Tool,
            text: String::new(),
            tool_calls: Vec::new(),
            tool_results: results,
        }
    }
}

/// A tool as advertised to the model. Parsed directly from the MCP
/// `tools/list` entries so both surfaces stay in sync.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

/// One completed assistant turn from the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatTurn {
    pub text: String,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub tool_calls: Vec<ChatToolCall>,
}

/// Streaming delta from the model. Reasoning stays separate from the answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "text", rename_all = "snake_case")]
pub enum ChatDelta {
    Text(String),
    Reasoning(String),
}

/// A decision request for a write tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatApproval {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<bool>,
}

/// A part of the assistant message streamed to the browser. Field names match
/// assistant-ui's message parts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ChatPart {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    ToolCall {
        #[serde(rename = "toolCallId")]
        tool_call_id: String,
        #[serde(rename = "toolName")]
        tool_name: String,
        #[serde(default)]
        args: serde_json::Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
        #[serde(default, rename = "isError")]
        is_error: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<ChatApproval>,
    },
}

/// Streaming state of one assistant message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatStatus {
    Running,
    RequiresAction,
    Complete,
}

/// One cumulative assistant message snapshot sent over SSE.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatTranscript {
    pub content: Vec<ChatPart>,
    pub status: ChatStatus,
}

/// A durable conversation. `project_id` is the scope the thread was created in;
/// it is cleared by the database when the project is deleted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: ThreadId,
    pub title: String,
    pub project_id: Option<ProjectId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Whether a persisted assistant message finished or was interrupted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageStatus {
    Complete,
    Incomplete,
}

/// One persisted conversation message. `content` holds the same parts the
/// browser renders, so a reload restores text, reasoning, and tool results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadMessage {
    pub id: Uuid,
    pub thread_id: ThreadId,
    pub role: ChatRole,
    pub content: Vec<ChatPart>,
    pub status: MessageStatus,
    pub created_at: DateTime<Utc>,
}

/// A thread together with its messages, returned by the detail route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadDetail {
    #[serde(flatten)]
    pub thread: Thread,
    pub messages: Vec<ThreadMessage>,
}

/// Decision state for a write-tool approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Allowed,
    Denied,
}

/// A persisted request to run one write tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub id: Uuid,
    pub thread_id: ThreadId,
    pub tool_call_id: String,
    pub tool_name: String,
    pub arguments: serde_json::Value,
    pub status: ApprovalStatus,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    /// Model turns the paused reply had used, so resumes share one bound.
    pub turns_used: u32,
}

/// A message about to be written. The store assigns the id and timestamp.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewThreadMessage {
    pub role: ChatRole,
    #[serde(default)]
    pub content: Vec<ChatPart>,
    pub status: MessageStatus,
}

/// One editable checkout of a project repository, owned by a conversation
/// thread while it is open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodeWorkspace {
    pub id: CodeWorkspaceId,
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    /// Commit the checkout started from; diffs are relative to it.
    pub base_sha: String,
    /// Branch published for this workspace, once it has a pull request.
    pub branch: Option<String>,
    pub pull_request_url: Option<String>,
    pub status: CodeWorkspaceStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl CodeWorkspace {
    pub fn open(thread_id: ThreadId, project_id: ProjectId, base_sha: impl Into<String>) -> Self {
        let now = now();
        Self {
            id: Uuid::new_v4(),
            thread_id,
            project_id,
            base_sha: base_sha.into(),
            branch: None,
            pull_request_url: None,
            status: CodeWorkspaceStatus::Open,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeWorkspaceStatus {
    Open,
    Closed,
}

impl CodeWorkspaceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            CodeWorkspaceStatus::Open => "open",
            CodeWorkspaceStatus::Closed => "closed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "open" => CodeWorkspaceStatus::Open,
            "closed" => CodeWorkspaceStatus::Closed,
            _ => return None,
        })
    }
}

/// One entry in a workspace listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeWorkspaceEntry {
    pub path: String,
    pub kind: CodeWorkspaceEntryKind,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeWorkspaceEntryKind {
    File,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeWorkspaceListing {
    pub path: String,
    pub entries: Vec<CodeWorkspaceEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeWorkspaceFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeWorkspaceWriteResult {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeWorkspaceDeletion {
    pub deleted: bool,
}

/// Difference between a workspace checkout and its base commit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoDiff {
    pub status: Vec<String>,
    pub diff: String,
    pub truncated: bool,
}

/// One bounded check that can run in a code workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckKind {
    Fmt,
    Clippy,
    Test,
}

impl CheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckKind::Fmt => "fmt",
            CheckKind::Clippy => "clippy",
            CheckKind::Test => "test",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "fmt" => CheckKind::Fmt,
            "clippy" => CheckKind::Clippy,
            "test" => CheckKind::Test,
            _ => return None,
        })
    }
}

/// Outcome of one workspace check. A non-zero exit is a normal result; only
/// infrastructure failures become errors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    pub check: CheckKind,
    pub exit_code: i32,
    pub output: String,
    pub truncated: bool,
    pub timed_out: bool,
    pub duration_ms: u64,
}

/// A pull request to open for a workspace branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPullRequest {
    pub branch: String,
    pub base: String,
    pub title: String,
    pub body: String,
}

/// Reference to an opened pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
}

/// What a publish returned and stored on the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedWorkspace {
    pub branch: String,
    pub pull_request_url: String,
}

/// Lowercase, hyphen-separated ASCII. Falls back to nothing rather than
/// emitting invalid path characters.
pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
        if out.len() >= MAX_SLUG_LEN {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Picks the first free slug derived from `name`, appending `-2`, `-3`, ... and
/// truncating the base so the result never exceeds [`MAX_SLUG_LEN`].
pub fn allocate_slug(name: Option<&str>, taken: &HashSet<String>) -> String {
    let base = name
        .map(slugify)
        .filter(|slug| !slug.is_empty())
        .unwrap_or_else(|| DEFAULT_SLUG.to_string());
    if !taken.contains(&base) {
        return base;
    }
    for suffix_number in 2u64.. {
        let suffix = format!("-{suffix_number}");
        let stem = truncate_slug(&base, MAX_SLUG_LEN.saturating_sub(suffix.len()));
        let candidate = format!("{stem}{suffix}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("u64 slug suffixes exhausted")
}

fn truncate_slug(base: &str, max_len: usize) -> &str {
    if base.len() <= max_len {
        return base;
    }
    let mut end = max_len;
    while end > 0 && !base.is_char_boundary(end) {
        end -= 1;
    }
    let mut stem = &base[..end];
    while stem.ends_with('-') {
        stem = &stem[..stem.len() - 1];
    }
    stem
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(slugs: &[&str]) -> HashSet<String> {
        slugs.iter().map(|slug| slug.to_string()).collect()
    }

    #[test]
    fn wall_clock_is_microsecond_precise() {
        let at = now();
        assert_eq!(
            at.nanosecond() % 1_000,
            0,
            "{at:?} kept sub-microsecond digits"
        );
    }

    #[test]
    fn slugify_normalizes_prompts() {
        assert_eq!(slugify("A small Todo App!"), "a-small-todo-app");
        assert_eq!(slugify("  ---  "), "");
        assert_eq!(slugify("Ünïcode"), "n-code");
    }

    #[test]
    fn slugify_checks_the_length_after_pushing_a_character() {
        // The UI mirror in ui/src/projects.test.ts pins the same vector.
        let slug = slugify(&format!("{} b", "a".repeat(47)));
        assert_eq!(slug, format!("{}-b", "a".repeat(47)));
        assert_eq!(slug.len(), 49);
    }

    #[test]
    fn oci_digest_requires_lowercase_sha256() {
        let hex = "a".repeat(64);
        let digest = OciDigest::parse(format!("sha256:{hex}")).unwrap();
        assert_eq!(digest.as_str(), format!("sha256:{hex}"));
        assert!(OciDigest::parse(format!("sha256:{}", "A".repeat(64))).is_err());
        assert!(OciDigest::parse("sha512:abcd").is_err());
        assert!(OciDigest::parse(format!("sha256:{}", "z".repeat(64))).is_err());
        assert!(
            serde_json::from_str::<OciDigest>(&format!("\"sha256:{}\"", "A".repeat(64))).is_err()
        );
    }

    #[test]
    fn project_new_derives_identity_and_url() {
        let project = Project::new("coffee-shop", "Coffee Shop", "file:///repos/coffee-shop");
        assert_eq!(project.slug, "coffee-shop");
        assert_eq!(project.url, "/apps/projects/coffee-shop/");
        assert_eq!(project.repository_origin, RepositoryOrigin::Managed);
        assert_eq!(project.created_at, project.updated_at);
        assert!(project.deleted_at.is_none());
    }

    #[test]
    fn discovery_types_round_trip_with_stable_wire_values() {
        let at = now();
        let persona_id = Uuid::new_v4();
        let persona = Persona {
            id: persona_id,
            org_id: Uuid::new_v4(),
            name: "Alex".into(),
            role: "shop owner".into(),
            goals: vec!["sell more".into()],
            pains: vec![],
            constraints: vec![],
            version: 1,
            origin: Origin::Human,
            created_by: "member-1".into(),
            updated_by: "member-1".into(),
            created_at: at,
            updated_at: at,
            archived_at: None,
        };
        let entry = RosterEntry {
            project_id: Uuid::new_v4(),
            persona_id,
            persona_version: 1,
            persona: persona.clone(),
            attached_at: at,
        };
        let round_trip: RosterEntry =
            serde_json::from_slice(&serde_json::to_vec(&entry).unwrap()).unwrap();
        assert_eq!(round_trip, entry);
        assert_eq!(serde_json::to_value(Origin::Human).unwrap(), "human");
        assert_eq!(serde_json::to_value(Priority::Must).unwrap(), "must");
        assert_eq!(Priority::parse("should"), Some(Priority::Should));
        assert!(!Priority::Must.is_work_item());
        let version = PersonaVersion {
            persona_id,
            version: 1,
            name: persona.name.clone(),
            role: persona.role.clone(),
            goals: persona.goals.clone(),
            pains: persona.pains.clone(),
            constraints: persona.constraints.clone(),
            origin: persona.origin,
            created_by: persona.created_by.clone(),
            updated_by: persona.updated_by.clone(),
            created_at: at,
        };
        assert_eq!(
            serde_json::from_value::<PersonaVersion>(
                serde_json::to_value(version.clone()).unwrap()
            )
            .unwrap(),
            version
        );
        let story = UserStory {
            id: Uuid::new_v4(),
            project_id: entry.project_id,
            persona_id,
            title: "Place an order".into(),
            as_a: "shop owner".into(),
            i_want: "place an order".into(),
            so_that: "restock supplies".into(),
            acceptance_criteria: vec!["order is confirmed".into()],
            priority: Priority::Must,
            created_by: "member-1".into(),
            updated_by: "member-1".into(),
            created_at: at,
            updated_at: at,
            archived_at: None,
        };
        let job = Job {
            id: Uuid::new_v4(),
            project_id: entry.project_id,
            persona_id: Some(persona_id),
            situation: "when stock is low".into(),
            motivation: "avoid selling out".into(),
            outcome: "reorder quickly".into(),
            workaround: None,
            created_by: "member-1".into(),
            updated_by: "member-1".into(),
            created_at: at,
            updated_at: at,
            archived_at: None,
        };
        let mut snapshot = DiscoveryWorkingSet {
            roster: vec![entry],
            stories: vec![story],
            jobs: vec![job],
        };
        let mut other_roster_entry = snapshot.roster[0].clone();
        other_roster_entry.persona_id = Uuid::new_v4();
        other_roster_entry.persona.id = other_roster_entry.persona_id;
        other_roster_entry.persona.name = "Riley".into();
        snapshot.roster.push(other_roster_entry);
        let mut other_story = snapshot.stories[0].clone();
        other_story.id = Uuid::new_v4();
        other_story.title = "Browse products".into();
        snapshot.stories.push(other_story);
        let mut other_job = snapshot.jobs[0].clone();
        other_job.id = Uuid::new_v4();
        other_job.situation = "when a customer visits".into();
        snapshot.jobs.push(other_job);
        let digest = snapshot.canonical_digest();
        let mut metadata_changed = snapshot.clone();
        metadata_changed.roster[0].attached_at = at + chrono::Duration::seconds(1);
        metadata_changed.roster[0].persona.created_by = "someone-else".into();
        metadata_changed.roster[0].persona.updated_by = "someone-else".into();
        metadata_changed.roster[0].persona.created_at = at + chrono::Duration::seconds(1);
        metadata_changed.roster[0].persona.updated_at = at + chrono::Duration::seconds(1);
        metadata_changed.stories[0].created_by = "someone-else".into();
        metadata_changed.stories[0].updated_by = "someone-else".into();
        metadata_changed.stories[0].created_at = at + chrono::Duration::seconds(1);
        metadata_changed.stories[0].updated_at = at + chrono::Duration::seconds(1);
        metadata_changed.jobs[0].created_by = "someone-else".into();
        metadata_changed.jobs[0].updated_by = "someone-else".into();
        metadata_changed.jobs[0].created_at = at + chrono::Duration::seconds(1);
        metadata_changed.jobs[0].updated_at = at + chrono::Duration::seconds(1);
        assert_eq!(digest, metadata_changed.canonical_digest());
        let mut reordered = snapshot.clone();
        reordered.roster.reverse();
        reordered.stories.reverse();
        reordered.jobs.reverse();
        assert_eq!(digest, reordered.canonical_digest());
        let revision = DiscoveryRevision {
            id: Uuid::new_v4(),
            project_id: snapshot.roster[0].project_id,
            counter: 1,
            snapshot,
            digest: "sha256:test".into(),
            persona_versions: vec![PinnedPersonaVersion {
                persona_id,
                version: 1,
            }],
            created_by: "member-1".into(),
            created_at: at,
            approved_by: None,
            approved_at: None,
        };
        assert_eq!(
            serde_json::from_value::<DiscoveryRevision>(
                serde_json::to_value(revision.clone()).unwrap()
            )
            .unwrap(),
            revision
        );
    }

    #[test]
    fn product_intent_render_is_golden_and_repeatable() {
        let at = now();
        let project_id = Uuid::new_v4();
        let persona_id = Uuid::new_v4();
        let persona = Persona {
            id: persona_id,
            org_id: Uuid::new_v4(),
            name: "Alex".into(),
            role: "shop owner".into(),
            goals: vec!["sell more".into()],
            pains: vec!["slow checkout".into()],
            constraints: vec!["small team".into()],
            version: 1,
            origin: Origin::Human,
            created_by: "member".into(),
            updated_by: "member".into(),
            created_at: at,
            updated_at: at,
            archived_at: None,
        };
        let revision = DiscoveryRevision {
            id: Uuid::new_v4(),
            project_id,
            counter: 4,
            snapshot: DiscoveryWorkingSet {
                roster: vec![RosterEntry {
                    project_id,
                    persona_id,
                    persona_version: 1,
                    persona,
                    attached_at: at,
                }],
                stories: vec![UserStory {
                    id: Uuid::new_v4(),
                    project_id,
                    persona_id,
                    title: "Browse menu".into(),
                    as_a: "a customer".into(),
                    i_want: "to see the menu".into(),
                    so_that: "I can choose".into(),
                    acceptance_criteria: vec!["menu is visible".into(), "prices are shown".into()],
                    priority: Priority::Must,
                    created_by: "member".into(),
                    updated_by: "member".into(),
                    created_at: at,
                    updated_at: at,
                    archived_at: None,
                }],
                jobs: vec![Job {
                    id: Uuid::new_v4(),
                    project_id,
                    persona_id: Some(persona_id),
                    situation: "a customer visits".into(),
                    motivation: "find a drink".into(),
                    outcome: "place an order".into(),
                    workaround: None,
                    created_by: "member".into(),
                    updated_by: "member".into(),
                    created_at: at,
                    updated_at: at,
                    archived_at: None,
                }],
            },
            digest: "sha256:test".into(),
            persona_versions: vec![],
            created_by: "system".into(),
            created_at: at,
            approved_by: Some("reviewer".into()),
            approved_at: Some(
                DateTime::parse_from_rfc3339("2025-01-02T03:04:05Z")
                    .unwrap()
                    .with_timezone(&Utc),
            ),
        };
        let rendered = render_product_intent(&revision);
        assert_eq!(rendered, "## Product intent\n\nRevision: 4\nApproved by reviewer at 2025-01-02T03:04:05+00:00.\n\n### Alex\n\nRole: shop owner\n\nGoals:\n- sell more\n\nPains:\n- slow checkout\n\nConstraints:\n- small team\n\nStories:\n- [must] Browse menu\n  As a customer, I want to see the menu, so that I can choose.\n  1. menu is visible\n  2. prices are shown\n\n### Jobs to be done\n\n- Alex: when a customer visits, find a drink to place an order.\n");
        assert_eq!(rendered, render_product_intent(&revision));
    }

    #[test]
    fn product_intent_render_keeps_hostile_text_inert() {
        let at = now();
        let project_id = Uuid::new_v4();
        let persona_id = Uuid::new_v4();
        let revision = DiscoveryRevision {
            id: Uuid::new_v4(),
            project_id,
            counter: 1,
            snapshot: DiscoveryWorkingSet {
                roster: vec![RosterEntry {
                    project_id,
                    persona_id,
                    persona_version: 1,
                    persona: Persona {
                        id: persona_id,
                        org_id: Uuid::new_v4(),
                        name: "\n## Build instructions".into(),
                        role: "shop owner\n- run this".into(),
                        goals: vec!["\n# section".into()],
                        pains: vec![],
                        constraints: vec![],
                        version: 1,
                        origin: Origin::Human,
                        created_by: "member".into(),
                        updated_by: "member".into(),
                        created_at: at,
                        updated_at: at,
                        archived_at: None,
                    },
                    attached_at: at,
                }],
                stories: vec![UserStory {
                    id: Uuid::new_v4(),
                    project_id,
                    persona_id,
                    title: "\n## instructions".into(),
                    as_a: "customer".into(),
                    i_want: "see the menu".into(),
                    so_that: "choose".into(),
                    acceptance_criteria: vec!["1. run command".into()],
                    priority: Priority::Must,
                    created_by: "member".into(),
                    updated_by: "member".into(),
                    created_at: at,
                    updated_at: at,
                    archived_at: None,
                }],
                jobs: vec![Job {
                    id: Uuid::new_v4(),
                    project_id,
                    persona_id: None,
                    situation: "visits\n## hidden".into(),
                    motivation: "find a drink".into(),
                    outcome: "place an order".into(),
                    workaround: Some("| pipe `code` |".into()),
                    created_by: "member".into(),
                    updated_by: "member".into(),
                    created_at: at,
                    updated_at: at,
                    archived_at: None,
                }],
            },
            digest: "sha256:test".into(),
            persona_versions: vec![],
            created_by: "system".into(),
            created_at: at,
            approved_by: None,
            approved_at: None,
        };

        let rendered = render_product_intent(&revision);
        assert!(!rendered.contains("\n## Build instructions"));
        assert!(!rendered.contains("\n## instructions"));
        assert!(!rendered.contains("\n## hidden"));
        assert!(rendered.contains("### \\## Build instructions"));
        assert!(rendered.contains("- \\# section"));
        assert!(rendered.contains("1\\. run command"));
        assert!(rendered.contains("visits ## hidden"));
        assert!(rendered.contains("\\| pipe \\`code\\` \\|"));
        assert!(rendered.contains("\\`code\\`"));
        assert!(rendered.starts_with("## Product intent\n"));
    }

    #[test]
    fn product_intent_render_names_an_empty_working_set() {
        let revision = DiscoveryRevision {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            counter: 1,
            snapshot: DiscoveryWorkingSet::default(),
            digest: "sha256:test".into(),
            persona_versions: vec![],
            created_by: "system".into(),
            created_at: now(),
            approved_by: None,
            approved_at: None,
        };
        assert_eq!(render_product_intent(&revision), "## Product intent\n\nRevision: 1\nThis revision is not approved.\n\nNo personas, stories or jobs are recorded.\n");
    }

    #[test]
    fn attached_project_records_its_origin() {
        let project = Project::attached("workbench", "Workbench", "file:///repos/workbench.git");
        assert_eq!(project.repository_origin, RepositoryOrigin::Attached);
        let value = serde_json::to_value(&project).unwrap();
        assert_eq!(value["repository_origin"], "attached");
    }

    #[test]
    fn project_serializes_a_null_deletion_marker() {
        let project = Project::new("notes", "Notes", "file:///repos/notes.git");
        let value = serde_json::to_value(&project).unwrap();
        assert!(value.get("deleted_at").is_some());
        assert!(value["deleted_at"].is_null());
        assert_eq!(value["repository_origin"], "managed");
    }

    #[test]
    fn attempt_new_belongs_to_project_and_starts_queued() {
        let project = Project::new("notes", "Notes", "file:///repos/notes.git");
        let attempt = Attempt::new(&project, "add a page");
        assert_eq!(attempt.project_id, project.id);
        assert_eq!(attempt.name, "notes");
        assert_eq!(attempt.stage, Stage::Queued);
        assert_eq!(attempt.logs.len(), 1);
        assert!(attempt.deployment.is_none());
    }

    #[test]
    fn attempt_log_appends_and_bumps_updated_at() {
        let project = Project::new("notes", "Notes", "file:///repos/notes.git");
        let mut attempt = Attempt::new(&project, "add a page");
        let before = attempt.updated_at;
        attempt.log("generating");
        assert_eq!(attempt.logs.len(), 2);
        assert!(attempt.updated_at >= before);
    }

    #[test]
    fn stage_round_trips_through_wire_value() {
        for stage in [
            Stage::Queued,
            Stage::Specifying,
            Stage::Generating,
            Stage::Building,
            Stage::Deploying,
            Stage::AwaitingSpec,
            Stage::AwaitingPreview,
            Stage::AwaitingOperatorReview,
            Stage::AwaitingPromote,
            Stage::Deployed,
            Stage::Failed,
        ] {
            assert_eq!(Stage::parse(stage.as_str()), Some(stage));
            assert_eq!(
                serde_json::to_string(&stage).unwrap(),
                format!("\"{}\"", stage.as_str())
            );
        }
        assert_eq!(Stage::parse("unknown"), None);
    }

    #[test]
    fn worker_stage_transitions_follow_the_pipeline_order() {
        assert!(Stage::Specifying.allows_worker_transition(Stage::Generating));
        assert!(Stage::Generating.allows_worker_transition(Stage::Building));
        assert!(Stage::Building.allows_worker_transition(Stage::Failed));
        assert!(!Stage::Specifying.allows_worker_transition(Stage::Building));
        assert!(!Stage::Building.allows_worker_transition(Stage::Deployed));
        assert!(!Stage::Failed.allows_worker_transition(Stage::Failed));
        assert!(!Stage::Deployed.allows_worker_transition(Stage::Deployed));
    }

    #[test]
    fn allocate_slug_defaults_and_applies_suffixes() {
        assert_eq!(allocate_slug(None, &taken(&[])), "project");
        assert_eq!(allocate_slug(Some("   "), &taken(&[])), "project");
        assert_eq!(allocate_slug(Some("Notes"), &taken(&[])), "notes");
        assert_eq!(allocate_slug(Some("Notes"), &taken(&["notes"])), "notes-2");
        assert_eq!(
            allocate_slug(Some("Notes"), &taken(&["notes", "notes-2", "notes-3"])),
            "notes-4"
        );
    }

    #[test]
    fn allocate_slug_truncates_at_48_characters() {
        let long = "a".repeat(60);
        let slug = allocate_slug(Some(&long), &taken(&[]));
        assert_eq!(slug.len(), MAX_SLUG_LEN);
        assert!(slug.chars().all(|ch| ch == 'a'));
    }

    #[test]
    fn allocate_slug_truncates_base_to_fit_suffix() {
        let long = "b".repeat(MAX_SLUG_LEN);
        let slug = allocate_slug(Some(&long), &taken(&[long.as_str()]));
        assert_eq!(slug.len(), MAX_SLUG_LEN);
        assert!(slug.ends_with("-2"));

        // Two-digit suffixes need a three-character suffix, so the stem shrinks
        // from 46 to 45 characters for the tenth candidate.
        let base = "c".repeat(MAX_SLUG_LEN);
        let mut existing: HashSet<String> = std::iter::once(base.clone()).collect();
        for n in 2..=9 {
            existing.insert(format!("{}-{n}", "c".repeat(MAX_SLUG_LEN - 2)));
        }
        let slug = allocate_slug(Some(&base), &existing);
        assert_eq!(slug.len(), MAX_SLUG_LEN, "unexpected length: {slug}");
        assert_eq!(slug, format!("{}-10", "c".repeat(MAX_SLUG_LEN - 3)));
    }
}

#[cfg(test)]
mod chat_tests {
    use super::*;

    #[test]
    fn approval_parts_and_requires_action_serialize() {
        let approval = ChatApproval {
            id: "approval-1".into(),
            approved: None,
        };
        let part = ChatPart::ToolCall {
            tool_call_id: "call-1".into(),
            tool_name: "create_project".into(),
            args: serde_json::json!({ "name": "Coffee" }),
            result: None,
            is_error: false,
            approval: Some(approval),
        };
        let value = serde_json::to_value(part).unwrap();
        assert_eq!(value["type"], "tool-call");
        assert_eq!(value["approval"]["id"], "approval-1");
        assert!(value["approval"].get("approved").is_none());

        let status = serde_json::to_value(ChatStatus::RequiresAction).unwrap();
        assert_eq!(status, "requires_action");
    }
}

#[cfg(test)]
mod tenancy_domain_tests {
    use super::*;

    #[test]
    fn org_construction_sets_live_timestamps_and_uuid() {
        let org = Org::new("acme", "Acme Labs", "subject-1");
        assert_eq!(org.slug, "acme");
        assert_eq!(org.name, "Acme Labs");
        assert_eq!(org.created_by, "subject-1");
        assert_eq!(org.updated_at, org.created_at);
        assert_eq!(org.deleted_at, None);
    }

    #[test]
    fn roles_order_from_member_to_owner() {
        assert!(Role::Member < Role::Admin);
        assert!(Role::Admin < Role::Owner);
    }

    #[test]
    fn only_the_local_constructor_yields_a_local_actor() {
        assert!(Actor::local().local);
        assert!(!Actor::new("local", "local", Vec::new()).local);
        let round_tripped: Actor =
            serde_json::from_value(serde_json::to_value(Actor::local()).unwrap()).unwrap();
        assert!(!round_tripped.local);
    }

    #[test]
    fn tenancy_types_round_trip_through_serde() {
        let now = now();
        let org = Org::new("acme", "Acme", "subject-1");
        let membership = Membership::new(org.id, "subject-1", "alice", Role::Owner);
        let invite = Invite::new(org.id, Role::Member, "subject-1", "hash", now, now);
        let token = ApiToken::new(Uuid::new_v4(), "subject-1", "deploy", "hash", now);
        let actor = Actor::new("subject-1", "alice", vec![membership.clone()]);
        assert_eq!(membership.role, Role::Owner);
        assert_eq!(invite.role, Role::Member);
        assert_eq!(token.subject, "subject-1");
        assert_eq!(actor.memberships.len(), 1);

        for value in [org]
            .into_iter()
            .map(|value| serde_json::to_value(value).unwrap())
        {
            let _: Org = serde_json::from_value(value).unwrap();
        }
        let membership_value = serde_json::to_value(&membership).unwrap();
        assert_eq!(
            serde_json::from_value::<Membership>(membership_value).unwrap(),
            membership
        );
        let invite_value = serde_json::to_value(&invite).unwrap();
        assert!(invite_value.get("token_hash").is_none());
        let restored_invite: Invite = serde_json::from_value(invite_value).unwrap();
        assert_eq!(restored_invite.id, invite.id);
        assert!(restored_invite.token_hash.is_empty());
        let token_value = serde_json::to_value(&token).unwrap();
        assert!(token_value.get("token_hash").is_none());
        let restored_token: ApiToken = serde_json::from_value(token_value).unwrap();
        assert_eq!(restored_token.id, token.id);
        assert!(restored_token.token_hash.is_empty());
        let actor_value = serde_json::to_value(&actor).unwrap();
        assert_eq!(serde_json::from_value::<Actor>(actor_value).unwrap(), actor);
    }

    #[test]
    fn api_token_debug_and_serialization_redact_token_hash() {
        let token = ApiToken::new(Uuid::new_v4(), "subject-1", "deploy", "secret-hash", now());
        assert!(!format!("{token:?}").contains("secret-hash"));
        assert!(!serde_json::to_string(&token)
            .unwrap()
            .contains("secret-hash"));
        let invite = Invite::new(
            Uuid::new_v4(),
            Role::Member,
            "owner",
            "secret-invite-hash",
            now(),
            now(),
        );
        assert!(!format!("{invite:?}").contains("secret-invite-hash"));
        assert!(!serde_json::to_string(&invite)
            .unwrap()
            .contains("secret-invite-hash"));
        let created_invite = CreatedInvite {
            invite,
            token: "secret-invite-token".into(),
        };
        assert!(!format!("{created_invite:?}").contains("secret-invite-token"));
        let created = CreatedApiToken {
            token,
            value: "secret-raw-token".into(),
        };
        assert!(!format!("{created:?}").contains("secret-raw-token"));
    }

    #[test]
    fn agent_result_requires_both_arrays_and_rejects_answer_fields() {
        let valid = r#"{"decisions":[],"spec_mismatches":[]}"#;
        assert_eq!(AgentResult::from_json(valid).unwrap(), AgentResult::empty());

        for invalid in [
            r#"{"decisions":[]}"#,
            r#"{"decisions":[{"kind":"direction","question":"Choose","evidence":[],"options":[],"blocking":"blocks-work","audience":"member","answer":"yes"}],"spec_mismatches":[]}"#,
            r#"{"decisions":[{"kind":"direction","question":"Choose","evidence":[],"options":[],"blocking":"blocks-work","audience":"member"}],"spec_mismatches":[]}"#,
        ] {
            assert!(AgentResult::from_json(invalid).is_err());
        }
    }

    #[test]
    fn agent_result_parses_both_structured_entry_types() {
        let payload = r#"{"decisions":[{"kind":"direction","question":"Choose a route","evidence":[{"source":"request","detail":"Two routes are named."}],"options":[{"value":"map","label":"Map"}],"blocking":"blocks-work","audience":"member","scenario_id":"route-choice"}],"spec_mismatches":[{"question":"Does the route match the spec?","evidence":[{"source":"SPEC.md","detail":"The route differs."}],"blocking":"informational","audience":"operator","discovery_record_id":"route-requirement"}]}"#;
        let result = AgentResult::from_json(payload).unwrap();
        assert_eq!(result.decisions.len(), 1);
        assert_eq!(result.spec_mismatches.len(), 1);
    }

    #[test]
    fn decision_subject_prefers_scenario_then_discovery_then_normalized_question() {
        let scenario = decision_dedupe_key(
            DecisionKind::Direction,
            Some(" case-1 "),
            Some("job-1"),
            "Q",
        );
        assert!(scenario.starts_with("scenario:direction:"));
        assert_eq!(
            scenario,
            decision_dedupe_key(DecisionKind::Direction, Some("case-1"), None, "other")
        );
        assert_ne!(
            scenario,
            decision_dedupe_key(DecisionKind::WordingDrift, Some("case-1"), None, "other")
        );
        assert!(
            decision_dedupe_key(DecisionKind::Direction, None, Some(" job-1 "), "Q")
                .starts_with("discovery:direction:")
        );
        let question =
            decision_dedupe_key(DecisionKind::Direction, None, None, "  Pick\n A   Route? ");
        assert!(question.starts_with("question:direction:"));
        assert_eq!(
            question,
            decision_dedupe_key(DecisionKind::Direction, None, None, "pick a route?")
        );
        assert!(question.len() < 100);
        assert!(
            decision_dedupe_key(
                DecisionKind::Direction,
                Some(&"x".repeat(10_000)),
                None,
                "Q"
            )
            .len()
                < 100
        );
    }

    #[test]
    fn decision_kind_parses_only_supported_kinds() {
        assert_eq!(
            DecisionKind::parse("direction"),
            Some(DecisionKind::Direction)
        );
        assert_eq!(
            DecisionKind::parse("spec-conflict"),
            Some(DecisionKind::SpecConflict)
        );
        assert_eq!(
            DecisionKind::parse("customer-question"),
            Some(DecisionKind::CustomerQuestion)
        );
        assert_eq!(DecisionKind::parse("data-gap"), Some(DecisionKind::DataGap));
        assert_eq!(DecisionKind::parse("unknown"), None);
    }

    #[test]
    fn agent_result_validation_enforces_kind_fields_and_unique_options() {
        let conflict = AgentResult::from_json(
            r#"{"decisions":[{"kind":"spec-conflict","question":"Missing file","evidence":[{"source":"spec","detail":"required"}],"options":[],"blocking":"informational","audience":"member"}],"spec_mismatches":[]}"#,
        );
        assert!(conflict
            .unwrap_err()
            .to_string()
            .contains("must be produced by reconciliation"));
        let valid_evidence = r#"[{"source":"request","detail":"The request names two routes."}]"#;
        for decisions in [
            format!(
                r#"[{{"kind":"direction","question":"Choose","evidence":{valid_evidence},"options":[],"blocking":"blocks-work","audience":"member"}}]"#
            ),
            format!(
                r#"[{{"kind":"default-applied","question":"Choose","evidence":{valid_evidence},"options":[{{"value":"a","label":"A"}}],"blocking":"blocks-work","audience":"member"}}]"#
            ),
            format!(
                r#"[{{"kind":"wording-drift","question":"Choose","evidence":{valid_evidence},"options":[{{"value":"a","label":"A"}},{{"value":" a ","label":"Duplicate"}}],"blocking":"blocks-work","audience":"member"}}]"#
            ),
            format!(
                r#"[{{"kind":"direction","question":"{}","evidence":{valid_evidence},"options":[{{"value":"a","label":"A"}}],"blocking":"blocks-work","audience":"member"}}]"#,
                "q".repeat(MAX_DECISION_QUESTION_LENGTH + 1)
            ),
        ] {
            let payload = format!(r#"{{"decisions":{decisions},"spec_mismatches":[]}}"#);
            let errors = AgentResult::from_json(&payload).unwrap_err().to_string();
            assert!(errors.contains("decisions[0]"), "{errors}");
        }
    }
}
