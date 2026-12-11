use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionBulkFailure {
    pub id: Uuid,
    pub reason: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("project not found: {0}")]
    ProjectNotFound(Uuid),
    #[error("project not found: {0}")]
    ProjectSlugNotFound(String),
    #[error("customer contact not found: {0}")]
    CustomerContactNotFound(Uuid),
    #[error("attempt not found: {0}")]
    AttemptNotFound(Uuid),
    #[error("board stage not found: {0}")]
    BoardStageNotFound(Uuid),
    #[error("work item not found: {0}")]
    WorkItemNotFound(Uuid),
    #[error("thread not found: {0}")]
    ThreadNotFound(Uuid),
    #[error("delivery not found: {0}")]
    DeliveryNotFound(Uuid),
    #[error("agent not found: {0}")]
    AgentNotFound(String),
    #[error("skill not found: {0}")]
    SkillNotFound(String),
    #[error("skill file not found: {skill}/{path}")]
    SkillFileNotFound { skill: String, path: String },
    #[error("trigger not found: {0}")]
    TriggerNotFound(Uuid),
    #[error("run not found: {0}")]
    RunNotFound(Uuid),
    #[error("workspace not found: {0}")]
    WorkspaceNotFound(Uuid),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("rate limited; retry after {retry_after} seconds")]
    RateLimited { retry_after: u64 },
    #[error("model token budget exhausted")]
    BudgetExhausted,
    #[error("bulk decision request failed")]
    DecisionBulkFailures {
        failures: Vec<DecisionBulkFailure>,
        conflict: bool,
    },
    #[error("gone: {0}")]
    Gone(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("org not found: {0}")]
    OrgNotFound(Uuid),
    #[error("persona not found: {0}")]
    PersonaNotFound(Uuid),
    #[error("user story not found: {0}")]
    UserStoryNotFound(Uuid),
    #[error("job not found: {0}")]
    JobNotFound(Uuid),
    #[error("persona version not found: {persona_id} version {version}")]
    PersonaVersionNotFound { persona_id: Uuid, version: i32 },
    #[error("roster entry not found for project {project_id} and persona {persona_id}")]
    RosterEntryNotFound { project_id: Uuid, persona_id: Uuid },
    #[error("persona version conflict: current version {}", current.version)]
    PersonaConflict {
        current: Box<crate::domain::Persona>,
    },
    #[error("discovery batch operation {index} failed: {source}")]
    DiscoveryBatchOperation { index: usize, source: Box<Error> },
    #[error("invite not found: {0}")]
    InviteNotFound(Uuid),
    #[error("invite not found")]
    InviteTokenNotFound,
    #[error("agent failed: {0}")]
    Agent(String),
    #[error("spec failed: {0}")]
    Spec(String),
    #[error("build failed: {0}")]
    Build(String),
    #[error("deploy failed: {0}")]
    Deploy(String),
    #[error("repository failed: {0}")]
    Repository(String),
    /// A self-authored failure message that already reads as a complete sentence.
    /// It is surfaced verbatim, so it must never carry remote-derived text.
    #[error("{0}")]
    Reported(String),
    #[error("store failed: {0}")]
    Store(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("configuration error: {0}")]
    Config(String),
    #[error("chat failed: {0}")]
    Chat(String),
    #[error("webhook failed: {0}")]
    Webhook(String),
    #[error("workspace failed: {0}")]
    Workspace(String),
    #[error("forge request failed: {0}")]
    Forge(String),
    #[error("run failed: {0}")]
    Run(String),
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("invalid authentication state: {0}")]
    AuthState(String),
    #[error(transparent)]
    BuiltinSkills(#[from] crate::skills::CatalogError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_text_is_stable_for_surfaces() {
        let id = Uuid::nil();
        assert_eq!(
            Error::ProjectNotFound(id).to_string(),
            format!("project not found: {id}")
        );
        assert_eq!(
            Error::AttemptNotFound(id).to_string(),
            format!("attempt not found: {id}")
        );
        assert_eq!(
            Error::Repository("push rejected".into()).to_string(),
            "repository failed: push rejected"
        );
        assert_eq!(
            Error::Reported("the project repository could not be cloned (git exited 128)".into())
                .to_string(),
            "the project repository could not be cloned (git exited 128)"
        );
        assert_eq!(
            Error::Config("WORKBENCH_FORGEJO_OWNER is required".into()).to_string(),
            "configuration error: WORKBENCH_FORGEJO_OWNER is required"
        );
        assert_eq!(
            Error::InvalidRequest("prompt must not be empty".into()).to_string(),
            "invalid request: prompt must not be empty"
        );
    }
}
